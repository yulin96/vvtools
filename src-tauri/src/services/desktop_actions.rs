use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use uuid::Uuid;

use crate::constants::{
    AUDIO_EXTENSIONS, FONT_EXTENSIONS, IMAGE_EXTENSIONS, PDF_EXTENSIONS, VIDEO_EXTENSIONS,
    has_extension,
};
use crate::media::image::read_static_image_info;
use crate::media::preflight::inspect_tasks;
use crate::services::desktop_request::validate_desktop_request;
use crate::services::task_queue::{TaskEvent, TaskQueue};
use crate::types::{
    CreateTasksRequest, DesktopActionRequest, DesktopNavigation, DesktopSettings,
    MediaInputMetadata, TaskKind, TaskStatus,
};
use crate::validation::{validate_create_request, validate_source_path};

#[derive(Debug, Clone)]
pub struct DesktopResult {
    pub request_id: String,
    pub name: String,
    pub successful: usize,
    pub skipped: usize,
    pub failed: usize,
    pub notice: String,
    pub pending_paths: Vec<String>,
}

impl DesktopResult {
    fn append_notice(&mut self, message: &str) {
        if message.is_empty() {
            return;
        }
        if !self.notice.is_empty() {
            self.notice.push('；');
        }
        self.notice.push_str(message);
    }

    fn submission_failed(&mut self, paths: impl Iterator<Item = String>, message: &str) {
        self.append_notice(message);
        for path in paths {
            self.failed += 1;
            self.pending_paths.push(path);
        }
    }
}

struct DesktopBatch {
    result: DesktopResult,
    tasks: HashMap<String, TaskStatus>,
    preparing: bool,
    notified: bool,
}

type ResultCallback = Arc<dyn Fn(DesktopResult) + Send + Sync>;
type NavigateCallback = Arc<dyn Fn(DesktopNavigation) + Send + Sync>;

pub struct DesktopActions {
    queue: TaskQueue,
    batches: Arc<Mutex<HashMap<String, DesktopBatch>>>,
    latest: Arc<Mutex<Option<DesktopResult>>>,
    on_result: ResultCallback,
    on_navigate: NavigateCallback,
}

impl DesktopActions {
    pub fn new(
        queue: TaskQueue,
        on_result: ResultCallback,
        on_navigate: NavigateCallback,
    ) -> Arc<Self> {
        let batches: Arc<Mutex<HashMap<String, DesktopBatch>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let latest: Arc<Mutex<Option<DesktopResult>>> = Arc::new(Mutex::new(None));
        let actions = Arc::new(Self {
            queue: queue.clone(),
            batches: batches.clone(),
            latest: latest.clone(),
            on_result: on_result.clone(),
            on_navigate,
        });

        let mut rx = queue.subscribe();
        let actions_weak = Arc::downgrade(&actions);
        tauri::async_runtime::spawn(async move {
            while let Some(event) = rx.recv().await {
                let tasks = match event {
                    TaskEvent::State(update) => update.tasks,
                    TaskEvent::Snapshot(snapshot) => snapshot.tasks,
                    TaskEvent::Progress(_) => continue,
                };
                let Some(this) = actions_weak.upgrade() else {
                    break;
                };
                for task in tasks {
                    let Some(ref req_id) = task.desktop_request_id else {
                        continue;
                    };
                    let settled = {
                        let mut map = this.batches.lock().unwrap();
                        let Some(batch) = map.get_mut(req_id) else {
                            continue;
                        };
                        let prev = batch.tasks.insert(task.id.clone(), task.status);
                        if task.status == TaskStatus::Failed && prev != Some(TaskStatus::Failed) {
                            let msg = task
                                .failure
                                .as_ref()
                                .map(|f| f.message.as_str())
                                .unwrap_or("图片处理失败");
                            batch.result.append_notice(msg);
                        }
                        try_settle_batch(batch)
                    };
                    if let Some(res) = settled {
                        this.batches.lock().unwrap().remove(&res.request_id);
                        {
                            let mut l = this.latest.lock().unwrap();
                            if l.as_ref().map(|x| &x.request_id) == Some(&res.request_id) {
                                *l = Some(res.clone());
                            }
                        }
                        (this.on_result)(res);
                    }
                }
            }
        });

        actions
    }

    pub fn result(&self) -> Option<DesktopResult> {
        self.latest.lock().unwrap().clone()
    }

    pub fn show_result(&self) {
        if let Some(res) = self.result() {
            (self.on_navigate)(DesktopNavigation {
                id: res.request_id,
                path: "/image".into(),
                section: None,
                paths: Some(res.pending_paths),
                notice: if res.notice.is_empty() {
                    None
                } else {
                    Some(res.notice)
                },
                preserve_batch: Some(true),
            });
        }
    }

    pub fn report_error(&self, message: String) {
        let res = DesktopResult {
            request_id: Uuid::new_v4().to_string(),
            name: "快捷处理".into(),
            successful: 0,
            skipped: 0,
            failed: 1,
            notice: message,
            pending_paths: Vec::new(),
        };
        *self.latest.lock().unwrap() = Some(res.clone());
        (self.on_result)(res);
    }

