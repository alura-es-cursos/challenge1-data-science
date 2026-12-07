// SPDX-License-Identifier: GPL-3.0-or-later
//! CAD drawing reader.
//!
//! DXF (ASCII) is parsed directly. DWG is a closed format, so it is first
//! converted to DXF with a converter installed on the machine: LibreDWG
//! (`dwg2dxf`) or the free ODA File Converter.

use anyhow::{Context, Result, anyhow, bail};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Point,
    Line,
    Polygon,
    Text,
    Block,
}

#[derive(Debug, Clone)]
pub struct Entity {
    pub kind: Kind,
    pub cad_type: String,
    pub layer: String,
    pub pts: Vec<(f64, f64)>,
    pub text: Option<String>,
    pub block: Option<String>,
    pub attributes: BTreeMap<String, String>,
}

impl Entity {
    fn new(cad_type: &str) -> Self {
        let kind = match cad_type {
            "LINE" | "LWPOLYLINE" | "POLYLINE" | "ARC" | "SPLINE" => Kind::Line,
            "CIRCLE" => Kind::Polygon,
            "TEXT" | "MTEXT" => Kind::Text,
            "INSERT" => Kind::Block,
            _ => Kind::Point,
        };
        Entity {
            kind,
            cad_type: cad_type.to_string(),
            layer: "0".into(),
            pts: vec![],
            text: None,
            block: None,
            attributes: BTreeMap::new(),
        }
    }
}

/// AutoCAD geographic location (`GEODATA` object), when the drawing has one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GeoData {
    /// Point in drawing units…
    pub design: (f64, f64),
    /// …and the same point in the coordinate system below.
    pub reference: (f64, f64),
    /// Direction of north in drawing coordinates.
    pub north: (f64, f64),
    /// Drawing units -> metres.
    pub unit_scale: f64,
    /// Coordinate system definition (id or XML).
    pub crs: String,
}

#[derive(Debug, Clone, Default)]
pub struct Drawing {
    pub entities: Vec<Entity>,
    pub geodata: Option<GeoData>,
    /// Metres per drawing unit, from `$INSUNITS`, if declared.
    pub unit_metres: Option<f64>,
}

const SUPPORTED: &[&str] = &[
    "POINT",
    "LINE",
    "LWPOLYLINE",
    "POLYLINE",
    "CIRCLE",
    "ARC",
    "TEXT",
    "MTEXT",
    "INSERT",
    "SPLINE",
];

/// Opens a .dxf or .dwg file.
pub fn open(path: &Path) -> Result<Drawing> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let dxf = match ext.as_str() {
        "dxf" => path.to_path_buf(),
        "dwg" => dwg_to_dxf(path)?,
        _ => bail!(
            "unsupported file type: {} (use .dwg or .dxf)",
            path.display()
        ),
    };
    let bytes = std::fs::read(&dxf).with_context(|| format!("reading {}", dxf.display()))?;
    if bytes.starts_with(b"AutoCAD Binary DXF") {
        bail!("binary DXF is not supported; save the drawing as ASCII DXF");
    }
    // Old DXFs are ANSI_1252; treat non-UTF-8 bytes as Latin-1.
    let text = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
    };
    Ok(read_dxf(&text))
}

/// Path of an installed DWG converter, if any.
pub fn converter() -> Option<String> {
    if Command::new("dwg2dxf").arg("--version").output().is_ok() {
        return Some("dwg2dxf (LibreDWG)".into());
    }
    oda_path()
}

fn oda_path() -> Option<String> {
    if let Ok(p) = std::env::var("ODA_CONVERTER") {
        return Some(p);
    }
    let mut candidates: Vec<PathBuf> = vec![
        "/Applications/ODAFileConverter.app/Contents/MacOS/ODAFileConverter".into(),
        "/usr/bin/ODAFileConverter".into(),
        "/opt/ODAFileConverter/ODAFileConverter".into(),
    ];
    for base in ["C:\\Program Files\\ODA", "C:\\Program Files (x86)\\ODA"] {
        if let Ok(dirs) = std::fs::read_dir(base) {
            for d in dirs.flatten() {
                candidates.push(d.path().join("ODAFileConverter.exe"));
            }
        }
    }
    candidates
        .into_iter()
        .find(|p| p.exists())
        .map(|p| p.to_string_lossy().into_owned())
}

