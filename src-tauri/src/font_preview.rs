use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tauri::http::{Request, Response, StatusCode};
use uuid::Uuid;

use crate::constants::{FONT_EXTENSIONS, has_extension};

#[derive(Default)]
pub struct FontPreviewStore {
    files: Mutex<HashMap<String, PathBuf>>,
}

impl FontPreviewStore {
    pub fn create_url(&self, path: &str) -> String {
        let token = Uuid::new_v4().to_string();
        {
            let mut guard = self.files.lock().unwrap();
            guard.clear();
            guard.insert(token.clone(), PathBuf::from(path));
        }
        if cfg!(target_os = "windows") {
            format!("http://vvtools-font.localhost/preview/{token}")
        } else {
            format!("vvtools-font://preview/{token}")
        }
    }

    pub fn clear(&self) {
        self.files.lock().unwrap().clear();
    }

    pub fn handle_request(&self, request: Request<Vec<u8>>) -> Response<Vec<u8>> {
        let uri = request.uri().to_string();
        let token = url::Url::parse(&uri).ok().and_then(|u| {
            let host = u.host_str().unwrap_or("");
            let path = u.path();
            if host == "preview" {
                Some(path.trim_start_matches('/').to_string())
            } else if host == "vvtools-font.localhost" {
                path.strip_prefix("/preview/").map(|s| s.to_string())
            } else {
                None
            }
        });

        let resolved = token.and_then(|tok| self.files.lock().unwrap().get(&tok).cloned());
        let Some(path) = resolved else {
            return not_found();
        };
        let path_str = path.to_string_lossy();
        if !path.is_file() || !has_extension(&path_str, FONT_EXTENSIONS) {
            return not_found();
        }
        let Ok(bytes) = fs::read(&path) else {
            return not_found();
        };
        let mime = font_mime(&path);
        Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", mime)
            .header("Access-Control-Allow-Origin", "*")
            .header("Cache-Control", "no-store")
            .body(bytes)
            .unwrap()
    }
}

fn font_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .as_deref()
    {
        Some("otf") => "font/otf",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttc") | Some("otc") => "font/collection",
        _ => "font/ttf",
    }
}

fn not_found() -> Response<Vec<u8>> {
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header("Access-Control-Allow-Origin", "*")
        .body("字体预览已失效".as_bytes().to_vec())
        .unwrap()
}