    pub async fn process(
        &self,
        input: DesktopActionRequest,
        settings: DesktopSettings,
    ) -> Result<(), String> {
        let request = validate_desktop_request(input)?;
        if request.action_id == "open" {
            let path = workspace_for_paths(&request.paths)
                .ok_or_else(|| "请选择同一种受支持的文件类型".to_string())?;
            (self.on_navigate)(DesktopNavigation {
                id: request.id,
                path: path.into(),
                section: None,
                paths: Some(request.paths),
                notice: None,
                preserve_batch: None,
            });
            return Ok(());
        }

        let action = settings
            .actions
            .iter()
            .find(|a| a.id == request.action_id && a.enabled)
            .cloned()
            .ok_or_else(|| "该快捷动作已停用，请在设置中启用".to_string())?;

        self.queue.clear_settled_batch(TaskKind::Image);
        let mut result = DesktopResult {
            request_id: request.id.clone(),
            name: action.name.clone(),
            successful: 0,
            skipped: 0,
            failed: 0,
            notice: String::new(),
            pending_paths: Vec::new(),
        };

        {
            self.batches.lock().unwrap().insert(
                request.id.clone(),
                DesktopBatch {
                    result: result.clone(),
                    tasks: HashMap::new(),
                    preparing: true,
                    notified: false,
                },
            );
        }

        let mut sources = Vec::new();
        for path in &request.paths {
            let info = match validate_source_path(path, TaskKind::Image, true) {
                Ok(()) => read_static_image_info(path)
                    .await
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e),
            };
            match info {
                Ok(info) => {
                    let preserve_alpha = info.has_alpha && action.options.format == "jpeg";
                    let mut entry = serde_json::json!({
                        "path": path,
                        "relativeDirectory": ""
                    });
                    if preserve_alpha {
                        entry["outputFormat"] = serde_json::Value::String("png".into());
                    }
                    sources.push((path.clone(), entry));
                }
                Err(err) => {
                    result.failed += 1;
                    result.append_notice(&err);
                    if has_extension(path, IMAGE_EXTENSIONS) {
                        result.pending_paths.push(path.clone());
                    }
                }
            }
        }

        let mut started_tasks: HashMap<String, TaskStatus> = HashMap::new();
        if !sources.is_empty() {
            let batch_item_ids: Vec<String> = (0..sources.len())
                .map(|i| format!("{}:{i}", request.id))
                .collect();
            let req = CreateTasksRequest {
                kind: TaskKind::Image,
                source_paths: Vec::new(),
                sources: sources.iter().map(|(_, v)| v.clone()).collect(),
                batch_item_ids: Some(batch_item_ids.clone()),
                output_mode: action.output_mode.clone(),
                output_directory: action.output_directory.clone(),
                output_suffix: action.output_suffix.clone(),
                output_name_template: Some("{name}{suffix}".into()),
                output_conflict_policy: Some(action.output_conflict_policy.clone()),
                preset_name: Some(action.name.clone()),
                input_metadata: None,
                page_numbers: None,
                font_indexes: None,
                font_instances: None,
                options: serde_json::to_value(&action.options).unwrap_or_default(),
                excluded_source_paths: None,
                continue_batch_task_id: None,
            };
            let validation = validate_create_request(req, true);
            if let Ok(valid_req) = validation {
                let (active_out, active_src) = self.queue.active_output_and_source_paths();
                let inspections = inspect_tasks(&valid_req, &active_out, &active_src).await;
                let mut filtered_sources = Vec::new();
                let mut filtered_ids = Vec::new();
                let mut input_meta = Vec::new();
                for ((path, src_val), (bid, insp)) in sources
                    .into_iter()
                    .zip(batch_item_ids.into_iter().zip(inspections.into_iter()))
                {
                    if insp.valid {
                        filtered_sources.push((path, src_val));
                        filtered_ids.push(bid);
                        input_meta.push(MediaInputMetadata {
                            path: insp.source_path,
                            width: insp.output_width.or(insp.width),
                            height: insp.output_height.or(insp.height),
                            input_width: insp.width,
                            input_height: insp.height,
                            frame_count: None,
                            source_frame_count: None,
                            max_raster_pixels: None,
                            sheet_count: None,
                            page_count: None,
                            font_count: None,
                            font_instances: None,
                        });
                    } else {
                        if insp.skipped == Some(true) {
                            result.skipped += 1;
                        } else {
                            result.failed += 1;
                        }
                        result.pending_paths.push(path);
                        result.append_notice(
                            insp.error
                                .as_deref()
                                .unwrap_or("输出已存在，已保留在待处理列表"),
                        );
                    }
                }
                if !filtered_sources.is_empty() {
                    let submit_req = CreateTasksRequest {
                        sources: filtered_sources.iter().map(|(_, v)| v.clone()).collect(),
                        batch_item_ids: Some(filtered_ids.clone()),
                        input_metadata: Some(input_meta),
                        ..valid_req
                    };
                    let submission = self.queue.create(&submit_req, Some(request.id.clone()));
                    if let Ok(created) = submission {
                        let started_ids: HashSet<String> = created
                            .iter()
                            .filter_map(|t| t.batch_input_id.clone())
                            .collect();
                        for ((path, _), bid) in filtered_sources.iter().zip(filtered_ids.iter()) {
                            if !started_ids.contains(bid) {
                                result.skipped += 1;
                                result.pending_paths.push(path.clone());
                                result.append_notice("输出在提交时发生冲突，已保留在待处理列表");
                            }
                        }
                        for t in created {
                            started_tasks.insert(t.id, t.status);
                        }
                    } else if let Err(error) = submission {
                        result.submission_failed(filtered_sources.into_iter().map(|s| s.0), &error);
                    }
                }
            } else if let Err(error) = validation {
                result.submission_failed(sources.into_iter().map(|s| s.0), &error);
            }
        }

