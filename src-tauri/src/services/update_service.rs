use std::sync::{Arc, Mutex};

use semver::Version;
use serde::Deserialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::{Update, UpdaterExt};

use crate::types::UpdateState;

const RELEASES_LATEST_URL: &str = "https://github.com/yulin96/vvtools/releases/latest";
const GITHUB_API_LATEST: &str = "https://api.github.com/repos/yulin96/vvtools/releases/latest";

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    body: Option<String>,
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
        let client = reqwest::Client::builder()
            .user_agent("VVTools")
            .build();
        let client = match client {
            Ok(c) => c,
            Err(err) => return self.set_error(app, err.to_string()),
        };
        let resp = match client.get(GITHUB_API_LATEST).send().await {
            Ok(r) if r.status().is_success() => r,
            Ok(r) => return self.set_error(app, format!("检查更新失败：HTTP {}", r.status())),
            Err(err) => return self.set_error(app, err.to_string()),
        };
        let release: GithubRelease = match resp.json().await {
            Ok(r) => r,
            Err(err) => return self.set_error(app, err.to_string()),
        };
        let latest = release.tag_name.trim_start_matches('v').to_string();
        let current = Version::parse(&self.current_version).ok();
        let remote = Version::parse(&latest).ok();
        let is_newer = match (current, remote) {
            (Some(c), Some(r)) => r > c,
            _ => latest != self.current_version,
        };
        if is_newer {
            self.set_state(
                app,
                UpdateState {
                    manual_install: Some(true),
                    status: "available".into(),
                    version: Some(latest),
                    percent: None,
                    message: None,
                    release_notes: release.body.filter(|s| !s.trim().is_empty()),
                },
            )
        } else {
            self.set_state(
                app,
                UpdateState {
                    manual_install: None,
                    status: "not-available".into(),
                    version: Some(self.current_version.clone()),
                    percent: None,
                    message: None,
                    release_notes: None,
                },
            )
        }
    }

    pub async fn download(&self, app: &AppHandle) -> Result<(), String> {
        let cur = self.get_state();
        if cur.manual_install == Some(true) || cfg!(target_os = "macos") {
            let url = if cfg!(target_os = "macos") {
                if let Some(version) = cur.version {
                    let arch = if cfg!(target_arch = "aarch64") {
                        "arm64"
                    } else {
                        "x64"
                    };
                    format!(
                        "https://github.com/yulin96/vvtools/releases/download/v{version}/vvtools-{version}-{arch}.dmg"
                    )
                } else {
                    RELEASES_LATEST_URL.to_string()
                }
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
