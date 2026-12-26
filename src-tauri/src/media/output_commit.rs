use std::path::{Path, PathBuf};
use std::{fs, io};

use uuid::Uuid;

use crate::media::output_directory::is_replaceable_output_directory;
use crate::rename::rename_exclusive;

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
    commit_with(
        staging_path,
        output_path,
        overwrite,
        rename_exclusive,
        |path| trash::delete(path).map_err(|e| e.to_string()),
    )
}

// An occupied destination can report EEXIST even on volumes that do not
// support exclusive moves. Exercise the actual operation on a vacant name.
fn check_move_support(
    target: &Path,
    directory: bool,
    move_exclusive: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let id = Uuid::new_v4();
    let from = target.with_file_name(format!(".vvtools-{id}.probe"));
    let to = target.with_file_name(format!(".vvtools-{id}.moved"));
    if directory {
        fs::create_dir(&from)?;
    } else {
        fs::File::create_new(&from)?;
    }
    let result = move_exclusive(&from, &to);
    let probe = if result.is_ok() { &to } else { &from };
    let cleanup = if directory {
        fs::remove_dir(probe)
    } else {
        fs::remove_file(probe)
    };
    result.and(cleanup)
}

fn commit_with(
    staging_path: &Path,
    output_path: &Path,
    overwrite: bool,
    move_exclusive: impl Fn(&Path, &Path) -> io::Result<()>,
    recycle: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let staged =
        fs::symlink_metadata(staging_path).map_err(|_| "处理器未生成临时输出文件".to_string())?;
    if !staged.is_file() && !staged.is_dir() {
        return Err("临时输出不是普通文件或目录，已停止写入".into());
    }
    let existing_meta = match fs::symlink_metadata(output_path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return move_exclusive(staging_path, output_path)
                .map_err(|e| format!("写入输出文件失败：{e}"));
        }
        Err(e) => return Err(format!("无法检查输出位置：{e}")),
    };

    if !overwrite {
        return Err("输出文件在处理期间已存在，未执行覆盖".into());
    }
    if existing_meta.is_dir() != staged.is_dir() {
        return Err("目标文件与目录类型不同，已保留现有内容".into());
    }
    check_move_support(output_path, staged.is_dir(), &move_exclusive)
        .map_err(|e| format!("无法安全写入输出位置，已保留原有内容：{e}"))?;

    // The probe can involve several round trips on a network volume.
    let current = fs::symlink_metadata(output_path)
        .map_err(|e| format!("无法重新确认输出位置，已停止覆盖：{e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if (current.dev(), current.ino()) != (existing_meta.dev(), existing_meta.ino()) {
            return Err("检查期间输出目标已更换，已停止覆盖".into());
        }
    }
    if current.file_type() != existing_meta.file_type()
        || current.len() != existing_meta.len()
        || current.modified().ok() != existing_meta.modified().ok()
    {
        return Err("检查期间输出目标发生变化，已停止覆盖".into());
    }
    if current.is_dir() && !is_replaceable_output_directory(output_path) {
        return Err("无法确认是 VVTools 输出目录，已保留现有内容".into());
    }

    recycle(output_path)
        .map_err(|e| format!("无法将已有输出移入回收站：{}（{e}）", output_path.display()))?;

    move_exclusive(staging_path, output_path).map_err(|e| {
        format!(
            "已有输出已移入回收站，但新文件写入失败：{}（{e}）",
            output_path.display()
        )
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::output_directory::mark_output_directory;

    fn write_item(path: &Path, is_dir: bool, bytes: &[u8]) {
        if is_dir {
            fs::create_dir(path).unwrap();
            fs::write(path.join("page.png"), bytes).unwrap();
            mark_output_directory(path).unwrap();
        } else {
            fs::write(path, bytes).unwrap();
        }
    }

    fn read_item(path: &Path, is_dir: bool) -> Vec<u8> {
        fs::read(if is_dir {
            path.join("page.png")
        } else {
            path.to_owned()
        })
        .unwrap()
    }

    #[test]
    fn unsupported_move_keeps_original_out_of_trash() {
        for is_dir in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let staged = dir.path().join("staged");
            let target = dir.path().join("target");
            let recycled = dir.path().join("recycled");
            write_item(&staged, is_dir, b"new");
            write_item(&target, is_dir, b"old");
            let err = commit_with(
                &staged,
                &target,
                true,
                |from, to| {
                    assert_eq!(from.parent(), target.parent());
                    assert_eq!(to.parent(), target.parent());
                    assert_eq!(from.is_dir(), is_dir);
                    Err(io::ErrorKind::Unsupported.into())
                },
                |path| fs::rename(path, &recycled).map_err(|e| e.to_string()),
            )
            .unwrap_err();
            assert!(
                !recycled.exists(),
                "old item was trashed before the failed move"
            );
            assert_eq!(read_item(&target, is_dir), b"old");
            assert_eq!(read_item(&staged, is_dir), b"new");
            assert!(err.contains("已保留"));
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn overwrite_checks_move_before_recycling_and_commits_afterwards() {
        for is_dir in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let staged = dir.path().join("staged");
            let target = dir.path().join("output");
            let recycled = dir.path().join("trash");
            write_item(&staged, is_dir, b"new");
            write_item(&target, is_dir, b"old");
            commit_with(
                &staged,
                &target,
                true,
                |from, to| {
                    assert_eq!(recycled.exists(), from == staged);
                    rename_exclusive(from, to)
                },
                |path| fs::rename(path, &recycled).map_err(|e| e.to_string()),
            )
            .unwrap();
            assert_eq!(read_item(&target, is_dir), b"new");
            assert_eq!(read_item(&recycled, is_dir), b"old");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn conflict_after_recycling_cannot_clobber_a_new_file() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged");
        let target = dir.path().join("target");
        let recycled = dir.path().join("trash");
        fs::write(&staged, b"new").unwrap();
        fs::write(&target, b"old").unwrap();
        let result = commit_with(&staged, &target, true, rename_exclusive, |path| {
            fs::rename(path, &recycled).unwrap();
            fs::write(path, b"unrelated").unwrap();
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"unrelated");
        assert_eq!(fs::read(&recycled).unwrap(), b"old");
        assert_eq!(fs::read(&staged).unwrap(), b"new");
    }

    #[test]
    fn changed_target_during_probe_is_not_recycled() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged");
        let target = dir.path().join("target");
        fs::write(&staged, b"new").unwrap();
        fs::write(&target, b"old").unwrap();
        let result = commit_with(
            &staged,
            &target,
            true,
            |from, to| {
                fs::write(&target, b"unrelated")?;
                rename_exclusive(from, to)
            },
            |_| panic!("changed target must not be trashed"),
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"unrelated");
        assert_eq!(fs::read(&staged).unwrap(), b"new");
    }
}
