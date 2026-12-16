use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;

use chrono::Utc;

use crate::types::{MediaTask, TaskCommand, TaskFailure};

pub struct TaskLogWriter {
    path: PathBuf,
    file: Option<File>,
    tail: String,
    write_error: String,
}

impl TaskLogWriter {
    pub fn path(&self) -> Option<String> {
        if self.write_error.is_empty() {
            Some(self.path.to_string_lossy().to_string())
        } else {
            None
        }
    }

    pub fn write_stderr(&mut self, text: &str) {
        if let Some(ref mut file) = self.file {
            if let Err(err) = file.write_all(text.as_bytes()) {
                self.write_error = format!("日志保存失败：{err}");
            }
        }
        self.tail.push_str(text);
        if self.tail.len() > 20_000 {
            let mut start = self.tail.len() - 20_000;
            while !self.tail.is_char_boundary(start) {
                start += 1;
            }
            self.tail.drain(..start);
        }
    }

    pub fn get_tail(&self) -> String {
        let mut parts = Vec::new();
        let trimmed = self.tail.trim();
        if !trimmed.is_empty() {
            parts.push(trimmed.to_string());
        }
        if !self.write_error.is_empty() {
            parts.push(self.write_error.clone());
        }
        parts.join("\n")
    }

    pub fn discard(mut self) {
        self.file.take();
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Debug, Clone)]
pub struct FailureLogService {
    directory: PathBuf,
}

impl FailureLogService {
    pub fn new(user_data_dir: PathBuf) -> Self {
        let directory = user_data_dir.join("logs").join("tasks");
        let _ = fs::create_dir_all(&directory);
        Self { directory }
    }

    pub fn create(&self, task: &MediaTask, command: &TaskCommand) -> TaskLogWriter {
        let _ = fs::create_dir_all(&self.directory);
        let path = self.directory.join(format!("{}.log", task.id));
        let mut write_error = String::new();
        let mut file = match File::create(&path) {
            Ok(f) => Some(f),
            Err(err) => {
                write_error = format!("日志保存失败：{err}");
                None
            }
        };
        if let Some(ref mut f) = file {
            let header = format!(
                "时间: {}\n源文件: {}\n输出文件: {}\n命令: {}\n\n错误日志:\n",
                Utc::now().to_rfc3339(),
                task.source_path,
                task.output_path,
                command.display
            );
            if let Err(err) = f.write_all(header.as_bytes()) {
                write_error = format!("日志保存失败：{err}");
            }
        }
        TaskLogWriter {
            path,
            file,
            tail: String::new(),
            write_error,
        }
    }

    pub fn write_failure(&self, task: &MediaTask, failure: &mut TaskFailure) -> Option<String> {
        if let Some(ref existing) = failure.log_path {
            return Some(existing.clone());
        }
        let path = self.directory.join(format!("{}.log", task.id));
        let mut lines = vec![
            format!("时间: {}", Utc::now().to_rfc3339()),
            format!("源文件: {}", task.source_path),
            format!("输出文件: {}", task.output_path),
            format!("错误: {}", failure.message),
        ];
        if let Some(ref cmd) = failure.command {
            lines.push(format!("命令: {}", cmd.display));
        }
        if let Some(ref tail) = failure.stderr_tail {
            if !tail.is_empty() {
                lines.push(format!("\n错误日志:\n{tail}"));
            }
        }
        if let Err(err) = fs::create_dir_all(&self.directory)
            .and_then(|_| fs::write(&path, lines.join("\n")))
        {
            let err_msg = format!("日志保存失败：{err}");
            failure.stderr_tail = Some(match failure.stderr_tail.take() {
                Some(prev) if !prev.is_empty() => format!("{prev}\n{err_msg}"),
                _ => err_msg,
            });
            return None;
        }
        Some(path.to_string_lossy().to_string())
    }
}
