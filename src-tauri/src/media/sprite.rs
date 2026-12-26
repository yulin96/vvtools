use std::fs;
use std::path::Path;
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio_util::sync::CancellationToken;

use crate::media::errors::{MediaError, create_task_command};
use crate::media::runtime::{MediaRuntime, hidden_async_command};
use crate::media::video::{VideoProbe, ffmpeg_input_threads, probe_video};
use crate::services::failure_log::FailureLogService;
use crate::types::{MediaTask, SpriteOptions};

#[derive(Debug, Clone)]
pub struct SpritePlan {
    pub duration: f64,
    pub interval_seconds: f64,
    pub frame_count: u32,
    pub frames_per_sheet: u32,
    pub sheet_count: u32,
    pub frame_width: u32,
    pub frame_height: u32,
    pub sheet_width: u32,
    pub sheet_height: u32,
}

pub fn create_sprite_plan(options: &SpriteOptions, probe: &VideoProbe) -> Result<SpritePlan, String> {
    let range_end = if options.end_time_seconds > 0.0 {
        options.end_time_seconds.min(probe.duration)
    } else {
        probe.duration
    };
    let duration = range_end - options.start_time_seconds;
    if duration <= 0.0 {
        return Err("采样开始时间超出视频时长".into());
    }
    if options.sampling_mode == "frame" && probe.frame_count.unwrap_or(0) == 0 {
        return Err("无法读取视频帧数，不能按帧抽取".into());
    }
    let source_frames = probe.frame_count.unwrap_or(1);
    let interval_seconds = match options.sampling_mode.as_str() {
        "count" => duration / (options.frame_count as f64),
        "frame" => (duration / (source_frames as f64)) * (options.frame_step as f64),
        _ => options.interval_seconds,
    };
    let frame_count = match options.sampling_mode.as_str() {
        "count" => options.frame_count,
        "frame" => source_frames.div_ceil(options.frame_step),
        _ => (duration / interval_seconds).ceil().max(1.0) as u32,
    };
    let max_frames = if options.sampling_mode == "frame" {
        100_000
    } else {
        10_000
    };
    if frame_count > max_frames {
        return Err(format!(
            "采样帧数超过 {max_frames}，请增大抽帧步长、采样间隔或缩短时间范围"
        ));
    }
    let frames_per_sheet = if options.export_mode == "single" {
        frame_count
    } else {
        frame_count.min(options.frames_per_sheet)
    };
    let src_w = probe.width.unwrap_or(options.frame_width) as f64;
    let src_h = probe.height.unwrap_or(options.frame_width) as f64;
    let frame_height = ((options.frame_width as f64 * src_h) / src_w).round().max(1.0) as u32;
    let columns = options.columns.min(frames_per_sheet).max(1);
    let rows = frames_per_sheet.div_ceil(columns);
    let sheet_width =
        options.margin * 2 + columns * options.frame_width + columns.saturating_sub(1) * options.padding;
    let sheet_height =
        options.margin as u64 * 2 + rows as u64 * frame_height as u64
            + rows.saturating_sub(1) as u64 * options.padding as u64;
    if sheet_width > 32_768 || sheet_height > 32_768 {
        return Err(format!(
            "雪碧图尺寸 {sheet_width} × {sheet_height} 超过 32768 像素，请减小帧宽、列数或每张帧数"
        ));
    }
    if (sheet_width as u64) * sheet_height > 64_000_000 {
        return Err(format!(
            "雪碧图尺寸 {sheet_width} × {sheet_height} 超过 6400 万像素，请减小帧宽或改为分批导出"
        ));
    }
    Ok(SpritePlan {
        duration,
        interval_seconds,
        frame_count,
        frames_per_sheet,
        sheet_count: frame_count.div_ceil(frames_per_sheet),
        frame_width: options.frame_width,
        frame_height,
        sheet_width,
        sheet_height: sheet_height as u32,
    })
}

