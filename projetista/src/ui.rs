// SPDX-License-Identifier: GPL-3.0-or-later
//! Graphical interface: a small local web server (127.0.0.1 only) serving a
//! single-page app. Double-click the program and the browser opens.

use crate::cad::{self, Drawing};
use crate::geo::Datum;
use crate::georef::{self, Transform};
use crate::{kml, kmz, locate, mapper, ops, pptx};
use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;

const PAGE: &str = include_str!("ui/index.html");
const APP_JS: &str = include_str!("ui/app.js");
const I18N_JS: &str = include_str!("ui/i18n.js");
const LEAFLET_JS: &str = include_str!("ui/vendor/leaflet/leaflet.js");
const LEAFLET_CSS: &str = include_str!("ui/vendor/leaflet/leaflet.css");
const LEAFLET_IMAGES: &[(&str, &[u8])] = &[
    (
        "layers.png",
        include_bytes!("ui/vendor/leaflet/images/layers.png"),
    ),
    (
        "layers-2x.png",
        include_bytes!("ui/vendor/leaflet/images/layers-2x.png"),
    ),
    (
        "marker-icon.png",
        include_bytes!("ui/vendor/leaflet/images/marker-icon.png"),
    ),
    (
        "marker-icon-2x.png",
        include_bytes!("ui/vendor/leaflet/images/marker-icon-2x.png"),
    ),
    (
        "marker-shadow.png",
        include_bytes!("ui/vendor/leaflet/images/marker-shadow.png"),
    ),
];

/// Removes the "CODE: " prefix used to tag errors for the interface.
pub fn strip_code(msg: &str) -> String {
    error_code(msg)
        .map(|c| msg.replacen(&format!("{c}: "), "", 1))
        .unwrap_or_else(|| msg.to_string())
}

fn error_code(msg: &str) -> Option<String> {
    let re = regex::Regex::new(r"\b([A-Z][A-Z_]{3,}): ").unwrap();
    re.captures(msg).map(|c| c[1].to_string())
}

/// Uploaded files and parsed drawings, so a DWG is converted only once.
#[derive(Default)]
struct State {
    files: HashMap<u64, PathBuf>,
    drawings: HashMap<u64, Drawing>,
    dir: PathBuf,
    quit: bool,
}

