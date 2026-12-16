use std::fs;
use std::process::Stdio;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio_util::sync::CancellationToken;

use crate::media::errors::{MediaError, create_task_command};
use crate::media::runtime::{MediaRuntime, hidden_async_command};
use crate::media::video::ffmpeg_input_threads;
use crate::services::failure_log::FailureLogService;
use crate::types::{AudioOptions, MediaTask};

#[derive(Debug, Clone)]
pub struct AudioProbe {
    pub duration: f64,
    pub audio_codec: String,
    pub format: Option<String>,
    pub channels: Option<u32>,
    pub sample_rate: Option<u32>,
}

pub fn build_audio_args(task: &MediaTask, options: &AudioOptions) -> Vec<String> {
    let mut args = vec!["-hide_banner".into(), "-nostdin".into(), "-n".into()];
    args.extend(ffmpeg_input_threads(task));
    args.extend([
        "-i".into(),
        task.source_path.clone(),
        "-map".into(),
        "0:a:0".into(),
        "-vn".into(),
    ]);
    if options.normalize_loudness {
        args.extend(["-af".into(), "loudnorm=I=-16:LRA=11:TP=-1.5".into()]);
    }
    if options.channels == "mono" {
        args.extend(["-ac".into(), "1".into()]);
    } else if options.channels == "stereo" {
        args.extend(["-ac".into(), "2".into()]);
    }
    match options.format.as_str() {
        "mp3" => args.extend([
            "-c:a".into(),
            "libmp3lame".into(),
            "-b:a".into(),
            format!("{}k", options.bitrate_kbps),
        ]),
        "m4a" => args.extend([
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            format!("{}k", options.bitrate_kbps),
            "-movflags".into(),
            "+faststart".into(),
        ]),
        "wav" => args.extend(["-c:a".into(), "pcm_s16le".into()]),
        _ => args.extend(["-c:a".into(), "flac".into()]),
    }
    args.extend([
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
        task.output_path.clone(),
    ]);
    args
}

#[derive(Deserialize)]
struct FfprobeJson {
    format: Option<FfprobeFormat>,
    streams: Option<Vec<FfprobeStream>>,
}
#[derive(Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
    format_name: Option<String>,
}
#[derive(Deserialize)]
struct FfprobeStream {
    codec_type: Option<String>,
    codec_name: Option<String>,
    channels: Option<u32>,
    sample_rate: Option<String>,
}

pub async fn probe_audio(
    source_path: &str,
    cancel: CancellationToken,
) -> Result<AudioProbe, MediaError> {
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let exe = MediaRuntime::global().ffprobe_path();
    let args = vec![
        "-v".into(),
        "error".into(),
        "-show_entries".into(),
        "format=duration,format_name:stream=codec_type,codec_name,channels,sample_rate".into(),
        "-of".into(),
        "json".into(),
        source_path.into(),
    ];
    let command = create_task_command(exe.to_string_lossy(), args.clone());
    let mut child = hidden_async_command(&exe)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| MediaError::Process {
            message: e.to_string(),
            exit_code: None,
            command: Some(command.clone()),
            stderr_tail: None,
            log_path: None,
        })?;

    let mut stdout_pipe = child.stdout.take().unwrap();
    let mut stderr_pipe = child.stderr.take().unwrap();
    let mut stdout_buf = Vec::new();
    let mut stderr_buf = Vec::new();

    let status = tokio::select! {
        _ = cancel.cancelled() => {
            let _ = child.kill().await;
            return Err(MediaError::Cancelled);
        }
        res = async {
            let _ = tokio::join!(
                stdout_pipe.read_to_end(&mut stdout_buf),
                stderr_pipe.read_to_end(&mut stderr_buf)
            );
            child.wait().await
        } => res.map_err(|e| MediaError::Process {
            message: e.to_string(),
            exit_code: None,
            command: Some(command.clone()),
            stderr_tail: None,
            log_path: None,
        })?
    };

    let stderr = String::from_utf8_lossy(&stderr_buf).trim().to_string();
    if !status.success() {
        return Err(MediaError::Process {
            message: "无法读取音频信息，请确认文件未损坏".into(),
            exit_code: status.code(),
            command: Some(command),
            stderr_tail: Some(stderr),
            log_path: None,
        });
    }
    let parsed: FfprobeJson = serde_json::from_slice(&stdout_buf).map_err(|_| MediaError::Process {
        message: "文件中没有可处理的音轨".into(),
        exit_code: None,
        command: Some(command.clone()),
        stderr_tail: Some(stderr.clone()),
        log_path: None,
    })?;
    let duration = parsed
        .format
        .as_ref()
        .and_then(|f| f.duration.as_deref())
        .and_then(|d| d.parse::<f64>().ok())
        .filter(|d| d.is_finite() && *d > 0.0)
        .ok_or_else(|| MediaError::Process {
            message: "文件中没有可处理的音轨".into(),
            exit_code: None,
            command: Some(command.clone()),
            stderr_tail: Some(stderr.clone()),
            log_path: None,
        })?;
    let audio_stream = parsed
        .streams
        .as_ref()
        .and_then(|s| s.iter().find(|st| st.codec_type.as_deref() == Some("audio")));
    let audio_codec = audio_stream
        .and_then(|s| s.codec_name.clone())
        .ok_or_else(|| MediaError::Process {
            message: "文件中没有可处理的音轨".into(),
            exit_code: None,
            command: Some(command),
            stderr_tail: Some(stderr),
            log_path: None,
        })?;
    Ok(AudioProbe {
        duration,
        audio_codec,
        format: parsed
            .format
            .and_then(|f| f.format_name)
            .and_then(|n| n.split(',').next().map(|s| s.to_string())),
        channels: audio_stream.and_then(|s| s.channels),
        sample_rate: audio_stream
            .and_then(|s| s.sample_rate.as_deref())
            .and_then(|s| s.parse::<u32>().ok())
            .filter(|&r| r > 0),
    })
}

