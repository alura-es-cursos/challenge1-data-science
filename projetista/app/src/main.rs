// SPDX-License-Identifier: GPL-3.0-or-later
//! Projetista desktop app: the interface in a native window (Tauri), with the
//! tools running in-process. No browser, no console window, no local server.

// No console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use projetista::ui::{ApiError, Session};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

struct App {
    session: Arc<Mutex<Session>>,
    /// Folder of the last file opened, so "Save" starts next to the input.
    last_dir: Mutex<Option<PathBuf>>,
}

impl App {
    fn remember_dir(&self, p: &Path) {
        if let Some(d) = p.parent() {
            *self.last_dir.lock().unwrap_or_else(|e| e.into_inner()) = Some(d.to_path_buf());
        }
    }
}

/// A file chosen in a native dialog or dropped on the window.
#[derive(Serialize)]
struct Picked {
    name: String,
    path: PathBuf,
    size: u64,
}

fn picked(path: PathBuf) -> Option<Picked> {
    let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
    Some(Picked {
        name: path.file_name()?.to_string_lossy().to_string(),
        size: meta.len(),
        path,
    })
}

fn err(e: impl std::fmt::Display) -> ApiError {
    ApiError {
        error: e.to_string(),
        code: None,
    }
}

/// Runs one interface request (the same routes as the browser version), off
/// the window's thread so the interface stays responsive.
#[tauri::command]
async fn api(state: State<'_, App>, route: String, body: Value) -> Result<Value, ApiError> {
    let session = state.session.clone();
    tauri::async_runtime::spawn_blocking(move || {
        session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .call(&route, body)
    })
    .await
    .map_err(err)?
}

/// Native "Open" dialog. `accept` is the list of extensions, e.g. ".dwg,.dxf".
#[tauri::command]
async fn open_file(
    app: AppHandle,
    state: State<'_, App>,
    accept: String,
) -> Result<Option<Picked>, ApiError> {
    let exts: Vec<String> = accept
        .split(',')
        .map(|e| e.trim().trim_start_matches('.').to_string())
        .filter(|e| !e.is_empty())
        .collect();
    let dir = state
        .last_dir
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let chosen = tauri::async_runtime::spawn_blocking(move || {
        let mut d = app.dialog().file();
        if !exts.is_empty() {
            let refs: Vec<&str> = exts.iter().map(String::as_str).collect();
            d = d.add_filter(exts.join(", ").to_uppercase(), &refs);
        }
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        d.blocking_pick_file()
    })
    .await
    .map_err(err)?;
    let Some(path) = chosen.and_then(|f| f.into_path().ok()) else {
        return Ok(None);
    };
    state.remember_dir(&path);
    Ok(picked(path))
}

/// Name and size of a file dropped on the window.
#[tauri::command]
fn stat_file(state: State<'_, App>, path: PathBuf) -> Option<Picked> {
    let p = picked(path)?;
    state.remember_dir(&p.path);
    Some(p)
}

/// Native "Save as" dialog, then writes the file. Returns where it was saved,
/// or nothing if the user cancelled.
#[tauri::command]
async fn save_file(
    app: AppHandle,
    state: State<'_, App>,
    name: String,
    b64: String,
) -> Result<Option<PathBuf>, ApiError> {
    let bytes = B64.decode(b64.as_bytes()).map_err(err)?;
    let dir = state
        .last_dir
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let chosen = tauri::async_runtime::spawn_blocking(move || {
        let mut d = app.dialog().file().set_file_name(&name);
        if let Some(ext) = Path::new(&name).extension().and_then(|e| e.to_str()) {
            d = d.add_filter(ext.to_uppercase(), &[ext]);
        }
        if let Some(dir) = dir {
            d = d.set_directory(dir);
        }
        d.blocking_save_file()
    })
    .await
    .map_err(err)?;
    let Some(path) = chosen.and_then(|f| f.into_path().ok()) else {
        return Ok(None);
    };
    std::fs::write(&path, bytes).map_err(|e| err(format!("{}: {e}", path.display())))?;
    state.remember_dir(&path);
    Ok(Some(path))
}

/// Shows a saved file in Explorer / Finder / the file manager.
#[tauri::command]
fn reveal(app: AppHandle, path: PathBuf) -> Result<(), ApiError> {
    app.opener().reveal_item_in_dir(path).map_err(err)
}

/// Opens a web link in the default browser (https only).
#[tauri::command]
fn open_url(app: AppHandle, url: String) -> Result<(), ApiError> {
    if !url.starts_with("https://") {
        return Err(err("only https links are opened"));
    }
    app.opener().open_url(url, None::<&str>).map_err(err)
}

fn main() {
    let session = match Session::new() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("Projetista could not start: {e:#}");
            std::process::exit(1);
        }
    };
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(App {
            session: Arc::new(Mutex::new(session)),
            last_dir: Mutex::new(None),
        })
        .invoke_handler(tauri::generate_handler![
            api, open_file, stat_file, save_file, reveal, open_url
        ])
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| {
            eprintln!("Projetista could not start: {e}");
            std::process::exit(1);
        });
}
