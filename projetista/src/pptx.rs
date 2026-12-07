// SPDX-License-Identifier: GPL-3.0-or-later
//! Builds presentations from a PowerPoint template.
//!
//! Write placeholders such as `{{client}}`, `{{date}}`, `{{length_m}}` in the
//! template. Data comes from CSV or JSON. Two modes:
//! - one .pptx per data row (default);
//! - `repeat_slide = N`: a single .pptx in which template slide N is
//!   duplicated for every row (e.g. one slide per pole or per section).
//!
//! Special placeholders: `{{_n}}` (row number) and `{{total_items}}`.

use anyhow::{Context, Result, bail};
use regex::Regex;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::Path;

pub type Row = BTreeMap<String, String>;

/// Reads rows from CSV (comma or semicolon, as saved by Excel) or JSON.
pub fn read_rows(path: &Path) -> Result<Vec<Row>> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    // Excel often saves CSV as Windows-1252.
    let txt = match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
    };
    if ext == "json" {
        let v: serde_json::Value = serde_json::from_str(&txt)?;
        let list = match v {
            serde_json::Value::Array(a) => a,
            o => vec![o],
        };
        return list
            .into_iter()
            .map(|o| {
                let o = o
                    .as_object()
                    .context("each JSON item must be an object")?
                    .clone();
                Ok(o.into_iter()
                    .map(|(k, v)| {
                        (
                            k,
                            v.as_str()
                                .map(String::from)
                                .unwrap_or_else(|| v.to_string()),
                        )
                    })
                    .collect())
            })
            .collect();
    }
    let first = txt.lines().next().unwrap_or("");
    let sep = if first.matches(';').count() > first.matches(',').count() {
        b';'
    } else if first.matches('\t').count() > first.matches(',').count() {
        b'\t'
    } else {
        b','
    };
    let mut rd = csv::ReaderBuilder::new()
        .delimiter(sep)
        .flexible(true)
        .from_reader(txt.as_bytes());
    let header: Vec<String> = rd
        .headers()?
        .iter()
        .map(|h| h.trim().trim_start_matches('\u{feff}').to_string())
        .collect();
    let mut out = vec![];
    for r in rd.records() {
        let r = r?;
        if r.iter().all(|c| c.trim().is_empty()) {
            continue;
        }
        out.push(
            header
                .iter()
                .cloned()
                .zip(r.iter().map(|s| s.to_string()))
                .collect(),
        );
    }
    Ok(out)
}

fn open_zip(path: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let mut z = zip::ZipArchive::new(
        std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?,
    )
    .context("the template is not a valid .pptx")?;
    let mut v = vec![];
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let mut b = vec![];
        f.read_to_end(&mut b)?;
        v.push((f.name().to_string(), b));
    }
    Ok(v)
}

fn save_zip(path: &Path, files: &[(String, Vec<u8>)]) -> Result<()> {
    let mut z = zip::ZipWriter::new(std::fs::File::create(path)?);
    for (n, b) in files {
        // [Content_Types].xml stays first because we keep the original order
        z.start_file(n, zip::write::SimpleFileOptions::default())?;
        z.write_all(b)?;
    }
    z.finish()?;
    Ok(())
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn lookup<'a>(data: &'a Row, k: &str) -> Option<&'a String> {
    let alias = match k {
        "total_itens" => "total_items",
        "total_items" => "total_itens",
        _ => "",
    };
    data.get(k)
        .or_else(|| {
            data.iter()
                .find(|(a, _)| a.eq_ignore_ascii_case(k))
                .map(|(_, v)| v)
        })
        .or_else(|| data.get(alias))
}

/// Replaces `{{key}}` in a slide's XML. PowerPoint often splits text into
/// several `<a:r>` runs, so a paragraph's runs are merged when a placeholder
/// is split across them.
pub fn fill(xml: &str, data: &Row) -> String {
    let re_par = Regex::new(r"(?s)<a:p>.*?</a:p>|<a:p .*?</a:p>").unwrap();
    let re_t = Regex::new(r"(?s)(<a:t>|<a:t [^>]*>)(.*?)</a:t>").unwrap();
    let re_ph = Regex::new(r"\{\{\s*([^}]+?)\s*\}\}").unwrap();
    let swap = |text: &str| {
        re_ph
            .replace_all(text, |c: &regex::Captures| {
                lookup(data, &c[1])
                    .map(|v| esc(v))
                    .unwrap_or_else(|| c[0].to_string())
            })
            .into_owned()
    };
    re_par
        .replace_all(xml, |p: &regex::Captures| {
            let par = &p[0];
            if !par.contains('{') {
                return par.to_string();
            }
            let texts: Vec<String> = re_t.captures_iter(par).map(|c| c[2].to_string()).collect();
            let joined: String = texts.concat();
            if !re_ph.is_match(&joined) {
                return par.to_string();
            }
            // Every run holds whole placeholders: replace run by run (keeps formatting).
            if texts
                .iter()
                .all(|t| t.matches("{{").count() == t.matches("}}").count())
            {
                return re_t
                    .replace_all(par, |c: &regex::Captures| {
                        format!("{}{}</a:t>", &c[1], swap(&c[2]))
                    })
                    .into_owned();
            }
            // Otherwise put all text in the first run and empty the others.
            let mut first = true;
            re_t.replace_all(par, |c: &regex::Captures| {
                if first {
                    first = false;
                    format!("{}{}</a:t>", &c[1], swap(&joined))
                } else {
                    format!("{}</a:t>", &c[1])
                }
            })
            .into_owned()
        })
        .into_owned()
}