pub async fn process_audio(
    task: &MediaTask,
    cancel: CancellationToken,
    on_progress: impl Fn(u32) + Send + Sync + 'static,
    failure_logs: &FailureLogService,
) -> Result<u64, MediaError> {
    let probe = probe_audio(&task.source_path, cancel.clone()).await?;
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let options: AudioOptions = serde_json::from_value(task.options.clone())
        .map_err(|_| MediaError::process("音频任务参数无效"))?;
    let exe = MediaRuntime::global().ffmpeg_path();
    let args = build_audio_args(task, &options);
    let command = create_task_command(exe.to_string_lossy(), args.clone());
    let mut log = failure_logs.create(task, &command);

    let mut child = hidden_async_command(&exe)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| MediaError::Process {
            message: e.to_string(),
            exit_code: None,
            command: Some(command.clone()),
            stderr_tail: None,
            log_path: log.path(),
        })?;

    let mut stdout_lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut stderr_pipe = child.stderr.take().unwrap();
    let (err_tx, mut err_rx) = tokio::sync::mpsc::channel::<String>(64);
    tokio::spawn(async move {
        let mut buf = [0u8; 4096];
        while let Ok(n) = stderr_pipe.read(&mut buf).await {
            if n == 0 {
                break;
            }
            if err_tx
                .send(String::from_utf8_lossy(&buf[..n]).to_string())
                .await
                .is_err()
            {
                break;
            }
        }
    });

    let duration_us = probe.duration * 1_000_000.0;
    let mut stdout_done = false;
    let mut stderr_done = false;
    while !stdout_done || !stderr_done {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                log.discard();
                let _ = fs::remove_file(&task.output_path);
                return Err(MediaError::Cancelled);
            }
            line = stdout_lines.next_line(), if !stdout_done => {
                match line {
                    Ok(Some(line)) => {
                        if let Some(val) = line.strip_prefix("out_time_us=") {
                            if let Ok(us) = val.trim().parse::<f64>() {
                                let pct = (us / duration_us) * 100.0;
                                if pct.is_finite() {
                                    on_progress(pct.clamp(0.0, 99.0).round() as u32);
                                }
                            }
                        }
                    }
                    _ => stdout_done = true,
                }
            }
            chunk = err_rx.recv(), if !stderr_done => {
                match chunk {
                    Some(text) => log.write_stderr(&text),
                    None => stderr_done = true,
                }
            }
        }
    }

    let status = child.wait().await.map_err(|e| MediaError::Process {
        message: e.to_string(),
        exit_code: None,
        command: Some(command.clone()),
        stderr_tail: Some(log.get_tail()),
        log_path: log.path(),
    })?;

    if cancel.is_cancelled() {
        log.discard();
        let _ = fs::remove_file(&task.output_path);
        return Err(MediaError::Cancelled);
    }
    if !status.success() {
        let _ = fs::remove_file(&task.output_path);
        return Err(MediaError::Process {
            message: "音频处理失败".into(),
            exit_code: status.code(),
            command: Some(command),
            stderr_tail: Some(log.get_tail()),
            log_path: log.path(),
        });
    }
    log.discard();
    on_progress(100);
    let size = fs::metadata(&task.output_path)
        .map(|m| m.len())
        .map_err(|e| MediaError::process(format!("读取输出音频大小失败：{e}")))?;
    Ok(size)
}