fn dwg_to_dxf(dwg: &Path) -> Result<PathBuf> {
    let tmp = std::env::temp_dir().join(format!("projetista-{}", std::process::id()));
    std::fs::create_dir_all(&tmp)?;
    let stem = dwg.file_stem().unwrap().to_string_lossy().to_string();
    let out = tmp.join(format!("{stem}.dxf"));

    // 1) LibreDWG
    if let Ok(st) = Command::new("dwg2dxf")
        .arg("-y")
        .arg("-o")
        .arg(&out)
        .arg(dwg)
        .status()
        && st.success()
        && out.exists()
    {
        return Ok(out);
    }
    // 2) ODA File Converter: <in_dir> <out_dir> <version> <type> <recurse> <audit> [filter]
    let oda = oda_path().unwrap_or_else(|| "ODAFileConverter".into());
    let dir = dwg
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let filter = dwg.file_name().unwrap().to_string_lossy().to_string();
    if let Ok(st) = Command::new(&oda)
        .args([dir.as_os_str(), tmp.as_os_str()])
        .args(["ACAD2013", "DXF", "0", "1", &filter])
        .status()
        && st.success()
        && out.exists()
    {
        return Ok(out);
    }
    Err(anyhow!(
        "DWG_CONVERTER_MISSING: could not convert the DWG. Install the free ODA File Converter \
         (https://www.opendesign.com/guestfiles/oda_file_converter) or LibreDWG, or save the drawing as DXF in your CAD."
    ))
}

