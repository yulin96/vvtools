use std::sync::{Arc, Mutex};
use std::time::Duration;

use semver::Version;
use serde::Deserialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::types::UpdateState;

const RELEASES_LATEST_URL: &str = "https://github.com/yulin96/vvtools/releases/latest";
const LATEST_MANIFEST_URL: &str =
    "https://github.com/yulin96/vvtools/releases/latest/download/latest.json";

#[derive(Deserialize)]
struct LatestManifest {
    version: String,
    #[serde(default)]
    notes: String,
}

pub struct UpdateService {
    state: Mutex<UpdateState>,
    pending_update: tokio::sync::Mutex<Option<Update>>,
    downloaded_bytes: tokio::sync::Mutex<Option<Vec<u8>>>,
    packaged: bool,
    current_version: String,
}

impl UpdateService {
    pub fn new(packaged: bool, current_version: String) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(UpdateState {
                manual_install: None,
                status: "idle".into(),
                version: None,
                percent: None,
                message: None,
                release_notes: None,
            }),
            pending_update: tokio::sync::Mutex::new(None),
            downloaded_bytes: tokio::sync::Mutex::new(None),
            packaged,
            current_version,
        })
    }

    pub fn get_state(&self) -> UpdateState {
        self.state.lock().unwrap().clone()
    }

    fn set_state(&self, app: &AppHandle, next: UpdateState) -> UpdateState {
        let mut guard = self.state.lock().unwrap();
        *guard = next.clone();
        drop(guard);
        let _ = app.emit("updates:changed", &next);
        next
    }

    pub async fn check(&self, app: &AppHandle) -> UpdateState {
        if !self.packaged {
            return UpdateState {
                manual_install: None,
                status: "unsupported".into(),
                version: None,
                percent: None,
                message: None,
                release_notes: None,
            };
        }
        {
            let cur = self.state.lock().unwrap();
            if cur.status == "checking" || cur.status == "downloading" {
                return cur.clone();
            }
        }
        self.set_state(
            app,
            UpdateState {
                manual_install: None,
                status: "checking".into(),
                version: None,
                percent: None,
                message: None,
                release_notes: None,
            },
        );

        let has_public_key = app
            .config()
            .plugins
            .0
            .get("updater")
            .and_then(|config| config.get("pubkey"))
            .and_then(|key| key.as_str())
            .is_some_and(|key| !key.trim().is_empty());
        if !has_public_key
            || cfg!(target_os = "macos")
            || (cfg!(target_os = "linux") && std::env::var_os("APPIMAGE").is_none())
        {
            return self.check_github_manual(app).await;
        }

        if let Ok(updater) = app.updater() {
            match updater.check().await {
                Ok(Some(update)) => {
                    let version = update.version.clone();
                    let notes = update.body.clone().filter(|s| !s.trim().is_empty());
                    *self.pending_update.lock().await = Some(update);
                    return self.set_state(
                        app,
                        UpdateState {
                            manual_install: Some(false),
                            status: "available".into(),
                            version: Some(version),
                            percent: None,
                            message: None,
                            release_notes: notes,
                        },
                    );
                }
                Ok(None) => {
                    return self.set_state(
                        app,
                        UpdateState {
                            manual_install: None,
                            status: "not-available".into(),
                            version: Some(self.current_version.clone()),
                            percent: None,
                            message: None,
                            release_notes: None,
                        },
                    );
                }
                Err(_) => {
                    // Fall back to GitHub API check so unsigned builds still report updates cleanly.
                    return self.check_github_manual(app).await;
                }
            }
        }

        self.check_github_manual(app).await
    }

    async fn check_github_manual(&self, app: &AppHandle) -> UpdateState {
        match check_latest_manual(
            &self.current_version,
            LATEST_MANIFEST_URL,
            RELEASES_LATEST_URL,
        )
        .await
        {
            Ok(next) => self.set_state(app, next),
            Err(message) => self.set_error(app, message),
        }
    }

    pub async fn download(&self, app: &AppHandle) -> Result<(), String> {
        let cur = self.get_state();
        if cur.manual_install == Some(true) || cfg!(target_os = "macos") {
            let url = if cfg!(all(target_os = "macos", target_arch = "aarch64"))
                && let Some(version) = cur.version
            {
                format!(
                    "https://github.com/yulin96/vvtools/releases/download/v{version}/vvtools-{version}-arm64.dmg"
                )
            } else {
                RELEASES_LATEST_URL.to_string()
            };
            app.opener()
                .open_url(url, None::<&str>)
                .map_err(|e| format!("打开下载页面失败：{e}"))?;
            return Ok(());
        }

        let guard = self.pending_update.lock().await;
        let Some(update) = guard.as_ref() else {
            return Err("没有可下载的更新".into());
        };
        let version = cur.version.clone();
        let notes = cur.release_notes.clone();
        self.set_state(
            app,
            UpdateState {
                manual_install: Some(false),
                status: "downloading".into(),
                version: version.clone(),
                percent: Some(0),
                message: None,
                release_notes: notes.clone(),
            },
        );
        let mut downloaded: u64 = 0;
        let mut last_percent = 0;
        let bytes = update
            .download(
                |chunk_len, content_len| {
                    downloaded += chunk_len as u64;
                    if let Some(total) = content_len.filter(|&t| t > 0) {
                        let pct = (((downloaded as f64 / total as f64) * 100.0).round() as u32).min(100);
                        if pct == last_percent {
                            return;
                        }
                        last_percent = pct;
                        let next = UpdateState {
                            manual_install: Some(false),
                            status: "downloading".into(),
                            version: version.clone(),
                            percent: Some(pct),
                            message: None,
                            release_notes: notes.clone(),
                        };
                        self.set_state(app, next);
                    }
                },
                || {},
            )
            .await
            .map_err(|e| {
                self.set_error(app, e.to_string());
                e.to_string()
            })?;
        *self.downloaded_bytes.lock().await = Some(bytes);
        self.set_state(
            app,
            UpdateState {
                manual_install: Some(false),
                status: "downloaded".into(),
                version,
                percent: Some(100),
                message: None,
                release_notes: notes,
            },
        );
        Ok(())
    }

    pub async fn install(&self, app: &AppHandle) -> Result<(), String> {
        let update = self
            .pending_update
            .lock()
            .await
            .take()
            .ok_or_else(|| "没有已下载的更新".to_string())?;
        let bytes = self
            .downloaded_bytes
            .lock()
            .await
            .take()
            .ok_or_else(|| "更新安装包尚未下载完成".to_string())?;
        update.install(bytes).map_err(|e| {
            let message = format!("安装更新失败：{e}");
            self.set_error(app, message.clone());
            message
        })?;
        app.restart();
    }

    pub fn open_release_page(&self, app: &AppHandle) -> Result<(), String> {
        app.opener()
            .open_url(RELEASES_LATEST_URL, None::<&str>)
            .map_err(|e| format!("打开发布页面失败：{e}"))
    }

    fn set_error(&self, app: &AppHandle, message: String) -> UpdateState {
        self.set_state(app, failure_state(self.get_state(), message))
    }
}

