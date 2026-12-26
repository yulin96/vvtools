use std::fs;
use std::path::Path;
use std::process::Stdio;

use serde::Deserialize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio_util::sync::CancellationToken;

use crate::media::errors::{MediaError, create_task_command};
use crate::media::runtime::{MediaRuntime, hidden_async_command};
use crate::services::failure_log::FailureLogService;
use crate::types::{MediaTask, VideoOptions};

#[derive(Debug, Clone)]
pub struct VideoProbe {
    pub duration: f64,
    pub video_codec: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub format: Option<String>,
    pub frame_count: Option<u32>,
}

fn crf_by_quality(quality: &str) -> &'static str {
    match quality {
        "high" => "20",
        "small" => "28",
        _ => "23",
    }
}

pub fn get_video_resolution_bounds(options: &VideoOptions) -> Option<(u32, u32)> {
    if options.resolution == "source" {
        return None;
    }
    let height = match options.resolution.as_str() {
        "custom" => options.custom_resolution_height,
        "1080p" => 1080,
        _ => 720,
    };
    let width = ((height as f64) * 16.0 / 9.0).round() as u32;
    Some((width, height))
}

fn resolve_software_video_encoder(
    codec: &str,
    source_codec: Option<&str>,
) -> Result<&'static str, MediaError> {
    match codec {
        "h264" => Ok("libx264"),
        "h265" => Ok("libx265"),
        "mpeg4" => Ok("mpeg4"),
        _ => match source_codec {
            Some("h264") => Ok("libx264"),
            Some("hevc") | Some("h265") => Ok("libx265"),
            Some("mpeg4") => Ok("mpeg4"),
            other => Err(MediaError::process(format!(
                "源视频编码 {} 暂不支持保持编码后重新处理，请选择 H.264、H.265 或 MPEG-4",
                other.unwrap_or("未知")
            ))),
        },
    }
}

fn video_codec_family(
    codec: &str,
    source_codec: Option<&str>,
) -> Result<Option<&'static str>, MediaError> {
    match codec {
        "h264" => Ok(Some("h264")),
        "h265" => Ok(Some("h265")),
        "mpeg4" => Ok(None),
        _ => match source_codec {
            Some("h264") => Ok(Some("h264")),
            Some("hevc") | Some("h265") => Ok(Some("h265")),
            Some("mpeg4") => Ok(None),
            other => Err(MediaError::process(format!(
                "源视频编码 {} 暂不支持保持编码后重新处理，请选择 H.264、H.265 或 MPEG-4",
                other.unwrap_or("未知")
            ))),
        },
    }
}

pub fn ffmpeg_input_threads(task: &MediaTask) -> Vec<String> {
    match task.processing_threads {
        Some(t) if t > 0 => vec!["-threads".into(), t.to_string()],
        _ => Vec::new(),
    }
}

pub fn clip_duration(options: &VideoOptions, duration: f64) -> Result<f64, String> {
    if options.operation == "convert" {
        return Ok(duration);
    }
    let end = if options.end_time_seconds == 0.0 {
        duration
    } else {
        options.end_time_seconds
    };
    if options.start_time_seconds < 0.0
        || options.start_time_seconds >= end
        || end > duration + 0.001
    {
        return Err(format!("时间范围无效，视频时长为 {duration:.3} 秒"));
    }
    Ok(end - options.start_time_seconds)
}