pub fn start(port: u16, open_browser: bool) -> Result<()> {
    let (srv, port) = (port..port + 20)
        .find_map(|p| {
            tiny_http::Server::http(("127.0.0.1", p))
                .ok()
                .map(|s| (s, p))
        })
        .context("no free port for the interface")?;
    let url = format!("http://127.0.0.1:{port}/");
    println!("Projetista is running at {url}");
    println!(
        "Keep this window open while you use it. Use the Quit button (or close this window) to stop."
    );
    if open_browser {
        let _ = webbrowser::open(&url);
    }
    let dir = std::env::temp_dir().join(format!("projetista-ui-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let mut st = State {
        dir: dir.clone(),
        ..Default::default()
    };
    for mut req in srv.incoming_requests() {
        let path = req.url().split('?').next().unwrap_or("").to_string();
        let resp = match path.as_str() {
            "/" | "/index.html" => text(PAGE, "text/html; charset=utf-8"),
            "/app.js" => text(APP_JS, "text/javascript; charset=utf-8"),
            "/i18n.js" => text(I18N_JS, "text/javascript; charset=utf-8"),
            "/vendor/leaflet/leaflet.js" => text(LEAFLET_JS, "text/javascript; charset=utf-8"),
            "/vendor/leaflet/leaflet.css" => text(LEAFLET_CSS, "text/css; charset=utf-8"),
            p if p.starts_with("/vendor/leaflet/images/") => match LEAFLET_IMAGES
                .iter()
                .find(|(n, _)| p.ends_with(n))
            {
                Some((_, b)) => tiny_http::Response::from_data(b.to_vec())
                    .with_header(header("Content-Type", "image/png")),
                None => tiny_http::Response::from_data(b"not found".to_vec()).with_status_code(404),
            },
            p if p.starts_with("/api/") => {
                let mut body = String::new();
                let r = req
                    .as_reader()
                    .read_to_string(&mut body)
                    .map_err(anyhow::Error::from)
                    .and_then(|_| {
                        serde_json::from_str::<Value>(if body.is_empty() { "{}" } else { &body })
                            .map_err(Into::into)
                    })
                    .and_then(|v| api(&mut st, &p[5..], v));
                let (status, v) = match r {
                    Ok(v) => (200, v),
                    Err(e) => {
                        let msg = format!("{e:#}");
                        (
                            400,
                            json!({"error": strip_code(&msg), "code": error_code(&msg)}),
                        )
                    }
                };
                text(&v.to_string(), "application/json; charset=utf-8").with_status_code(status)
            }
            _ => tiny_http::Response::from_data(b"not found".to_vec()).with_status_code(404),
        };
        let _ = req.respond(resp);
        if st.quit {
            break;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

fn header(k: &str, v: &str) -> tiny_http::Header {
    tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap()
}

fn text(s: &str, ct: &str) -> tiny_http::Response<std::io::Cursor<Vec<u8>>> {
    tiny_http::Response::from_data(s.as_bytes().to_vec())
        .with_header(header("Content-Type", ct))
        .with_header(header("Cache-Control", "no-store"))
}

#[derive(Deserialize)]
struct Upload {
    name: String,
    b64: String,
}

fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn safe_name(n: &str) -> String {
    let s: String = n
        .chars()
        .map(|c| {
            if r#"\/:*?"<>|"#.contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    if s.trim().is_empty() {
        "file".into()
    } else {
        s
    }
}

impl Upload {
    fn stem(&self) -> String {
        std::path::Path::new(&self.name)
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "output".into())
    }
    fn key(&self) -> u64 {
        hash(&self.name) ^ hash(&self.b64)
    }
}

impl State {
    /// Writes an upload to the temp folder (once) and returns its path.
    fn save(&mut self, u: &Upload) -> Result<PathBuf> {
        let key = u.key();
        if let Some(p) = self.files.get(&key) {
            return Ok(p.clone());
        }
        let dir = self.dir.join(format!("{key:x}"));
        std::fs::create_dir_all(&dir)?;
        let p = dir.join(safe_name(&u.name));
        std::fs::write(
            &p,
            B64.decode(&u.b64)
                .context("the file was damaged during upload")?,
        )?;
        self.files.insert(key, p.clone());
        Ok(p)
    }
    fn drawing(&mut self, u: &Upload) -> Result<Drawing> {
        let key = u.key();
        if let Some(d) = self.drawings.get(&key) {
            return Ok(d.clone());
        }
        let p = self.save(u)?;
        let d = cad::open(&p)?;
        self.drawings.insert(key, d.clone());
        Ok(d)
    }
}

fn upload(v: &Value, k: &str) -> Result<Upload> {
    serde_json::from_value(
        v.get(k)
            .cloned()
            .filter(|x| !x.is_null())
            .with_context(|| format!("NO_FILE: choose a file first ({k})"))?,
    )
    .context("invalid upload")
}

fn download(name: &str, bytes: &[u8]) -> Value {
    json!({"name": name, "b64": B64.encode(bytes), "size": bytes.len()})
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k)
        .and_then(|x| x.as_str())
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
}

fn datum(v: &Value, k: &str) -> Option<Datum> {
    v.get(k)
        .and_then(|x| serde_json::from_value(x.clone()).ok())
}

fn layers_and_texts(v: &Value) -> (Vec<String>, bool) {
    (
        serde_json::from_value(v["layers"].clone()).unwrap_or_default(),
        v["skip_texts"].as_bool().unwrap_or(false),
    )
}

fn cad_result(st: &mut State, u: &Upload, v: &Value, t: &Transform) -> Result<Value> {
    let mut d = st.drawing(u)?;
    let (layers, skip) = layers_and_texts(v);
    ops::filter(&mut d, &layers, skip);
    let doc = ops::cad_to_doc(&d, t, &u.stem());
    let c = georef::center(
        &d.entities
            .iter()
            .flat_map(|e| e.pts.iter().copied())
            .collect::<Vec<_>>(),
    );
    let (lat, lon) = t.to_geo(c);
    Ok(json!({
        "geojson": kmz::to_geojson(&doc),
        "groups": kmz::group_summary(&doc),
        "transform": t,
        "center": [lat, lon],
        "center_m": t.to_metres(c),
        "file": download(&format!("{}.kmz", u.stem()), &kml::kmz_bytes(&kmz::to_kml(&doc, 8, None), &[])?),
    }))
}

fn api(st: &mut State, route: &str, v: Value) -> Result<Value> {
    match route {
        "status" => {
            Ok(json!({"version": env!("CARGO_PKG_VERSION"), "dwg_converter": cad::converter()}))
        }
        "quit" => {
            st.quit = true;
            Ok(json!({"ok": true}))
        }
        "geocode/suggest" => {
            let q = s(&v, "q").unwrap_or_default();
            if q.chars().count() < 4 {
                return Ok(json!({"places": []}));
            }
            Ok(json!({"places": georef::search(&q, 5)?}))
        }
        "cad/layers" => {
            let u = upload(&v, "file")?;
            let d = st.drawing(&u)?;
            Ok(
                json!({"layers": ops::layers(&d), "entities": d.entities.len(), "geodata": d.geodata.is_some(), "unit_metres": d.unit_metres}),
            )
        }
        "cad/locate" => {
            let u = upload(&v, "file")?;
            let mut d = st.drawing(&u)?;
            let (layers, skip) = layers_and_texts(&v);
            ops::filter(&mut d, &layers, skip);
            let input = locate::Input {
                reference: v
                    .get("reference")
                    .and_then(|r| serde_json::from_value(r.clone()).ok()),
                address: s(&v, "address"),
                zone: s(&v, "zone")
                    .and_then(|z| z.parse().ok())
                    .or(v["zone"].as_u64().map(|z| z as u8)),
                south: v["south"].as_bool(),
                datum: datum(&v, "datum"),
                tolerance_km: v["tolerance_km"].as_f64(),
                force_local: v["local"].as_bool().unwrap_or(false),
                file_name: u.name.clone(),
                recent: serde_json::from_value(v["recent"].clone()).unwrap_or_default(),
                timezone: s(&v, "timezone"),
                online: v["online"].as_bool().unwrap_or(true),
            };
            let rep = locate::locate(&d, &input)?;
            let mut out = json!({"report": rep});
            if let Some(t) = &rep.transform {
                let r = cad_result(st, &u, &v, t)?;
                for (k, x) in r.as_object().unwrap() {
                    out[k] = x.clone();
                }
            }
            Ok(out)
        }
        "cad/export" => {
            let u = upload(&v, "file")?;
            let t: Transform =
                serde_json::from_value(v["transform"].clone()).context("invalid transform")?;
            cad_result(st, &u, &v, &t)
        }
        "kmz/open" | "kmz/edit" => {
            let u = upload(&v, "file")?;
            let p = st.save(&u)?;
            let size = std::fs::metadata(&p)?.len();
            let doc = kmz::parse(&kml::read_text(&p)?, &u.stem())?;
            if route == "kmz/open" {
                return Ok(json!({
                    "name": doc.name,
                    "size": size,
                    "groups": kmz::group_summary(&doc),
                    "geojson": kmz::to_geojson(&doc),
                    "dropped": doc.dropped,
                    "fields": mapper::field_samples(&doc),
                    "icons": kmz::ICONS.iter().map(|(n, h)| json!({"name": n, "href": h})).collect::<Vec<_>>(),
                }));
            }
            let e: kmz::Edits =
                serde_json::from_value(v["edits"].clone()).context("invalid edits")?;
            let (out, rep) = kmz::apply(&doc, &e);
            let bytes = kmz::to_kmz(&out, e.decimals.unwrap_or(7), e.legend.as_ref())?;
            Ok(json!({
                "report": rep,
                "size_in": size,
                "size_out": bytes.len(),
                "geojson": kmz::to_geojson(&out),
                "groups": kmz::group_summary(&out),
                "file": download(&format!("{}_edited.kmz", u.stem()), &bytes),
            }))
        }
        "map" => {
            let u = upload(&v, "file")?;
            let doc = kmz::parse(&kml::read_text(&st.save(&u)?)?, &u.stem())?;
            let rules: mapper::RuleSet =
                serde_json::from_value(v["rules"].clone()).context("invalid rules")?;
            if rules.rules.is_empty() {
                bail!("NO_RULES: create at least one rule");
            }
            let (out, counts) = mapper::map(&doc, &rules)?;
            Ok(json!({
                "counts": counts,
                "geojson": kmz::to_geojson(&out),
                "groups": kmz::group_summary(&out),
                "file": download(&format!("{}_mapped.kmz", u.stem()), &kml::kmz_bytes(&kmz::to_kml(&out, 8, None), &[])?),
            }))
        }
        "slides/info" => {
            let u = upload(&v, "template")?;
            let (m, n) = pptx::placeholders(&st.save(&u)?)?;
            Ok(json!({"placeholders": m, "slides": n}))
        }
        "data/info" => {
            let u = upload(&v, "data")?;
            let rows = pptx::read_rows(&st.save(&u)?)?;
            let columns: Vec<String> = rows
                .first()
                .map(|x| x.keys().cloned().collect())
                .unwrap_or_default();
            Ok(
                json!({"rows": rows.len(), "columns": columns, "sample": rows.iter().take(5).collect::<Vec<_>>()}),
            )
        }
        "slides" => {
            let template = st.save(&upload(&v, "template")?)?;
            let data = upload(&v, "data")?;
            let rows = pptx::read_rows(&st.save(&data)?)?;
            if rows.is_empty() {
                bail!("EMPTY_DATA: the data sheet is empty");
            }
            let out_dir = st.dir.join(format!(
                "slides-{:x}",
                hash(&format!("{:?}", std::time::SystemTime::now()))
            ));
            std::fs::create_dir_all(&out_dir)?;
            if let Some(n) = v["repeat_slide"].as_u64().filter(|n| *n > 0) {
                let out = out_dir.join("presentation.pptx");
                pptx::render_repeated(&template, &rows, n as usize, &out)?;
                return Ok(
                    json!({"files": [format!("{}.pptx", data.stem())], "count": rows.len(), "file": download(&format!("{}.pptx", data.stem()), &std::fs::read(out)?)}),
                );
            }
            let pattern = s(&v, "name").unwrap_or_else(|| "presentation_{{_n}}.pptx".into());
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
            let mut names = vec![];
            for (i, r) in rows.iter().enumerate() {
                let mut r = r.clone();
                r.insert("_n".into(), (i + 1).to_string());
                r.insert("total_items".into(), rows.len().to_string());
                let mut name = pptx::file_name(&pattern, &r, i);
                if names.contains(&name) {
                    name = name.replacen(".pptx", &format!("_{}.pptx", i + 1), 1);
                }
                let p = out_dir.join(&name);
                pptx::render_one(&template, &r, &p)?;
                z.start_file(&name, zip::write::SimpleFileOptions::default())?;
                z.write_all(&std::fs::read(&p)?)?;
                names.push(name);
            }
            let bytes = z.finish()?.into_inner();
            Ok(
                json!({"files": names, "count": rows.len(), "file": download("presentations.zip", &bytes)}),
            )
        }
        "coord" => Ok(
            json!({"rows": ops::coord(&s(&v, "text").unwrap_or_default(), datum(&v, "datum").unwrap_or_default())?}),
        ),
        "geocode" => {
            let a = s(&v, "address").context("NO_ADDRESS: type an address")?;
            let p = georef::geocode(&a)?;
            Ok(
                json!({"place": p, "rows": ops::coord(&format!("{},{}", p.lat, p.lon), Datum::Sirgas2000)?}),
            )
        }
        "takeoff" => {
            let u = upload(&v, "file")?;
            let d = st.drawing(&u)?;
            let scale = v["scale"]
                .as_f64()
                .filter(|x| *x > 0.0)
                .or(d.unit_metres)
                .unwrap_or(1.0);
            let rows = ops::takeoff(&d, scale);
            Ok(
                json!({"rows": rows, "file": download(&format!("{}_takeoff.csv", u.stem()), ops::takeoff_csv(&rows).as_bytes())}),
            )
        }
        "points" => {
            let u = upload(&v, "file")?;
            let rows = pptx::read_rows(&st.save(&u)?)?;
            let op = ops::PointOptions {
                col_a: s(&v, "col_a").context("NO_COLUMN: choose the latitude/easting column")?,
                col_b: s(&v, "col_b").context("NO_COLUMN: choose the longitude/northing column")?,
                zone: s(&v, "zone").and_then(|z| z.parse().ok()),
                south: s(&v, "hemisphere").as_deref() != Some("N"),
                datum: datum(&v, "datum").unwrap_or_default(),
                name: s(&v, "name"),
                group_by: s(&v, "group_by"),
            };
            let (doc, msg) = ops::points_to_doc(&rows, &u.stem(), &op)?;
            Ok(json!({
                "message": msg,
                "geojson": kmz::to_geojson(&doc),
                "groups": kmz::group_summary(&doc),
                "file": download(&format!("{}.kmz", u.stem()), &kml::kmz_bytes(&kmz::to_kml(&doc, 8, None), &[])?),
            }))
        }
        _ => bail!("unknown route: {route}"),
    }
}