/// Minimal ASCII DXF parser (group code / value pairs).
pub fn read_dxf(txt: &str) -> Drawing {
    let lines: Vec<&str> = txt.lines().map(|l| l.trim()).collect();
    let pairs: Vec<(i32, &str)> = lines
        .chunks(2)
        .filter(|c| c.len() == 2)
        .filter_map(|c| c[0].parse::<i32>().ok().map(|k| (k, c[1])))
        .collect();

    let mut drawing = Drawing {
        unit_metres: header_units(&pairs),
        geodata: read_geodata(&pairs),
        ..Default::default()
    };
    let ents = &mut drawing.entities;
    let mut in_entities = false;
    let mut current: Option<Entity> = None;
    let mut open_polyline: Option<Entity> = None; // POLYLINE waiting for VERTEX/SEQEND
    let mut open_insert: Option<Entity> = None; // INSERT waiting for ATTRIB/SEQEND
    let mut attr_tag = String::new();
    let mut attr_val = String::new();
    let mut cur_type = String::new();
    let mut x_pending: Option<f64> = None;
    let mut circ = (0.0, 0.0, 0.0);
    let mut arc = (0.0, 360.0);
    let mut flag70 = 0i32;

    let finish =
        |e: &mut Entity, t: &str, circ: (f64, f64, f64), arc: (f64, f64), flag70: i32| match t {
            "CIRCLE" => e.pts = circle(circ.0, circ.1, circ.2, 0.0, 360.0, true),
            "ARC" => e.pts = circle(circ.0, circ.1, circ.2, arc.0, arc.1, false),
            "LWPOLYLINE" | "POLYLINE" if flag70 & 1 == 1 && e.pts.len() > 2 => {
                e.kind = Kind::Polygon
            }
            _ => {}
        };

    let mut i = 0;
    while i < pairs.len() {
        let (k, v) = pairs[i];
        i += 1;
        if k == 0 {
            if let Some(mut e) = current.take() {
                match cur_type.as_str() {
                    "VERTEX" => {
                        if let Some(p) = open_polyline.as_mut() {
                            p.pts.extend(e.pts);
                        }
                    }
                    "ATTRIB" => {
                        if let Some(p) = open_insert.as_mut() {
                            p.attributes.insert(attr_tag.clone(), attr_val.clone());
                        }
                    }
                    "POLYLINE" => {
                        e.kind = if flag70 & 1 == 1 {
                            Kind::Polygon
                        } else {
                            Kind::Line
                        };
                        open_polyline = Some(e);
                    }
                    "INSERT" if pairs.get(i - 1).map(|p| p.1 == "ATTRIB").unwrap_or(false) => {
                        open_insert = Some(e)
                    }
                    t if SUPPORTED.contains(&t) => {
                        finish(&mut e, t, circ, arc, flag70);
                        ents.push(e);
                    }
                    _ => {}
                }
            }
            if (v == "SEQEND" || (v != "VERTEX" && open_polyline.is_some()))
                && let Some(p) = open_polyline.take()
            {
                ents.push(p);
            }
            if (v == "SEQEND" || (v != "ATTRIB" && open_insert.is_some()))
                && let Some(p) = open_insert.take()
            {
                ents.push(p);
            }
            match v {
                "SECTION" => {}
                "ENDSEC" => in_entities = false,
                _ if !in_entities => {}
                _ => {
                    cur_type = v.to_string();
                    current = Some(Entity::new(v));
                    circ = (0.0, 0.0, 0.0);
                    arc = (0.0, 360.0);
                    flag70 = 0;
                    x_pending = None;
                    attr_tag.clear();
                    attr_val.clear();
                }
            }
            continue;
        }
        if k == 2 && v == "ENTITIES" {
            in_entities = true;
            continue;
        }
        let Some(e) = current.as_mut() else { continue };
        let num = || v.parse::<f64>().unwrap_or(0.0);
        match (cur_type.as_str(), k) {
            (_, 8) => e.layer = v.to_string(),
            ("ATTRIB", 2) => attr_tag = v.to_string(),
            ("ATTRIB", 1) => attr_val = v.to_string(),
            ("INSERT", 2) => e.block = Some(v.to_string()),
            ("TEXT" | "MTEXT", 1) | ("MTEXT", 3) => {
                e.text = Some(format!(
                    "{}{}",
                    e.text.take().unwrap_or_default(),
                    clean_mtext(v)
                ))
            }
            ("CIRCLE" | "ARC", 10) => circ.0 = num(),
            ("CIRCLE" | "ARC", 20) => circ.1 = num(),
            ("CIRCLE" | "ARC", 40) => circ.2 = num(),
            ("ARC", 50) => arc.0 = num(),
            ("ARC", 51) => arc.1 = num(),
            (_, 70) => flag70 = v.parse().unwrap_or(0),
            // TEXT stores its insertion point in 10/20 and an optional alignment point in 11/21.
            ("TEXT" | "MTEXT", 11) | ("TEXT" | "MTEXT", 21) => {}
            (_, 10) | (_, 11) => x_pending = Some(num()),
            (t, 20) | (t, 21) if t != "LINE" || e.pts.len() < 2 => {
                if let Some(x) = x_pending.take() {
                    // SPLINE: uses control/fit points only (approximation)
                    e.pts.push((x, num()));
                }
            }
            _ => {}
        }
    }
    ents.retain(|e| !e.pts.is_empty());
    drawing
}

/// `$INSUNITS` -> metres per drawing unit.
fn header_units(pairs: &[(i32, &str)]) -> Option<f64> {
    let i = pairs.iter().position(|p| p.0 == 9 && p.1 == "$INSUNITS")?;
    let code: i32 = pairs.get(i + 1).filter(|p| p.0 == 70)?.1.parse().ok()?;
    match code {
        1 => Some(0.0254),
        2 => Some(0.3048),
        4 => Some(0.001),
        5 => Some(0.01),
        6 => Some(1.0),
        7 => Some(1000.0),
        14 => Some(0.1),
        _ => None,
    }
}