pub fn build_video_args(
    task: &MediaTask,
    options: &VideoOptions,
    source_video_codec: Option<&str>,
    hardware_encoder: Option<&str>,
) -> Result<Vec<String>, MediaError> {
    let mut args = vec!["-hide_banner".into(), "-nostdin".into(), "-n".into()];
    args.extend(ffmpeg_input_threads(task));
    if options.operation != "convert" && options.start_time_seconds > 0.0 {
        args.extend(["-ss".into(), options.start_time_seconds.to_string()]);
    }
    args.push("-i".into());
    args.push(task.source_path.clone());

    if options.operation != "convert" {
        if options.end_time_seconds > 0.0 {
            args.extend([
                "-t".into(),
                (options.end_time_seconds - options.start_time_seconds).to_string(),
            ]);
        }
        args.extend(["-map".into(), "0:v:0".into()]);
        if options.operation == "trim" {
            args.extend(["-map".into(), "0:a?".into(), "-c".into(), "copy".into()]);
        } else {
            let mut filter = format!(
                "fps={},scale=w='min(iw\\,{})':h=-1:flags=lanczos",
                options.animation_fps, options.animation_width
            );
            args.push("-an".into());
            if options.operation == "gif" {
                // Per-frame palettes avoid buffering the entire clip in the split filter.
                filter.push_str(",split[a][b];[a]palettegen=stats_mode=single[p];[b][p]paletteuse=new=1:dither=bayer");
                args.extend(["-c:v".into(), "gif".into()]);
            } else {
                args.extend([
                    "-c:v".into(),
                    "libwebp_anim".into(),
                    "-quality".into(),
                    "80".into(),
                ]);
            }
            args.extend(["-vf".into(), filter, "-loop".into(), "0".into()]);
        }
        args.extend([
            "-progress".into(),
            "pipe:1".into(),
            "-nostats".into(),
            task.output_path.clone(),
        ]);
        return Ok(args);
    }

    let copy_video = options.copies_video();

    if !copy_video {
        if let Some((w, h)) = get_video_resolution_bounds(options) {
            args.push("-vf".into());
            args.push(format!(
                "scale=w='min({w}\\,iw)':h='min({h}\\,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2"
            ));
        } else {
            // 4:2:0 encoders need even dimensions. Preserve every source pixel.
            args.extend(["-vf".into(), "pad=ceil(iw/2)*2:ceil(ih/2)*2:0:0".into()]);
        }
    }

    args.extend(["-map".into(), "0:v:0".into(), "-map".into(), "0:a?".into()]);

    if copy_video {
        args.extend(["-c:v".into(), "copy".into()]);
    } else {
        let encoder = match hardware_encoder {
            Some(hw) => hw.to_string(),
            None => resolve_software_video_encoder(&options.codec, source_video_codec)?.to_string(),
        };
        args.extend(["-c:v".into(), encoder.clone()]);

        if options.rate_control == "bitrate" {
            args.extend([
                "-b:v".into(),
                format!("{}M", options.bitrate_mbps),
                "-maxrate".into(),
                format!("{}M", options.bitrate_mbps),
                "-bufsize".into(),
                format!("{}M", options.bitrate_mbps * 2.0),
            ]);
        } else if encoder.ends_with("_videotoolbox") {
            let q = match options.quality.as_str() {
                "high" => "75",
                "small" => "40",
                _ => "60",
            };
            args.extend(["-q:v".into(), q.into()]);
        } else if encoder.ends_with("_nvenc") {
            args.extend([
                "-cq".into(),
                crf_by_quality(&options.quality).into(),
                "-b:v".into(),
                "0".into(),
            ]);
        } else if encoder.ends_with("_qsv") {
            args.extend([
                "-global_quality".into(),
                crf_by_quality(&options.quality).into(),
            ]);
        } else if encoder.ends_with("_amf") {
            args.extend([
                "-rc".into(),
                "qvbr".into(),
                "-qvbr_quality_level".into(),
                crf_by_quality(&options.quality).into(),
            ]);
        } else if encoder == "mpeg4" {
            let q = match options.quality.as_str() {
                "high" => "2",
                "small" => "10",
                _ => "5",
            };
            args.extend(["-q:v".into(), q.into()]);
        } else {
            args.extend(["-crf".into(), crf_by_quality(&options.quality).into()]);
        }

        if encoder.ends_with("_videotoolbox") {
            args.extend(["-realtime".into(), "true".into()]);
        } else if encoder.ends_with("_nvenc") {
            args.extend(["-preset".into(), "p4".into()]);
        } else if encoder.ends_with("_amf") {
            args.extend(["-quality".into(), "quality".into()]);
        } else if encoder != "mpeg4" {
            args.extend(["-preset".into(), "medium".into()]);
        }

        if let Some(threads) = task.processing_threads {
            args.extend(["-threads:v".into(), threads.to_string()]);
            if encoder == "libx265" {
                args.extend([
                    "-x265-params".into(),
                    format!("pools={threads}:frame-threads=1"),
                ]);
            }
        }
        args.extend(["-pix_fmt".into(), "yuv420p".into()]);

        if options.frame_rate != "source" {
            let fps = if options.frame_rate == "custom" {
                options.custom_frame_rate.to_string()
            } else {
                options.frame_rate.clone()
            };
            args.extend(["-r".into(), fps]);
        }
    }

    match options.audio_mode.as_str() {
        "none" => args.push("-an".into()),
        "copy" => args.extend(["-c:a".into(), "copy".into()]),
        _ => args.extend([
            "-c:a".into(),
            "aac".into(),
            "-b:a".into(),
            format!("{}k", options.audio_bitrate_kbps),
        ]),
    }

    let out_ext = if options.format == "source" {
        Path::new(&task.output_path)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_lowercase()))
            .unwrap_or_default()
    } else {
        format!(".{}", options.format)
    };
    if matches!(out_ext.as_str(), ".mp4" | ".mov") {
        args.extend(["-movflags".into(), "+faststart".into()]);
    }

    args.extend([
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
        task.output_path.clone(),
    ]);
    Ok(args)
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
    width: Option<u32>,
    height: Option<u32>,
    #[serde(default)]
    side_data_list: Vec<StreamSideData>,
}

