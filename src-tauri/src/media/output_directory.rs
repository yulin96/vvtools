use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use sha2::{Digest, Sha256};

pub const OUTPUT_DIRECTORY_MARKER: &str = ".vvtools-output";

fn directory_signature(directory: &Path) -> Result<String, std::io::Error> {
    let mut names = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().to_string();
        if name == OUTPUT_DIRECTORY_MARKER {
            continue;
        }
        let ft = entry.file_type()?;
        if ft.is_file() && name == ".DS_Store" {
            continue;
        }
        if ft.is_file() {
            names.push(name);
        } else {
            names.push(format!("/{name}"));
        }
    }
    names.sort();
    let serialized = serde_json::to_string(&names).unwrap_or_else(|_| "[]".into());
    let mut hasher = Sha256::new();
    hasher.update(serialized.as_bytes());
    Ok(format!("VVTools/1 {}", hex::encode(hasher.finalize())))
}

pub fn mark_output_directory(directory: &Path) -> Result<(), String> {
    let sig = directory_signature(directory).map_err(|e| format!("无法生成输出目录标记：{e}"))?;
    let marker = directory.join(OUTPUT_DIRECTORY_MARKER);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&marker)
        .map_err(|e| format!("写入输出目录标记失败：{e}"))?;
    file.write_all(sig.as_bytes())
        .map_err(|e| format!("写入输出目录标记失败：{e}"))?;
    Ok(())
}

pub fn is_replaceable_output_directory(directory: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(directory) else {
        return false;
    };
    if !meta.is_dir() {
        return false;
    }
    let marker = directory.join(OUTPUT_DIRECTORY_MARKER);
    let Ok(marker_meta) = fs::symlink_metadata(&marker) else {
        return false;
    };
    if !marker_meta.is_file() || marker_meta.len() != ("VVTools/1 ".len() + 64) as u64 {
        return false;
    }
    let Ok(content) = fs::read_to_string(&marker) else {
        return false;
    };
    let Ok(expected) = directory_signature(directory) else {
        return false;
    };
    content == expected
}
