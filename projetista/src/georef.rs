// SPDX-License-Identifier: GPL-3.0-or-later
//! Georeferencing primitives: the `Transform` that turns drawing coordinates
//! into latitude/longitude, geocoding, and fitting a drawing to a known
//! reference location.
//!
//! The classic "the drawing landed in the ocean" problem comes from a wrong
//! UTM zone, the wrong hemisphere (missing 10,000,000 m false northing),
//! swapped X/Y, a drawing in millimetres, or local (0,0-based) coordinates.
//! `fit_to_reference` tries all of these against a known location.

use crate::geo::{self, Datum, Similarity};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Transform {
    pub zone: u8,
    pub south: bool,
    pub datum: Datum,
    /// Coordinates are already degrees (x = lon, y = lat).
    pub geographic: bool,
    pub swap_xy: bool,
    /// Drawing units -> projected metres (scale, rotation, offset).
    pub pre: Similarity,
    /// Manual adjustment made by the user, in projected metres.
    #[serde(default)]
    pub adjust: Similarity,
    #[serde(default)]
    pub description: String,
}

impl Transform {
    pub fn utm(zone: u8, south: bool, datum: Datum) -> Self {
        Transform {
            zone,
            south,
            datum,
            geographic: false,
            swap_xy: false,
            pre: Similarity::default(),
            adjust: Similarity::default(),
            description: String::new(),
        }
    }
    fn input(&self, p: (f64, f64)) -> (f64, f64) {
        if self.swap_xy { (p.1, p.0) } else { p }
    }
    /// Drawing coordinate -> projected metres (UTM in `datum`).
    pub fn to_metres(&self, p: (f64, f64)) -> (f64, f64) {
        if self.geographic {
            let (la, lo) = self.datum.to_sirgas(p.1, p.0);
            return geo::sirgas_to_utm(la, lo, self.zone, self.south, self.datum);
        }
        self.adjust.apply(self.pre.apply(self.input(p)))
    }
    /// Drawing coordinate -> (lat, lon) SIRGAS 2000 / WGS84.
    pub fn to_geo(&self, p: (f64, f64)) -> (f64, f64) {
        if self.geographic && self.adjust == Similarity::default() {
            return self.datum.to_sirgas(p.1, p.0);
        }
        let (e, n) = if self.geographic {
            self.adjust.apply(self.to_metres(p))
        } else {
            self.to_metres(p)
        };
        geo::utm_to_sirgas(e, n, self.zone, self.south, self.datum)
    }
}

pub fn user_agent() -> String {
    format!(
        "Projetista/{} (+https://github.com/23Edu4rd0/challenge1-data-science)",
        env!("CARGO_PKG_VERSION")
    )
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(true)
        .timeout(std::time::Duration::from_secs(15))
        .build()
}

#[derive(Debug, Clone, Serialize)]
pub struct Place {
    pub label: String,
    pub lat: f64,
    pub lon: f64,
}

/// Geocodes free text with OpenStreetMap Nominatim.
pub fn search(query: &str, limit: usize) -> Result<Vec<Place>> {
    let resp: serde_json::Value = agent()
        .get("https://nominatim.openstreetmap.org/search")
        .set("User-Agent", &user_agent())
        .query("q", query)
        .query("format", "json")
        .query("limit", &limit.to_string())
        .call()
        .context("GEOCODER_OFFLINE: could not reach the address search service (no internet?)")?
        .into_json()?;
    Ok(resp
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| {
                    Some(Place {
                        label: r["display_name"].as_str()?.to_string(),
                        lat: r["lat"].as_str()?.parse().ok()?,
                        lon: r["lon"].as_str()?.parse().ok()?,
                    })
                })
                .collect()
        })
        .unwrap_or_default())
}

/// Best match for an address.
pub fn geocode(address: &str) -> Result<Place> {
    search(address, 1)?.into_iter().next().context(
        "ADDRESS_NOT_FOUND: address not found; try a simpler address (street, number, city)",
    )
}

