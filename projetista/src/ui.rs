// SPDX-License-Identifier: GPL-3.0-or-later
//! Graphical interface. The page in `ui/` talks to a [`Session`] through
//! `call(route, json)`. Two front ends carry it:
//! - the desktop app (`app/`), through native commands;
//! - [`start`], a small web server on 127.0.0.1 for the browser.

use crate::cad::{self, Drawing};
use crate::geo::Datum;
use crate::georef::{self, Transform};
use crate::{kml, kmz, locate, mapper, ops, pptx};
use anyhow::{Context, Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde::Deserialize;
use serde_json::{Value, json};
use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

const PAGE: &str = include_str!("ui/index.html");
const APP_JS: &str = include_str!("ui/app.js");
const I18N_JS: &str = include_str!("ui/i18n.js");
const ICONS_JS: &str = include_str!("ui/icons.js");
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

const FONTS: &[(&str, &[u8])] = &[
    ("inter.woff2", include_bytes!("ui/fonts/inter.woff2")),
    (
        "jetbrains-mono.woff2",
        include_bytes!("ui/fonts/jetbrains-mono.woff2"),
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

/// An error for the interface: the message, and a code it can translate.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ApiError {
    pub error: String,
    pub code: Option<String>,
}

/// One user's working session: uploaded files, parsed drawings and a private
/// temporary folder, removed when the session is dropped.
pub struct Session {
    st: State,
}

impl Session {
    pub fn new() -> Result<Self> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("projetista-ui-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        Ok(Session {
            st: State {
                dir,
                ..Default::default()
            },
        })
    }
    /// Runs one interface request, e.g. `cad/locate` with its JSON body.
    pub fn call(&mut self, route: &str, body: Value) -> std::result::Result<Value, ApiError> {
        api(&mut self.st, route, body).map_err(|e| {
            let msg = format!("{e:#}");
            ApiError {
                error: strip_code(&msg),
                code: error_code(&msg),
            }
        })
    }
    /// True once the interface asked to quit.
    pub fn quit_requested(&self) -> bool {
        self.st.quit
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.st.dir);
    }
}

/// A file of the interface by its URL path, with its content type.
pub fn asset(path: &str) -> Option<(&'static [u8], &'static str)> {
    let js = "text/javascript; charset=utf-8";
    Some(match path {
        "/" | "/index.html" => (PAGE.as_bytes(), "text/html; charset=utf-8"),
        "/app.js" => (APP_JS.as_bytes(), js),
        "/i18n.js" => (I18N_JS.as_bytes(), js),
        "/icons.js" => (ICONS_JS.as_bytes(), js),
        "/vendor/leaflet/leaflet.js" => (LEAFLET_JS.as_bytes(), js),
        "/vendor/leaflet/leaflet.css" => (LEAFLET_CSS.as_bytes(), "text/css; charset=utf-8"),
        p => {
            let name = p.rsplit('/').next()?;
            if p.starts_with("/vendor/leaflet/images/") {
                (
                    LEAFLET_IMAGES.iter().find(|(n, _)| *n == name)?.1,
                    "image/png",
                )
            } else if p.starts_with("/fonts/") {
                (FONTS.iter().find(|(n, _)| *n == name)?.1, "font/woff2")
            } else {
                return None;
            }
        }
    })
}

pub fn start(port: u16, open_browser: bool) -> Result<()> {
    let (listener, port) = (port..port + 20)
        .find_map(|p| TcpListener::bind(("127.0.0.1", p)).ok().map(|l| (l, p)))
        .context("no free port for the interface")?;
    let url = format!("http://127.0.0.1:{port}/");
    println!("Projetista is running at {url}");
    println!(
        "Keep this window open while you use it. Use the Quit button (or close this window) to stop."
    );
    if open_browser {
        let _ = webbrowser::open(&url);
    }
    let session = Arc::new(Mutex::new(Session::new()?));
    let (quit_tx, quit_rx) = mpsc::channel::<()>();
    let shared = session.clone();
    // One thread per connection: the page's files are served at once, while
    // the tools themselves run one at a time (they share the session).
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (session, quit) = (shared.clone(), quit_tx.clone());
            thread::spawn(move || {
                if serve(stream, port, &session) {
                    let _ = quit.send(());
                }
            });
        }
    });
    let _ = quit_rx.recv();
    // The listener thread still holds the session: clean up its files here.
    let _ = std::fs::remove_dir_all(&session.lock().unwrap_or_else(|e| e.into_inner()).st.dir);
    Ok(())
}

