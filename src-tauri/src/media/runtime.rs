use std::path::PathBuf;
use std::sync::OnceLock;

use tokio::process::Command;
use tokio::sync::Mutex;

use crate::path_key::current_platform;
use crate::types::{CapabilityStatus, HardwareVideoCapability, RuntimeCapabilities};

#[derive(Debug, Clone)]
pub struct MediaRuntime {
    packaged: bool,
    resource_dir: PathBuf,
    hardware_encoders: std::sync::Arc<Mutex<Option<Vec<String>>>>,
}

static RUNTIME: OnceLock<MediaRuntime> = OnceLock::new();

impl MediaRuntime {
    pub fn init(packaged: bool, resource_dir: PathBuf) -> &'static Self {
        RUNTIME.get_or_init(|| Self {
            packaged,
            resource_dir,
            hardware_encoders: std::sync::Arc::new(Mutex::new(None)),
        })
    }

    pub fn global() -> &'static Self {
        RUNTIME.get_or_init(|| Self {
            packaged: false,
            resource_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            hardware_encoders: std::sync::Arc::new(Mutex::new(None)),
        })
    }

    fn bin_root(&self) -> PathBuf {
        if self.packaged {
            self.resource_dir.join("bin")
        } else {
            let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            let direct = cwd.join(".media-bin").join("current");
            if direct.exists() {
                direct
            } else {
                cwd.parent()
                    .map(|p| p.join(".media-bin").join("current"))
                    .unwrap_or(direct)
            }
        }
    }

    fn binary_path(&self, rel: &str) -> PathBuf {
        let with_ext = if cfg!(target_os = "windows") {
            format!("{rel}.exe")
        } else {
            rel.to_string()
        };
        self.bin_root().join(with_ext)
    }

    pub fn ffmpeg_path(&self) -> PathBuf {
        self.binary_path("ffmpeg")
    }

    pub fn ffprobe_path(&self) -> PathBuf {
        self.binary_path("ffprobe")
    }

    pub fn qpdf_path(&self) -> Result<PathBuf, String> {
        Ok(self.binary_path("qpdf/bin/qpdf"))
    }

    pub async fn get_hardware_video_encoders(&self) -> Result<Vec<String>, String> {
        let mut guard = self.hardware_encoders.lock().await;
        if let Some(ref cached) = *guard {
            return Ok(cached.clone());
        }
        let detected = detect_hardware_video_encoders(&self.ffmpeg_path()).await?;
        *guard = Some(detected.clone());
        Ok(detected)
    }

    pub async fn refresh_hardware_video_encoders(&self) -> Result<Vec<String>, String> {
        let detected = detect_hardware_video_encoders(&self.ffmpeg_path()).await?;
        *self.hardware_encoders.lock().await = Some(detected.clone());
        Ok(detected)
    }

    pub async fn resolve_hardware_video_encoder(&self, codec: &str) -> Option<String> {
        let available = self.get_hardware_video_encoders().await.ok()?;
        hardware_encoder_candidates(codec, current_platform())
            .into_iter()
            .find(|c| available.iter().any(|a| a == c))
            .map(|s| s.to_string())
    }

    pub async fn capabilities(&self) -> RuntimeCapabilities {
        let (ffmpeg, ffprobe, qpdf, hw_res) = tokio::join!(
            inspect_binary(self.ffmpeg_path(), &["-version"]),
            inspect_binary(self.ffprobe_path(), &["-version"]),
            async {
                match self.qpdf_path() {
                    Ok(path) => inspect_binary(path, &["--version"]).await,
                    Err(err) => CapabilityStatus {
                        available: false,
                        version: None,
                        error: Some(err),
                    },
                }
            },
            self.refresh_hardware_video_encoders()
        );

        let hardware_video = match hw_res {
            Ok(encoders) => HardwareVideoCapability {
                available: !encoders.is_empty(),
                version: if encoders.is_empty() {
                    None
                } else {
                    Some(encoders.join("、"))
                },
                error: if encoders.is_empty() {
                    Some("未检测到可用的硬件编码器".into())
                } else {
                    None
                },
                encoders,
            },
            Err(err) => HardwareVideoCapability {
                available: false,
                encoders: Vec::new(),
                version: None,
                error: Some(err),
            },
        };

        RuntimeCapabilities {
            ffmpeg,
            ffprobe,
            sharp: CapabilityStatus {
                available: true,
                version: Some("Rust Native (image + ravif + oxideav-webp)".into()),
                error: None,
            },
            hardware_video,
            pdfium: CapabilityStatus {
                available: true,
                version: Some("Rust Native (Hayro 0.10 + pdf-writer)".into()),
                error: None,
            },
            qpdf,
            fonttools: CapabilityStatus {
                available: true,
                version: Some("Rust Native (Fontations skrifa + skeravar + ttf2woff2)".into()),
                error: None,
            },
        }
    }
}