        let pending_set: HashSet<String> = result.pending_paths.iter().cloned().collect();
        result.pending_paths = request
            .paths
            .iter()
            .filter(|p| pending_set.contains(*p))
            .cloned()
            .collect();

        let settled = {
            let mut map = self.batches.lock().unwrap();
            let batch = map.get_mut(&request.id).unwrap();
            // Fast failures can arrive before create() returns.
            result.append_notice(&batch.result.notice);
            batch.result = result;
            for (id, st) in started_tasks {
                batch.tasks.entry(id).or_insert(st);
            }
            batch.preparing = false;
            *self.latest.lock().unwrap() = Some(batch.result.clone());
            try_settle_batch(batch)
        };
        if let Some(res) = settled {
            self.batches.lock().unwrap().remove(&res.request_id);
            *self.latest.lock().unwrap() = Some(res.clone());
            (self.on_result)(res);
        }
        Ok(())
    }
}

fn try_settle_batch(batch: &mut DesktopBatch) -> Option<DesktopResult> {
    if batch.preparing
        || batch.notified
        || batch
            .tasks
            .values()
            .any(|s| matches!(s, TaskStatus::Pending | TaskStatus::Processing))
    {
        return None;
    }
    batch.result.successful = batch
        .tasks
        .values()
        .filter(|s| **s == TaskStatus::Completed)
        .count();
    batch.result.skipped += batch
        .tasks
        .values()
        .filter(|s| matches!(s, TaskStatus::Skipped | TaskStatus::Cancelled))
        .count();
    batch.result.failed += batch
        .tasks
        .values()
        .filter(|s| **s == TaskStatus::Failed)
        .count();
    batch.notified = true;
    Some(batch.result.clone())
}

pub fn workspace_for_paths(paths: &[String]) -> Option<&'static str> {
    if paths.is_empty() {
        return None;
    }
    let groups: &[(&str, &[&str])] = &[
        ("/image", IMAGE_EXTENSIONS),
        ("/video", VIDEO_EXTENSIONS),
        ("/audio", AUDIO_EXTENSIONS),
        ("/pdf", PDF_EXTENSIONS),
        ("/font", FONT_EXTENSIONS),
    ];
    groups
        .iter()
        .find(|(_, exts)| paths.iter().all(|p| has_extension(p, exts)))
        .map(|(path, _)| *path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::default_concurrency_settings;
    use crate::services::failure_log::FailureLogService;

    #[tokio::test]
    async fn invalid_quick_action_keeps_inputs_pending_with_the_reason() {
        let dir = tempfile::tempdir().unwrap();
        let queue = TaskQueue::new(
            default_concurrency_settings().custom,
            FailureLogService::new(dir.path().to_path_buf()),
            None,
        );
        let actions = DesktopActions::new(queue, Arc::new(|_| {}), Arc::new(|_| {}));
        let path = dir.path().join("test.png");
        image::RgbImage::new(8, 8).save(&path).unwrap();
        let paths = vec![path.to_string_lossy().into_owned()];
        let mut settings = crate::constants::default_desktop_settings();
        settings.actions[0].output_mode = "custom".into();
        let request = DesktopActionRequest {
            version: 1,
            id: Uuid::new_v4().to_string(),
            action_id: settings.actions[0].id.clone(),
            paths: paths.clone(),
        };
        actions.process(request, settings).await.unwrap();
        let result = actions.result().unwrap();
        assert_eq!(result.failed, 1);
        assert_eq!(result.pending_paths, paths);
        assert!(result.notice.contains("输出目录无效"));
    }

    // Tauri calls setup on a synchronous thread without an entered Tokio runtime.
    #[test]
    fn desktop_actions_initialize_without_tokio_context() {
        let dir = tempfile::tempdir().unwrap();
        let queue = TaskQueue::new(
            default_concurrency_settings().custom,
            FailureLogService::new(dir.path().to_path_buf()),
            None,
        );
        let actions = DesktopActions::new(queue, Arc::new(|_| {}), Arc::new(|_| {}));
        assert!(actions.result().is_none());
    }
}