pub fn build_sprite_args(
    task: &MediaTask,
    options: &SpriteOptions,
    plan: &SpritePlan,
    sheet_index: u32,
    output_path: &str,
) -> Vec<String> {
    let first_frame = sheet_index * plan.frames_per_sheet;
    let frames = plan.frames_per_sheet.min(plan.frame_count - first_frame);
    let columns = options.columns.min(frames).max(1);
    let rows = frames.div_ceil(columns);
    let by_frame = options.sampling_mode == "frame";
    let start = if by_frame {
        options.start_time_seconds
    } else {
        options.start_time_seconds + (first_frame as f64) * plan.interval_seconds
    };
    let duration = if by_frame {
        plan.duration
    } else {
        (plan.duration - (first_frame as f64) * plan.interval_seconds)
            .min((frames as f64) * plan.interval_seconds)
    };
    let first_src = first_frame * options.frame_step;
    let last_src = first_src + (frames - 1) * options.frame_step;
    let color = &options.background_color[1..];
    let filter = format!(
        "{},scale={}:-1:flags=lanczos,tile={}x{}:nb_frames={}:padding={}:margin={}:color=0x{}",
        if by_frame {
            format!(
                "select='between(n\\,{first_src}\\,{last_src})*not(mod(n\\,{}))',setpts=N/FRAME_RATE/TB",
                options.frame_step
            )
        } else {
            // The plan counts a final partial interval, even for very short clips.
            format!("fps=1/{}:eof_action=pass", plan.interval_seconds)
        },
        plan.frame_width,
        columns,
        rows,
        frames,
        options.padding,
        options.margin,
        color,
    );
    let mut args = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-y".into(),
        "-ss".into(),
        start.to_string(),
        "-t".into(),
        (if by_frame {
            duration
        } else {
            duration.max(plan.interval_seconds)
        })
        .to_string(),
    ];
    args.extend(ffmpeg_input_threads(task));
    args.extend([
        "-i".into(),
        task.source_path.clone(),
        "-vf".into(),
        filter,
        "-frames:v".into(),
        "1".into(),
    ]);
    if task.processing_threads.is_some() {
        args.extend(["-threads:v".into(), "1".into()]);
    }
    match options.image_format.as_str() {
        "jpeg" => {
            let qscale = (31.0 - (options.quality as f64 / 100.0) * 29.0)
                .round()
                .clamp(2.0, 31.0) as u32;
            args.extend(["-q:v".into(), qscale.to_string()]);
        }
        "webp" => args.extend(["-quality".into(), options.quality.to_string()]),
        _ => args.extend(["-compression_level".into(), "9".into()]),
    }
    args.extend([
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
        output_path.to_string(),
    ]);
    args
}

pub fn build_frame_sprite_batch_args(
    task: &MediaTask,
    options: &SpriteOptions,
    plan: &SpritePlan,
    full_output_pattern: &str,
) -> Vec<String> {
    let full_sheets = plan.frame_count / plan.frames_per_sheet;
    let full_frames = full_sheets * plan.frames_per_sheet;
    let tail_frames = plan.frame_count - full_frames;
    let scale = format!("scale={}:-1:flags=lanczos", plan.frame_width);
    let color = &options.background_color[1..];
    let tile = |frames: u32| -> String {
        let cols = options.columns.min(frames).max(1);
        format!(
            "tile={}x{}:nb_frames={}:padding={}:margin={}:color=0x{}",
            cols,
            frames.div_ceil(cols),
            frames,
            options.padding,
            options.margin,
            color
        )
    };
    let select = |first: u32, last: u32| -> String {
        format!(
            "select='between(n\\,{first}\\,{last})*not(mod(n\\,{}))',setpts=N/FRAME_RATE/TB,{scale}",
            options.frame_step
        )
    };
    let filters = if tail_frames > 0 {
        format!(
            "[0:v]split=2[full][tail];[full]{},{}[sheets];[tail]{},{}[last]",
            select(0, (full_frames - 1) * options.frame_step),
            tile(plan.frames_per_sheet),
            select(full_frames * options.frame_step, (plan.frame_count - 1) * options.frame_step),
            tile(tail_frames)
        )
    } else {
        format!(
            "[0:v]{},{}[sheets]",
            select(0, (full_frames - 1) * options.frame_step),
            tile(plan.frames_per_sheet)
        )
    };
    let quality_args: Vec<String> = match options.image_format.as_str() {
        "jpeg" => {
            let qscale = (31.0 - (options.quality as f64 / 100.0) * 29.0)
                .round()
                .clamp(2.0, 31.0) as u32;
            vec!["-q:v".into(), qscale.to_string()]
        }
        "webp" => vec![
            "-c:v".into(),
            "libwebp".into(),
            "-quality".into(),
            options.quality.to_string(),
        ],
        _ => vec!["-compression_level".into(), "9".into()],
    };
    let mut args = vec![
        "-hide_banner".into(),
        "-nostdin".into(),
        "-y".into(),
        "-ss".into(),
        options.start_time_seconds.to_string(),
        "-t".into(),
        plan.duration.to_string(),
    ];
    args.extend(ffmpeg_input_threads(task));
    args.extend([
        "-i".into(),
        task.source_path.clone(),
        "-filter_complex".into(),
        filters,
        "-progress".into(),
        "pipe:1".into(),
        "-nostats".into(),
        "-map".into(),
        "[sheets]".into(),
        "-frames:v".into(),
        full_sheets.to_string(),
    ]);
    if task.processing_threads.is_some() {
        args.extend(["-threads:v".into(), "1".into()]);
    }
    args.extend(quality_args.clone());
    args.extend([
        "-fps_mode".into(),
        "passthrough".into(),
        "-f".into(),
        "image2".into(),
        "-start_number".into(),
        "1".into(),
        full_output_pattern.to_string(),
    ]);
    if tail_frames > 0 {
        if let Some(last_path) = task.output_paths.as_ref().and_then(|p| p.last()) {
            args.extend([
                "-map".into(),
                "[last]".into(),
                "-frames:v".into(),
                "1".into(),
            ]);
            if task.processing_threads.is_some() {
                args.extend(["-threads:v".into(), "1".into()]);
            }
            args.extend(quality_args);
            args.push(last_path.clone());
        }
    }
    args
}