#[derive(Deserialize)]
struct StreamSideData {
    rotation: Option<i32>,
}

pub async fn probe_video(
    source_path: &str,
    cancel: CancellationToken,
    frame_range: Option<(f64, Option<f64>)>,
) -> Result<VideoProbe, MediaError> {
    let mut probe = probe_video_metadata(source_path, cancel.clone()).await?;
    if let Some((start, end)) = frame_range {
        let count =
            probe_video_frame_count(source_path, cancel, start, end.unwrap_or(probe.duration))
                .await?;
        probe.frame_count = Some(count);
    }
    Ok(probe)
}

async fn probe_video_metadata(
    source_path: &str,
    cancel: CancellationToken,
) -> Result<VideoProbe, MediaError> {
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let exe = MediaRuntime::global().ffprobe_path();
    let args = vec![
        "-v".into(),
        "error".into(),
        "-show_entries".into(),
        "format=duration,format_name:stream=codec_type,codec_name,width,height:stream_side_data=rotation".into(),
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
            message: "无法读取视频信息，请确认文件未损坏".into(),
            exit_code: status.code(),
            command: Some(command),
            stderr_tail: Some(stderr),
            log_path: None,
        });
    }
    let parsed: FfprobeJson = serde_json::from_slice(&stdout_buf).map_err(|_| MediaError::Process {
        message: "FFprobe 未返回有效的视频时长".into(),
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
            message: "FFprobe 未返回有效的视频时长".into(),
            exit_code: None,
            command: Some(command.clone()),
            stderr_tail: Some(stderr.clone()),
            log_path: None,
        })?;
    let video_stream = parsed
        .streams
        .as_ref()
        .and_then(|s| s.iter().find(|st| st.codec_type.as_deref() == Some("video")));
    let video_codec = video_stream
        .and_then(|s| s.codec_name.clone())
        .ok_or_else(|| MediaError::Process {
            message: "FFprobe 未返回有效的视频时长".into(),
            exit_code: None,
            command: Some(command),
            stderr_tail: Some(stderr),
            log_path: None,
        })?;
    let format = parsed
        .format
        .and_then(|f| f.format_name)
        .and_then(|n| n.split(',').next().map(|s| s.to_string()));
    // FFmpeg applies the display matrix before scaling and tiling.
    let mut width = video_stream.and_then(|s| s.width);
    let mut height = video_stream.and_then(|s| s.height);
    if video_stream
        .and_then(|s| s.side_data_list.iter().find_map(|data| data.rotation))
        .is_some_and(|degrees| degrees.rem_euclid(180) == 90)
    {
        std::mem::swap(&mut width, &mut height);
    }
    Ok(VideoProbe {
        duration,
        video_codec,
        width,
        height,
        format,
        frame_count: None,
    })
}

