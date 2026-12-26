use tauri::menu::{Menu, MenuBuilder, MenuItemBuilder, PredefinedMenuItem, SubmenuBuilder};
use tauri::{AppHandle, Wry};

use crate::types::DesktopQuickAction;

pub fn build_application_menu(
    app: &AppHandle,
    quick_actions: &[DesktopQuickAction],
    has_result: bool,
) -> tauri::Result<Menu<Wry>> {
    let mut file_builder = SubmenuBuilder::new(app, "文件")
        .item(
            &MenuItemBuilder::with_id("file:open", "添加到 VVTools…")
                .accelerator("CmdOrCtrl+O")
                .build(app)?,
        );

    for action in quick_actions.iter().filter(|a| a.enabled) {
        file_builder = file_builder.item(
            &MenuItemBuilder::with_id(
                format!("quick:{}", action.id),
                format!("{}…", action.name),
            )
            .build(app)?,
        );
    }

    if has_result {
        file_builder = file_builder
            .separator()
            .item(&MenuItemBuilder::with_id("file:show-result", "查看最近快捷处理结果").build(app)?);
    }

    if !cfg!(target_os = "macos") {
        file_builder = file_builder
            .separator()
            .item(
                &MenuItemBuilder::with_id("nav:/settings", "设置…")
                    .accelerator("CmdOrCtrl+,")
                    .build(app)?,
            )
            .item(
                &MenuItemBuilder::with_id("app:quit", "退出 VVTools")
                    .accelerator("CmdOrCtrl+Q")
                    .build(app)?,
            );
    }
    let file_menu = file_builder.build()?;

    let nav_menu = SubmenuBuilder::new(app, "工作区")
        .item(
            &MenuItemBuilder::with_id("nav:/image", "图片处理")
                .accelerator("CmdOrCtrl+1")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id("nav:/video", "视频处理")
                .accelerator("CmdOrCtrl+2")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id("nav:/sprite", "视频雪碧图")
                .accelerator("CmdOrCtrl+3")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id("nav:/audio", "音频处理")
                .accelerator("CmdOrCtrl+4")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id("nav:/pdf", "PDF 处理")
                .accelerator("CmdOrCtrl+5")
                .build(app)?,
        )
        .item(
            &MenuItemBuilder::with_id("nav:/font", "字体处理")
                .accelerator("CmdOrCtrl+6")
                .build(app)?,
        )
        .separator()
        .item(
            &MenuItemBuilder::with_id("nav:/rename", "批量重命名")
                .accelerator("CmdOrCtrl+7")
                .build(app)?,
        )
        .build()?;

    let help_menu = SubmenuBuilder::new(app, "帮助")
        .item(&MenuItemBuilder::with_id("help:readme", "VVTools 使用说明").build(app)?)
        .build()?;

    let mut menu_builder = MenuBuilder::new(app);
    if cfg!(target_os = "macos") {
        let app_menu = SubmenuBuilder::new(app, "VVTools")
            .item(&PredefinedMenuItem::about(app, Some("关于 VVTools"), None)?)
            .separator()
            .item(
                &MenuItemBuilder::with_id("nav:/settings", "设置…")
                    .accelerator("CmdOrCtrl+,")
                    .build(app)?,
            )
            .separator()
            .item(&PredefinedMenuItem::hide(app, Some("隐藏 VVTools"))?)
            .item(&PredefinedMenuItem::hide_others(app, Some("隐藏其他"))?)
            .item(&PredefinedMenuItem::show_all(app, Some("全部显示"))?)
            .separator()
            .item(
                &MenuItemBuilder::with_id("app:quit", "退出 VVTools")
                    .accelerator("CmdOrCtrl+Q")
                    .build(app)?,
            )
            .build()?;
        let edit_menu = SubmenuBuilder::new(app, "编辑")
            .undo()
            .redo()
            .separator()
            .cut()
            .copy()
            .paste()
            .select_all()
            .build()?;
        let window_menu = SubmenuBuilder::new(app, "窗口")
            .minimize()
            .maximize()
            .separator()
            .item(&MenuItemBuilder::with_id("window:show", "显示主窗口").build(app)?)
            .build()?;
        menu_builder = menu_builder
            .item(&app_menu)
            .item(&file_menu)
            .item(&edit_menu)
            .item(&nav_menu)
            .item(&window_menu)
            .item(&help_menu);
    } else {
        menu_builder = menu_builder
            .item(&file_menu)
            .item(&nav_menu)
            .item(&help_menu);
    }

    menu_builder.build()
}
