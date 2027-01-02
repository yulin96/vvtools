pub mod commands;
pub mod constants;
pub mod font_preview;
pub mod media;
pub mod menu;
pub mod path_key;
mod rename;
pub mod services;
pub mod types;
pub mod validation;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tauri::image::Image;
#[cfg(target_os = "macos")]
use tauri::window::EffectState;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use tauri::window::{Effect, EffectsBuilder};
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, RunEvent, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;
use uuid::Uuid;

use crate::constants::IMAGE_EXTENSIONS;
use crate::font_preview::FontPreviewStore;
use crate::media::runtime::MediaRuntime;
use crate::menu::build_application_menu;
use crate::path_key::current_platform;
use crate::services::desktop_actions::{DesktopActions, DesktopResult};
use crate::services::desktop_integration::{DesktopIntegration, DesktopIntegrationOptions};
use crate::services::desktop_request::{is_desktop_launch, read_desktop_launch};
use crate::services::failure_log::FailureLogService;
use crate::services::settings_store::{SettingsStore, normalize_desktop_settings};
use crate::services::task_concurrency::{available_parallelism_count, resolve_task_concurrency};
use crate::services::task_queue::{TaskEvent, TaskQueue};
use crate::services::task_resources::device_task_budget;
use crate::services::update_service::UpdateService;
use crate::services::window_state::{WindowBounds, WindowState, WindowStateStore, restore_window_bounds};
use crate::types::{AppSettings, DesktopActionRequest, DesktopNavigation, DesktopSettings, ThemeMode};

const DEFAULT_WIDTH: f64 = 1280.0;
const DEFAULT_HEIGHT: f64 = 800.0;
const MIN_WIDTH: f64 = 1040.0;
const MIN_HEIGHT: f64 = 680.0;

const LIGHT_ICON_PNG: &[u8] = include_bytes!("../icons/icon.png");
const DARK_ICON_PNG: &[u8] = include_bytes!("../icons/icon-dark.png");

pub struct AppState {
    pub clipboard: Arc<Mutex<Option<arboard::Clipboard>>>,
    pub settings: Mutex<SettingsStore>,
    pub window_state: WindowStateStore,
    pub queue: TaskQueue,
    pub updates: Arc<UpdateService>,
    pub desktop_integration: DesktopIntegration,
    pub desktop_actions: Arc<DesktopActions>,
    pub font_preview: Arc<FontPreviewStore>,
    pub pending_navigation: Mutex<Vec<DesktopNavigation>>,
    pub last_revealed_result: Mutex<String>,
    pub settings_serial: tokio::sync::Mutex<()>,
    pub request_dir: PathBuf,
    pub pending_desktop_launches: AtomicUsize,
    pub is_quitting: AtomicBool,
    pub close_dialog_open: AtomicBool,
}