fn is_slide(n: &str) -> bool {
    n.starts_with("ppt/slides/slide") && n.ends_with(".xml")
}

/// One .pptx with every placeholder replaced by `data`.
pub fn render_one(template: &Path, data: &Row, out: &Path) -> Result<()> {
    let mut files = open_zip(template)?;
    for (n, b) in files.iter_mut() {
        if is_slide(n) || n.starts_with("ppt/notesSlides/") || n == "docProps/core.xml" {
            *b = fill(&String::from_utf8_lossy(b), data).into_bytes();
        }
    }
    save_zip(out, &files)
}

/// One .pptx where slide `n` (1 = first) is repeated for every row.
/// The other slides get the first row plus `{{total_items}}` (cover, closing).
pub fn render_repeated(template: &Path, rows: &[Row], n: usize, out: &Path) -> Result<()> {
    if rows.is_empty() {
        bail!("no data rows");
    }
    let mut files = open_zip(template)?;
    let get = |files: &Vec<(String, Vec<u8>)>, name: &str| {
        files
            .iter()
            .find(|(a, _)| a == name)
            .map(|(_, b)| String::from_utf8_lossy(b).into_owned())
    };

    // Which file is the N-th slide, following presentation.xml order
    let pres =
        get(&files, "ppt/presentation.xml").context("template without ppt/presentation.xml")?;
    let rels =
        get(&files, "ppt/_rels/presentation.xml.rels").context("template without relationships")?;
    let re_sld = Regex::new(r#"<p:sldId [^>]*?r:id="([^"]+)"[^>]*/>"#).unwrap();
    let ids: Vec<(String, String)> = re_sld
        .captures_iter(&pres)
        .map(|c| (c[0].to_string(), c[1].to_string()))
        .collect();
    let (orig_tag, rid) = ids
        .get(n.max(1) - 1)
        .with_context(|| format!("the template has only {} slides", ids.len()))?
        .clone();
    let re_rel = Regex::new(&format!(
        r#"<Relationship [^>]*Id="{}"[^>]*/>"#,
        regex::escape(&rid)
    ))
    .unwrap();
    let rel_tag = re_rel
        .find(&rels)
        .context("slide relationship not found")?
        .as_str()
        .to_string();
    let target = Regex::new(r#"Target="([^"]+)""#)
        .unwrap()
        .captures(&rel_tag)
        .unwrap()[1]
        .to_string();
    let slide_file = format!("ppt/{}", target.trim_start_matches("/ppt/"));
    let base_xml = get(&files, &slide_file).context("slide XML not found")?;
    let slide_rels_name = slide_file.replace("slides/", "slides/_rels/") + ".rels";
    let slide_rels = get(&files, &slide_rels_name).unwrap_or_default();
    // Notes belong to a single slide; copies do not take them.
    let copy_rels = Regex::new(r#"<Relationship [^>]*notesSlide[^>]*/>"#)
        .unwrap()
        .replace_all(&slide_rels, "")
        .into_owned();

    let mut next_slide = files
        .iter()
        .filter(|(a, _)| is_slide(a))
        .filter_map(|(a, _)| a[16..a.len() - 4].parse::<usize>().ok())
        .max()
        .unwrap_or(0)
        + 1;
    let mut next_id = Regex::new(r#"<p:sldId id="(\d+)""#)
        .unwrap()
        .captures_iter(&pres)
        .filter_map(|c| c[1].parse::<u64>().ok())
        .max()
        .unwrap_or(255)
        + 1;

    let mut types =
        get(&files, "[Content_Types].xml").context("template without [Content_Types].xml")?;
    let mut new_ids = String::new();
    let mut new_rels = String::new();
    let originals: Vec<String> = files
        .iter()
        .map(|(a, _)| a.clone())
        .filter(|a| is_slide(a) && *a != slide_file)
        .collect();
    for (i, row) in rows.iter().enumerate() {
        let mut row = row.clone();
        row.entry("_n".into())
            .or_insert_with(|| (i + 1).to_string());
        row.insert("total_items".into(), rows.len().to_string());
        let xml = fill(&base_xml, &row);
        if i == 0 {
            files.iter_mut().find(|(a, _)| *a == slide_file).unwrap().1 = xml.into_bytes();
            continue;
        }
        let name = format!("ppt/slides/slide{next_slide}.xml");
        let new_rid = format!("rIdPj{next_slide}");
        files.push((name.clone(), xml.into_bytes()));
        if !copy_rels.is_empty() {
            files.push((
                format!("ppt/slides/_rels/slide{next_slide}.xml.rels"),
                copy_rels.clone().into_bytes(),
            ));
        }
        types = types.replace(
            "</Types>",
            &format!("<Override PartName=\"/{name}\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/></Types>"),
        );
        new_rels += &format!(
            "<Relationship Id=\"{new_rid}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{next_slide}.xml\"/>"
        );
        new_ids += &format!("<p:sldId id=\"{next_id}\" r:id=\"{new_rid}\"/>");
        next_slide += 1;
        next_id += 1;
    }
    let pres = pres.replacen(&orig_tag, &format!("{orig_tag}{new_ids}"), 1);
    let rels = rels.replace("</Relationships>", &format!("{new_rels}</Relationships>"));
    let mut summary = rows[0].clone();
    summary.insert("total_items".into(), rows.len().to_string());
    for (a, b) in files.iter_mut() {
        match a.as_str() {
            "ppt/presentation.xml" => *b = pres.clone().into_bytes(),
            "ppt/_rels/presentation.xml.rels" => *b = rels.clone().into_bytes(),
            "[Content_Types].xml" => *b = types.clone().into_bytes(),
            x if originals.iter().any(|o| o == x) => {
                *b = fill(&String::from_utf8_lossy(b), &summary).into_bytes()
            }
            _ => {}
        }
    }
    save_zip(out, &files)
}

/// File name from a pattern such as "Report_{{site}}.pptx".
pub fn file_name(pattern: &str, data: &Row, i: usize) -> String {
    let re = Regex::new(r"\{\{\s*([^}]+?)\s*\}\}").unwrap();
    let s = re
        .replace_all(pattern, |c: &regex::Captures| {
            lookup(data, &c[1]).cloned().unwrap_or_default()
        })
        .into_owned();
    let mut s: String = s
        .chars()
        .map(|c| if r#"\/:*?"<>|"#.contains(c) { '_' } else { c })
        .collect();
    if s.trim().is_empty() || s.trim().eq_ignore_ascii_case(".pptx") {
        s = format!("presentation_{}.pptx", i + 1);
    }
    if !s.to_lowercase().ends_with(".pptx") {
        s += ".pptx";
    }
    s
}

/// Placeholders found in the template and the number of slides.
pub fn placeholders(template: &Path) -> Result<(Vec<String>, usize)> {
    let files = open_zip(template)?;
    let re_t = Regex::new(r"(?s)<a:t>(.*?)</a:t>|<a:t [^>]*>(.*?)</a:t>").unwrap();
    let re_p = Regex::new(r"(?s)<a:p>.*?</a:p>|<a:p .*?</a:p>").unwrap();
    let re_m = Regex::new(r"\{\{\s*([^}]+?)\s*\}\}").unwrap();
    let mut found: Vec<String> = vec![];
    let mut slides = 0;
    for (n, b) in &files {
        if !is_slide(n) {
            continue;
        }
        slides += 1;
        let xml = String::from_utf8_lossy(b);
        for p in re_p.find_iter(&xml) {
            let txt: String = re_t
                .captures_iter(p.as_str())
                .map(|c| c.get(1).or(c.get(2)).unwrap().as_str().to_string())
                .collect();
            for m in re_m.captures_iter(&txt) {
                if !found.contains(&m[1].to_string()) {
                    found.push(m[1].to_string());
                }
            }
        }
    }
    Ok((found, slides))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_placeholder() {
        let xml = "<a:p><a:r><a:t>Site: {{si</a:t></a:r><a:r><a:t>te}} ok</a:t></a:r></a:p>";
        let d: Row = [("site".to_string(), "R&D".to_string())].into();
        let s = fill(xml, &d);
        assert!(s.contains("Site: R&amp;D ok"), "{s}");
    }
    #[test]
    fn total_alias() {
        let d: Row = [("total_items".to_string(), "3".to_string())].into();
        assert!(fill("<a:p><a:r><a:t>{{total_itens}}</a:t></a:r></a:p>", &d).contains(">3<"));
    }
}
