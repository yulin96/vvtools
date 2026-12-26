use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;
use tempfile::tempdir;
use tokio_util::sync::CancellationToken;
use vvtools_lib::constants::{
    default_audio_options, default_concurrency_settings, default_image_options,
    default_sprite_options, default_video_options,
};
use vvtools_lib::media::audio::probe_audio;
use vvtools_lib::media::preflight::inspect_tasks;
use vvtools_lib::media::runtime::{MediaRuntime, hidden_async_command};
use vvtools_lib::media::video::probe_video;
use vvtools_lib::services::failure_log::FailureLogService;
use vvtools_lib::services::task_queue::{TaskEvent, TaskQueue};
use vvtools_lib::services::task_resources::device_task_budget_from;
use vvtools_lib::types::{MediaTask, TaskStatus};
use vvtools_lib::validation::validate_create_request;

fn queue(dir: &Path) -> TaskQueue {
    TaskQueue::new(
        default_concurrency_settings().custom,
        FailureLogService::new(dir.to_owned()),
        Some(device_task_budget_from(4, 4 << 30)),
    )
}

fn wait_for_tasks(queue: &TaskQueue) -> Vec<MediaTask> {
    let deadline = Instant::now() + Duration::from_secs(15);
    while queue.active_count() != 0 {
        assert!(
            Instant::now() < deadline,
            "queue stalled: {:?}",
            queue.list()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    queue.list()
}

// A synchronous Tauri command runs outside Tokio, unlike #[tokio::test].
#[test]
fn synchronous_submit_and_retry_replace_failed_row() {
    let dir = tempdir().unwrap();
    let queue = queue(dir.path());
    let src = dir.path().join("source.png");
    let other = dir.path().join("other.png");
    image::RgbImage::new(128, 128).save(&other).unwrap();
    fs::write(&src, b"invalid").unwrap();
    let mut options = default_image_options();
    options.resize_mode = "width".into();
    options.width = 32;
    let request = serde_json::from_value(json!({
        "kind": "image", "sources": [{"path": src}, {"path": other}],
        "outputMode": "source", "outputSuffix": "_out", "options": options
    }))
    .unwrap();
    let request = validate_create_request(request, true).unwrap();
    let created = queue.create(&request, None).unwrap();
    assert_eq!(wait_for_tasks(&queue)[0].status, TaskStatus::Failed);

    image::RgbImage::new(256, 256).save(&src).unwrap();
    let retry = queue.retry(&created[0].id).unwrap().unwrap();
    let tasks = wait_for_tasks(&queue);
    assert_eq!(tasks.len(), 2);
    assert_eq!(tasks[1].id, created[1].id);
    assert_eq!(tasks[1].status, TaskStatus::Completed);
    assert!(queue.retry(&created[0].id).unwrap().is_none());
    assert_eq!(tasks[0].id, retry.id);
    assert_eq!(tasks[0].status, TaskStatus::Completed);
    assert_eq!(
        image::image_dimensions(&retry.output_path).unwrap(),
        (32, 32)
    );
}

#[test]
#[ignore = "requires staged FFmpeg and FFprobe"]
fn synchronous_video_conversion_and_extraction() {
    let dir = tempdir().unwrap();
    let queue = queue(dir.path());
    let src = dir.path().join("测试 source.mov");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let status = hidden_async_command(&MediaRuntime::global().ffmpeg_path())
            .args([
                "-v",
                "error",
                "-nostdin",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=25",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440",
                "-t",
                "0.6",
                "-c:v",
                "mpeg4",
                "-c:a",
                "aac",
            ])
            .arg(&src)
            .status()
            .await
            .unwrap();
        assert!(status.success());
    });
    for (kind, options) in [
        ("video", json!(default_video_options())),
        ("audio", json!(default_audio_options())),
        ("sprite", json!(default_sprite_options())),
    ] {
        let request = serde_json::from_value(json!({
            "kind": kind, "sourcePaths": [src], "outputMode": "source",
            "outputSuffix": "_out", "options": options
        }))
        .unwrap();
        let request = validate_create_request(request, true).unwrap();
        let inspected = runtime.block_on(inspect_tasks(
            &request,
            &Default::default(),
            &Default::default(),
        ));
        assert!(inspected[0].valid, "{:?}", inspected[0].error);
        queue.create(&request, None).unwrap();
    }
    let tasks = wait_for_tasks(&queue);
    assert_eq!(tasks.len(), 3);
    for task in &tasks {
        assert_eq!(task.status, TaskStatus::Completed, "{:?}", task.failure);
        assert!(
            task.output_size.unwrap() > 0,
            "empty output: {:?}",
            task.kind
        );
    }
    let video = runtime
        .block_on(probe_video(
            &tasks[0].output_path,
            CancellationToken::new(),
            None,
        ))
        .unwrap();
    assert_eq!(video.video_codec, "h264");
    assert_eq!((video.width, video.height), (Some(320), Some(180)));
    let audio = runtime
        .block_on(probe_audio(&tasks[1].output_path, CancellationToken::new()))
        .unwrap();
    assert_eq!(audio.audio_codec, "mp3");
    image::image_dimensions(&tasks[2].output_paths.as_ref().unwrap()[0]).unwrap();
}