fn failure_state(previous: UpdateState, message: String) -> UpdateState {
    UpdateState {
        status: "error".into(),
        percent: None,
        message: Some(message),
        ..previous
    }
}

fn network_error(err: reqwest::Error) -> String {
    err.without_url().to_string()
}

fn update_client(follow_redirects: bool) -> Result<reqwest::Client, String> {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let policy = if follow_redirects {
        reqwest::redirect::Policy::limited(5)
    } else {
        reqwest::redirect::Policy::none()
    };
    let builder = reqwest::Client::builder()
        .user_agent("VVTools")
        .redirect(policy)
        .connect_timeout(Duration::from_secs(15));
    #[cfg(not(test))]
    let builder = builder.https_only(true);
    #[cfg(test)]
    let builder = builder.no_proxy();
    builder.build().map_err(network_error)
}

fn normalize_version(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let version = trimmed.strip_prefix('v').unwrap_or(trimmed);
    Version::parse(version).map_err(|_| "无效版本".to_string())?;
    Ok(version.to_owned())
}

fn version_from_location(location: &str) -> Option<String> {
    let path = location.split(['?', '#']).next()?.trim_end_matches('/');
    let tag = path.rsplit_once("/releases/tag/")?.1;
    if tag.contains('/') {
        return None;
    }
    let version = tag.strip_prefix('v')?;
    Version::parse(version).ok()?;
    Some(version.to_owned())
}

async fn fetch_manifest(
    client: &reqwest::Client,
    url: &str,
) -> Result<(String, Option<String>), String> {
    let manifest: LatestManifest = client
        .get(url)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(network_error)?
        .error_for_status()
        .map_err(network_error)?
        .json()
        .await
        .map_err(network_error)?;
    let version = normalize_version(&manifest.version)?;
    let notes = manifest.notes.trim();
    let release_notes = (!notes.is_empty()).then(|| notes.to_owned());
    Ok((version, release_notes))
}

async fn fetch_release_redirect(
    client: &reqwest::Client,
    url: &str,
) -> Result<(String, Option<String>), String> {
    let response = client
        .get(url)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(network_error)?;
    if !response.status().is_redirection() {
        return Err(format!("HTTP {}", response.status().as_u16()));
    }
    let location = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .ok_or_else(|| "缺少跳转地址".to_string())?;
    let version = version_from_location(location).ok_or_else(|| "无效版本".to_string())?;
    Ok((version, None))
}

