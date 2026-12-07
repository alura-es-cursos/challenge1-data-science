// SPDX-License-Identifier: GPL-3.0-or-later
//! Geodesy: UTM <-> geographic conversion, datum transformation
//! (SAD69 and Córrego Alegre -> SIRGAS 2000 using the official IBGE
//! parameters), 2D similarity fitting and planar measurements.
#![allow(non_snake_case)]

use serde::{Deserialize, Serialize};

const K0: f64 = 0.9996;

/// Reference ellipsoid (semi-major axis, flattening).
#[derive(Debug, Clone, Copy)]
pub struct Ellipsoid {
    pub a: f64,
    pub f: f64,
}
pub const GRS80: Ellipsoid = Ellipsoid {
    a: 6_378_137.0,
    f: 1.0 / 298.257_222_101,
};
/// Reference Ellipsoid 1967 (SAD69).
pub const GRS67: Ellipsoid = Ellipsoid {
    a: 6_378_160.0,
    f: 1.0 / 298.25,
};
/// Hayford / International 1924 (Córrego Alegre).
pub const HAYFORD: Ellipsoid = Ellipsoid {
    a: 6_378_388.0,
    f: 1.0 / 297.0,
};

/// Horizontal datums used in Brazil.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, clap::ValueEnum, Default)]
#[serde(rename_all = "lowercase")]
pub enum Datum {
    /// SIRGAS 2000 (≈ WGS84) — current official datum
    #[default]
    #[serde(alias = "wgs84")]
    Sirgas2000,
    /// SAD69 (IBGE parameters)
    Sad69,
    /// Córrego Alegre (IBGE parameters)
    #[serde(alias = "corrego-alegre")]
    CorregoAlegre,
}

impl Datum {
    pub fn ellipsoid(self) -> Ellipsoid {
        match self {
            Datum::Sirgas2000 => GRS80,
            Datum::Sad69 => GRS67,
            Datum::CorregoAlegre => HAYFORD,
        }
    }
    /// Geocentric translation (m) from this datum to SIRGAS 2000 (IBGE R.PR 01/2005).
    fn delta(self) -> (f64, f64, f64) {
        match self {
            Datum::Sirgas2000 => (0.0, 0.0, 0.0),
            Datum::Sad69 => (-67.35, 3.88, -38.22),
            Datum::CorregoAlegre => (-205.57, 168.77, -4.12),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Datum::Sirgas2000 => "SIRGAS 2000",
            Datum::Sad69 => "SAD69",
            Datum::CorregoAlegre => "Córrego Alegre",
        }
    }
    /// EPSG code of the UTM projection in this datum, when one exists.
    pub fn epsg_utm(self, zone: u8, south: bool) -> Option<u32> {
        let z = zone as u32;
        match (self, south) {
            (Datum::Sirgas2000, true) if (17..=25).contains(&z) => Some(31960 + z),
            (Datum::Sirgas2000, false) if (17..=22).contains(&z) => Some(31954 + z),
            (Datum::Sad69, true) if (17..=25).contains(&z) => Some(29160 + z),
            (Datum::Sad69, false) if (18..=22).contains(&z) => Some(29100 + z),
            (Datum::CorregoAlegre, true) if (21..=25).contains(&z) => Some(22500 + z),
            _ => None,
        }
    }
    /// (lat, lon) in this datum -> (lat, lon) SIRGAS 2000.
    pub fn to_sirgas(self, lat: f64, lon: f64) -> (f64, f64) {
        if self == Datum::Sirgas2000 {
            return (lat, lon);
        }
        let (x, y, z) = geocentric(lat, lon, self.ellipsoid());
        let d = self.delta();
        geodetic(x + d.0, y + d.1, z + d.2, GRS80)
    }
    /// (lat, lon) SIRGAS 2000 -> (lat, lon) in this datum.
    #[allow(clippy::wrong_self_convention)] // reads as "datum.from_sirgas(lat, lon)"
    pub fn from_sirgas(self, lat: f64, lon: f64) -> (f64, f64) {
        if self == Datum::Sirgas2000 {
            return (lat, lon);
        }
        let (x, y, z) = geocentric(lat, lon, GRS80);
        let d = self.delta();
        geodetic(x - d.0, y - d.1, z - d.2, self.ellipsoid())
    }
}