async fn probe_video_frame_count(
    source_path: &str,
    cancel: CancellationToken,
    start: f64,
    end: f64,
) -> Result<u32, MediaError> {
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let exe = MediaRuntime::global().ffprobe_path();
    let args = vec![
        "-v".into(),
        "error".into(),
        "-select_streams".into(),
        "v:0".into(),
        "-read_intervals".into(),
        format!("{start}%"),
        "-show_entries".into(),
        "frame=best_effort_timestamp_time".into(),
        "-of".into(),
        "compact".into(),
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

    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut stderr_pipe = child.stderr.take().unwrap();
    let stderr_handle = tokio::spawn(async move {
        let mut buf = String::new();
        let _ = stderr_pipe.read_to_string(&mut buf).await;
        buf
    });

    let mut frame_count = 0u32;
    let mut reached_end = false;

    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                return Err(MediaError::Cancelled);
            }
            line = lines.next_line() => {
                match line {
                    Ok(Some(line)) => {
                        if !line.starts_with("frame|") {
                            continue;
                        }
                        if let Some(ts_str) = line.split('|').find_map(|p| p.strip_prefix("best_effort_timestamp_time=")) {
                            if let Ok(ts) = ts_str.parse::<f64>() {
                                if ts.is_finite() {
                                    if ts >= end {
                                        reached_end = true;
                                        let _ = child.kill().await;
                                        break;
                                    } else if ts + 1e-6 >= start {
                                        frame_count += 1;
                                    }
                                }
                            }
                        }
                    }
                    Ok(None) => break,
                    Err(_) => break,
                }
            }
        }
    }

    let status = child.wait().await.ok();
    let stderr = stderr_handle.await.unwrap_or_default();
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    if !reached_end && !status.map(|s| s.success()).unwrap_or(false) {
        return Err(MediaError::Process {
            message: "无法读取视频信息，请确认文件未损坏".into(),
            exit_code: status.and_then(|s| s.code()),
            command: Some(command),
            stderr_tail: Some(stderr.trim().to_string()),
            log_path: None,
        });
    }
    if frame_count < 1 {
        return Err(MediaError::Process {
            message: "FFprobe 未返回有效的视频时长".into(),
            exit_code: None,
            command: Some(command),
            stderr_tail: Some(stderr),
            log_path: None,
        });
    }
    Ok(frame_count)
}

pub async fn process_video(
    task: &MediaTask,
    cancel: CancellationToken,
    on_progress: impl Fn(u32) + Send + Sync + 'static,
    failure_logs: &FailureLogService,
) -> Result<u64, MediaError> {
    let probe = probe_video(&task.source_path, cancel.clone(), None).await?;
    if cancel.is_cancelled() {
        return Err(MediaError::Cancelled);
    }
    let options: VideoOptions = serde_json::from_value(task.options.clone())
        .map_err(|_| MediaError::process("视频任务参数无效"))?;
    let mut hardware_encoder: Option<String> = None;
    let duration = clip_duration(&options, probe.duration).map_err(MediaError::process)?;
    if options.operation == "convert"
        && !options.copies_video()
        && options.encoder_mode != "software"
    {
        let family = video_codec_family(&options.codec, Some(&probe.video_codec))?;
        if options.encoder_mode == "hardware" && family.is_none() {
            return Err(MediaError::process(
                "MPEG-4 仅支持 CPU 编码，请选择自动或 CPU 编码",
            ));
        }
        if let Some(fam) = family {
            hardware_encoder = MediaRuntime::global()
                .resolve_hardware_video_encoder(fam)
                .await;
            if hardware_encoder.is_none() && options.encoder_mode == "hardware" {
                let label = if fam == "h264" { "H.264" } else { "H.265" };
                return Err(MediaError::process(format!(
                    "当前设备或 FFmpeg 不支持 {label} 硬件编码，请选择自动或 CPU 编码"
                )));
            }
        }
    }

    let exe = MediaRuntime::global().ffmpeg_path();
    let args = build_video_args(
        task,
        &options,
        Some(&probe.video_codec),
        hardware_encoder.as_deref(),
    )?;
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

    let duration_us = duration * 1_000_000.0;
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
            message: "视频处理失败".into(),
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
        .map_err(|e| MediaError::process(format!("读取输出视频大小失败：{e}")))?;
    Ok(size)
}
