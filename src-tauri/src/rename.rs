use std::io;
use std::path::Path;

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub(crate) fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        Ok(()) => Ok(()),
        Err(error) => fallback_move(from, to, error.into()),
    }
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
fn unsupported(error: &io::Error) -> bool {
    use rustix::io::Errno;
    error.kind() == io::ErrorKind::Unsupported
        || [Errno::NOTSUP, Errno::OPNOTSUPP, Errno::NOSYS, Errno::INVAL]
            .iter()
            .any(|code| Some(code.raw_os_error()) == error.raw_os_error())
}

// A normal rename after checking the destination can still replace an unrelated
// file. Linking creates the new name exclusively and preserves the same inode.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn fallback_move(from: &Path, to: &Path, error: io::Error) -> io::Result<()> {
    use std::fs;
    use std::os::unix::fs::MetadataExt;
    if !unsupported(&error) {
        return Err(error);
    }
    let source = fs::symlink_metadata(from)?;
    if !source.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "当前文件系统不支持安全移动此类项目，请更换磁盘",
        ));
    }
    fs::hard_link(from, to).map_err(|e| {
        if unsupported(&e) {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "当前文件系统不支持排他重命名或硬链接，请更换磁盘",
            )
        } else {
            e
        }
    })?;
    let same_file = |path: &Path| {
        fs::symlink_metadata(path).is_ok_and(|m| (m.dev(), m.ino()) == (source.dev(), source.ino()))
    };
    if !same_file(to) || !same_file(from) {
        return Err(io::Error::other(
            "移动期间文件已变化，请检查源文件和目标文件",
        ));
    }
    if let Err(err) = fs::remove_file(from) {
        if same_file(to)
            && let Err(cleanup) = fs::remove_file(to)
        {
            return Err(io::Error::other(format!(
                "移除原名称失败：{err}，未能清理硬链接 {}：{cleanup}",
                to.display()
            )));
        }
        return Err(err);
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn rename_exclusive(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;

    let wide = |path: &Path| -> io::Result<Vec<u16>> {
        let mut text: Vec<_> = path.as_os_str().encode_wide().collect();
        if text.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        text.push(0);
        Ok(text)
    };
    let from = wide(from)?;
    let to = wide(to)?;
    // SAFETY: both buffers are NUL-terminated and live through the call.
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn refuses_occupied_files_and_empty_directories() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source");
        let target = dir.path().join("target");
        fs::write(&source, b"new").unwrap();
        fs::write(&target, b"old").unwrap();
        assert!(rename_exclusive(&source, &target).is_err());
        assert_eq!(fs::read(&source).unwrap(), b"new");
        assert_eq!(fs::read(&target).unwrap(), b"old");
        let one = dir.path().join("one");
        let two = dir.path().join("two");
        fs::create_dir(&one).unwrap();
        fs::create_dir(&two).unwrap();
        assert!(rename_exclusive(&one, &two).is_err());
        assert!(one.is_dir() && two.is_dir());
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod fallback_tests {
    use super::*;
    use rustix::io::Errno;
    use std::fs;
    use std::os::unix::fs::{MetadataExt, symlink};

    #[test]
    fn unsupported_flags_move_regular_files_by_linking() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        let to = dir.path().join("to");
        for code in [Errno::NOTSUP, Errno::OPNOTSUPP, Errno::INVAL, Errno::NOSYS] {
            fs::write(&from, b"original").unwrap();
            let inode = fs::metadata(&from).unwrap().ino();
            fallback_move(&from, &to, code.into()).unwrap();
            assert!(!from.exists());
            assert_eq!(fs::metadata(&to).unwrap().ino(), inode);
            assert_eq!(fs::read(&to).unwrap(), b"original");
            fs::remove_file(&to).unwrap();
        }
    }

    #[test]
    fn fallback_never_replaces_files_or_dangling_links_or_retries_other_errors() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from");
        let to = dir.path().join("to");
        fs::write(&from, b"source").unwrap();
        for code in [Errno::EXIST, Errno::ACCESS, Errno::IO] {
            let err = fallback_move(&from, &to, code.into()).unwrap_err();
            assert_eq!(err.raw_os_error(), Some(code.raw_os_error()));
            assert!(!to.exists());
        }
        fs::write(&to, b"unrelated").unwrap();
        assert_eq!(
            fallback_move(&from, &to, Errno::NOSYS.into())
                .unwrap_err()
                .kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&to).unwrap(), b"unrelated");
        fs::remove_file(&to).unwrap();
        symlink(dir.path().join("missing"), &to).unwrap();
        assert!(fallback_move(&from, &to, Errno::INVAL.into()).is_err());
        assert!(to.is_symlink());
        assert_eq!(fs::read(&from).unwrap(), b"source");
    }
}
