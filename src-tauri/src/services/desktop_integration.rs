use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use sha2::{Digest, Sha256};

use crate::constants::{
    AUDIO_EXTENSIONS, FONT_EXTENSIONS, IMAGE_EXTENSIONS, PDF_EXTENSIONS, VIDEO_EXTENSIONS,
};
use crate::types::{DesktopIntegrationState, DesktopSettings};

pub const SHELL_CLSID: &str = "{D8E3EB9A-31F4-4795-AD5E-31FEC06F3AA1}";
pub const SHELL_REGISTRY_KEY: &str = r"HKEY_CURRENT_USER\Software\VVTools\Shell";
const WORKFLOW_IDS: &[&str] = &["image-share", "image-web", "open"];

fn all_shell_extensions() -> Vec<&'static str> {
    let mut set = BTreeSet::new();
    for ext in IMAGE_EXTENSIONS
        .iter()
        .chain(VIDEO_EXTENSIONS.iter())
        .chain(AUDIO_EXTENSIONS.iter())
        .chain(PDF_EXTENSIONS.iter())
        .chain(FONT_EXTENSIONS.iter())
    {
        set.insert(*ext);
    }
    set.into_iter().collect()
}

fn reg_string(value: &str) -> String {
    format!(
        "\"{}\"",
        value.replace('\\', r"\\").replace('"', r#"\""#)
    )
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

pub fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

pub fn mac_workflow(action_id: &str, name: &str, executable: &str) -> (String, String) {
    let script = format!(
        "if [ ! -x {} ]; then\n  /usr/bin/osascript -e {}\n  exit 1\nfi\n{} {} -- \"$@\" >/dev/null 2>&1 &\n",
        shell_quote(executable),
        shell_quote("display alert \"VVTools 无法启动\" message \"请重新安装 VVTools，或移除失效的快速操作。\""),
        shell_quote(executable),
        shell_quote(&format!("--vvtools-action={action_id}")),
    );
    let header = r#"<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0">"#;
    let file_type = if action_id == "open" {
        "public.data"
    } else {
        "public.image"
    };
    let input_type = if action_id == "open" {
        "com.apple.Automator.fileSystemObject"
    } else {
        "com.apple.Automator.fileSystemObject.image"
    };
    let info = format!(
        "{header}<dict><key>CFBundleIdentifier</key><string>com.vvtools.quickaction.{}</string><key>CFBundleName</key><string>{}</string><key>CFBundlePackageType</key><string>BNDL</string><key>NSServices</key><array><dict><key>NSMenuItem</key><dict><key>default</key><string>{}</string></dict><key>NSMessage</key><string>runWorkflowAsService</string><key>NSSendFileTypes</key><array><string>{file_type}</string></array><key>NSReturnTypes</key><array/><key>NSRequiredContext</key><dict><key>NSApplicationIdentifier</key><string>com.apple.finder</string></dict></dict></array></dict></plist>",
        xml_escape(action_id),
        xml_escape(name),
        xml_escape(name),
    );
    let document = format!(
        "{header}<dict><key>AMApplicationBuild</key><string>523</string><key>AMApplicationVersion</key><string>2.10</string><key>AMDocumentVersion</key><string>2</string><key>actions</key><array><dict><key>action</key><dict><key>ActionBundlePath</key><string>/System/Library/Automator/Run Shell Script.action</string><key>ActionName</key><string>Run Shell Script</string><key>ActionParameters</key><dict><key>COMMAND_STRING</key><string>{}</string><key>inputMethod</key><integer>1</integer><key>shell</key><string>/bin/bash</string></dict><key>AMActionVersion</key><string>2.0.3</string><key>AMParameterProperties</key><dict/><key>BundleIdentifier</key><string>com.apple.RunShellScript</string><key>AMAccepts</key><dict><key>Types</key><array><string>com.apple.cocoa.string</string></array><key>Container</key><string>List</string></dict><key>AMProvides</key><dict><key>Types</key><array><string>com.apple.cocoa.string</string></array><key>Container</key><string>List</string></dict></dict></dict></array><key>workflowMetaData</key><dict><key>serviceInputTypeIdentifier</key><string>{input_type}</string><key>serviceOutputTypeIdentifier</key><string>com.apple.Automator.nothing</string><key>serviceApplicationBundleID</key><string>com.apple.finder</string><key>serviceApplicationPath</key><string>/System/Library/CoreServices/Finder.app</string><key>serviceProcessesInput</key><integer>0</integer><key>workflowTypeIdentifier</key><string>com.apple.Automator.servicesMenu</string></dict></dict></plist>",
        xml_escape(&script),
    );
    (info, document)
}

pub fn integration_fingerprint(
    settings: &DesktopSettings,
    executable: &str,
    dll: &str,
) -> String {
    let summary: Vec<serde_json::Value> = settings
        .actions
        .iter()
        .map(|a| serde_json::json!({ "id": a.id, "name": a.name, "enabled": a.enabled }))
        .collect();
    let payload = serde_json::json!([executable, dll, summary]).to_string();
    let mut hasher = Sha256::new();
    hasher.update(payload.as_bytes());
    hex::encode(hasher.finalize())
}

pub fn windows_registration(
    settings: &DesktopSettings,
    executable: &str,
    dll: &str,
    requests: &str,
    remove: bool,
) -> String {
    let shell_keys: Vec<String> = all_shell_extensions()
        .into_iter()
        .map(|ext| {
            format!(r"HKEY_CURRENT_USER\Software\Classes\SystemFileAssociations\{ext}\shell\VVTools")
        })
        .collect();
    let class_key = format!(r"HKEY_CURRENT_USER\Software\Classes\CLSID\{SHELL_CLSID}");

    let mut text = String::from("Windows Registry Editor Version 5.00\r\n\r\n");
    for key in std::iter::once(SHELL_REGISTRY_KEY)
        .chain(std::iter::once(class_key.as_str()))
        .chain(shell_keys.iter().map(|s| s.as_str()))
    {
        text.push_str(&format!("[-{key}]\r\n\r\n"));
    }
    if remove {
        return text;
    }

    let fingerprint = integration_fingerprint(settings, executable, dll);
    let order = settings
        .actions
        .iter()
        .map(|a| a.id.as_str())
        .collect::<Vec<_>>()
        .join(",");
    text.push_str(&format!(
        "[{SHELL_REGISTRY_KEY}]\r\n\"Executable\"={}\r\n\"RequestDirectory\"={}\r\n\"Fingerprint\"={}\r\n\"ActionOrder\"={}\r\n",
        reg_string(executable),
        reg_string(requests),
        reg_string(&fingerprint),
        reg_string(&order),
    ));
    for action in &settings.actions {
        text.push_str(&format!(
            "{}={}\r\n{}=dword:0000000{}\r\n",
            reg_string(&format!("{}-name", action.id)),
            reg_string(&action.name),
            reg_string(&format!("{}-enabled", action.id)),
            u8::from(action.enabled),
        ));
    }
    text.push_str(&format!(
        "\r\n[{class_key}]\r\n@=\"VVTools file actions\"\r\n\r\n[{class_key}\\InProcServer32]\r\n@={}\r\n\"ThreadingModel\"=\"Apartment\"\r\n",
        reg_string(dll),
    ));
    for key in &shell_keys {
        text.push_str(&format!(
            "\r\n[{key}]\r\n\"MUIVerb\"=\"VVTools\"\r\n\"ExplorerCommandHandler\"={}\r\n\"MultiSelectModel\"=\"Player\"\r\n\"Icon\"={}\r\n",
            reg_string(SHELL_CLSID),
            reg_string(&format!("{executable},0")),
        ));
    }
    text
}

#[derive(Debug, Clone)]
pub struct DesktopIntegrationOptions {
    pub platform: String,
    pub packaged: bool,
    pub executable: PathBuf,
    pub resources: PathBuf,
    pub user_data: PathBuf,
    pub home: PathBuf,
    pub requests: PathBuf,
}

#[derive(Debug, Clone)]
pub struct DesktopIntegration {
    options: DesktopIntegrationOptions,
}

impl DesktopIntegration {
    pub fn new(options: DesktopIntegrationOptions) -> Self {
        Self { options }
    }

    fn workflow_contents(&self, id: &str) -> PathBuf {
        self.options
            .home
            .join("Library")
            .join("Services")
            .join(format!("VVTools-{id}.workflow"))
            .join("Contents")
    }

    pub fn sync(&self, settings: &DesktopSettings) -> Result<(), String> {
        let plat = self.options.platform.as_str();
        if settings.context_menu_enabled && (!self.options.packaged || plat == "linux") {
            return Err(if plat == "linux" {
                "当前仅支持 Windows 和 macOS 文件右键".into()
            } else {
                "文件右键需要安装版 VVTools".into()
            });
        }
        if !self.options.packaged || plat == "linux" {
            return Ok(());
        }
        let exe = self.options.executable.to_string_lossy().to_string();

        if plat == "darwin" {
            for &id in WORKFLOW_IDS {
                let action = settings.actions.iter().find(|a| a.id == id);
                let contents = self.workflow_contents(id);
                let bundle = contents.parent().unwrap();
                if !settings.context_menu_enabled || action.map(|a| !a.enabled).unwrap_or(false) {
                    let _ = fs::remove_dir_all(bundle);
                    continue;
                }
                let title = format!(
                    "VVTools · {}",
                    action.map(|a| a.name.as_str()).unwrap_or("添加到 VVTools")
                );
                let (info, doc) = mac_workflow(id, &title, &exe);
                fs::create_dir_all(contents.join("Resources"))
                    .map_err(|e| format!("创建快速操作目录失败：{e}"))?;
                fs::write(contents.join("Info.plist"), info)
                    .map_err(|e| format!("写入快速操作配置失败：{e}"))?;
                fs::write(contents.join("Resources").join("document.wflow"), doc)
                    .map_err(|e| format!("写入快速操作脚本失败：{e}"))?;
            }
            return Ok(());
        }

        let dll = self.options.resources.join("shell").join("vvtools-shell.dll");
        if settings.context_menu_enabled && !dll.is_file() {
            return Err("Windows 右键组件不可用，请重新安装 VVTools".into());
        }
        fs::create_dir_all(&self.options.user_data)
            .map_err(|e| format!("创建数据目录失败：{e}"))?;
        fs::create_dir_all(&self.options.requests)
            .map_err(|e| format!("创建请求目录失败：{e}"))?;

        let reg_text = windows_registration(
            settings,
            &exe,
            &dll.to_string_lossy(),
            &self.options.requests.to_string_lossy(),
            !settings.context_menu_enabled,
        );
        let reg_file = self.options.user_data.join("desktop-integration.reg");
        let mut utf16: Vec<u8> = vec![0xFF, 0xFE];
        for unit in reg_text.encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&reg_file, &utf16).map_err(|e| format!("写入注册表文件失败：{e}"))?;
        let status = run_hidden_command("reg.exe", &["import", &reg_file.to_string_lossy()]);
        let _ = fs::remove_file(&reg_file);
        status.map(|_| ())
    }

    pub fn state(&self, settings: &DesktopSettings) -> DesktopIntegrationState {
        let plat = self.options.platform.as_str();
        if !self.options.packaged || plat == "linux" {
            return DesktopIntegrationState {
                platform: plat.into(),
                status: "unavailable".into(),
                message: if plat == "linux" {
                    "文件右键目前支持 Windows 和 macOS".into()
                } else {
                    "文件右键在安装版中启用".into()
                },
            };
        }
        let exe = self.options.executable.to_string_lossy().to_string();

        if plat == "darwin" {
            let mut installed = 0usize;
            let mut matched = true;
            for &id in WORKFLOW_IDS {
                let action = settings.actions.iter().find(|a| a.id == id);
                let expected = settings.context_menu_enabled && action.map(|a| a.enabled).unwrap_or(true);
                let contents = self.workflow_contents(id);
                let info = fs::read_to_string(contents.join("Info.plist"));
                let doc = fs::read_to_string(contents.join("Resources").join("document.wflow"));
                match (info, doc) {
                    (Ok(info), Ok(doc)) => {
                        installed += 1;
                        let title = format!(
                            "VVTools · {}",
                            action.map(|a| a.name.as_str()).unwrap_or("添加到 VVTools")
                        );
                        let (exp_info, exp_doc) = mac_workflow(id, &title, &exe);
                        if !expected || info != exp_info || doc != exp_doc {
                            matched = false;
                        }
                    }
                    _ => {
                        if expected {
                            matched = false;
                        }
                    }
                }
            }
            let (status, message) = if installed == 0 && !settings.context_menu_enabled {
                ("not-installed", "尚未安装快速操作")
            } else if matched {
                (
                    "installed",
                    "快速操作已安装；Finder 未显示时，请在系统设置中启用对应服务",
                )
            } else {
                ("needs-repair", "快速操作缺失或与当前设置不一致，请修复入口")
            };
            return DesktopIntegrationState {
                platform: plat.into(),
                status: status.into(),
                message: message.into(),
            };
        }

        let reg_output =
            run_hidden_command("reg.exe", &["query", SHELL_REGISTRY_KEY, "/v", "Fingerprint"]);
        let Ok(stdout) = reg_output else {
            return DesktopIntegrationState {
                platform: plat.into(),
                status: if settings.context_menu_enabled {
                    "needs-repair".into()
                } else {
                    "not-installed".into()
                },
                message: if settings.context_menu_enabled {
                    "未检测到有效入口，请修复入口".into()
                } else {
                    "尚未安装文件右键入口".into()
                },
            };
        };
        let dll = self.options.resources.join("shell").join("vvtools-shell.dll");
        let fp = integration_fingerprint(settings, &exe, &dll.to_string_lossy());
        let matched = settings.context_menu_enabled && dll.is_file() && stdout.contains(&fp);
        DesktopIntegrationState {
            platform: plat.into(),
            status: if matched {
                "installed".into()
            } else {
                "needs-repair".into()
            },
            message: if matched {
                "经典右键入口已安装；Windows 11 请使用“显示更多选项”".into()
            } else {
                "右键入口与当前安装位置或设置不一致，请修复入口".into()
            },
        }
    }
}

fn run_hidden_command(program: &str, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let output = cmd.output().map_err(|e| format!("系统集成命令失败：{e}"))?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Err(if !stderr.is_empty() {
            stderr
        } else if !stdout.is_empty() {
            stdout
        } else {
            "系统集成命令失败".into()
        })
    }
}
