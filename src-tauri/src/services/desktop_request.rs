use std::collections::HashSet;
use std::fs;
use std::path::Path;

use uuid::Uuid;

use crate::path_key::normalize_lexical;
use crate::types::DesktopActionRequest;

pub fn is_desktop_launch(argv: &[String]) -> bool {
    argv.iter()
        .any(|arg| arg == "--vvtools-request" || arg.starts_with("--vvtools-action="))
}

fn is_valid_uuid(s: &str) -> bool {
    Uuid::parse_str(s).is_ok()
}

pub fn validate_desktop_request(req: DesktopActionRequest) -> Result<DesktopActionRequest, String> {
    if req.version != 1
        || !is_valid_uuid(&req.id)
        || !matches!(req.action_id.as_str(), "image-share" | "image-web" | "open")
        || req.paths.is_empty()
        || req.paths.len() > 500
        || req.paths.iter().any(|p| {
            p.is_empty() || p.len() > 8192 || p.contains('\0') || !Path::new(p).is_absolute()
        })
    {
        return Err("快捷处理请求无效：请选择 1–500 个本地文件".into());
    }
    let mut unique = Vec::new();
    let mut seen = HashSet::new();
    for p in req.paths {
        if seen.insert(p.clone()) {
            unique.push(p);
        }
    }
    Ok(DesktopActionRequest {
        version: 1,
        id: req.id,
        action_id: req.action_id,
        paths: unique,
    })
}

pub fn read_desktop_launch(
    argv: &[String],
    request_dir: &Path,
) -> Result<Option<DesktopActionRequest>, String> {
    if let Some(index) = argv.iter().position(|a| a == "--vvtools-request") {
        let Some(raw_path) = argv.get(index + 1) else {
            return Err("快捷处理请求文件位置无效".into());
        };
        let path = Path::new(raw_path);
        let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        let stem = file_name.strip_suffix(".json").unwrap_or("");
        let parent_matches = path
            .parent()
            .map(|p| normalize_lexical(p) == normalize_lexical(request_dir))
            .unwrap_or(false);
        if !path.is_absolute()
            || !parent_matches
            || !file_name.ends_with(".json")
            || !is_valid_uuid(stem)
        {
            return Err("快捷处理请求文件位置无效".into());
        }
        let meta = fs::symlink_metadata(path).map_err(|_| "快捷处理请求文件无效".to_string())?;
        if !meta.is_file() || meta.len() > 1024 * 1024 {
            let _ = fs::remove_file(path);
            return Err("快捷处理请求文件过大或无效".into());
        }
        let content = fs::read_to_string(path).map_err(|e| format!("读取快捷请求失败：{e}"));
        let _ = fs::remove_file(request_dir.join(file_name));
        let parsed: DesktopActionRequest =
            serde_json::from_str(&content?).map_err(|_| "快捷处理请求内容无效".to_string())?;
        return Ok(Some(validate_desktop_request(parsed)?));
    }

    let Some(action_arg) = argv.iter().find(|a| a.starts_with("--vvtools-action=")) else {
        return Ok(None);
    };
    let Some(sep_idx) = argv.iter().position(|a| a == "--") else {
        return Err("快捷处理缺少文件列表".into());
    };
    let action_id = action_arg["--vvtools-action=".len()..].to_string();
    let paths = argv[sep_idx + 1..].to_vec();
    Ok(Some(validate_desktop_request(DesktopActionRequest {
        version: 1,
        id: Uuid::new_v4().to_string(),
        action_id,
        paths,
    })?))
}
