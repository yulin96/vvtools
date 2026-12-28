use std::fs;
use std::path::Path;

use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::{DialogExt, FilePath};
use tauri_plugin_opener::OpenerExt;

use crate::constants::{
    AUDIO_EXTENSIONS, FONT_EXTENSIONS, IMAGE_EXTENSIONS, PDF_EXTENSIONS, TEXT_EXTENSIONS,
    VIDEO_EXTENSIONS,
};
use crate::media::font::{inspect_font_file, read_font_format_support};
use crate::media::font_edit::save_edited_font_file;
use crate::media::image::{collect_image_inputs, inspect_image_metadata};
use crate::media::preflight::inspect_tasks as run_inspect_tasks;
use crate::media::runtime::MediaRuntime;
use crate::path_key::{current_platform, path_key};
use crate::services::file_renamer::{
    inspect_rename_files as run_inspect_rename_files,
    inspect_rename_plan as run_inspect_rename_plan, rename_files as run_rename_files,
};
use crate::types::{
    AppSettings, CreateTasksRequest, DesktopIntegrationState, DesktopNavigation, FontFormatSupport,
    FontInspection, ImageInputFile, ImageSourceMetadata, InspectRenameFilesResult, MediaInspection,
    MediaTask, RenameFileResult, RenamePlanInspection, RuntimeCapabilities,
    SaveEditedFontResult, TaskKind, TaskSnapshot, ThemeMode, UpdateState,
};
use crate::validation::{
    sanitize_rename_requests, validate_create_request, validate_font_edit_values,
    validate_source_path,
};
use crate::AppState;

fn file_path_to_string(fp: FilePath) -> Option<String> {
    fp.into_path()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
}

fn strip_dots<'a>(exts: &'a [&'a str]) -> Vec<&'a str> {
    exts.iter().map(|e| e.trim_start_matches('.')).collect()
}

#[tauri::command]
pub fn get_platform() -> &'static str {
    current_platform()
}

#[tauri::command]
pub async fn select_files(app: AppHandle, kind: TaskKind) -> Result<Vec<String>, String> {
    let (filter_name, exts): (&str, Vec<&str>) = match kind {
        TaskKind::Video | TaskKind::Sprite => ("视频文件", strip_dots(VIDEO_EXTENSIONS)),
        TaskKind::Audio => {
            let mut all = strip_dots(AUDIO_EXTENSIONS);
            for ext in strip_dots(VIDEO_EXTENSIONS) {
                if !all.contains(&ext) {
                    all.push(ext);
                }
            }
            ("音频和视频文件", all)
        }
        TaskKind::Image => ("图片文件", strip_dots(IMAGE_EXTENSIONS)),
        TaskKind::Pdf => ("PDF 文件", strip_dots(PDF_EXTENSIONS)),
        TaskKind::Font => ("字体文件", strip_dots(FONT_EXTENSIONS)),
    };
    let exts_owned: Vec<String> = exts.into_iter().map(|s| s.to_string()).collect();
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut builder = app.dialog().file();
    let ext_refs: Vec<&str> = exts_owned.iter().map(|s| s.as_str()).collect();
    builder = builder.add_filter(filter_name, &ext_refs);
    builder.pick_files(move |files| {
        let paths = files
            .unwrap_or_default()
            .into_iter()
            .filter_map(file_path_to_string)
            .collect();
        let _ = tx.send(paths);
    });
    rx.await.map_err(|_| "文件选择已取消".to_string())
}

#[tauri::command]
pub async fn select_font_for_inspection(app: AppHandle) -> Result<Option<String>, String> {
    let exts = strip_dots(FONT_EXTENSIONS);
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter("字体文件", &exts)
        .pick_file(move |file| {
            let _ = tx.send(file.and_then(file_path_to_string));
        });
    rx.await.map_err(|_| "文件选择已取消".to_string())
}

#[tauri::command]
pub async fn select_text_file(app: AppHandle) -> Result<Option<String>, String> {
    let exts = strip_dots(TEXT_EXTENSIONS);
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .add_filter("文本文件", &exts)
        .pick_file(move |file| {
            let _ = tx.send(file.and_then(file_path_to_string));
        });
    rx.await.map_err(|_| "文件选择已取消".to_string())
}