/// What an EPSG code tells us about a drawing's coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Crs {
    Utm { datum: Datum, zone: u8, south: bool },
    Geographic { datum: Datum },
}

/// Decodes the EPSG codes commonly used in Brazil.
pub fn crs_from_epsg(code: u32) -> Option<Crs> {
    let utm = |datum, zone: u32, south| {
        Some(Crs::Utm {
            datum,
            zone: zone as u8,
            south,
        })
    };
    match code {
        4326 | 4674 => Some(Crs::Geographic {
            datum: Datum::Sirgas2000,
        }),
        4618 | 4291 => Some(Crs::Geographic {
            datum: Datum::Sad69,
        }),
        4225 => Some(Crs::Geographic {
            datum: Datum::CorregoAlegre,
        }),
        31977..=31985 => utm(Datum::Sirgas2000, code - 31960, true),
        31971..=31976 => utm(Datum::Sirgas2000, code - 31954, false),
        32701..=32760 => utm(Datum::Sirgas2000, code - 32700, true),
        32601..=32660 => utm(Datum::Sirgas2000, code - 32600, false),
        29177..=29185 => utm(Datum::Sad69, code - 29160, true),
        29118..=29122 => utm(Datum::Sad69, code - 29100, false),
        // deprecated SAD69 codes, still common in older drawings
        29187..=29195 => utm(Datum::Sad69, code - 29170, true),
        29168..=29172 => utm(Datum::Sad69, code - 29150, false),
        22521..=22525 => utm(Datum::CorregoAlegre, code - 22500, true),
        _ => None,
    }
}

fn geocentric(lat: f64, lon: f64, el: Ellipsoid) -> (f64, f64, f64) {
    let e2 = el.f * (2.0 - el.f);
    let (p, l) = (lat.to_radians(), lon.to_radians());
    let n = el.a / (1.0 - e2 * p.sin().powi(2)).sqrt();
    (
        n * p.cos() * l.cos(),
        n * p.cos() * l.sin(),
        n * (1.0 - e2) * p.sin(),
    )
}

fn geodetic(x: f64, y: f64, z: f64, el: Ellipsoid) -> (f64, f64) {
    let e2 = el.f * (2.0 - el.f);
    let p = (x * x + y * y).sqrt();
    let mut lat = (z / (p * (1.0 - e2))).atan();
    for _ in 0..10 {
        let n = el.a / (1.0 - e2 * lat.sin().powi(2)).sqrt();
        lat = ((z + e2 * n * lat.sin()) / p).atan();
    }
    (lat.to_degrees(), y.atan2(x).to_degrees())
}

/// UTM in the given datum -> (lat, lon) SIRGAS 2000.
pub fn utm_to_sirgas(e: f64, n: f64, zone: u8, south: bool, datum: Datum) -> (f64, f64) {
    let (la, lo) = utm_to_geo_el(e, n, zone, south, datum.ellipsoid());
    datum.to_sirgas(la, lo)
}

/// (lat, lon) SIRGAS 2000 -> UTM in the given datum.
pub fn sirgas_to_utm(lat: f64, lon: f64, zone: u8, south: bool, datum: Datum) -> (f64, f64) {
    let (la, lo) = datum.from_sirgas(lat, lon);
    geo_to_utm_el(la, lo, zone, south, datum.ellipsoid())
}

/// UTM zone from longitude.
pub fn zone_of(lon: f64) -> u8 {
    (((lon + 180.0) / 6.0).floor() as i32 + 1).clamp(1, 60) as u8
}

pub fn central_meridian(zone: u8) -> f64 {
    (zone as f64 - 1.0) * 6.0 - 180.0 + 3.0
}