async fn check_latest_manual(
    current_version: &str,
    manifest_url: &str,
    release_url: &str,
) -> Result<UpdateState, String> {
    let manifest_client = update_client(true)?;
    let (latest, release_notes) = match fetch_manifest(&manifest_client, manifest_url).await {
        Ok(result) => result,
        Err(_) => {
            let release_client = update_client(false)?;
            fetch_release_redirect(&release_client, release_url).await?
        }
    };
    let current = Version::parse(current_version).ok();
    let remote = Version::parse(&latest).ok();
    let is_newer = match (current, remote) {
        (Some(c), Some(r)) => r > c,
        _ => latest != current_version,
    };
    if is_newer {
        Ok(UpdateState {
            manual_install: Some(true),
            status: "available".into(),
            version: Some(latest),
            percent: None,
            message: None,
            release_notes,
        })
    } else {
        Ok(UpdateState {
            manual_install: None,
            status: "not-available".into(),
            version: Some(current_version.to_owned()),
            percent: None,
            message: None,
            release_notes: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn serve<F>(handler: F) -> (String, tokio::task::JoinHandle<()>)
    where
        F: Fn(&str) -> String + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handler = Arc::new(handler);
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req
                        .lines()
                        .next()
                        .and_then(|line| line.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let response = handler(path);
                    let _ = stream.write_all(response.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        (base, task)
    }

    #[test]
    fn only_failures_with_a_known_update_offer_manual_download() {
        let mut state = UpdateService::new(true, "1.0.0".into()).get_state();
        state.status = "checking".into();
        assert!(failure_state(state.clone(), "offline".into()).version.is_none());
        state.version = Some("1.1.0".into());
        state.percent = Some(42);
        for status in ["downloading", "downloaded"] {
            state.status = status.into();
            let failed = failure_state(state.clone(), "failed".into());
            assert_eq!(failed.status, "error");
            assert_eq!(failed.version.as_deref(), Some("1.1.0"));
            assert_eq!(failed.percent, None);
        }
    }

    #[test]
    fn parses_release_location_versions() {
        assert_eq!(
            version_from_location("https://github.com/yulin96/vvtools/releases/tag/v0.1.6"),
            Some("0.1.6".into())
        );
        assert_eq!(
            version_from_location("/yulin96/vvtools/releases/tag/v1.2.3/?ref=test#top"),
            Some("1.2.3".into())
        );
        for invalid in [
            "https://github.com/yulin96/vvtools/releases",
            "https://github.com/yulin96/vvtools/releases/tag/0.1.6",
            "https://github.com/yulin96/vvtools/releases/tag/v0.1.6/extra",
            "https://github.com/yulin96/vvtools/releases/tag/v0.1",
        ] {
            assert_eq!(version_from_location(invalid), None, "{invalid}");
        }
    }

    #[tokio::test]
    async fn checks_updates_from_redirected_manifest_and_compares_versions() {
        let (base, task) = serve(|path| match path {
            "/releases/latest/download/latest.json" => concat!(
                "HTTP/1.1 302 Found\r\n",
                "Location: /releases/download/v0.2.0/latest.json\r\n",
                "Content-Length: 0\r\n\r\n"
            )
            .to_string(),
            "/releases/download/v0.2.0/latest.json" => {
                let body = r#"{"version":"v0.2.0","notes":"  - 修复更新检查\n"}"#;
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                )
            }
            _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_string(),
        })
        .await;
        let manifest_url = format!("{base}/releases/latest/download/latest.json");
        let release_url = format!("{base}/releases/latest");

        let available = check_latest_manual("0.1.5", &manifest_url, &release_url)
            .await
            .unwrap();
        assert_eq!(available.status, "available");
        assert_eq!(available.manual_install, Some(true));
        assert_eq!(available.version.as_deref(), Some("0.2.0"));
        assert_eq!(available.release_notes.as_deref(), Some("- 修复更新检查"));

        let current = check_latest_manual("0.2.0", &manifest_url, &release_url)
            .await
            .unwrap();
        assert_eq!(current.status, "not-available");
        assert_eq!(current.version.as_deref(), Some("0.2.0"));

        let newer = check_latest_manual("0.2.1", &manifest_url, &release_url)
            .await
            .unwrap();
        assert_eq!(newer.status, "not-available");
        assert_eq!(newer.version.as_deref(), Some("0.2.1"));

        task.abort();
    }

    #[tokio::test]
    async fn falls_back_to_release_redirect_when_manifest_unavailable() {
        let (base, task) = serve(|path| match path {
            "/releases/latest/download/latest.json" => {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_string()
            }
            "/releases/latest" => concat!(
                "HTTP/1.1 302 Found\r\n",
                "Location: https://github.com/yulin96/vvtools/releases/tag/v0.2.0\r\n",
                "Content-Length: 0\r\n\r\n"
            )
            .to_string(),
            "/broken" => "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n".to_string(),
            _ => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_string(),
        })
        .await;
        let manifest_url = format!("{base}/releases/latest/download/latest.json");
        let release_url = format!("{base}/releases/latest");

        let available = check_latest_manual("0.1.5", &manifest_url, &release_url)
            .await
            .unwrap();
        assert_eq!(available.status, "available");
        assert_eq!(available.manual_install, Some(true));
        assert_eq!(available.version.as_deref(), Some("0.2.0"));
        assert_eq!(available.release_notes, None);

        let failed = check_latest_manual("0.1.5", &manifest_url, &format!("{base}/broken")).await;
        assert!(failed.is_err());

        task.abort();
    }
}