async fn run_sprite_command(
    task: &MediaTask,
    args: Vec<String>,
    cancel: CancellationToken,
    failure_logs: &FailureLogService,
    on_frames: Option<&(dyn Fn(u32) + Send + Sync)>,
) -> Result<(), MediaError> {
    let exe = MediaRuntime::global().ffmpeg_path();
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

    let mut stdout_done = false;
    let mut stderr_done = false;
    while !stdout_done || !stderr_done {
        tokio::select! {
            _ = cancel.cancelled() => {
                let _ = child.kill().await;
                log.discard();
                return Err(MediaError::Cancelled);
            }
            line = stdout_lines.next_line(), if !stdout_done => {
                match line {
                    Ok(Some(line)) => {
                        if let (Some(cb), Some(val)) = (on_frames, line.strip_prefix("frame=")) {
                            if let Ok(frames) = val.trim().parse::<u32>() {
                                cb(frames);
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
        return Err(MediaError::Cancelled);
    }
    if !status.success() {
        return Err(MediaError::Process {
            message: "雪碧图导出失败".into(),
            exit_code: status.code(),
            command: Some(command),
            stderr_tail: Some(log.get_tail()),
            log_path: log.path(),
        });
    }
    log.discard();
    Ok(())
}

fn sheet_size(path: &str) -> Result<u64, &'static str> {
    fs::metadata(path)
        .ok()
        .filter(|meta| meta.is_file() && meta.len() > 0)
        .map(|meta| meta.len())
        .ok_or("未生成有效的雪碧图，请检查采样范围")
}

pub async fn process_sprite(
    task: &MediaTask,
    cancel: CancellationToken,
    on_progress: impl Fn(u32) + Send + Sync + 'static,
    failure_logs: &FailureLogService,
) -> Result<u64, MediaError> {
    let options: SpriteOptions = serde_json::from_value(task.options.clone())
        .map_err(|_| MediaError::process("雪碧图参数无效"))?;
    let output_paths = task.output_paths.clone().unwrap_or_default();
    let mut probe = probe_video(&task.source_path, cancel.clone(), None).await?;
    probe.frame_count = task.source_frame_count;
    let plan = create_sprite_plan(&options, &probe).map_err(MediaError::process)?;
    if output_paths.len() != plan.sheet_count as usize {
        return Err(MediaError::process("雪碧图输出数量与采样计划不匹配"));
    }
    fs::create_dir_all(&task.output_path)
        .map_err(|e| MediaError::process(format!("创建雪碧图目录失败：{e}")))?;

    let result = async {
        if options.sampling_mode == "frame" && plan.sheet_count > 1 {
            let ext = if options.image_format == "jpeg" {
                "jpg"
            } else {
                &options.image_format
            };
            let prefix = format!(".frames-{}-", task.id);
            let pattern = Path::new(&task.output_path)
                .join(format!("{prefix}%06d.{ext}"))
                .to_string_lossy()
                .to_string();
            let full_sheets = plan.frame_count / plan.frames_per_sheet;
            let args = build_frame_sprite_batch_args(task, &options, &plan, &pattern);
            let sheet_count = plan.sheet_count;
            let on_progress_ref = &on_progress;
            let cb = |frames: u32| {
                let pct = ((frames.min(full_sheets) as f64 / sheet_count as f64) * 100.0)
                    .round()
                    .min(99.0) as u32;
                on_progress_ref(pct);
            };
            run_sprite_command(task, args, cancel.clone(), failure_logs, Some(&cb)).await?;
            let mut total = 0u64;
            for (idx, dst) in output_paths.iter().enumerate() {
                if cancel.is_cancelled() {
                    return Err(MediaError::Cancelled);
                }
                if (idx as u32) < full_sheets {
                    let src = Path::new(&task.output_path)
                        .join(format!("{prefix}{:06}.{ext}", idx + 1));
                    fs::rename(&src, dst)
                        .map_err(|e| MediaError::process(format!("重命名雪碧图分片失败：{e}")))?;
                }
                total += sheet_size(dst).map_err(MediaError::process)?;
            }
            on_progress(100);
            return Ok(total);
        }

        let mut total = 0u64;
        for (idx, dst) in output_paths.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(MediaError::Cancelled);
            }
            let args = build_sprite_args(task, &options, &plan, idx as u32, dst);
            run_sprite_command(task, args, cancel.clone(), failure_logs, None).await?;
            total += sheet_size(dst).map_err(MediaError::process)?;
            on_progress((((idx + 1) as f64 / output_paths.len() as f64) * 100.0).round() as u32);
        }
        Ok(total)
    }
    .await;

    if result.is_err() {
        let _ = fs::remove_dir_all(&task.output_path);
    }
    result
}
