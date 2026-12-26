use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use chrono::Utc;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::media::audio::process_audio;
use crate::media::errors::MediaError;
use crate::media::font::process_font;
use crate::media::image::process_image;
use crate::media::output_commit::{commit_staged_output, create_staging_output_path};
use crate::media::output_directory::{is_replaceable_output_directory, mark_output_directory};
use crate::media::output_path::{ProtectedSources, ResolveOutputPathOptions, resolve_output_path};
use crate::media::pdf::process_pdf;
use crate::media::sprite::process_sprite;
use crate::media::task_plan::{TaskSource, plan_source_outputs, task_output_directory, task_sources};
use crate::media::video::process_video;
use crate::path_key::path_key;
use crate::services::failure_log::FailureLogService;
use crate::services::task_resources::{TaskResourceBudget, TaskResources, task_resources};
use crate::types::{
    CreateTasksRequest, FontOptions, MediaInputMetadata, MediaTask, TaskConcurrencyLimits,
    TaskKind, TaskProgressUpdate, TaskSnapshot, TaskStateUpdate, TaskStatus,
};

struct InnerQueue {
    order: Vec<String>,
    tasks: HashMap<String, MediaTask>,
    running: HashMap<String, CancellationToken>,
    reserved_paths: HashSet<String>,
    last_progress: HashMap<String, (Instant, u32)>,
    batch_sources: HashMap<String, Arc<[String]>>,
    resources: HashMap<String, TaskResources>,
    concurrency: TaskConcurrencyLimits,
    stopping: bool,
    sequence: u64,
    next_resource_kind: usize,
    events: broadcast::Sender<TaskEvent>,
}

#[derive(Clone)]
pub enum TaskEvent {
    State(TaskStateUpdate),
    Progress(TaskProgressUpdate),
    Snapshot(TaskSnapshot),
}

impl InnerQueue {
    fn snapshot(&self) -> TaskSnapshot {
        TaskSnapshot {
            sequence: self.sequence,
            tasks: self
                .order
                .iter()
                .filter_map(|id| self.tasks.get(id).cloned())
                .collect(),
        }
    }

    // Assign sequence numbers and enqueue the events under the same lock. A later
    // progress event must never overtake another task's completion.
    fn publish_state(&mut self, tasks: Vec<MediaTask>, removed_task_ids: Vec<String>) {
        self.sequence += 1;
        let _ = self.events.send(TaskEvent::State(TaskStateUpdate {
            sequence: self.sequence,
            tasks,
            removed_task_ids,
        }));
    }
}

pub struct TaskEvents {
    inner: std::sync::Weak<Mutex<InnerQueue>>,
    receiver: broadcast::Receiver<TaskEvent>,
}

impl TaskEvents {
    pub async fn recv(&mut self) -> Option<TaskEvent> {
        match self.receiver.recv().await {
            Ok(event) => Some(event),
            Err(broadcast::error::RecvError::Closed) => None,
            Err(broadcast::error::RecvError::Lagged(_)) => {
                // Resume at exactly the snapshot boundary, without replaying older deltas.
                let inner = self.inner.upgrade()?;
                let guard = inner.lock().unwrap();
                self.receiver = guard.events.subscribe();
                Some(TaskEvent::Snapshot(guard.snapshot()))
            }
        }
    }
}

#[derive(Clone)]
pub struct TaskQueue {
    inner: Arc<Mutex<InnerQueue>>,
    // Serialize task admission with two-phase renames, without blocking running tasks.
    admission: Arc<Mutex<()>>,
    failure_logs: FailureLogService,
    budget: Option<TaskResourceBudget>,
}

impl TaskQueue {
    pub fn new(
        concurrency: TaskConcurrencyLimits,
        failure_logs: FailureLogService,
        budget: Option<TaskResourceBudget>,
    ) -> Self {
        Self {
            admission: Arc::new(Mutex::new(())),
            inner: Arc::new(Mutex::new(InnerQueue {
                order: Vec::new(),
                tasks: HashMap::new(),
                running: HashMap::new(),
                reserved_paths: HashSet::new(),
                last_progress: HashMap::new(),
                batch_sources: HashMap::new(),
                resources: HashMap::new(),
                concurrency,
                stopping: false,
                sequence: 0,
                next_resource_kind: 0,
                events: broadcast::channel(1024).0,
            })),
            failure_logs,
            budget,
        }
    }

