// SPDX-License-Identifier: GPL-3.0-or-later
//! High-level operations shared by the command line and the user interface.

use crate::cad::{Drawing, Kind};
use crate::geo::{self, Datum};
use crate::georef::Transform;
use crate::kml;
use crate::kmz::{Doc, Geom, Placemark, Style};
use crate::pptx::Row;
use anyhow::{Result, bail};
use std::collections::BTreeMap;

/// Keeps only the chosen layers (empty = all) and optionally drops texts.
pub fn filter(d: &mut Drawing, layers: &[String], skip_texts: bool) {
    if !layers.is_empty() {
        d.entities
            .retain(|e| layers.iter().any(|c| c.eq_ignore_ascii_case(&e.layer)));
    }
    if skip_texts {
        d.entities.retain(|e| e.kind != Kind::Text);
    }
}

/// Layers and entity counts.
pub fn layers(d: &Drawing) -> Vec<(String, usize)> {
    let mut m: BTreeMap<String, usize> = BTreeMap::new();
    for e in &d.entities {
        *m.entry(e.layer.clone()).or_default() += 1;
    }
    m.into_iter().collect()
}

/// Converts a georeferenced drawing into a KML document: one folder per layer,
/// with layer, block, text, block attributes and measurements as fields.
pub fn cad_to_doc(d: &Drawing, t: &Transform, name: &str) -> Doc {
    let mut doc = Doc {
        name: name.to_string(),
        ..Default::default()
    };
    for e in &d.entities {
        let gp: Vec<(f64, f64)> = e
            .pts
            .iter()
            .map(|p| {
                let (la, lo) = t.to_geo(*p);
                (lo, la)
            })
            .collect();
        let m: Vec<(f64, f64)> = e.pts.iter().map(|p| t.to_metres(*p)).collect();
        let mut f: BTreeMap<String, String> = BTreeMap::new();
        f.insert("layer".into(), e.layer.clone());
        f.insert("cad_type".into(), e.cad_type.clone());
        if let Some(b) = &e.block {
            f.insert("block".into(), b.clone());
        }
        if let Some(tx) = &e.text {
            f.insert("text".into(), tx.clone());
        }
        for (k, v) in &e.attributes {
            f.insert(k.clone(), v.clone());
        }
        let geom = match e.kind {
            Kind::Line => {
                f.insert("length_m".into(), format!("{:.2}", geo::length(&m)));
                Geom::Line(gp)
            }
            Kind::Polygon => {
                f.insert("area_m2".into(), format!("{:.2}", geo::area(&m)));
                let mut ring = gp.clone();
                ring.push(gp[0]);
                Geom::Polygon(vec![ring])
            }
            _ => {
                f.insert("utm_e".into(), format!("{:.2}", m[0].0));
                f.insert("utm_n".into(), format!("{:.2}", m[0].1));
                Geom::Point(gp[0])
            }
        };
        let label = e
            .text
            .clone()
            .or_else(|| {
                e.attributes.values().next().map(|v| {
                    format!("{} {}", e.block.clone().unwrap_or_default(), v)
                        .trim()
                        .to_string()
                })
            })
            .or_else(|| e.block.clone())
            .unwrap_or_default();
        let mut style = Style::for_color(&kml::color_for(&e.layer));
        if e.kind == Kind::Text {
            // texts: label only, small dot
            style.icon_scale = Some(0.4);
        }
        if !doc.groups.contains(&e.layer) {
            doc.groups.push(e.layer.clone());
        }
        doc.placemarks.push(Placemark {
            name: label,
            description: String::new(),
            group: e.layer.clone(),
            fields: f,
            style,
            geom,
        });
    }
    doc
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct TakeoffRow {
    pub kind: String,
    pub layer: String,
    pub block: String,
    pub count: usize,
    pub length_m: f64,
    pub area_m2: f64,
}

/// Quantity takeoff: length per layer, areas and block counts.
pub fn takeoff(d: &Drawing, scale: f64) -> Vec<TakeoffRow> {
    let mut by_layer: BTreeMap<String, (usize, f64, f64)> = BTreeMap::new();
    let mut blocks: BTreeMap<(String, String), usize> = BTreeMap::new();
    for e in &d.entities {
        let pts: Vec<(f64, f64)> = e.pts.iter().map(|p| (p.0 * scale, p.1 * scale)).collect();
        let q = by_layer.entry(e.layer.clone()).or_default();
        q.0 += 1;
        match e.kind {
            Kind::Line => q.1 += geo::length(&pts),
            Kind::Polygon => {
                let mut ring = pts.clone();
                ring.push(pts[0]);
                q.1 += geo::length(&ring);
                q.2 += geo::area(&pts);
            }
            _ => {}
        }
        if let Some(b) = &e.block {
            *blocks.entry((e.layer.clone(), b.clone())).or_default() += 1;
        }
    }
    let mut rows: Vec<TakeoffRow> = by_layer
        .into_iter()
        .map(|(layer, (count, length_m, area_m2))| TakeoffRow {
            kind: "layer".into(),
            layer,
            block: String::new(),
            count,
            length_m,
            area_m2,
        })
        .collect();
    rows.extend(
        blocks
            .into_iter()
            .map(|((layer, block), count)| TakeoffRow {
                kind: "block".into(),
                layer,
                block,
                count,
                length_m: 0.0,
                area_m2: 0.0,
            }),
    );
    rows
}

/// CSV with `;` and decimal comma, which opens correctly in Excel set to Portuguese or English.
pub fn takeoff_csv(rows: &[TakeoffRow]) -> String {
    let n = |v: f64| {
        if v == 0.0 {
            String::new()
        } else {
            format!("{v:.2}").replace('.', ",")
        }
    };
    let mut s = String::from("\u{feff}kind;layer;block;count;length_m;area_m2\n");
    for r in rows {
        s += &format!(
            "{};{};{};{};{};{}\n",
            r.kind,
            r.layer,
            r.block,
            r.count,
            n(r.length_m),
            n(r.area_m2)
        );
    }
    s
}

pub struct PointOptions {
    pub col_a: String,
    pub col_b: String,
    /// When set, the columns are UTM easting/northing.
    pub zone: Option<u8>,
    pub south: bool,
    pub datum: Datum,
    pub name: Option<String>,
    pub group_by: Option<String>,
}

/// Spreadsheet of points -> KML document.
pub fn points_to_doc(rows: &[Row], title: &str, op: &PointOptions) -> Result<(Doc, String)> {
    let mut doc = Doc {
        name: title.to_string(),
        ..Default::default()
    };
    let mut skipped = 0;
    let get = |l: &Row, c: &str| {
        l.get(c)
            .or_else(|| {
                l.iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case(c))
                    .map(|(_, v)| v)
            })
            .cloned()
    };
    for (i, l) in rows.iter().enumerate() {
        let num = |c: &str| get(l, c).and_then(|v| v.trim().replace(',', ".").parse::<f64>().ok());
        let (Some(a), Some(b)) = (num(&op.col_a), num(&op.col_b)) else {
            skipped += 1;
            continue;
        };
        let (la, lo) = match op.zone {
            Some(z) => geo::utm_to_sirgas(a, b, z, op.south, op.datum),
            None => op.datum.to_sirgas(a, b),
        };
        if !(la.abs() <= 90.0 && lo.abs() <= 180.0) {
            skipped += 1;
            continue;
        }
        let g = op
            .group_by
            .as_deref()
            .and_then(|c| get(l, c))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Points".into());
        let n = op
            .name
            .as_deref()
            .and_then(|c| get(l, c))
            .unwrap_or_else(|| format!("{}", i + 1));
        if !doc.groups.contains(&g) {
            doc.groups.push(g.clone());
        }
        doc.placemarks.push(Placemark {
            name: n,
            description: String::new(),
            group: g.clone(),
            fields: l.clone(),
            style: Style::for_color(&kml::color_for(&g)),
            geom: Geom::Point((lo, la)),
        });
    }
    if doc.placemarks.is_empty() {
        bail!(
            "NO_POINTS: no row has valid coordinates in columns \"{}\" and \"{}\"",
            op.col_a,
            op.col_b
        );
    }
    let msg = format!(
        "{} points in {} groups; {} rows without coordinates skipped",
        doc.placemarks.len(),
        doc.groups.len(),
        skipped
    );
    Ok((doc, msg))
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CoordRow {
    pub datum: String,
    pub lat: String,
    pub lon: String,
    pub utm: String,
    pub epsg: String,
}

/// Converts a coordinate and returns the same position in the three datums.
/// Input: "lat, lon" or "E N zone[S|N]", in `datum`.
pub fn coord(text: &str, datum: Datum) -> Result<Vec<CoordRow>> {
    let parts: Vec<&str> = text
        .split([' ', ',', ';', '\t'])
        .filter(|s| !s.is_empty())
        .collect();
    let (lat, lon) = match parts.len() {
        2 => {
            let (a, b) = (parts[0].parse::<f64>()?, parts[1].parse::<f64>()?);
            datum.to_sirgas(a, b)
        }
        3 => {
            let (e, n) = (parts[0].parse::<f64>()?, parts[1].parse::<f64>()?);
            let z = parts[2].to_uppercase();
            let south = !z.ends_with('N');
            let zone: u8 = z.trim_end_matches(['S', 'N']).parse()?;
            geo::utm_to_sirgas(e, n, zone, south, datum)
        }
        4 => {
            return coord(
                &format!("{} {} {}{}", parts[0], parts[1], parts[2], parts[3]),
                datum,
            );
        }
        _ => bail!("use \"lat, lon\" or \"E N zone\" (e.g. 333400 7394600 23S)"),
    };
    let zone = geo::zone_of(lon);
    let south = lat < 0.0;
    Ok([Datum::Sirgas2000, Datum::Sad69, Datum::CorregoAlegre]
        .into_iter()
        .map(|d| {
            let (la, lo) = d.from_sirgas(lat, lon);
            let (e, n) = geo::sirgas_to_utm(lat, lon, zone, south, d);
            CoordRow {
                datum: d.name().into(),
                lat: format!("{la:.7}"),
                lon: format!("{lo:.7}"),
                utm: format!(
                    "{e:.2} E  {n:.2} N  zone {zone}{}",
                    if south { "S" } else { "N" }
                ),
                epsg: d
                    .epsg_utm(zone, south)
                    .map(|c| c.to_string())
                    .unwrap_or("-".into()),
            }
        })
        .collect())
}