#[test]
fn concurrent_completions_and_progress_arrive_in_sequence() {
    let dir = tempdir().unwrap();
    let queue = TaskQueue::new(
        default_concurrency_settings().custom,
        FailureLogService::new(dir.path().to_owned()),
        None,
    );
    let mut events = queue.subscribe();
    let src = dir.path().join("source.png");
    image::RgbImage::new(64, 64).save(&src).unwrap();
    let request = serde_json::from_value(json!({
        "kind": "image", "sources": vec![json!({"path":src}); 70],
        "outputMode":"source", "outputSuffix":"_out", "options":default_image_options()
    }))
    .unwrap();
    queue.create(&request, None).unwrap();
    let tasks = wait_for_tasks(&queue);
    assert_eq!(tasks.len(), 70);
    tauri::async_runtime::block_on(async {
        let mut settled = 0;
        let mut progress = 0;
        for sequence in 1..=queue.snapshot().sequence {
            let event = tokio::time::timeout(Duration::from_secs(2), events.recv())
                .await
                .unwrap()
                .unwrap();
            let actual = match event {
                TaskEvent::State(update) => {
                    settled += update
                        .tasks
                        .iter()
                        .filter(|task| task.completed_at.is_some())
                        .count();
                    update.sequence
                }
                TaskEvent::Progress(update) => {
                    progress += 1;
                    update.sequence
                }
                TaskEvent::Snapshot(_) => panic!("unexpected overflow"),
            };
            assert_eq!(actual, sequence);
        }
        assert_eq!(settled, tasks.len());
        assert!(progress > 0);
    });
}

#[test]
#[ignore = "requires staged FFmpeg and FFprobe"]
fn odd_dimensions_are_padded_only_for_transcoding() {
    let dir = tempdir().unwrap();
    let queue = queue(dir.path());
    let src = dir.path().join("odd.mov");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        let status = hidden_async_command(&MediaRuntime::global().ffmpeg_path())
            .args([
                "-v",
                "error",
                "-nostdin",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=321x181:rate=25:duration=0.6",
                "-c:v",
                "png",
            ])
            .arg(&src)
            .status()
            .await
            .unwrap();
        assert!(status.success());
    });
    for (codec, expected) in [("h264", (322, 182)), ("source", (321, 181))] {
        let mut opts = default_video_options();
        opts.encoder_mode = "software".into();
        opts.codec = codec.into();
        opts.format = "mov".into();
        let request = serde_json::from_value(json!({
            "kind":"video", "sourcePaths":[src], "outputMode":"source",
            "outputSuffix":"_out", "options":opts
        }))
        .unwrap();
        let request = validate_create_request(request, true).unwrap();
        let inspected = runtime.block_on(inspect_tasks(
            &request,
            &Default::default(),
            &Default::default(),
        ));
        queue.create(&request, None).unwrap();
        let task = wait_for_tasks(&queue).remove(0);
        assert_eq!(task.status, TaskStatus::Completed, "{:?}", task.failure);
        let video = runtime
            .block_on(probe_video(
                &task.output_path,
                CancellationToken::new(),
                None,
            ))
            .unwrap();
        let dims = (Some(expected.0), Some(expected.1));
        assert_eq!((video.width, video.height), dims);
        assert_eq!(
            (inspected[0].output_width, inspected[0].output_height),
            dims
        );
    }
}

#[tokio::test]
#[ignore = "requires staged FFmpeg and FFprobe"]
async fn rotated_video_preflight_matches_rendered_files() {
    let dir = tempdir().unwrap();
    let src = dir.path().join("source.mov");
    let rotated = dir.path().join("rotated.mov");
    let ffmpeg = MediaRuntime::global().ffmpeg_path();
    assert!(
        hidden_async_command(&ffmpeg)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:duration=0.6",
                "-c:v",
                "mpeg4"
            ])
            .arg(&src)
            .status()
            .await
            .unwrap()
            .success()
    );
    assert!(
        hidden_async_command(&ffmpeg)
            .args(["-v", "error", "-display_rotation", "90", "-i"])
            .arg(&src)
            .args(["-c", "copy"])
            .arg(&rotated)
            .status()
            .await
            .unwrap()
            .success()
    );

    let queue = queue(dir.path());
    let mut opts = default_video_options();
    opts.encoder_mode = "software".into();
    for (kind, options) in [
        ("video", json!(opts)),
        ("sprite", json!(default_sprite_options())),
    ] {
        let request = serde_json::from_value(json!({
            "kind": kind, "sourcePaths": [rotated], "outputMode":"source",
            "outputSuffix":"_out", "options":options
        }))
        .unwrap();
        let request = validate_create_request(request, true).unwrap();
        let inspected = inspect_tasks(&request, &Default::default(), &Default::default()).await;
        queue.create(&request, None).unwrap();
        let task = wait_for_tasks(&queue).pop().unwrap();
        assert_eq!(task.status, TaskStatus::Completed, "{:?}", task.failure);
        let dims = if let Some(paths) = task.output_paths {
            image::image_dimensions(&paths[0]).unwrap()
        } else {
            let output = probe_video(&task.output_path, CancellationToken::new(), None)
                .await
                .unwrap();
            (output.width.unwrap(), output.height.unwrap())
        };
        assert_eq!(
            (inspected[0].output_width, inspected[0].output_height),
            (Some(dims.0), Some(dims.1))
        );
        assert!(dims.0 < dims.1);
    }
}
