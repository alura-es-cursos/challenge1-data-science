// SPDX-License-Identifier: GPL-3.0-or-later
//! Low-level KML/KMZ helpers: escaping, colours, reading and packaging files.

use anyhow::{Context, Result};
use std::io::{Read, Write};
use std::path::Path;

pub fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Stable KML colour (aabbggrr) for a name.
pub fn color_for(name: &str) -> String {
    const PALETTE: &[&str] = &[
        "ff3c14dc", "ff00a5ff", "ff00d7ff", "ff32cd32", "ffd1ce00", "ffe16941", "ffd355ba",
        "ff82004b", "ff808000", "ff3f85cd", "ff7f7fff", "ff9afa00",
    ];
    let h = name
        .bytes()
        .fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32);
    PALETTE[h as usize % PALETTE.len()].to_string()
}

/// "#RRGGBB" / "RRGGBB" / "aabbggrr" -> KML "aabbggrr".
pub fn to_kml_color(c: &str) -> String {
    let c = c.trim().trim_start_matches('#');
    if c.len() == 6 {
        format!("ff{}{}{}", &c[4..6], &c[2..4], &c[0..2]).to_lowercase()
    } else {
        c.to_lowercase()
    }
}

/// KML "aabbggrr" -> "#rrggbb".
pub fn to_hex(c: &str) -> String {
    if c.len() == 8 {
        format!("#{}{}{}", &c[6..8], &c[4..6], &c[2..4])
    } else {
        "#888888".into()
    }
}

/// Alpha of a KML colour, 0..1.
pub fn alpha(c: &str) -> f64 {
    if c.len() == 8 {
        u8::from_str_radix(&c[0..2], 16)
            .map(|a| a as f64 / 255.0)
            .unwrap_or(1.0)
    } else {
        1.0
    }
}

pub fn with_alpha(c: &str, a: f64) -> String {
    let c = to_kml_color(c);
    format!(
        "{:02x}{}",
        (a.clamp(0.0, 1.0) * 255.0).round() as u8,
        &c[2..]
    )
}

/// Reads a .kml or .kmz and returns the KML text plus the other files inside the KMZ.
pub fn read_text(path: &Path) -> Result<String> {
    read_bytes(&std::fs::read(path).with_context(|| format!("reading {}", path.display()))?)
}

pub fn read_bytes(bytes: &[u8]) -> Result<String> {
    if bytes.starts_with(b"PK") {
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes))?;
        let names: Vec<String> = (0..z.len())
            .filter_map(|i| z.by_index(i).ok().map(|f| f.name().to_string()))
            .collect();
        // doc.kml by convention, otherwise the first .kml at the shallowest level
        let mut kmls: Vec<&String> = names
            .iter()
            .filter(|n| n.to_lowercase().ends_with(".kml"))
            .collect();
        kmls.sort_by_key(|n| (n.to_lowercase() != "doc.kml", n.matches('/').count()));
        let name = kmls
            .first()
            .context("the KMZ has no .kml inside")?
            .to_string();
        let mut s = String::new();
        z.by_name(&name)?.read_to_string(&mut s)?;
        Ok(s)
    } else {
        Ok(String::from_utf8_lossy(bytes).into_owned())
    }
}

/// Packs KML (and extra files such as a legend image) into KMZ bytes.
pub fn kmz_bytes(kml: &str, extra: &[(String, Vec<u8>)]) -> Result<Vec<u8>> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let opt = zip::write::SimpleFileOptions::default();
    z.start_file("doc.kml", opt)?;
    z.write_all(kml.as_bytes())?;
    for (name, bytes) in extra {
        z.start_file(name, opt)?;
        z.write_all(bytes)?;
    }
    Ok(z.finish()?.into_inner())
}

/// Saves as .kml or .kmz depending on the extension.
pub fn save(path: &Path, kml: &str, extra: &[(String, Vec<u8>)]) -> Result<()> {
    if path
        .extension()
        .map(|e| e.eq_ignore_ascii_case("kml"))
        .unwrap_or(false)
    {
        std::fs::write(path, kml)?;
    } else {
        std::fs::write(path, kmz_bytes(kml, extra)?)
            .with_context(|| format!("writing {}", path.display()))?;
    }
    Ok(())
}