    pub fn subscribe(&self) -> TaskEvents {
        TaskEvents {
            inner: Arc::downgrade(&self.inner),
            receiver: self.inner.lock().unwrap().events.subscribe(),
        }
    }

    pub fn list(&self) -> Vec<MediaTask> {
        self.snapshot().tasks
    }

    pub fn get(&self, id: &str) -> Option<MediaTask> {
        self.inner.lock().unwrap().tasks.get(id).cloned()
    }

    pub fn snapshot(&self) -> TaskSnapshot {
        self.inner.lock().unwrap().snapshot()
    }

    pub fn active_count(&self) -> usize {
        let guard = self.inner.lock().unwrap();
        guard
            .tasks
            .values()
            .filter(|t| matches!(t.status, TaskStatus::Pending | TaskStatus::Processing))
            .count()
    }

    pub(crate) fn with_rename_guard<T>(&self, rename: impl FnOnce(&HashSet<String>) -> T) -> T {
        let _admission = self.admission.lock().unwrap();
        rename(&self.active_file_paths())
    }

    pub fn active_file_paths(&self) -> HashSet<String> {
        let guard = self.inner.lock().unwrap();
        let mut set = HashSet::new();
        for t in guard.tasks.values() {
            if matches!(t.status, TaskStatus::Pending | TaskStatus::Processing) {
                set.insert(t.source_path.clone());
                set.extend(t.combined_sources.iter().cloned());
                set.insert(t.output_path.clone());
                if let Some(ref paths) = t.output_paths {
                    for p in paths {
                        set.insert(p.clone());
                    }
                }
            }
        }
        set
    }

    pub fn active_output_and_source_paths(&self) -> (HashSet<String>, HashSet<String>) {
        let guard = self.inner.lock().unwrap();
        let mut outputs = HashSet::new();
        let mut sources = HashSet::new();
        for t in guard.tasks.values() {
            if matches!(t.status, TaskStatus::Pending | TaskStatus::Processing) {
                outputs.insert(t.output_path.clone());
                sources.insert(t.source_path.clone());
                sources.extend(t.combined_sources.iter().cloned());
            }
        }
        (outputs, sources)
    }

    pub fn clear_settled_batch(&self, kind: TaskKind) {
        let mut guard = self.inner.lock().unwrap();
        let ids = settled_batch_task_ids(&guard, kind);
        if ids.is_empty() {
            return;
        }
        let id_set: HashSet<&str> = ids.iter().map(|s| s.as_str()).collect();
        guard.order.retain(|id| !id_set.contains(id.as_str()));
        for id in &ids {
            guard.tasks.remove(id);
            guard.batch_sources.remove(id);
        }
        guard.publish_state(Vec::new(), ids);
    }

    pub fn create(
        &self,
        request: &CreateTasksRequest,
        desktop_request_id: Option<String>,
    ) -> Result<Vec<MediaTask>, String> {
        let replace = {
            let guard = self.inner.lock().unwrap();
            request
                .continue_batch_task_id
                .as_ref()
                .and_then(|id| guard.tasks.get(id))
                .map(|t| t.kind != request.kind)
                .unwrap_or(true)
        };
        self.create_internal(request, replace, desktop_request_id, None)
    }