/// (lat, lon) degrees -> (E, N) metres in the given zone.
pub fn geo_to_utm_el(lat: f64, lon: f64, zone: u8, south: bool, el: Ellipsoid) -> (f64, f64) {
    let (A, e2) = (el.a, el.f * (2.0 - el.f));
    let ep2 = e2 / (1.0 - e2);
    let phi = lat.to_radians();
    let lam = (lon - central_meridian(zone)).to_radians();
    let n = A / (1.0 - e2 * phi.sin().powi(2)).sqrt();
    let t = phi.tan().powi(2);
    let c = ep2 * phi.cos().powi(2);
    let a = phi.cos() * lam;
    let m = A
        * ((1.0 - e2 / 4.0 - 3.0 * e2 * e2 / 64.0 - 5.0 * e2.powi(3) / 256.0) * phi
            - (3.0 * e2 / 8.0 + 3.0 * e2 * e2 / 32.0 + 45.0 * e2.powi(3) / 1024.0)
                * (2.0 * phi).sin()
            + (15.0 * e2 * e2 / 256.0 + 45.0 * e2.powi(3) / 1024.0) * (4.0 * phi).sin()
            - (35.0 * e2.powi(3) / 3072.0) * (6.0 * phi).sin());
    let x = K0
        * n
        * (a + (1.0 - t + c) * a.powi(3) / 6.0
            + (5.0 - 18.0 * t + t * t + 72.0 * c - 58.0 * ep2) * a.powi(5) / 120.0)
        + 500_000.0;
    let mut y = K0
        * (m + n
            * phi.tan()
            * (a * a / 2.0
                + (5.0 - t + 9.0 * c + 4.0 * c * c) * a.powi(4) / 24.0
                + (61.0 - 58.0 * t + t * t + 600.0 * c - 330.0 * ep2) * a.powi(6) / 720.0));
    if south {
        y += 10_000_000.0;
    }
    (x, y)
}

/// (E, N) metres -> (lat, lon) degrees.
pub fn utm_to_geo_el(e: f64, n: f64, zone: u8, south: bool, el: Ellipsoid) -> (f64, f64) {
    let (A, e2) = (el.a, el.f * (2.0 - el.f));
    let ep2 = e2 / (1.0 - e2);
    let x = e - 500_000.0;
    let y = if south { n - 10_000_000.0 } else { n };
    let m = y / K0;
    let mu = m / (A * (1.0 - e2 / 4.0 - 3.0 * e2 * e2 / 64.0 - 5.0 * e2.powi(3) / 256.0));
    let e1 = (1.0 - (1.0 - e2).sqrt()) / (1.0 + (1.0 - e2).sqrt());
    let phi1 = mu
        + (3.0 * e1 / 2.0 - 27.0 * e1.powi(3) / 32.0) * (2.0 * mu).sin()
        + (21.0 * e1 * e1 / 16.0 - 55.0 * e1.powi(4) / 32.0) * (4.0 * mu).sin()
        + (151.0 * e1.powi(3) / 96.0) * (6.0 * mu).sin()
        + (1097.0 * e1.powi(4) / 512.0) * (8.0 * mu).sin();
    let n1 = A / (1.0 - e2 * phi1.sin().powi(2)).sqrt();
    let t1 = phi1.tan().powi(2);
    let c1 = ep2 * phi1.cos().powi(2);
    let r1 = A * (1.0 - e2) / (1.0 - e2 * phi1.sin().powi(2)).powf(1.5);
    let d = x / (n1 * K0);
    let lat = phi1
        - (n1 * phi1.tan() / r1)
            * (d * d / 2.0
                - (5.0 + 3.0 * t1 + 10.0 * c1 - 4.0 * c1 * c1 - 9.0 * ep2) * d.powi(4) / 24.0
                + (61.0 + 90.0 * t1 + 298.0 * c1 + 45.0 * t1 * t1 - 252.0 * ep2 - 3.0 * c1 * c1)
                    * d.powi(6)
                    / 720.0);
    let lon = (d - (1.0 + 2.0 * t1 + c1) * d.powi(3) / 6.0
        + (5.0 - 2.0 * c1 + 28.0 * t1 - 3.0 * c1 * c1 + 8.0 * ep2 + 24.0 * t1 * t1) * d.powi(5)
            / 120.0)
        / phi1.cos();
    (lat.to_degrees(), central_meridian(zone) + lon.to_degrees())
}

/// Great-circle distance in metres (haversine).
pub fn distance(lat1: f64, lon1: f64, lat2: f64, lon2: f64) -> f64 {
    let r = 6_371_008.8;
    let (p1, p2) = (lat1.to_radians(), lat2.to_radians());
    let dp = p2 - p1;
    let dl = (lon2 - lon1).to_radians();
    let h = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * r * h.sqrt().asin()
}