pub fn hardware_encoder_candidates(codec: &str, platform: &str) -> Vec<&'static str> {
    match (platform, codec) {
        ("darwin", "h264") => vec!["h264_videotoolbox"],
        ("darwin", "h265") => vec!["hevc_videotoolbox"],
        ("win32", "h264") => vec!["h264_nvenc", "h264_qsv", "h264_amf"],
        ("win32", "h265") => vec!["hevc_nvenc", "hevc_qsv", "hevc_amf"],
        ("linux", "h264") => vec!["h264_nvenc", "h264_qsv"],
        ("linux", "h265") => vec!["hevc_nvenc", "hevc_qsv"],
        _ => Vec::new(),
    }
}

pub fn hidden_async_command(program: &PathBuf) -> Command {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new(program);
        cmd.creation_flags(0x0800_0000);
        cmd
    }
    #[cfg(not(target_os = "windows"))]
    Command::new(program)
}

async fn read_process_output(executable: &PathBuf, args: &[&str]) -> Result<(String, String), String> {
    let output = hidden_async_command(executable)
        .args(args)
        .output()
        .await
        .map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    if output.status.success() {
        Ok((stdout, stderr))
    } else {
        let msg = stderr.trim();
        Err(if msg.is_empty() {
            format!("退出码 {}", output.status.code().unwrap_or(-1))
        } else {
            msg.to_string()
        })
    }
}

async fn inspect_binary(path: PathBuf, args: &[&str]) -> CapabilityStatus {
    match read_process_output(&path, args).await {
        Ok((stdout, _)) => CapabilityStatus {
            available: true,
            version: Some(
                stdout
                    .lines()
                    .next()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .unwrap_or_else(|| "可用".into()),
            ),
            error: None,
        },
        Err(err) => CapabilityStatus {
            available: false,
            version: None,
            error: Some(err),
        },
    }
}

async fn detect_hardware_video_encoders(executable: &PathBuf) -> Result<Vec<String>, String> {
    let (stdout, stderr) = read_process_output(executable, &["-hide_banner", "-encoders"]).await?;
    let list = format!("{stdout}\n{stderr}");
    let plat = current_platform();
    let mut candidates = hardware_encoder_candidates("h264", plat);
    candidates.extend(hardware_encoder_candidates("h265", plat));

    let mut available = Vec::new();
    for encoder in candidates {
        if available.iter().any(|e| e == encoder) {
            continue;
        }
        if !list.split_whitespace().any(|tok| tok == encoder) {
            continue;
        }
        if can_start_hardware_encoder(executable, encoder).await {
            available.push(encoder.to_string());
        }
    }
    Ok(available)
}

async fn can_start_hardware_encoder(executable: &PathBuf, encoder: &str) -> bool {
    read_process_output(
        executable,
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=size=64x64:rate=1",
            "-frames:v",
            "1",
            "-an",
            "-c:v",
            encoder,
            "-f",
            "null",
            "-",
        ],
    )
    .await
    .is_ok()
}
