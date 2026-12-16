use std::fs;
use std::path::{Path, PathBuf};

use crate::media::output_directory::is_replaceable_output_directory;

pub fn create_staging_output_path(output_path: &str, task_id: &str, is_dir: bool) -> PathBuf {
    let path = Path::new(output_path);
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let ext = if is_dir {
        String::new()
    } else {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{e}"))
            .unwrap_or_default()
    };
    dir.join(format!(".vvtools-{task_id}.tmp{ext}"))
}

pub fn commit_staged_output(
    staging_path: &Path,
    output_path: &Path,
    overwrite: bool,
) -> Result<(), String> {
    let staged = fs::symlink_metadata(staging_path)
        .map_err(|_| "处理器未生成临时输出文件".to_string())?;
    let existing = fs::symlink_metadata(output_path).ok();

    let Some(existing_meta) = existing else {
        fs::rename(staging_path, output_path)
            .map_err(|e| format!("写入输出文件失败：{e}"))?;
        return Ok(());
    };

    if !overwrite {
        return Err("输出文件在处理期间已存在，未执行覆盖".into());
    }
    if existing_meta.is_dir() != staged.is_dir() {
        return Err("目标文件与目录类型不同，已保留现有内容".into());
    }
    if existing_meta.is_dir() && !is_replaceable_output_directory(output_path) {
        return Err("无法确认是 VVTools 输出目录，已保留现有内容".into());
    }

    trash::delete(output_path)
        .map_err(|e| format!("无法将已有输出移入回收站：{}（{e}）", output_path.display()))?;

    fs::rename(staging_path, output_path).map_err(|e| {
        format!(
            "已有输出已移入回收站，但新文件写入失败：{}（{e}）",
            output_path.display()
        )
    })?;
    Ok(())
}