#[tauri::command]
pub async fn select_rename_files(app: AppHandle) -> Result<Vec<String>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_files(move |files| {
        let paths = files
            .unwrap_or_default()
            .into_iter()
            .filter_map(file_path_to_string)
            .collect();
        let _ = tx.send(paths);
    });
    rx.await.map_err(|_| "文件选择已取消".to_string())
}

#[tauri::command]
pub async fn select_output_directory(
    app: AppHandle,
    state: State<'_, AppState>,
    current: Option<String>,
) -> Result<Option<String>, String> {
    let default_dir = current
        .filter(|c| Path::new(c).is_absolute())
        .unwrap_or_else(|| state.settings.lock().unwrap().get().common.output_directory);
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut builder = app.dialog().file();
    if Path::new(&default_dir).is_dir() {
        builder = builder.set_directory(&default_dir);
    }
    builder.pick_folder(move |folder| {
        let _ = tx.send(folder.and_then(file_path_to_string));
    });
    rx.await.map_err(|_| "目录选择已取消".to_string())
}

#[tauri::command]
pub async fn select_image_directory(app: AppHandle) -> Result<Vec<ImageInputFile>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog().file().pick_folder(move |folder| {
        let _ = tx.send(folder.and_then(file_path_to_string));
    });
    let Some(dir) = rx.await.map_err(|_| "目录选择已取消".to_string())? else {
        return Ok(Vec::new());
    };
    tokio::task::spawn_blocking(move || collect_image_inputs(&[dir]))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn expand_image_inputs(paths: Vec<String>) -> Result<Vec<ImageInputFile>, String> {
    tokio::task::spawn_blocking(move || collect_image_inputs(&paths))
        .await
        .map_err(|e| e.to_string())?
}

fn with_clipboard<T>(
    clipboard: &std::sync::Mutex<Option<arboard::Clipboard>>,
    action: impl FnOnce(&mut arboard::Clipboard) -> Result<T, arboard::Error>,
) -> Result<T, String> {
    let mut guard = clipboard.lock().map_err(|_| "无法访问剪贴板")?;
    if guard.is_none() {
        *guard = Some(arboard::Clipboard::new().map_err(|e| e.to_string())?);
    }
    action(guard.as_mut().unwrap()).map_err(|e| match e {
        arboard::Error::ContentNotAvailable => "剪贴板中没有可粘贴的图片".into(),
        _ => format!("无法访问剪贴板：{e}"),
    })
}