/// Reads the AutoCAD `GEODATA` object from the OBJECTS section.
fn read_geodata(pairs: &[(i32, &str)]) -> Option<GeoData> {
    let start = pairs.iter().position(|p| p.0 == 0 && p.1 == "GEODATA")?;
    let mut g = GeoData {
        unit_scale: 1.0,
        north: (0.0, 1.0),
        ..Default::default()
    };
    let mut seen = (false, false);
    let mut crs = String::new();
    for &(k, v) in pairs[start + 1..].iter().take_while(|p| p.0 != 0) {
        let n = v.parse::<f64>().unwrap_or(0.0);
        match k {
            10 => {
                g.design.0 = n;
                seen.0 = true;
            }
            20 => g.design.1 = n,
            11 => {
                g.reference.0 = n;
                seen.1 = true;
            }
            21 => g.reference.1 = n,
            12 => g.north.0 = n,
            22 => g.north.1 = n,
            40 => g.unit_scale = if n > 0.0 { n } else { 1.0 },
            301 | 303 => crs.push_str(v),
            _ => {}
        }
    }
    g.crs = crs;
    (seen.0 && seen.1).then_some(g)
}

fn circle(cx: f64, cy: f64, r: f64, a0: f64, a1: f64, closed: bool) -> Vec<(f64, f64)> {
    let mut a1 = a1;
    if a1 <= a0 {
        a1 += 360.0;
    }
    let n = 36;
    let mut v: Vec<(f64, f64)> = (0..=n)
        .map(|k| {
            let a = (a0 + (a1 - a0) * k as f64 / n as f64).to_radians();
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect();
    if closed {
        v.pop();
    }
    v
}

fn clean_mtext(s: &str) -> String {
    let re = regex::Regex::new(r"\\[A-Za-z][^;\\]*;|\\P|[{}]").unwrap();
    re.replace_all(s, " ").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_entities() {
        let dxf = "0\nSECTION\n2\nHEADER\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n8\nNET\n10\n1\n20\n2\n11\n3\n21\n4\n\
0\nLWPOLYLINE\n8\nLOT\n70\n1\n10\n0\n20\n0\n10\n10\n20\n0\n10\n10\n20\n10\n\
0\nINSERT\n8\nPOLES\n2\nPOLE\n10\n5\n20\n5\n66\n1\n0\nATTRIB\n2\nHEIGHT\n1\n11\n0\nSEQEND\n\
0\nTEXT\n8\nTX\n10\n1\n20\n1\n11\n9\n21\n9\n1\nRua A\n0\nENDSEC\n0\nEOF\n";
        let d = read_dxf(dxf);
        let e = &d.entities;
        assert_eq!(e.len(), 4);
        assert_eq!(e[0].pts, vec![(1.0, 2.0), (3.0, 4.0)]);
        assert_eq!(e[1].kind, Kind::Polygon);
        assert_eq!(e[2].attributes.get("HEIGHT").unwrap(), "11");
        assert_eq!(e[3].text.as_deref(), Some("Rua A"));
        assert_eq!(e[3].pts, vec![(1.0, 1.0)]);
        assert_eq!(d.unit_metres, Some(0.001));
    }
    #[test]
    fn reads_geodata() {
        let dxf = "0\nSECTION\n2\nOBJECTS\n0\nGEODATA\n90\n2\n70\n2\n10\n100\n20\n200\n30\n0\n11\n333000\n21\n7394000\n31\n0\n\
12\n0\n22\n1\n40\n1\n303\n<Alias id=\"SIRGAS2000.UTM-23S\"\n301\n/>\n0\nENDSEC\n0\nEOF\n";
        let g = read_dxf(dxf).geodata.unwrap();
        assert_eq!(g.design, (100.0, 200.0));
        assert_eq!(g.reference, (333000.0, 7394000.0));
        assert!(g.crs.contains("UTM-23S"));
    }
}
