use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::path_key::{current_platform, path_key_for_platform};
use crate::rename::rename_exclusive;
use crate::types::{
    InspectRenameFilesResult, RenameFileInfo, RenameFileRequest, RenameFileResult,
    RenamePlanInspection, RenameRejectedFile,
};

const MAX_RENAME_FILES: usize = 500;

fn path_entry_exists(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok()
}

fn is_windows_reserved_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).to_ascii_lowercase();
    matches!(
        stem.as_str(),
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

fn file_extension_with_dot(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(name);
    if let Some(dot) = base.rfind('.') {
        if dot > 0 {
            return base[dot..].to_string();
        }
    }
    String::new()
}

fn file_stem_js_style(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(name);
    let ext = file_extension_with_dot(base);
    base[..base.len() - ext.len()].to_string()
}

fn format_time(time: std::io::Result<SystemTime>) -> String {
    match time {
        Ok(t) => DateTime::<Utc>::from(t).to_rfc3339(),
        Err(_) => Utc::now().to_rfc3339(),
    }
}

fn read_file_info(path: &str) -> Result<RenameFileInfo, String> {
    let p = Path::new(path);
    let meta = fs::symlink_metadata(p).map_err(|e| format!("无法访问文件：{e}"))?;
    if !meta.is_file() {
        return Err("仅支持普通文件".into());
    }
    let name = p
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "文件名无效".to_string())?
        .to_string();
    let extension = file_extension_with_dot(&name);
    let stem = file_stem_js_style(&name);
    let created = meta.created().or_else(|_| meta.modified());
    Ok(RenameFileInfo {
        path: path.to_string(),
        name,
        stem,
        extension,
        size: meta.len(),
        created_at: format_time(created),
        modified_at: format_time(meta.modified()),
    })
}

pub fn inspect_rename_files(paths: &[String]) -> Result<InspectRenameFilesResult, String> {
    let mut unique = Vec::new();
    let mut seen = HashSet::new();
    for p in paths {
        if seen.insert(p.clone()) {
            unique.push(p.clone());
        }
    }
    if unique.len() > MAX_RENAME_FILES {
        return Err(format!("单次最多添加 {MAX_RENAME_FILES} 个文件"));
    }
    let mut files = Vec::new();
    let mut rejected = Vec::new();
    for path in unique {
        if !Path::new(&path).is_absolute() {
            rejected.push(RenameRejectedFile {
                path,
                reason: "文件路径必须是绝对路径".into(),
            });
            continue;
        }
        match read_file_info(&path) {
            Ok(info) => files.push(info),
            Err(reason) => rejected.push(RenameRejectedFile { path, reason }),
        }
    }
    Ok(InspectRenameFilesResult { files, rejected })
}

fn validate_target_name(source_path: &str, target_name: &str) -> Result<(), String> {
    if target_name.is_empty()
        || target_name == "."
        || target_name == ".."
        || target_name.contains('/')
        || target_name.contains('\\')
    {
        return Err(format!(
            "新名称无效：{}",
            if target_name.is_empty() {
                "空名称"
            } else {
                target_name
            }
        ));
    }
    if target_name
        .chars()
        .any(|c| (c as u32) <= 31 || "<>:\"/\\|?*".contains(c))
        || target_name.ends_with('.')
        || target_name.ends_with(' ')
        || is_windows_reserved_name(target_name)
    {
        return Err(format!("新名称包含系统不支持的字符或保留名称：{target_name}"));
    }
    if target_name.len() > 255 {
        return Err(format!("新名称过长：{target_name}"));
    }
    if file_extension_with_dot(target_name) != file_extension_with_dot(source_path) {
        return Err(format!("不允许修改文件扩展名：{target_name}"));
    }
    Ok(())
}