/// Answers one HTTP request, then closes the connection. Returns true when
/// the page asked to quit.
fn serve(stream: TcpStream, port: u16, session: &Mutex<Session>) -> bool {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return false;
    }
    let mut parts = line.split_whitespace();
    let (method, target) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    let (mut len, mut host, mut origin) = (0usize, String::new(), None::<String>);
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).unwrap_or(0) == 0 {
            return false;
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            let v = v.trim();
            if k.eq_ignore_ascii_case("content-length") {
                len = v.parse().unwrap_or(0);
            } else if k.eq_ignore_ascii_case("host") {
                host = v.to_ascii_lowercase();
            } else if k.eq_ignore_ascii_case("origin") {
                origin = Some(v.to_ascii_lowercase());
            }
        }
    }
    // Only this page may use the server: other web sites (directly, or by
    // pointing their own domain at 127.0.0.1) are turned away.
    let ours = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    let trusted = ours.contains(&host)
        && origin.is_none_or(|o| ours.iter().any(|h| o == format!("http://{h}")));
    let path = target.split('?').next().unwrap_or("");
    let mut quit = false;
    let (status, ct, body): (u16, &str, Cow<[u8]>) = if !trusted {
        (403, "text/plain", Cow::Borrowed(b"forbidden"))
    } else if let Some(route) = path.strip_prefix("/api/") {
        let mut buf = vec![0; len];
        let parsed = reader
            .read_exact(&mut buf)
            .map_err(|e| e.to_string())
            .and_then(|_| {
                serde_json::from_slice::<Value>(if buf.is_empty() { b"{}" } else { &buf })
                    .map_err(|e| e.to_string())
            });
        let r = match parsed {
            Ok(v) => {
                let mut s = session.lock().unwrap_or_else(|e| e.into_inner());
                let r = s.call(route, v);
                quit = s.quit_requested();
                r
            }
            Err(e) => Err(ApiError {
                error: e,
                code: None,
            }),
        };
        let (status, v) = match r {
            Ok(v) => (200, v),
            Err(e) => (400, json!(e)),
        };
        let body = Cow::Owned(v.to_string().into_bytes());
        (status, "application/json; charset=utf-8", body)
    } else if let Some((bytes, ct)) = asset(path).filter(|_| matches!(method, "GET" | "HEAD")) {
        (200, ct, Cow::Borrowed(bytes))
    } else {
        (404, "text/plain", Cow::Borrowed(b"not found"))
    };
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        _ => "Not Found",
    };
    let mut out = &stream;
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = out.write_all(head.as_bytes());
    if method != "HEAD" {
        let _ = out.write_all(&body);
    }
    let _ = out.flush();
    let _ = stream.shutdown(Shutdown::Write);
    quit
}

/// A file chosen in the interface: its content in base64 (browser), or its
/// path on this computer (desktop app, which reads it directly).
#[derive(Deserialize)]
struct Upload {
    name: String,
    #[serde(default)]
    b64: String,
    #[serde(default)]
    path: Option<PathBuf>,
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
        match &self.path {
            // The same path edited since: a new key, so the drawing is read again.
            Some(p) => {
                let m = std::fs::metadata(p).ok();
                let stamp = m
                    .as_ref()
                    .and_then(|m| m.modified().ok())
                    .map(|t| format!("{t:?}"))
                    .unwrap_or_default();
                hash(&p.to_string_lossy()) ^ hash(&stamp) ^ m.map_or(0, |m| m.len())
            }
            None => hash(&self.name) ^ hash(&self.b64),
        }
    }
}

impl State {
    /// Writes an upload to the temp folder (once) and returns its path.
    fn save(&mut self, u: &Upload) -> Result<PathBuf> {
        let key = u.key();
        if let Some(p) = self.files.get(&key) {
            return Ok(p.clone());
        }
        if let Some(p) = &u.path {
            if !p.is_file() {
                bail!("NO_FILE: {} was not found", p.display());
            }
            self.files.insert(key, p.clone());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_reads_files_by_path() {
        let mut s = Session::new().unwrap();
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/network_local.dxf");
        let v = s
            .call(
                "cad/layers",
                json!({"file": {"name": "network_local.dxf", "path": p}}),
            )
            .unwrap();
        assert!(v["layers"].as_array().unwrap().len() > 3);
        let e = s
            .call(
                "cad/layers",
                json!({"file": {"name": "x.dxf", "path": "/no/such/x.dxf"}}),
            )
            .unwrap_err();
        assert_eq!(e.code.as_deref(), Some("NO_FILE"));
    }

    /// Sends one raw request to `serve` and returns the status line and body.
    fn http(request: &str) -> (String, String) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let session = Arc::new(Mutex::new(Session::new().unwrap()));
        let server = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            serve(stream, port, &session);
        });
        let mut c = TcpStream::connect(("127.0.0.1", port)).unwrap();
        c.write_all(request.replace("PORT", &port.to_string()).as_bytes())
            .unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        server.join().unwrap();
        let (head, body) = out.split_once("\r\n\r\n").unwrap();
        (head.lines().next().unwrap().to_string(), body.to_string())
    }

    #[test]
    fn server_answers_only_its_own_page() {
        let (st, body) = http("GET / HTTP/1.1\r\nHost: 127.0.0.1:PORT\r\n\r\n");
        assert_eq!(st, "HTTP/1.1 200 OK");
        assert!(body.contains("<html"));
        let api =
            "POST /api/status HTTP/1.1\r\nHost: localhost:PORT\r\nContent-Length: 2\r\n\r\n{}";
        let (st, body) = http(api);
        assert_eq!(st, "HTTP/1.1 200 OK");
        assert!(body.contains("\"version\""));
        let (st, _) = http("GET / HTTP/1.1\r\nHost: evil.example:PORT\r\n\r\n");
        assert_eq!(st, "HTTP/1.1 403 Forbidden");
        let cross = "POST /api/status HTTP/1.1\r\nHost: 127.0.0.1:PORT\r\nOrigin: https://evil.example\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(http(cross).0, "HTTP/1.1 403 Forbidden");
        let (st, _) = http("GET /nope HTTP/1.1\r\nHost: 127.0.0.1:PORT\r\n\r\n");
        assert_eq!(st, "HTTP/1.1 404 Not Found");
    }

    #[test]
    fn assets_are_served() {
        assert!(asset("/").is_some());
        assert_eq!(asset("/fonts/inter.woff2").unwrap().1, "font/woff2");
        assert!(asset("/vendor/leaflet/images/layers.png").is_some());
        assert!(asset("/fonts/../ui.rs").is_none());
        assert!(asset("/nope").is_none());
    }
}