/// Length of a planar polyline.
pub fn length(pts: &[(f64, f64)]) -> f64 {
    pts.windows(2)
        .map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt())
        .sum()
}

/// Area of a planar polygon (shoelace).
pub fn area(pts: &[(f64, f64)]) -> f64 {
    if pts.len() < 3 {
        return 0.0;
    }
    let mut s = 0.0;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        s += a.0 * b.1 - b.0 * a.1;
    }
    s.abs() / 2.0
}

/// A (source, target) pair of planar points.
pub type ControlPoint = ((f64, f64), (f64, f64));

/// 2D similarity: x' = a·x − b·y + tx ; y' = b·x + a·y + ty
/// (rotation + uniform scale + translation).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Similarity {
    pub a: f64,
    pub b: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Default for Similarity {
    fn default() -> Self {
        Similarity {
            a: 1.0,
            b: 0.0,
            tx: 0.0,
            ty: 0.0,
        }
    }
}

impl Similarity {
    pub fn apply(&self, p: (f64, f64)) -> (f64, f64) {
        (
            self.a * p.0 - self.b * p.1 + self.tx,
            self.b * p.0 + self.a * p.1 + self.ty,
        )
    }
    pub fn scale(&self) -> f64 {
        self.a.hypot(self.b)
    }
    #[allow(dead_code)]
    pub fn rotation_deg(&self) -> f64 {
        self.b.atan2(self.a).to_degrees()
    }
    /// Least-squares fit from (source, target) pairs. One pair gives a pure
    /// translation; two or more give rotation + scale too.
    pub fn fit(pairs: &[ControlPoint]) -> Option<Similarity> {
        match pairs.len() {
            0 => None,
            1 => {
                let (s, t) = pairs[0];
                Some(Similarity {
                    a: 1.0,
                    b: 0.0,
                    tx: t.0 - s.0,
                    ty: t.1 - s.1,
                })
            }
            n => {
                let n = n as f64;
                let (mut sx, mut sy, mut tx, mut ty) = (0.0, 0.0, 0.0, 0.0);
                for (s, t) in pairs {
                    sx += s.0;
                    sy += s.1;
                    tx += t.0;
                    ty += t.1;
                }
                let (sx, sy, tx, ty) = (sx / n, sy / n, tx / n, ty / n);
                let (mut num_a, mut num_b, mut den) = (0.0, 0.0, 0.0);
                for (s, t) in pairs {
                    let (x, y) = (s.0 - sx, s.1 - sy);
                    let (u, v) = (t.0 - tx, t.1 - ty);
                    num_a += x * u + y * v;
                    num_b += x * v - y * u;
                    den += x * x + y * y;
                }
                if den < 1e-12 {
                    return Similarity::fit(&pairs[..1]);
                }
                let (a, b) = (num_a / den, num_b / den);
                Some(Similarity {
                    a,
                    b,
                    tx: tx - (a * sx - b * sy),
                    ty: ty - (b * sx + a * sy),
                })
            }
        }
    }
    /// Rotation/scale about `center`, then a translation.
    #[allow(dead_code)]
    pub fn about(
        center: (f64, f64),
        rotation_deg: f64,
        scale: f64,
        dx: f64,
        dy: f64,
    ) -> Similarity {
        let (s, c) = rotation_deg.to_radians().sin_cos();
        let (a, b) = (scale * c, scale * s);
        Similarity {
            a,
            b,
            tx: center.0 - (a * center.0 - b * center.1) + dx,
            ty: center.1 - (b * center.0 + a * center.1) + dy,
        }
    }
}