pub fn parse_latlon(s: &str) -> Result<(f64, f64)> {
    let v: Vec<f64> = s
        .split([',', ';', ' '])
        .filter(|x| !x.is_empty())
        .map(|x| x.trim().parse())
        .collect::<Result<_, _>>()?;
    if v.len() != 2 || v[0].abs() > 90.0 || v[1].abs() > 180.0 {
        bail!("use the format \"-23.55, -46.63\" (latitude, longitude)");
    }
    Ok((v[0], v[1]))
}

/// Representative point of a drawing (median, robust to stray entities).
pub fn center(pts: &[(f64, f64)]) -> (f64, f64) {
    let med = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    (
        med(pts.iter().map(|p| p.0).collect()),
        med(pts.iter().map(|p| p.1).collect()),
    )
}

/// Do these coordinates look like longitude/latitude degrees?
pub fn looks_geographic(pts: &[(f64, f64)]) -> bool {
    let c = center(pts);
    (c.0 != 0.0 || c.1 != 0.0) && pts.iter().all(|p| p.0.abs() <= 180.0 && p.1.abs() <= 90.0) && {
        // a local drawing in metres that happens to be small would also pass, so
        // require a spread typical of degrees (< ~0.5° across)
        let (minx, maxx) = pts
            .iter()
            .fold((f64::MAX, f64::MIN), |a, p| (a.0.min(p.0), a.1.max(p.0)));
        maxx - minx < 0.5 && c.0.abs() > 1.0 && c.1.abs() > 1.0
    }
}

#[derive(Debug, Clone)]
pub struct FitOptions {
    pub zone: Option<u8>,
    pub south: Option<bool>,
    pub datum: Datum,
    pub tolerance_km: f64,
    pub force_local: bool,
    /// Metres per drawing unit, if known.
    pub unit_metres: Option<f64>,
}