    fn create_internal(
        &self,
        request: &CreateTasksRequest,
        replace_settled_batch: bool,
        desktop_request_id: Option<String>,
        retry_of: Option<&MediaTask>,
    ) -> Result<Vec<MediaTask>, String> {
        let created = {
            let _admission = self.admission.lock().unwrap();
            let mut guard = self.inner.lock().unwrap();
            if guard.stopping {
                return Err("应用正在退出，无法提交任务".into());
            }
            let (retry_position, discarded_ids) = if let Some(original) = retry_of {
                let Some(index) = guard.order.iter().position(|id| id == &original.id) else {
                    return Ok(Vec::new());
                };
                (Some(index), vec![original.id.clone()])
            } else if replace_settled_batch {
                (None, settled_batch_task_ids(&guard, request.kind))
            } else {
                (None, Vec::new())
            };
            let sources = task_sources(request);
            let meta_map: HashMap<&str, &MediaInputMetadata> = request
                .input_metadata
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .map(|m| (m.path.as_str(), m))
                .collect();

            let active_tasks: Vec<&MediaTask> = guard
                .tasks
                .values()
                .filter(|t| matches!(t.status, TaskStatus::Pending | TaskStatus::Processing))
                .collect();
            let overwrites: HashSet<PathBuf> = active_tasks
                .iter()
                .filter(|t| t.output_conflict_policy.as_deref() == Some("overwrite"))
                .map(|t| PathBuf::from(path_key(&t.output_path)))
                .collect();
            for source in &sources {
                if is_being_overwritten(&overwrites, &source.path) {
                    return Err(format!("源文件正在被其他任务覆盖，暂时无法提交：{}", source.path));
                }
            }
            let active_sources: HashSet<String> = active_tasks
                .iter()
                .flat_map(|t| std::iter::once(&t.source_path).chain(&t.combined_sources))
                .cloned()
                .collect();
            let mut source_paths: Vec<String> = sources.iter().map(|s| s.path.clone()).collect();
            if let Some(ref excluded) = request.excluded_source_paths {
                source_paths.extend(excluded.iter().cloned());
            }
            if request.continue_batch_task_id.is_some() {
                let mut selected: HashSet<String> = source_paths.iter().cloned().collect();
                for t in guard.tasks.values() {
                    if t.kind == request.kind {
                        for path in std::iter::once(&t.source_path).chain(&t.combined_sources) {
                            if selected.insert(path.clone()) {
                                source_paths.push(path.clone());
                            }
                        }
                    }
                }
            }

            let mut staged_reserved = guard.reserved_paths.clone();
            let mut staged_tasks: Vec<MediaTask> = Vec::new();
            let source_paths: Arc<[String]> = source_paths.into();

            let protected = ProtectedSources::new(&source_paths, &active_sources);
            let combined = crate::media::task_plan::combines_sources(request);
            let output_count = if combined { 1 } else { sources.len() };
            for source in sources.iter().take(output_count) {
                let source_meta = meta_map.get(source.path.as_str()).copied();
                let out_dir = task_output_directory(request, source);
                fs::create_dir_all(&out_dir)
                    .map_err(|e| format!("无法创建输出目录：{e}"))?;
                let plan = plan_source_outputs(
                    request,
                    source,
                    source_meta,
                    &mut staged_reserved,
                    &protected,
                )?;
                let source_size = if plan.units.is_empty() {
                    0
                } else if combined {
                    request
                        .source_paths
                        .iter()
                        .filter_map(|p| fs::metadata(p).ok())
                        .map(|m| m.len())
                        .sum()
                } else {
                    fs::metadata(&source.path).map(|m| m.len()).unwrap_or(0)
                };
                let unit_count = plan.units.len();
                for (unit_idx, unit) in plan.units.into_iter().enumerate() {
                    let id = Uuid::new_v4().to_string();
                    let batch_item_id = source.batch_item_id.as_ref().map(|bid| {
                        if unit_count == 1 {
                            bid.clone()
                        } else {
                            format!("{bid}:{}", unit_idx + 1)
                        }
                    });
                    let options = resolve_task_options(request, source);
                    let task = MediaTask {
                        combined_sources: if combined {
                            request.source_paths.clone()
                        } else {
                            Vec::new()
                        },
                        desktop_request_id: desktop_request_id.clone(),
                        id: id.clone(),
                        kind: request.kind,
                        batch_input_id: retry_of
                            .and_then(|r| r.batch_input_id.clone())
                            .or_else(|| source.batch_item_id.clone()),
                        batch_item_id,
                        source_path: source.path.clone(),
                        relative_directory: if request.kind == TaskKind::Sprite {
                            None
                        } else {
                            retry_of
                                .and_then(|r| r.relative_directory.clone())
                                .or_else(|| Some(source.relative_directory.clone()))
                        },
                        output_path: unit.output_path,
                        status: TaskStatus::Pending,
                        progress: Some(0),
                        options,
                        source_size,
                        output_size: None,
                        created_at: Utc::now().to_rfc3339(),
                        started_at: None,
                        completed_at: None,
                        retry_of: retry_of.map(|r| r.id.clone()),
                        output_suffix: Some(request.output_suffix.clone()),
                        output_name_template: request.output_name_template.clone(),
                        output_conflict_policy: request.output_conflict_policy.clone(),
                        preset_name: request.preset_name.clone(),
                        source_width: source_meta.and_then(|m| m.width),
                        source_height: source_meta.and_then(|m| m.height),
                        input_width: source_meta.and_then(|m| m.input_width),
                        input_height: source_meta.and_then(|m| m.input_height),
                        max_raster_pixels: if combined {
                            meta_map.values().filter_map(|m| m.max_raster_pixels).max()
                        } else {
                            source_meta.and_then(|m| m.max_raster_pixels)
                        },
                        processing_threads: None,
                        frame_count: if request.kind == TaskKind::Sprite {
                            source_meta.and_then(|m| m.frame_count)
                        } else {
                            None
                        },
                        source_frame_count: if request.kind == TaskKind::Sprite {
                            source_meta.and_then(|m| m.source_frame_count)
                        } else {
                            None
                        },
                        page_number: None,
                        page_numbers: unit.page_numbers,
                        output_paths: unit.output_paths,
                        font_index: unit.font_index,
                        font_instance: unit.font_instance,
                        skipped_reason: None,
                        failure: None,
                    };
                    staged_tasks.push(task);
                }
            }

            if staged_tasks.is_empty() {
                return Ok(Vec::new());
            }

            let discard_set: HashSet<&str> = discarded_ids.iter().map(|s| s.as_str()).collect();
            guard.order.retain(|id| !discard_set.contains(id.as_str()));
            for id in &discarded_ids {
                guard.tasks.remove(id);
                guard.batch_sources.remove(id);
            }
            let position = retry_position.unwrap_or(guard.order.len());
            guard
                .order
                .splice(position..position, staged_tasks.iter().map(|t| t.id.clone()));
            for task in &staged_tasks {
                guard.tasks.insert(task.id.clone(), task.clone());
            }
            if source_paths.len() > 1
                && request.output_conflict_policy.as_deref() == Some("overwrite")
            {
                for task in &staged_tasks {
                    guard.batch_sources.insert(task.id.clone(), Arc::clone(&source_paths));
                }
            }
            guard.reserved_paths = staged_reserved;
            guard.publish_state(staged_tasks.clone(), discarded_ids);
            staged_tasks
        };

        self.dispatch();
        Ok(created)
    }