impl AppState {
    pub fn apply_icon_theme(&self, app: &AppHandle, mode: ThemeMode) {
        let Some(window) = app.get_webview_window("main") else {
            return;
        };
        let dark = match mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => matches!(window.theme(), Ok(tauri::Theme::Dark)),
        };
        let bytes = if dark { DARK_ICON_PNG } else { LIGHT_ICON_PNG };
        if let Ok(icon) = Image::from_bytes(bytes) {
            let _ = window.set_icon(icon);
        }
    }

    pub fn push_navigation(&self, app: &AppHandle, mut nav: DesktopNavigation) {
        if nav.preserve_batch == Some(true) {
            *self.last_revealed_result.lock().unwrap() = nav.id.clone();
        }
        nav.id = Uuid::new_v4().to_string();
        self.pending_navigation.lock().unwrap().push(nav);
        show_or_create_main_window(app, self);
    }

    pub async fn update_settings_and_sync(
        &self,
        app: &AppHandle,
        patch: &Value,
    ) -> Result<AppSettings, String> {
        let _serial = self.settings_serial.lock().await;
        let previous = self.settings.lock().unwrap().get();
        let next_desktop = normalize_desktop_settings(patch.get("desktop"), &previous.desktop);
        let reg_key = |d: &DesktopSettings| -> String {
            let actions: Vec<Value> = d
                .actions
                .iter()
                .map(|a| serde_json::json!({ "id": a.id, "name": a.name, "enabled": a.enabled }))
                .collect();
            serde_json::json!([d.context_menu_enabled, actions]).to_string()
        };
        let desktop_changed = reg_key(&previous.desktop) != reg_key(&next_desktop);

        if desktop_changed {
            let integration = self.desktop_integration.clone();
            let d = next_desktop.clone();
            tokio::task::spawn_blocking(move || integration.sync(&d))
                .await
                .map_err(|e| e.to_string())??;
        }

        let update_res = { self.settings.lock().unwrap().update(patch) };
        let updated = match update_res {
            Ok(updated) => updated,
            Err(err) => {
                if desktop_changed {
                    let integration = self.desktop_integration.clone();
                    let prev_d = previous.desktop.clone();
                    if let Ok(Err(rollback_err)) =
                        tokio::task::spawn_blocking(move || integration.sync(&prev_d)).await
                    {
                        return Err(format!("{err}；入口恢复失败，请在设置中修复：{rollback_err}"));
                    }
                }
                return Err(err);
            }
        };

        if previous.common.concurrency != updated.common.concurrency {
            self.queue.set_concurrency(resolve_task_concurrency(
                &updated.common.concurrency,
                available_parallelism_count(),
            ));
        }
        if desktop_changed {
            refresh_menu(app, self);
        }
        Ok(updated)
    }

    pub fn enqueue_launch_argv(&self, app: &AppHandle, argv: Vec<String>) {
        if !is_desktop_launch(&argv) {
            show_or_create_main_window(app, self);
            return;
        }
        let app_handle = app.clone();
        self.pending_desktop_launches.fetch_add(1, Ordering::SeqCst);
        tauri::async_runtime::spawn(async move {
            let state = app_handle.state::<AppState>();
            let _serial = state.settings_serial.lock().await;
            let desktop_settings = state.settings.lock().unwrap().get().desktop;
            let res = match read_desktop_launch(&argv, &state.request_dir) {
                Ok(Some(req)) => {
                    if req.action_id != "open" && !desktop_settings.context_menu_enabled {
                        Err("文件右键入口已停用，请在设置中启用".into())
                    } else {
                        state.desktop_actions.process(req, desktop_settings).await
                    }
                }
                Ok(None) => Ok(()),
                Err(err) => Err(err),
            };
            if let Err(err) = res {
                state.desktop_actions.report_error(err);
            }
            state.pending_desktop_launches.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

fn refresh_menu(app: &AppHandle, state: &AppState) {
    let quick_actions = state.settings.lock().unwrap().get().desktop.actions;
    let has_result = state.desktop_actions.result().is_some();
    if let Ok(menu) = build_application_menu(app, &quick_actions, has_result) {
        let _ = app.set_menu(menu);
    }
}

fn save_window_state(window: &WebviewWindow, store: &WindowStateStore) {
    let maximized = window.is_maximized().unwrap_or(false);
    if let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) {
        if size.width > 0 && size.height > 0 {
            store.save(WindowState {
                bounds: WindowBounds {
                    x: pos.x,
                    y: pos.y,
                    width: size.width,
                    height: size.height,
                },
                maximized,
            });
        }
    }
}

fn create_main_window(app: &AppHandle, state: &AppState) -> Option<WebviewWindow> {
    let stored = state.window_state.load();
    let monitors = app.available_monitors().unwrap_or_default();
    let work_areas: Vec<WindowBounds> = monitors
        .iter()
        .map(|m| {
            let area = m.work_area();
            WindowBounds {
                x: area.position.x,
                y: area.position.y,
                width: area.size.width,
                height: area.size.height,
            }
        })
        .collect();
    let primary = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| {
            let area = m.work_area();
            WindowBounds {
                x: area.position.x,
                y: area.position.y,
                width: area.size.width,
                height: area.size.height,
            }
        })
        .unwrap_or(WindowBounds {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        });

    let restored = restore_window_bounds(
        stored.map(|s| s.bounds),
        &work_areas,
        primary,
        MIN_WIDTH as u32,
        MIN_HEIGHT as u32,
    );

    let mut builder = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("VVTools")
        .min_inner_size(MIN_WIDTH, MIN_HEIGHT)
        .inner_size(DEFAULT_WIDTH, DEFAULT_HEIGHT)
        .visible(false);

    #[cfg(target_os = "windows")]
    {
        builder = builder
            .decorations(false)
            .transparent(true)
            .drag_and_drop(true);
    }
    #[cfg(target_os = "macos")]
    {
        builder = builder
            .decorations(true)
            .transparent(true)
            .title_bar_style(tauri::TitleBarStyle::Overlay)
            .hidden_title(true)
            .traffic_light_position(tauri::LogicalPosition::new(14., 19.))
            .effects(
                EffectsBuilder::new()
                    .effect(Effect::UnderWindowBackground)
                    .state(EffectState::FollowsWindowActiveState)
                    .build(),
            );
    }

    if let Ok(icon) = Image::from_bytes(LIGHT_ICON_PNG) {
        if let Ok(next) = builder.icon(icon) {
            builder = next;
        } else {
            return None;
        }
    }

    let window = builder.build().ok()?;
    #[cfg(target_os = "windows")]
    let _ = window.set_effects(EffectsBuilder::new().effect(Effect::Mica).build());
    if let Some(bounds) = restored {
        let _ = window.set_size(PhysicalSize::new(bounds.width, bounds.height));
        let _ = window.set_position(PhysicalPosition::new(bounds.x, bounds.y));
    } else {
        let _ = window.center();
    }
    if stored.map(|s| s.maximized).unwrap_or(false) {
        let _ = window.maximize();
    }
    let _ = window.show();
    let _ = window.set_focus();
    Some(window)
}

fn show_or_create_main_window(app: &AppHandle, state: &AppState) {
    if let Some(res) = state.desktop_actions.result() {
        let should_push = {
            let nav_empty = state.pending_navigation.lock().unwrap().is_empty();
            let last = state.last_revealed_result.lock().unwrap();
            nav_empty
                && *last != res.request_id
                && (!res.pending_paths.is_empty() || !res.notice.is_empty())
        };
        if should_push {
            *state.last_revealed_result.lock().unwrap() = res.request_id.clone();
            state.pending_navigation.lock().unwrap().push(DesktopNavigation {
                id: Uuid::new_v4().to_string(),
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

    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    } else {
        let _ = create_main_window(app, state);
    }

    if let Some(front) = state.pending_navigation.lock().unwrap().first().cloned() {
        let _ = app.emit("desktop:navigation", &front);
    }
}

fn handle_desktop_result(app: &AppHandle, result: DesktopResult) {
    let state = app.state::<AppState>();
    if state.is_quitting.load(Ordering::SeqCst) {
        return;
    }
    refresh_menu(app, &state);
    let settings = state.settings.lock().unwrap().get().desktop;
    if settings.notify_on_complete {
        let mut body = format!(
            "成功 {} · 跳过 {} · 失败 {}",
            result.successful, result.skipped, result.failed
        );
        if !result.notice.is_empty() {
            body.push('\n');
            body.push_str(&result.notice.chars().take(240).collect::<String>());
        }
        let _ = app
            .notification()
            .builder()
            .title(format!("VVTools · {}", result.name))
            .body(body)
            .show();
    }
    if settings.reveal_on_complete {
        state.desktop_actions.show_result();
    }
}

fn select_desktop_files_from_menu(app: &AppHandle, action_id: String) {
    let app_handle = app.clone();
    let mut builder = app.dialog().file();
    if action_id != "open" {
        let exts: Vec<&str> = IMAGE_EXTENSIONS
            .iter()
            .map(|e| e.trim_start_matches('.'))
            .collect();
        builder = builder.add_filter("图片", &exts);
    }
    builder.pick_files(move |files| {
        let paths: Vec<String> = files
            .unwrap_or_default()
            .into_iter()
            .filter_map(|fp| fp.into_path().ok().map(|p| p.to_string_lossy().to_string()))
            .collect();
        if paths.is_empty() {
            return;
        }
        let app_inner = app_handle.clone();
        tauri::async_runtime::spawn(async move {
            let state = app_inner.state::<AppState>();
            state.pending_desktop_launches.fetch_add(1, Ordering::SeqCst);
            let desktop = state.settings.lock().unwrap().get().desktop;
            let req = DesktopActionRequest {
                version: 1,
                id: Uuid::new_v4().to_string(),
                action_id,
                paths,
            };
            if let Err(err) = state.desktop_actions.process(req, desktop).await {
                state.desktop_actions.report_error(err);
            }
            state.pending_desktop_launches.fetch_sub(1, Ordering::SeqCst);
        });
    });
}

fn quit_application(app: &AppHandle, state: &AppState) {
    state.is_quitting.store(true, Ordering::SeqCst);
    state.queue.shutdown();
    state.font_preview.clear();
    app.exit(0);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let font_preview = Arc::new(FontPreviewStore::default());
    let preview_for_proto = font_preview.clone();
    let initial_argv: Vec<String> = std::env::args().collect();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            let state = app.state::<AppState>();
            state.enqueue_launch_argv(app, argv);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .register_uri_scheme_protocol("vvtools-font", move |_ctx, req| {
            preview_for_proto.handle_request(req)
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            let packaged = !cfg!(debug_assertions);
            let resource_dir = app
                .path()
                .resource_dir()
                .unwrap_or_else(|_| std::env::current_dir().unwrap_or_default());
            MediaRuntime::init(packaged, resource_dir.clone());

            let user_data = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("VVTools"));
            let downloads = app
                .path()
                .download_dir()
                .unwrap_or_else(|_| user_data.clone());
            let home = app.path().home_dir().unwrap_or_else(|_| user_data.clone());
            let request_dir = user_data.join("desktop-requests");

            let settings_store = SettingsStore::new(&user_data, &downloads);
            let initial_settings = settings_store.get();
            let window_state = WindowStateStore::new(&user_data);
            let failure_logs = FailureLogService::new(user_data.clone());
            let concurrency = resolve_task_concurrency(
                &initial_settings.common.concurrency,
                available_parallelism_count(),
            );
            let queue = TaskQueue::new(concurrency, failure_logs, Some(device_task_budget()));

            let mut events = queue.subscribe();
            let event_handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                while let Some(event) = events.recv().await {
                    let _ = match event {
                        TaskEvent::State(update) => event_handle.emit("tasks:changed", &update),
                        TaskEvent::Snapshot(snapshot) => event_handle.emit("tasks:changed", &snapshot),
                        TaskEvent::Progress(update) => {
                            event_handle.emit("tasks:progress-changed", &update)
                        }
                    };
                }
            });

            let executable = std::env::current_exe().unwrap_or_default();
            let desktop_integration = DesktopIntegration::new(DesktopIntegrationOptions {
                platform: current_platform().into(),
                packaged,
                executable,
                resources: resource_dir,
                user_data: user_data.clone(),
                home,
                requests: request_dir.clone(),
            });

            let handle_for_result = handle.clone();
            let handle_for_nav = handle.clone();
            let desktop_actions = DesktopActions::new(
                queue.clone(),
                Arc::new(move |res| handle_desktop_result(&handle_for_result, res)),
                Arc::new(move |nav| {
                    let st = handle_for_nav.state::<AppState>();
                    st.push_navigation(&handle_for_nav, nav);
                }),
            );

            let version = app.package_info().version.to_string();
            let updates = UpdateService::new(packaged, version);

            let state = AppState {
                clipboard: Arc::new(Mutex::new(None)),
                settings: Mutex::new(settings_store),
                window_state,
                queue,
                updates: updates.clone(),
                desktop_integration,
                desktop_actions,
                font_preview: font_preview.clone(),
                pending_navigation: Mutex::new(Vec::new()),
                last_revealed_result: Mutex::new(String::new()),
                settings_serial: tokio::sync::Mutex::new(()),
                request_dir,
                pending_desktop_launches: AtomicUsize::new(0),
                is_quitting: AtomicBool::new(false),
                close_dialog_open: AtomicBool::new(false),
            };

            // The webview and desktop callbacks can access AppState immediately.
            app.manage(state);
            let state = handle.state::<AppState>();
            let show_at_start = !is_desktop_launch(&initial_argv);
            if show_at_start {
                let _ = create_main_window(&handle, &state);
            }
            refresh_menu(&handle, &state);

            if initial_settings.desktop.context_menu_enabled {
                let integration = state.desktop_integration.clone();
                let h_err = handle.clone();
                tauri::async_runtime::spawn(async move {
                    let state = h_err.state::<AppState>();
                    let _guard = state.settings_serial.lock().await;
                    let d_settings = state.settings.lock().unwrap().get().desktop;
                    if !d_settings.context_menu_enabled {
                        return;
                    }
                    if let Ok(Err(err)) =
                        tokio::task::spawn_blocking(move || integration.sync(&d_settings)).await
                    {
                        state.desktop_actions.report_error(err);
                    }
                });
            }

            if !show_at_start {
                state.enqueue_launch_argv(&handle, initial_argv.clone());
            }

            if packaged {
                let h_upd = handle.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                    let _ = updates.check(&h_upd).await;
                });
            }

            Ok(())
        })
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            let state = app.state::<AppState>();
            if let Some(path) = id.strip_prefix("nav:") {
                state.push_navigation(
                    app,
                    DesktopNavigation {
                        id: Uuid::new_v4().to_string(),
                        path: path.to_string(),
                        section: None,
                        paths: None,
                        notice: None,
                        preserve_batch: None,
                    },
                );
            } else if id == "file:open" {
                select_desktop_files_from_menu(app, "open".into());
            } else if let Some(action_id) = id.strip_prefix("quick:") {
                select_desktop_files_from_menu(app, action_id.to_string());
            } else if id == "file:show-result" {
                state.desktop_actions.show_result();
            } else if id == "window:show" {
                show_or_create_main_window(app, &state);
            } else if id == "help:readme" {
                let _ = app
                    .opener()
                    .open_url("https://github.com/yulin96/vvtools#readme", None::<&str>);
            } else if id == "app:quit" {
                let active = state.queue.active_count();
                let pending = state.pending_desktop_launches.load(Ordering::SeqCst);
                if active > 0 || pending > 0 {
                    let app_clone = app.clone();
                    let msg = if active > 0 {
                        format!("还有 {active} 个任务尚未完成，确定取消任务并退出吗？")
                    } else {
                        "快捷任务正在准备，确定取消并退出吗？".into()
                    };
                    app.dialog()
                        .message(msg)
                        .title("退出 VVTools")
                        .kind(MessageDialogKind::Warning)
                        .buttons(MessageDialogButtons::OkCancelCustom(
                            "取消任务并退出".into(),
                            "返回".into(),
                        ))
                        .show(move |confirmed| {
                            if confirmed {
                                let st = app_clone.state::<AppState>();
                                quit_application(&app_clone, &st);
                            }
                        });
                } else {
                    quit_application(app, &state);
                }
            }
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let state = app.state::<AppState>();
                let active = state.queue.active_count();
                let pending = state.pending_desktop_launches.load(Ordering::SeqCst);
                if state.is_quitting.load(Ordering::SeqCst) || (active == 0 && pending == 0) {
                    if let Some(w) = app.get_webview_window("main") {
                        save_window_state(&w, &state.window_state);
                    }
                    return;
                }
                api.prevent_close();
                let behavior = state.settings.lock().unwrap().get().common.close_behavior;
                if behavior == "minimizeToTray" {
                    let _ = window.hide();
                } else if behavior == "quit" {
                    quit_application(app, &state);
                } else if !state.close_dialog_open.swap(true, Ordering::SeqCst) {
                    let app_clone = app.clone();
                    let msg = if active > 0 {
                        format!(
                            "还有 {active} 个任务尚未完成。\n\n选择“后台继续”可隐藏窗口并继续处理，或选择“取消任务并退出”。"
                        )
                    } else {
                        "快捷任务正在准备。\n\n选择“后台继续”可隐藏窗口并继续处理，或选择“取消任务并退出”。"
                            .into()
                    };
                    app.dialog()
                        .message(msg)
                        .title("仍有任务正在处理")
                        .kind(MessageDialogKind::Warning)
                        .buttons(MessageDialogButtons::OkCancelCustom(
                            "后台继续".into(),
                            "取消任务并退出".into(),
                        ))
                        .show(move |continue_bg| {
                            let st = app_clone.state::<AppState>();
                            st.close_dialog_open.store(false, Ordering::SeqCst);
                            if continue_bg {
                                if let Some(w) = app_clone.get_webview_window("main") {
                                    let _ = w.hide();
                                }
                            } else {
                                quit_application(&app_clone, &st);
                            }
                        });
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_platform,
            commands::select_files,
            commands::select_font_for_inspection,
            commands::select_text_file,
            commands::select_rename_files,
            commands::select_output_directory,
            commands::select_image_directory,
            commands::expand_image_inputs,
            commands::paste_image,
            commands::copy_image,
            commands::preview_image,
            commands::preview_image_input,
            commands::inspect_image_input,
            commands::get_font_format_support,
            commands::inspect_font,
            commands::save_edited_font,
            commands::inspect_rename_files,
            commands::inspect_rename_plan,
            commands::rename_files,
            commands::open_output_directory,
            commands::create_tasks,
            commands::inspect_tasks,
            commands::get_tasks,
            commands::cancel_task,
            commands::retry_task,
            commands::open_task_output,
            commands::get_settings,
            commands::get_settings_recovery_notice,
            commands::update_settings,
            commands::get_capabilities,
            commands::get_version,
            commands::get_release_notes,
            commands::set_window_theme,
            commands::set_app_icon_theme,
            commands::get_update_state,
            commands::check_for_updates,
            commands::download_update,
            commands::install_update,
            commands::open_release_page,
            commands::open_source_page,
            commands::get_desktop_integration,
            commands::repair_desktop_integration,
            commands::open_desktop_system_settings,
            commands::get_desktop_navigation,
            commands::acknowledge_desktop_navigation,
        ])
        .build(tauri::generate_context!())
        .expect("error while building VVTools Tauri application");

    app.run(|app_handle, event| match event {
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            let state = app_handle.state::<AppState>();
            show_or_create_main_window(app_handle, &state);
        }
        #[cfg(target_os = "macos")]
        RunEvent::Opened { urls } => {
            let paths: Vec<String> = urls
                .into_iter()
                .filter_map(|u| u.to_file_path().ok().map(|p| p.to_string_lossy().to_string()))
                .collect();
            if !paths.is_empty() {
                let mut argv = vec!["--vvtools-action=open".into(), "--".into()];
                argv.extend(paths);
                let state = app_handle.state::<AppState>();
                state.enqueue_launch_argv(app_handle, argv);
            }
        }
        RunEvent::Exit => {
            if let Ok(mut directory) = crate::media::task_plan::PASTE_DIRECTORY.lock() {
                directory.take();
            }
        }
        RunEvent::ExitRequested { api, .. } => {
            let state = app_handle.state::<AppState>();
            if !state.is_quitting.load(Ordering::SeqCst)
                && (cfg!(target_os = "macos")
                    || state.queue.active_count() > 0
                    || state.pending_desktop_launches.load(Ordering::SeqCst) > 0)
            {
                api.prevent_exit();
            } else {
                state.queue.shutdown();
                state.font_preview.clear();
            }
        }
        _ => {}
    });
}
