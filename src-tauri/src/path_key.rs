use std::path::{Component, Path, PathBuf};

pub fn current_platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "darwin"
    } else if cfg!(target_os = "windows") {
        "win32"
    } else {
        "linux"
    }
}

pub fn normalize_lexical(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    normalized.push(component.as_os_str());
                }
            }
            _ => normalized.push(component.as_os_str()),
        }
    }
    normalized
}

pub fn path_key_for_platform(path: &str, platform: &str) -> String {
    let resolved = if Path::new(path).is_absolute() {
        normalize_lexical(Path::new(path))
    } else if let Ok(cwd) = std::env::current_dir() {
        normalize_lexical(&cwd.join(path))
    } else {
        normalize_lexical(Path::new(path))
    };
    let text = resolved.to_string_lossy().to_string();
    if platform == "linux" {
        text
    } else {
        text.to_lowercase()
    }
}

pub fn path_key(path: &str) -> String {
    path_key_for_platform(path, current_platform())
}