    pub fn cancel(&self, task_id: &str) -> bool {
        let token = {
            let mut guard = self.inner.lock().unwrap();
            let Some(task) = guard.tasks.get_mut(task_id) else {
                return false;
            };
            match task.status {
                TaskStatus::Pending => {
                    task.status = TaskStatus::Cancelled;
                    task.completed_at = Some(Utc::now().to_rfc3339());
                    let out = task.output_path.clone();
                    let cloned = task.clone();
                    guard.reserved_paths.remove(&path_key(&out));
                    guard.publish_state(vec![cloned], Vec::new());
                    None
                }
                TaskStatus::Processing => {
                    let Some(token) = guard.running.get(task_id) else {
                        return false;
                    };
                    Some(token.clone())
                }
                _ => return false,
            }
        };
        if let Some(tok) = token {
            tok.cancel();
        } else {
            self.dispatch();
        }
        true
    }

    pub fn retry(&self, task_id: &str) -> Result<Option<MediaTask>, String> {
        let (original, batch_sources) = {
            let guard = self.inner.lock().unwrap();
            let Some(orig) = guard.tasks.get(task_id) else {
                return Ok(None);
            };
            if orig.status != TaskStatus::Failed {
                return Ok(None);
            }
            (orig.clone(), guard.batch_sources.get(task_id).cloned())
        };

        let out_dir = Path::new(&original.output_path)
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut meta = MediaInputMetadata {
            path: original.source_path.clone(),
            width: original.source_width,
            height: original.source_height,
            input_width: original.input_width,
            input_height: original.input_height,
            frame_count: original.frame_count,
            source_frame_count: original.source_frame_count,
            max_raster_pixels: original.max_raster_pixels,
            sheet_count: None,
            page_count: None,
            font_count: None,
            font_instances: None,
        };
        let mut source_paths = Vec::new();
        let mut sources = Vec::new();
        let mut page_numbers = None;
        let mut font_indexes = None;
        let mut font_instances = None;

        match original.kind {
            TaskKind::Image => {
                sources.push(serde_json::json!({
                    "path": original.source_path,
                    "relativeDirectory": ""
                }));
            }
            TaskKind::Video | TaskKind::Audio => {
                source_paths.push(original.source_path.clone());
            }
            TaskKind::Sprite => {
                source_paths.push(original.source_path.clone());
                meta.sheet_count = Some(original.output_paths.as_ref().map(|p| p.len()).unwrap_or(1) as u32);
            }
            TaskKind::Pdf => {
                if original.combined_sources.is_empty() {
                    source_paths.push(original.source_path.clone());
                } else {
                    source_paths = original.combined_sources.clone();
                }
                let pages = original
                    .page_numbers
                    .clone()
                    .or_else(|| original.page_number.map(|p| vec![p]));
                meta.page_count = Some(
                    pages
                        .as_ref()
                        .and_then(|ps| ps.iter().copied().max())
                        .unwrap_or(1),
                );
                page_numbers = pages;
            }
            TaskKind::Font => {
                let fopts: FontOptions = serde_json::from_value(original.options.clone())
                    .map_err(|_| "字体参数无效".to_string())?;
                sources.push(serde_json::json!({
                    "path": original.source_path,
                    "outputFormat": fopts.output_format
                }));
                let insts = original.font_instance.clone().map(|i| vec![i]);
                meta.font_count = Some(original.font_index.unwrap_or(0) + 1);
                meta.font_instances = insts.clone();
                font_indexes = original.font_index.map(|i| vec![i]);
                font_instances = insts;
            }
        }

        let excluded = batch_sources.map(|bs| {
            let mut removed_one = false;
            bs.iter()
                .filter(|p| {
                    if !removed_one && *p == &original.source_path {
                        removed_one = true;
                        false
                    } else {
                        true
                    }
                })
                .cloned()
                .collect()
        });

        let request = CreateTasksRequest {
            kind: original.kind,
            source_paths,
            sources,
            batch_item_ids: original.batch_item_id.clone().map(|id| vec![id]),
            output_mode: "custom".into(),
            output_directory: out_dir,
            output_suffix: original.output_suffix.clone().unwrap_or_default(),
            output_name_template: original.output_name_template.clone(),
            output_conflict_policy: original.output_conflict_policy.clone(),
            preset_name: original.preset_name.clone(),
            input_metadata: Some(vec![meta]),
            page_numbers,
            font_indexes,
            font_instances,
            options: original.options.clone(),
            excluded_source_paths: excluded,
            continue_batch_task_id: None,
        };

        let created = self.create_internal(
            &request,
            false,
            original.desktop_request_id.clone(),
            Some(&original),
        )?;
        Ok(created.into_iter().next())
    }