#[tauri::command]
pub async fn paste_image(state: State<'_, AppState>) -> Result<String, String> {
    let clipboard = state.clipboard.clone();
    let path = {
        let mut dir = crate::media::task_plan::PASTE_DIRECTORY
            .lock()
            .map_err(|_| "暂存目录不可用")?;
        if dir.is_none() {
            *dir = Some(
                tempfile::Builder::new()
                    .prefix("vvtools-paste-")
                    .tempdir()
                    .map_err(|e| format!("无法创建暂存目录：{e}"))?,
            );
        }
        dir.as_ref()
            .unwrap()
            .path()
            .join(format!("粘贴图片-{}.png", uuid::Uuid::new_v4().simple()))
    };
    tokio::task::spawn_blocking(move || {
        let data = with_clipboard(&clipboard, |c| c.get_image())?;
        let (w, h) = (data.width as u32, data.height as u32);
        let pixels = crate::media::raster::pixels((w, h))?;
        crate::media::raster::check_memory(crate::media::raster::image_bytes(0, pixels, 0))?;
        image::save_buffer(&path, &data.bytes, w, h, image::ColorType::Rgba8)
            .map_err(|e| format!("暂存剪贴板图片失败：{e}"))?;
        Ok(path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| e.to_string())?
}

async fn result_image(
    state: &AppState,
    id: &str,
    original: bool,
) -> Result<image::DynamicImage, String> {
    let task = state
        .queue
        .get(id)
        .filter(|t| {
            t.kind == TaskKind::Image
                && t.output_paths.is_none()
                && t.status == crate::types::TaskStatus::Completed
        })
        .ok_or("图片结果不可用")?;
    if original && path_key(&task.source_path) == path_key(&task.output_path) {
        return Err("原图已被覆盖，无法对比".into());
    }
    let path = if original {
        &task.source_path
    } else {
        &task.output_path
    };
    crate::media::image::decoded_image(path, &tokio_util::sync::CancellationToken::new())
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn copy_image(state: State<'_, AppState>, task_id: String) -> Result<(), String> {
    let image = result_image(&state, &task_id, false).await?;
    let clipboard = state.clipboard.clone();
    tokio::task::spawn_blocking(move || {
        let data = arboard::ImageData {
            width: image.width() as usize,
            height: image.height() as usize,
            bytes: image.into_rgba8().into_raw().into(),
        };
        with_clipboard(&clipboard, |c| c.set_image(data))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn preview_image(
    state: State<'_, AppState>,
    task_id: String,
    original: bool,
) -> Result<tauri::ipc::Response, String> {
    let image = result_image(&state, &task_id, original).await?;
    preview_response(image, 2560, false).await
}

#[tauri::command]
pub async fn preview_image_input(path: String) -> Result<tauri::ipc::Response, String> {
    validate_source_path(&path, TaskKind::Image, true)?;
    let image = crate::media::image::decoded_image(&path, &tokio_util::sync::CancellationToken::new())
        .await
        .map_err(|e| e.to_string())?;
    preview_response(image, 1600, true).await
}

async fn preview_response(
    image: image::DynamicImage,
    max_edge: u32,
    include_dimensions: bool,
) -> Result<tauri::ipc::Response, String> {
    tokio::task::spawn_blocking(move || {
        crate::media::image::encode_preview(image, max_edge, include_dimensions)
            .map(tauri::ipc::Response::new)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn inspect_image_input(path: String) -> Result<ImageSourceMetadata, String> {
    validate_source_path(&path, TaskKind::Image, true)?;
    inspect_image_metadata(&path).await
}

#[tauri::command]
pub async fn get_font_format_support(path: String) -> Result<FontFormatSupport, String> {
    validate_source_path(&path, TaskKind::Font, true)?;
    tokio::task::spawn_blocking(move || read_font_format_support(&path, None))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn inspect_font(
    state: State<'_, AppState>,
    path: String,
) -> Result<FontInspection, String> {
    validate_source_path(&path, TaskKind::Font, true)?;
    let preview_url = state.font_preview.create_url(&path);
    tokio::task::spawn_blocking(move || inspect_font_file(&path, preview_url))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn save_edited_font(
    app: AppHandle,
    state: State<'_, AppState>,
    path: String,
    edits: Value,
) -> Result<Option<SaveEditedFontResult>, String> {
    validate_source_path(&path, TaskKind::Font, true)?;
    let source_key = path_key(&path);
    if state.queue.active_file_paths().iter().any(|p| path_key(p) == source_key) {
        return Err("该字体正在被任务使用，暂时无法另存编辑结果".into());
    }
    let edits = validate_font_edit_values(edits)?;
    let src_path = Path::new(&path);
    let ext = src_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    let stem = src_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("font");
    let default_name = format!("{stem}-edited.{ext}");
    let upper = ext.to_uppercase();

    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut builder = app
        .dialog()
        .file()
        .set_file_name(&default_name)
        .add_filter(&upper, &[ext.as_str()]);
    if let Some(parent) = src_path.parent() {
        builder = builder.set_directory(parent);
    }
    builder.save_file(move |file| {
        let _ = tx.send(file.and_then(file_path_to_string));
    });
    let Some(output_path) = rx.await.map_err(|_| "保存已取消".to_string())? else {
        return Ok(None);
    };

    let out_p = Path::new(&output_path);
    let out_ext = out_p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    if !out_p.is_absolute() || out_ext != ext {
        return Err(format!("编辑后的字体必须另存为 .{upper} 文件"));
    }
    let output_key = path_key(&output_path);
    if output_key == source_key {
        return Err("不能覆盖当前打开的源字体".into());
    }
    // The queue may have changed while the save dialog was open.
    for active in state.queue.active_file_paths() {
        let key = path_key(&active);
        if key == source_key || key == output_key {
            return Err("源字体或目标文件正在被任务使用，请稍后重试".into());
        }
    }
    if out_p.symlink_metadata().is_ok() {
        return Err("目标文件已存在，请使用新的文件名".into());
    }

    let out_clone = output_path.clone();
    tokio::task::spawn_blocking(move || save_edited_font_file(&path, &out_clone, &edits))
        .await
        .map_err(|e| e.to_string())??;
    Ok(Some(SaveEditedFontResult { output_path }))
}

#[tauri::command]
pub async fn inspect_rename_files(paths: Vec<String>) -> Result<InspectRenameFilesResult, String> {
    tokio::task::spawn_blocking(move || run_inspect_rename_files(&paths))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn inspect_rename_plan(
    state: State<'_, AppState>,
    items: Value,
) -> Result<Vec<RenamePlanInspection>, String> {
    let requests = sanitize_rename_requests(items)?;
    let blocked = state.queue.active_file_paths();
    tokio::task::spawn_blocking(move || run_inspect_rename_plan(&requests, &blocked, None))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn rename_files(
    state: State<'_, AppState>,
    items: Value,
) -> Result<Vec<RenameFileResult>, String> {
    let requests = sanitize_rename_requests(items)?;
    let queue = state.queue.clone();
    tokio::task::spawn_blocking(move || {
        queue.with_rename_guard(|blocked| run_rename_files(&requests, blocked, None))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn open_output_directory(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let dir = state.settings.lock().unwrap().get().common.output_directory;
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建输出目录：{e}"))?;
    app.opener()
        .open_path(&dir, None::<&str>)
        .map_err(|e| format!("无法打开输出目录：{e}"))
}

#[tauri::command]
pub async fn create_tasks(
    state: State<'_, AppState>,
    request: CreateTasksRequest,
) -> Result<Vec<MediaTask>, String> {
    let queue = state.queue.clone();
    tokio::task::spawn_blocking(move || {
        let valid = validate_create_request(request, true)?;
        queue.create(&valid, None)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn inspect_tasks(
    state: State<'_, AppState>,
    request: CreateTasksRequest,
) -> Result<Vec<MediaInspection>, String> {
    let valid = validate_create_request(request, false)?;
    let (active_out, active_src) = state.queue.active_output_and_source_paths();
    Ok(run_inspect_tasks(&valid, &active_out, &active_src).await)
}

#[tauri::command]
pub fn get_tasks(state: State<'_, AppState>) -> TaskSnapshot {
    state.queue.snapshot()
}

#[tauri::command]
pub fn cancel_task(state: State<'_, AppState>, task_id: String) -> bool {
    state.queue.cancel(&task_id)
}

#[tauri::command]
pub async fn retry_task(
    state: State<'_, AppState>,
    task_id: String,
) -> Result<Option<MediaTask>, String> {
    let queue = state.queue.clone();
    tokio::task::spawn_blocking(move || queue.retry(&task_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn open_task_output(
    app: AppHandle,
    state: State<'_, AppState>,
    task_id: String,
) -> Result<(), String> {
    let task = state
        .queue
        .get(&task_id)
        .ok_or_else(|| "任务不存在".to_string())?;
    let out_path = Path::new(&task.output_path);
    let is_folder_export = task
        .output_paths
        .as_ref()
        .is_some_and(|paths| !paths.is_empty());

    if out_path.exists() && is_folder_export {
        app.opener()
            .open_path(&task.output_path, None::<&str>)
            .map_err(|e| e.to_string())
    } else if out_path.exists() {
        app.opener()
            .reveal_item_in_dir(out_path)
            .map_err(|e| e.to_string())
    } else if let Some(parent) = out_path.parent() {
        app.opener()
            .open_path(parent.to_string_lossy().as_ref(), None::<&str>)
            .map_err(|e| e.to_string())
    } else {
        Err("输出目录不存在".into())
    }
}

#[tauri::command]
pub fn get_settings(state: State<'_, AppState>) -> AppSettings {
    state.settings.lock().unwrap().get()
}

#[tauri::command]
pub fn get_settings_recovery_notice(state: State<'_, AppState>) -> Option<String> {
    state.settings.lock().unwrap().recovery_notice()
}

#[tauri::command]
pub async fn update_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: Value,
) -> Result<AppSettings, String> {
    state.update_settings_and_sync(&app, &settings).await
}

#[tauri::command]
pub async fn get_capabilities() -> RuntimeCapabilities {
    MediaRuntime::global().capabilities().await
}

#[tauri::command]
pub fn get_version(app: AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
pub fn get_release_notes(app: AppHandle) -> String {
    let version = app.package_info().version.to_string();
    let packaged = !cfg!(debug_assertions);
    let path = if packaged {
        app.path()
            .resource_dir()
            .map(|d| d.join("release-notes.md"))
            .unwrap_or_default()
    } else {
        let cwd = std::env::current_dir().unwrap_or_default();
        let direct = cwd.join("release-notes.md");
        if direct.exists() {
            direct
        } else {
            cwd.parent()
                .map(|p| p.join("release-notes.md"))
                .unwrap_or(direct)
        }
    };
    let Ok(content) = fs::read_to_string(&path) else {
        return String::new();
    };
    let trimmed = content.trim().to_string();
    if packaged {
        return trimmed;
    }
    extract_version_release_notes(&trimmed, &version).unwrap_or_default()
}

fn extract_version_release_notes(markdown: &str, version: &str) -> Option<String> {
    let target = format!("## v{version}");
    let mut lines = markdown.lines().peekable();
    let mut collecting = false;
    let mut out = Vec::new();
    while let Some(line) = lines.next() {
        let t = line.trim();
        if t.starts_with("## ") {
            if collecting {
                break;
            }
            if t == target || t.starts_with(&format!("{target} ")) {
                collecting = true;
                continue;
            }
        } else if collecting {
            out.push(line);
        }
    }
    if !collecting {
        return None;
    }
    Some(out.join("\n").trim().to_string())
}

#[tauri::command]
pub fn set_window_theme(app: AppHandle, theme: String) -> Result<(), String> {
    let tauri_theme = match theme.as_str() {
        "dark" => tauri::Theme::Dark,
        "light" => tauri::Theme::Light,
        _ => return Err("窗口主题无效".into()),
    };
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.set_theme(Some(tauri_theme));
    }
    Ok(())
}

#[tauri::command]
pub fn set_app_icon_theme(
    app: AppHandle,
    state: State<'_, AppState>,
    theme: ThemeMode,
) -> Result<(), String> {
    state.apply_icon_theme(&app, theme);
    Ok(())
}

#[tauri::command]
pub fn get_update_state(state: State<'_, AppState>) -> UpdateState {
    state.updates.get_state()
}

#[tauri::command]
pub async fn check_for_updates(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<UpdateState, String> {
    Ok(state.updates.check(&app).await)
}

#[tauri::command]
pub async fn download_update(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.updates.download(&app).await
}

#[tauri::command]
pub async fn install_update(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.updates.install(&app).await
}

#[tauri::command]
pub fn open_release_page(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    state.updates.open_release_page(&app)
}

#[tauri::command]
pub fn open_source_page(app: AppHandle) -> Result<(), String> {
    app.opener()
        .open_url("https://github.com/yulin96/vvtools", None::<&str>)
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_desktop_integration(state: State<'_, AppState>) -> DesktopIntegrationState {
    let desktop = state.settings.lock().unwrap().get().desktop;
    state.desktop_integration.state(&desktop)
}

#[tauri::command]
pub async fn repair_desktop_integration(
    state: State<'_, AppState>,
) -> Result<DesktopIntegrationState, String> {
    let _guard = state.settings_serial.lock().await;
    let desktop = state.settings.lock().unwrap().get().desktop;
    let integration = state.desktop_integration.clone();
    let d_clone = desktop.clone();
    tokio::task::spawn_blocking(move || integration.sync(&d_clone))
        .await
        .map_err(|e| e.to_string())??;
    Ok(state.desktop_integration.state(&desktop))
}

#[tauri::command]
pub fn open_desktop_system_settings(app: AppHandle) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        app.opener()
            .open_url(
                "x-apple.systempreferences:com.apple.preference.keyboard?Services",
                None::<&str>,
            )
            .map_err(|e| e.to_string())
    } else {
        Err("Windows 无需另行启用系统服务".into())
    }
}

#[tauri::command]
pub fn get_desktop_navigation(state: State<'_, AppState>) -> Option<DesktopNavigation> {
    state.pending_navigation.lock().unwrap().first().cloned()
}

#[tauri::command]
pub fn acknowledge_desktop_navigation(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
) -> Result<(), String> {
    if id.len() > 100 {
        return Err("导航请求无效".into());
    }
    let next = {
        let mut queue = state.pending_navigation.lock().unwrap();
        if queue.first().map(|n| n.id.as_str()) == Some(id.as_str()) {
            queue.remove(0);
        }
        queue.first().cloned()
    };
    if let Some(nav) = next {
        let _ = app.emit("desktop:navigation", &nav);
    }
    Ok(())
}