/// Douglas–Peucker simplification of a planar polyline.
pub fn simplify(pts: &[(f64, f64)], tol: f64) -> Vec<usize> {
    if pts.len() < 3 || tol <= 0.0 {
        return (0..pts.len()).collect();
    }
    let mut keep = vec![false; pts.len()];
    keep[0] = true;
    keep[pts.len() - 1] = true;
    let mut stack = vec![(0, pts.len() - 1)];
    while let Some((i, j)) = stack.pop() {
        let (a, b) = (pts[i], pts[j]);
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        let mut best = (0.0, 0);
        for (k, p) in pts.iter().enumerate().take(j).skip(i + 1) {
            let d = if len < 1e-12 {
                (p.0 - a.0).hypot(p.1 - a.1)
            } else {
                ((p.0 - a.0) * dy - (p.1 - a.1) * dx).abs() / len
            };
            if d > best.0 {
                best = (d, k);
            }
        }
        if best.0 > tol {
            keep[best.1] = true;
            stack.push((i, best.1));
            stack.push((best.1, j));
        }
    }
    keep.iter()
        .enumerate()
        .filter(|(_, k)| **k)
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn round_trip() {
        // Praça da Sé, São Paulo
        let (lat, lon) = (-23.5503, -46.6340);
        let z = zone_of(lon);
        assert_eq!(z, 23);
        let (e, n) = geo_to_utm_el(lat, lon, z, true, GRS80);
        assert!((e - 333_400.0).abs() < 200.0, "E={e}");
        assert!((n - 7_394_600.0).abs() < 300.0, "N={n}");
        let (la, lo) = utm_to_geo_el(e, n, z, true, GRS80);
        assert!((la - lat).abs() < 1e-6 && (lo - lon).abs() < 1e-6);
    }
    #[test]
    fn datums() {
        let (lat, lon) = (-23.5503, -46.6340);
        for d in [Datum::Sad69, Datum::CorregoAlegre] {
            let (a, b) = d.to_sirgas(lat, lon);
            let dist = distance(lat, lon, a, b);
            assert!(dist > 20.0 && dist < 120.0, "{d:?} {dist}");
            let (c, e) = d.from_sirgas(a, b);
            assert!((c - lat).abs() < 1e-8 && (e - lon).abs() < 1e-8);
            let (ee, nn) = sirgas_to_utm(lat, lon, 23, true, d);
            let (x, y) = utm_to_sirgas(ee, nn, 23, true, d);
            assert!(distance(lat, lon, x, y) < 0.01);
        }
    }
    #[test]
    fn epsg() {
        let sad = |zone| {
            Some(Crs::Utm {
                datum: Datum::Sad69,
                zone,
                south: true,
            })
        };
        assert_eq!(crs_from_epsg(29183), sad(23));
        assert_eq!(crs_from_epsg(29193), sad(23), "deprecated SAD69 code");
        assert_eq!(Datum::Sad69.epsg_utm(23, true), Some(29183));
        assert_eq!(
            crs_from_epsg(31983),
            Some(Crs::Utm {
                datum: Datum::Sirgas2000,
                zone: 23,
                south: true
            })
        );
        assert_eq!(
            crs_from_epsg(29193 - 10),
            Some(Crs::Utm {
                datum: Datum::Sad69,
                zone: 23,
                south: true
            })
        );
        for d in [Datum::Sirgas2000, Datum::Sad69, Datum::CorregoAlegre] {
            let code = d.epsg_utm(23, true).unwrap();
            assert_eq!(
                crs_from_epsg(code),
                Some(Crs::Utm {
                    datum: d,
                    zone: 23,
                    south: true
                })
            );
        }
    }
    #[test]
    fn similarity_fit() {
        let t = Similarity::about((10.0, 5.0), 30.0, 2.0, 100.0, -50.0);
        let src = [(0.0, 0.0), (10.0, 0.0), (3.0, 7.0)];
        let pairs: Vec<_> = src.iter().map(|p| (*p, t.apply(*p))).collect();
        let f = Similarity::fit(&pairs).unwrap();
        assert!((f.rotation_deg() - 30.0).abs() < 1e-9 && (f.scale() - 2.0).abs() < 1e-9);
        let q = f.apply((4.0, 4.0));
        let r = t.apply((4.0, 4.0));
        assert!((q.0 - r.0).abs() < 1e-6 && (q.1 - r.1).abs() < 1e-6);
    }
    #[test]
    fn douglas_peucker() {
        let pts = [
            (0.0, 0.0),
            (1.0, 0.01),
            (2.0, -0.01),
            (3.0, 5.0),
            (4.0, 0.0),
        ];
        assert_eq!(simplify(&pts, 0.5), vec![0, 2, 3, 4]);
        assert_eq!(simplify(&pts, 0.0).len(), 5);
    }
}