/// Finds the interpretation that puts the drawing closest to `reference`
/// (lat, lon). Falls back to centring a local drawing on the reference.
/// Returns the transform and the distance (m) between drawing centre and reference
/// (`None` when the drawing was treated as local).
pub fn fit_to_reference(
    pts: &[(f64, f64)],
    reference: (f64, f64),
    op: &FitOptions,
) -> Result<(Transform, Option<f64>)> {
    if pts.is_empty() {
        bail!("the drawing has no entities with coordinates");
    }
    let c = center(pts);
    let (rlat, rlon) = reference;
    let ref_zone = op.zone.unwrap_or_else(|| geo::zone_of(rlon));

    if looks_geographic(pts) && !op.force_local {
        let t = Transform {
            geographic: true,
            description: "coordinates already in degrees (lon/lat)".into(),
            ..Transform::utm(geo::zone_of(c.0), c.1 < 0.0, op.datum)
        };
        let (la, lo) = t.to_geo(c);
        if geo::distance(la, lo, rlat, rlon) < op.tolerance_km * 1000.0 {
            return Ok((t, Some(geo::distance(la, lo, rlat, rlon))));
        }
    }

    let zones: Vec<u8> = match op.zone {
        Some(z) => vec![z],
        None => [ref_zone as i32 - 1, ref_zone as i32, ref_zone as i32 + 1]
            .iter()
            .filter(|z| (1..=60).contains(*z))
            .map(|z| *z as u8)
            .collect(),
    };
    let hemis: Vec<bool> = op
        .south
        .map(|s| vec![s])
        .unwrap_or_else(|| vec![true, false]);
    let scales: Vec<f64> = match op.unit_metres {
        Some(u) => vec![u, 1.0],
        None => vec![1.0, 0.001, 0.01],
    };

    let mut best: Option<(f64, Transform)> = None;
    if !op.force_local {
        for &zone in &zones {
            for &south in &hemis {
                for &scale in &scales {
                    for swap_xy in [false, true] {
                        let t = Transform {
                            swap_xy,
                            pre: Similarity {
                                a: scale,
                                ..Default::default()
                            },
                            ..Transform::utm(zone, south, op.datum)
                        };
                        let (la, lo) = t.to_geo(c);
                        if !la.is_finite() || !lo.is_finite() {
                            continue;
                        }
                        let d = geo::distance(la, lo, rlat, rlon);
                        if best.as_ref().map(|m| d < m.0).unwrap_or(true) {
                            best = Some((d, t));
                        }
                    }
                }
            }
        }
    }
    if let Some((d, mut t)) = best
        && d <= op.tolerance_km * 1000.0
    {
        let mut notes = vec![];
        if t.zone != geo::zone_of(rlon) {
            notes.push(format!(
                "zone {} (the address is in zone {})",
                t.zone,
                geo::zone_of(rlon)
            ));
        }
        if t.pre.a != 1.0 {
            notes.push(format!("scale ×{} (drawing was not in metres)", t.pre.a));
        }
        if t.swap_xy {
            notes.push("X and Y were swapped".into());
        }
        t.description = format!(
            "UTM zone {}{} {}, drawing centre {:.2} km from the reference{}",
            t.zone,
            if t.south { "S" } else { "N" },
            t.datum.name(),
            d / 1000.0,
            if notes.is_empty() {
                String::new()
            } else {
                format!(" — fixed: {}", notes.join(", "))
            }
        );
        return Ok((t, Some(d)));
    }

    // Local drawing: move its centre onto the reference.
    let south = rlat < 0.0;
    let zone = geo::zone_of(rlon);
    let (e, n) = geo::sirgas_to_utm(rlat, rlon, zone, south, op.datum);
    let s = op.unit_metres.unwrap_or(1.0);
    Ok((
        Transform {
            pre: Similarity { a: s, b: 0.0, tx: e - c.0 * s, ty: n - c.1 * s },
            description: "local coordinates — drawing centred on the reference location (no rotation; use Adjust to fine-tune)".into(),
            ..Transform::utm(zone, south, op.datum)
        },
        None,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn op() -> FitOptions {
        FitOptions {
            zone: None,
            south: None,
            datum: Datum::Sirgas2000,
            tolerance_km: 30.0,
            force_local: false,
            unit_metres: None,
        }
    }
    #[test]
    fn fixes_hemisphere_and_zone() {
        let (lat, lon) = (-22.9068, -43.1729);
        let (e, n) = geo::sirgas_to_utm(lat, lon, 23, true, Datum::Sirgas2000);
        let pts = vec![(e, n - 10_000_000.0)];
        let (t, _) = fit_to_reference(&pts, (lat, lon), &op()).unwrap();
        let (la, lo) = t.to_geo(pts[0]);
        assert!(geo::distance(la, lo, lat, lon) < 50.0, "{}", t.description);
    }
    #[test]
    fn local_goes_to_reference() {
        let (t, d) = fit_to_reference(
            &[(0.0, 0.0), (100.0, 50.0), (10.0, 10.0)],
            (-23.55, -46.63),
            &op(),
        )
        .unwrap();
        assert!(d.is_none());
        let (la, lo) = t.to_geo((10.0, 10.0));
        assert!(geo::distance(la, lo, -23.55, -46.63) < 1.0);
    }
    #[test]
    fn millimetres() {
        let (lat, lon) = (-15.79, -47.88);
        let (e, n) = geo::sirgas_to_utm(lat, lon, 23, true, Datum::Sirgas2000);
        let (t, _) = fit_to_reference(&[(e * 1000.0, n * 1000.0)], (lat, lon), &op()).unwrap();
        assert_eq!(t.pre.a, 0.001);
    }
    #[test]
    fn sad69_drawing() {
        let (lat, lon) = (-23.55, -46.63);
        let (e, n) = geo::sirgas_to_utm(lat, lon, 23, true, Datum::Sad69);
        let mut o = op();
        o.datum = Datum::Sad69;
        let (t, _) = fit_to_reference(&[(e, n)], (lat, lon), &o).unwrap();
        let (la, lo) = t.to_geo((e, n));
        assert!(geo::distance(la, lo, lat, lon) < 0.05);
    }
    #[test]
    fn adjust_moves_and_round_trips_json() {
        let mut t = Transform::utm(23, true, Datum::Sirgas2000);
        t.adjust = Similarity::about((333_000.0, 7_394_000.0), 0.0, 1.0, 10.0, 0.0);
        let p = (333_000.0, 7_394_000.0);
        assert!((t.to_metres(p).0 - 333_010.0).abs() < 1e-9);
        let back: Transform = serde_json::from_str(&serde_json::to_string(&t).unwrap()).unwrap();
        assert_eq!(back, t);
    }
}
