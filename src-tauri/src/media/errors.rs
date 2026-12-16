use thiserror::Error;

use crate::types::{TaskCommand, TaskFailure};

#[derive(Debug, Error)]
pub enum MediaError {
    #[error("任务已取消")]
    Cancelled,
    #[error("{message}")]
    Skipped {
        message: String,
        output_size: Option<u64>,
    },
    #[error("{message}")]
    Process {
        message: String,
        exit_code: Option<i32>,
        command: Option<TaskCommand>,
        stderr_tail: Option<String>,
        log_path: Option<String>,
    },
}

impl MediaError {
    pub fn process(message: impl Into<String>) -> Self {
        Self::Process {
            message: message.into(),
            exit_code: None,
            command: None,
            stderr_tail: None,
            log_path: None,
        }
    }

    pub fn into_task_failure(self) -> TaskFailure {
        match self {
            MediaError::Process {
                message,
                exit_code,
                command,
                stderr_tail,
                log_path,
            } => TaskFailure {
                message,
                exit_code,
                command,
                stderr_tail,
                log_path,
            },
            other => TaskFailure {
                message: other.to_string(),
                exit_code: None,
                command: None,
                stderr_tail: None,
                log_path: None,
            },
        }
    }
}

pub fn create_task_command(executable: impl Into<String>, args: Vec<String>) -> TaskCommand {
    let executable = executable.into();
    let display = std::iter::once(quote_arg(&executable))
        .chain(args.iter().map(|a| quote_arg(a)))
        .collect::<Vec<_>>()
        .join(" ");
    TaskCommand {
        executable,
        args,
        display,
    }
}

fn quote_arg(arg: &str) -> String {
    if arg.is_empty() || arg.chars().any(|c| c.is_whitespace() || c == '"') {
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        arg.to_string()
    }
}