    pub fn set_concurrency(&self, limits: TaskConcurrencyLimits) {
        self.inner.lock().unwrap().concurrency = limits;
        self.dispatch();
    }

    pub fn shutdown(&self) {
        let tokens = {
            let mut guard = self.inner.lock().unwrap();
            guard.stopping = true;
            let mut cancelled = Vec::new();
            for id in guard.order.clone() {
                if let Some(task) = guard.tasks.get_mut(&id) {
                    if task.status == TaskStatus::Pending {
                        task.status = TaskStatus::Cancelled;
                        task.completed_at = Some(Utc::now().to_rfc3339());
                        let out = task.output_path.clone();
                        cancelled.push(task.clone());
                        guard.reserved_paths.remove(&path_key(&out));
                    }
                }
            }
            if !cancelled.is_empty() {
                guard.publish_state(cancelled, Vec::new());
            }
            guard.running.values().cloned().collect::<Vec<_>>()
        };
        for tok in tokens {
            tok.cancel();
        }
    }

    fn dispatch(&self) {
        loop {
            let to_run = {
                let mut guard = self.inner.lock().unwrap();
                if guard.stopping {
                    return;
                }
                let mut running_counts: HashMap<TaskKind, usize> = HashMap::new();
                for id in guard.running.keys() {
                    if let Some(task) = guard.tasks.get(id) {
                        *running_counts.entry(task.kind).or_default() += 1;
                    }
                }
                let mut next_by_kind: HashMap<TaskKind, String> = HashMap::new();
                let mut pending_counts: HashMap<TaskKind, usize> = HashMap::new();
                for id in &guard.order {
                    let Some(task) = guard.tasks.get(id) else {
                        continue;
                    };
                    if task.status != TaskStatus::Pending {
                        continue;
                    }
                    if running_counts.get(&task.kind).copied().unwrap_or(0)
                        >= guard.concurrency.get(task.kind)
                    {
                        continue;
                    }
                    next_by_kind.entry(task.kind).or_insert_with(|| id.clone());
                    *pending_counts.entry(task.kind).or_default() += 1;
                }
                if next_by_kind.is_empty() {
                    return;
                }

                let chosen: Option<(String, Option<TaskResources>)> = match self.budget {
                    None => next_by_kind.values().next().cloned().map(|id| (id, None)),
                    Some(budget) => {
                        let used_cpu: usize = guard.resources.values().map(|r| r.cpu).sum();
                        let used_mem: u64 = guard.resources.values().map(|r| r.memory_bytes).sum();
                        let avail_cpu = budget.cpu.saturating_sub(used_cpu);
                        let avail_mem = budget.memory_bytes.saturating_sub(used_mem);
                        if avail_cpu < 1 {
                            return;
                        }
                        let mut waiting_jobs = 0usize;
                        for (kind, count) in &pending_counts {
                            let rem = guard
                                .concurrency
                                .get(*kind)
                                .saturating_sub(running_counts.get(kind).copied().unwrap_or(0));
                            waiting_jobs += (*count).min(rem);
                        }
                        let mut picked = None;
                        for offset in 0..TaskKind::ALL.len() {
                            let idx = (guard.next_resource_kind + offset) % TaskKind::ALL.len();
                            let kind = TaskKind::ALL[idx];
                            let Some(id) = next_by_kind.get(&kind) else {
                                continue;
                            };
                            let task = guard.tasks.get(id).unwrap();
                            let mem = task_resources(task, budget, 1, budget.cpu).memory_bytes;
                            if mem > avail_mem {
                                continue;
                            }
                            let slots = waiting_jobs.min((avail_mem / mem.max(1)) as usize).max(1);
                            let alloc = task_resources(task, budget, slots, avail_cpu);
                            if alloc.cpu > avail_cpu {
                                continue;
                            }
                            guard.next_resource_kind = (idx + 1) % TaskKind::ALL.len();
                            picked = Some((id.clone(), Some(alloc)));
                            break;
                        }
                        picked
                    }
                };

                let Some((task_id, allocation)) = chosen else {
                    return;
                };
                let cancel = CancellationToken::new();
                guard.running.insert(task_id.clone(), cancel.clone());
                if let Some(alloc) = allocation {
                    guard.resources.insert(task_id.clone(), alloc);
                }
                let task = guard.tasks.get_mut(&task_id).unwrap();
                task.status = TaskStatus::Processing;
                task.progress = Some(0);
                task.started_at = Some(Utc::now().to_rfc3339());
                let cloned = task.clone();
                guard.publish_state(vec![cloned.clone()], Vec::new());
                (cloned, allocation, cancel)
            };

            let (task, allocation, cancel) = to_run;
            let queue = self.clone();
            // Synchronous IPC commands can dispatch from the UI thread outside Tokio.
            tauri::async_runtime::spawn(async move {
                queue.run_task(task, allocation, cancel).await;
            });
        }
    }