pub fn inspect_rename_plan(
    items: &[RenameFileRequest],
    blocked_paths: &HashSet<String>,
    platform: Option<&str>,
) -> Vec<RenamePlanInspection> {
    let plat = platform.unwrap_or(current_platform());
    let blocked: HashSet<String> = blocked_paths
        .iter()
        .map(|p| path_key_for_platform(p, plat))
        .collect();

    let mut inspections: Vec<RenamePlanInspection> = items
        .iter()
        .map(|item| {
            let p = Path::new(&item.source_path);
            let target_path = if p.is_absolute() {
                p.parent()
                    .map(|dir| dir.join(&item.target_name).to_string_lossy().to_string())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let check = || -> Result<(), String> {
                if !p.is_absolute() {
                    return Err("文件路径必须是绝对路径".into());
                }
                read_file_info(&item.source_path)?;
                validate_target_name(&item.source_path, &item.target_name)?;
                if blocked.contains(&path_key_for_platform(&item.source_path, plat)) {
                    return Err("文件正在被处理，暂时不能重命名".into());
                }
                if blocked.contains(&path_key_for_platform(&target_path, plat)) {
                    return Err("目标名称正在被处理，暂时不能使用".into());
                }
                Ok(())
            };
            match check() {
                Ok(()) => RenamePlanInspection {
                    source_path: item.source_path.clone(),
                    changed: item.source_path != target_path,
                    target_path,
                    valid: true,
                    error: None,
                },
                Err(error) => RenamePlanInspection {
                    source_path: item.source_path.clone(),
                    target_path,
                    valid: false,
                    changed: false,
                    error: Some(error),
                },
            }
        })
        .collect();

    let mut source_counts: HashMap<String, usize> = HashMap::new();
    let mut target_counts: HashMap<String, usize> = HashMap::new();
    for item in &inspections {
        if !item.valid {
            continue;
        }
        *source_counts
            .entry(path_key_for_platform(&item.source_path, plat))
            .or_default() += 1;
        *target_counts
            .entry(path_key_for_platform(&item.target_path, plat))
            .or_default() += 1;
    }

    for item in &mut inspections {
        if !item.valid {
            continue;
        }
        let sk = path_key_for_platform(&item.source_path, plat);
        let tk = path_key_for_platform(&item.target_path, plat);
        if source_counts.get(&sk).copied().unwrap_or(0) > 1 {
            item.valid = false;
            item.error = Some("文件重复".into());
        } else if target_counts.get(&tk).copied().unwrap_or(0) > 1 {
            item.valid = false;
            item.error = Some("新名称与批次中的其他文件重复".into());
        } else if item.changed
            && path_entry_exists(Path::new(&item.target_path))
            && !source_counts.contains_key(&tk)
        {
            item.valid = false;
            item.error = Some("目标文件已存在".into());
        }
    }

    inspections
}

struct StagedRename {
    source_path: PathBuf,
    temp_path: PathBuf,
}

struct CommittedRename {
    target_path: PathBuf,
    temp_path: PathBuf,
}

fn rollback(staged: &[StagedRename], committed: &[CommittedRename]) -> Vec<String> {
    let mut failures = Vec::new();
    // Never restore an unrelated entry if moving a committed item back failed.
    let mut unavailable = HashSet::new();
    for item in committed.iter().rev() {
        if let Err(err) = rename_exclusive(&item.target_path, &item.temp_path) {
            unavailable.insert(&item.temp_path);
            failures.push(format!("{}：{err}", item.target_path.display()));
        }
    }
    for item in staged.iter().rev() {
        if !unavailable.contains(&item.temp_path)
            && let Err(err) = rename_exclusive(&item.temp_path, &item.source_path)
        {
            failures.push(format!("{}：{err}", item.temp_path.display()));
        }
    }
    failures
}

pub fn rename_files(
    items: &[RenameFileRequest],
    blocked_paths: &HashSet<String>,
    platform: Option<&str>,
) -> Result<Vec<RenameFileResult>, String> {
    if items.is_empty() {
        return Ok(Vec::new());
    }
    if items.len() > MAX_RENAME_FILES {
        return Err(format!("单次最多重命名 {MAX_RENAME_FILES} 个文件"));
    }
    let plat = platform.unwrap_or(current_platform());
    let blocked: HashSet<String> = blocked_paths
        .iter()
        .map(|p| path_key_for_platform(p, plat))
        .collect();

    let mut source_keys = HashSet::new();
    let mut target_keys = HashSet::new();
    let mut ops = Vec::with_capacity(items.len());

    for item in items {
        let p = Path::new(&item.source_path);
        if !p.is_absolute() {
            return Err("文件路径必须是绝对路径".into());
        }
        read_file_info(&item.source_path)?;
        validate_target_name(&item.source_path, &item.target_name)?;
        let sk = path_key_for_platform(&item.source_path, plat);
        if !source_keys.insert(sk.clone()) {
            return Err(format!("文件重复：{}", item.source_path));
        }
        if blocked.contains(&sk) {
            return Err(format!("文件正在被处理，暂时不能重命名：{}", item.source_path));
        }
        let target_path = p
            .parent()
            .ok_or_else(|| "无法解析目录".to_string())?
            .join(&item.target_name)
            .to_string_lossy()
            .to_string();
        let tk = path_key_for_platform(&target_path, plat);
        if blocked.contains(&tk) {
            return Err(format!("目标名称正在被处理，暂时不能使用：{target_path}"));
        }
        if !target_keys.insert(tk.clone()) {
            return Err(format!("多个文件的新名称重复：{}", item.target_name));
        }
        ops.push((item.source_path.clone(), target_path, item.target_name.clone(), tk));
    }

    for (src, dst, _, tk) in &ops {
        if src != dst && path_entry_exists(Path::new(dst)) && !source_keys.contains(tk) {
            return Err(format!("目标文件已存在：{dst}"));
        }
    }

    let changed: Vec<&(String, String, String, String)> =
        ops.iter().filter(|(src, dst, _, _)| src != dst).collect();
    let mut staged: Vec<StagedRename> = Vec::with_capacity(changed.len());
    let mut committed: Vec<CommittedRename> = Vec::with_capacity(changed.len());

    let mut execute = || -> Result<(), String> {
        for (src, _, _, _) in &changed {
            let src_path = PathBuf::from(src);
            let parent = src_path.parent().ok_or_else(|| "无法解析父目录".to_string())?;
            let temp_path = loop {
                let candidate = parent.join(format!(".vvtools-rename-{}", Uuid::new_v4()));
                if !path_entry_exists(&candidate) {
                    break candidate;
                }
            };
            rename_exclusive(&src_path, &temp_path).map_err(|e| format!("重命名失败：{e}"))?;
            staged.push(StagedRename {
                source_path: src_path,
                temp_path,
            });
        }
        for (idx, (_, dst, _, _)) in changed.iter().enumerate() {
            let dst_path = PathBuf::from(dst);
            if path_entry_exists(&dst_path) {
                return Err(format!("目标文件已存在：{dst}"));
            }
            rename_exclusive(&staged[idx].temp_path, &dst_path)
                .map_err(|e| format!("重命名失败：{e}"))?;
            committed.push(CommittedRename {
                target_path: dst_path,
                temp_path: staged[idx].temp_path.clone(),
            });
        }
        Ok(())
    };

    if let Err(message) = execute() {
        let failures = rollback(&staged, &committed);
        if failures.is_empty() {
            return Err(format!("{message}；已恢复原文件名"));
        }
        return Err(format!(
            "{message}；部分文件回滚失败：{}",
            failures.join("；")
        ));
    }

    Ok(ops
        .into_iter()
        .map(|(source_path, target_path, target_name, _)| RenameFileResult {
            renamed: source_path != target_path,
            source_path,
            target_path,
            target_name,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rollback_does_not_replace_a_reoccupied_temporary_path() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let target = dir.path().join("target");
        let temp = dir.path().join("temporary");
        fs::write(&target, b"original").unwrap();
        fs::write(&temp, b"unrelated").unwrap();

        let errors = rollback(
            &[StagedRename {
                source_path: source.clone(),
                temp_path: temp.clone(),
            }],
            &[CommittedRename {
                target_path: target.clone(),
                temp_path: temp.clone(),
            }],
        );
        assert_eq!(fs::read(&temp).unwrap(), b"unrelated");
        assert_eq!(fs::read(&target).unwrap(), b"original");
        assert!(!source.exists());
        assert!(!errors.is_empty());
    }
}