    async fn run_task(
        &self,
        task: MediaTask,
        allocation: Option<TaskResources>,
        cancel: CancellationToken,
    ) {
        let is_group = task
            .output_paths
            .as_ref()
            .map(|p| !p.is_empty())
            .unwrap_or(false);
        let staging_path = create_staging_output_path(&task.output_path, &task.id, is_group);
        let mut proc_task = task.clone();
        if let Some(alloc) = allocation {
            proc_task.processing_threads = Some(alloc.threads);
        }
        proc_task.output_path = staging_path.to_string_lossy().to_string();
        if let Some(ref paths) = task.output_paths {
            proc_task.output_paths = Some(
                paths
                    .iter()
                    .map(|p| {
                        let name = Path::new(p).file_name().unwrap_or_default();
                        staging_path.join(name).to_string_lossy().to_string()
                    })
                    .collect(),
            );
        }

        let queue_for_progress = self.clone();
        let task_id_for_progress = task.id.clone();
        let on_progress = move |pct: u32| {
            queue_for_progress.report_progress(&task_id_for_progress, pct);
        };

        let result = match proc_task.kind {
            TaskKind::Video => {
                process_video(&proc_task, cancel.clone(), on_progress, &self.failure_logs).await
            }
            TaskKind::Sprite => {
                process_sprite(&proc_task, cancel.clone(), on_progress, &self.failure_logs).await
            }
            TaskKind::Audio => {
                process_audio(&proc_task, cancel.clone(), on_progress, &self.failure_logs).await
            }
            TaskKind::Pdf => process_pdf(&proc_task, cancel.clone(), on_progress).await,
            TaskKind::Font => process_font(&proc_task, cancel.clone(), on_progress).await,
            TaskKind::Image => process_image(&proc_task, cancel.clone(), on_progress).await,
        };

        {
            let mut guard = self.inner.lock().unwrap();
            let mut current_output = guard
                .tasks
                .get(&task.id)
                .map(|t| t.output_path.clone())
                .unwrap_or_else(|| task.output_path.clone());
            let mut current_output_paths = guard
                .tasks
                .get(&task.id)
                .and_then(|t| t.output_paths.clone());

            let commit_result: Result<u64, MediaError> = match result {
                Err(err) => Err(err),
                Ok(_size) if cancel.is_cancelled() => Err(MediaError::Cancelled),
                Ok(size) => {
                    let overwrite = task.output_conflict_policy.as_deref() == Some("overwrite");
                    if is_group {
                        if let Err(err) = mark_output_directory(&staging_path) {
                            Err(MediaError::process(err))
                        } else {
                            if overwrite
                                && fs::symlink_metadata(&current_output).is_ok()
                                && !is_replaceable_output_directory(Path::new(&current_output))
                            {
                                let parent = Path::new(&current_output)
                                    .parent()
                                    .map(|p| p.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                let empty_protected = ProtectedSources::default();
                                let opts = ResolveOutputPathOptions {
                                    source_path: &task.source_path,
                                    output_directory: &parent,
                                    extension: "",
                                    protected_source_paths: &empty_protected,
                                    output_suffix: task.output_suffix.as_deref().unwrap_or(""),
                                    name_template: "{name}{suffix}",
                                    conflict_policy: "rename",
                                    preset_name: None,
                                    width: None,
                                    height: None,
                                    page: None,
                                    index: None,
                                    instance: None,
                                };
                                let next = resolve_output_path(&opts, &mut guard.reserved_paths);
                                guard.reserved_paths.remove(&path_key(&current_output));
                                current_output = next.path.clone();
                                if let Some(ref mut ps) = current_output_paths {
                                    for p in ps.iter_mut() {
                                        let name = Path::new(p).file_name().unwrap_or_default();
                                        *p = Path::new(&next.path)
                                            .join(name)
                                            .to_string_lossy()
                                            .to_string();
                                    }
                                }
                            }
                            commit_staged_output(&staging_path, Path::new(&current_output), overwrite)
                                .map(|()| size)
                                .map_err(MediaError::process)
                        }
                    } else {
                        commit_staged_output(&staging_path, Path::new(&current_output), overwrite)
                            .map(|()| size)
                            .map_err(MediaError::process)
                    }
                }
            };

            let _ = if staging_path.is_dir() {
                fs::remove_dir_all(&staging_path)
            } else {
                fs::remove_file(&staging_path)
            };

            let mut updated_task = None;
            if let Some(t) = guard.tasks.get_mut(&task.id) {
                t.output_path = current_output.clone();
                t.output_paths = current_output_paths;
                match commit_result {
                    Ok(output_size) => {
                        t.output_size = Some(output_size);
                        t.status = TaskStatus::Completed;
                        t.progress = Some(100);
                    }
                    Err(MediaError::Skipped {
                        message,
                        output_size,
                    }) => {
                        t.status = TaskStatus::Skipped;
                        t.progress = Some(100);
                        t.output_size = output_size;
                        t.skipped_reason = Some(message);
                    }
                    Err(MediaError::Cancelled) => {
                        t.status = TaskStatus::Cancelled;
                        t.progress = None;
                    }
                    Err(err) if cancel.is_cancelled() => {
                        let _ = err;
                        t.status = TaskStatus::Cancelled;
                        t.progress = None;
                    }
                    Err(err) => {
                        t.status = TaskStatus::Failed;
                        let mut failure = err.into_task_failure();
                        failure.log_path = self.failure_logs.write_failure(t, &mut failure);
                        t.failure = Some(failure);
                    }
                }
                t.completed_at = Some(Utc::now().to_rfc3339());
                updated_task = Some(t.clone());
            }

            guard.running.remove(&task.id);
            guard.resources.remove(&task.id);
            guard.last_progress.remove(&task.id);
            guard.reserved_paths.remove(&path_key(&current_output));

            if let Some(task) = updated_task {
                guard.publish_state(vec![task], Vec::new());
            }
        }
        self.dispatch();
    }

    fn report_progress(&self, task_id: &str, progress: u32) {
        let clamped = progress.min(100);
        let mut guard = self.inner.lock().unwrap();
        let now = Instant::now();
        if let Some((last_at, last_pct)) = guard.last_progress.get(task_id)
            && (*last_pct == clamped || now.duration_since(*last_at).as_millis() < 150)
        {
            return;
        }
        if let Some(task) = guard.tasks.get_mut(task_id) {
            task.progress = Some(clamped);
        } else {
            return;
        }
        guard
            .last_progress
            .insert(task_id.to_string(), (now, clamped));
        guard.sequence += 1;
        let _ = guard.events.send(TaskEvent::Progress(TaskProgressUpdate {
            sequence: guard.sequence,
            id: task_id.to_string(),
            progress: Some(clamped),
        }));
    }
}

fn is_being_overwritten(overwrites: &HashSet<PathBuf>, path: &str) -> bool {
    !overwrites.is_empty()
        && Path::new(&path_key(path))
            .ancestors()
            .any(|ancestor| overwrites.contains(ancestor))
}

fn settled_batch_task_ids(guard: &InnerQueue, kind: TaskKind) -> Vec<String> {
    let has_active = guard.tasks.values().any(|t| {
        t.kind == kind && matches!(t.status, TaskStatus::Pending | TaskStatus::Processing)
    });
    if has_active {
        return Vec::new();
    }
    guard
        .order
        .iter()
        .filter(|id| guard.tasks.get(*id).map(|t| t.kind == kind).unwrap_or(false))
        .cloned()
        .collect()
}

fn resolve_task_options(request: &CreateTasksRequest, source: &TaskSource) -> serde_json::Value {
    if request.kind == TaskKind::Image {
        if let Some(ref fmt) = source.output_format {
            let mut opts = request.options.clone();
            if let Some(obj) = opts.as_object_mut() {
                obj.insert("format".into(), serde_json::Value::String(fmt.clone()));
            }
            return opts;
        }
    }
    if request.kind == TaskKind::Font {
        if let Ok(mut fopts) = serde_json::from_value::<FontOptions>(request.options.clone()) {
            if let Some(ref fmt) = source.font_output_format {
                fopts.output_format = fmt.clone();
            }
            if let Some(ref preset) = source.font_subset_preset {
                if preset != "none" && fopts.operation == "convert" {
                    fopts.operation = "subset".into();
                    if preset == "latin" {
                        fopts.subset_mode = "latin".into();
                    } else {
                        fopts.subset_mode = "chinese".into();
                        fopts.subset_chinese_level = preset.clone();
                    }
                    fopts.subset_include_latin = true;
                    fopts.subset_extra_text = Some(String::new());
                    fopts.subset_text = Some(String::new());
                    fopts.subset_text_file = Some(String::new());
                }
            }
            return serde_json::to_value(fopts).unwrap_or_else(|_| request.options.clone());
        }
    }
    request.options.clone()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::default_concurrency_settings;

    #[test]
    fn overwrite_check_matches_exact_paths_and_descendants_only() {
        let outputs = HashSet::from([PathBuf::from(path_key("out"))]);
        assert!(is_being_overwritten(&outputs, "out"));
        assert!(is_being_overwritten(&outputs, "out/sub/page.png"));
        assert!(!is_being_overwritten(&outputs, "out/../other.png"));
        assert!(!is_being_overwritten(&outputs, "out-other/page.png"));
    }

    #[test]
    fn rename_guard_excludes_submission_but_allows_queue_reads() {
        let dir = tempfile::tempdir().unwrap();
        let queue = TaskQueue::new(
            default_concurrency_settings().custom,
            FailureLogService::new(dir.path().to_owned()),
            None,
        );
        let other = queue.clone();
        queue.with_rename_guard(|blocked| {
            assert!(blocked.is_empty());
            assert!(other.admission.try_lock().is_err());
            assert_eq!(other.active_count(), 0);
        });
        assert!(other.admission.try_lock().is_ok());
    }

    #[tokio::test]
    async fn slow_subscriber_recovers_at_snapshot_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let queue = TaskQueue::new(
            default_concurrency_settings().custom,
            FailureLogService::new(dir.path().to_owned()),
            None,
        );
        queue.inner.lock().unwrap().events = broadcast::channel(1).0;
        let mut events = queue.subscribe();
        for _ in 0..2 {
            queue.inner.lock().unwrap().publish_state(vec![], vec![]);
        }
        assert!(matches!(events.recv().await, Some(TaskEvent::Snapshot(s)) if s.sequence == 2));
        queue.inner.lock().unwrap().publish_state(vec![], vec![]);
        assert!(matches!(events.recv().await, Some(TaskEvent::State(s)) if s.sequence == 3));
    }
}
