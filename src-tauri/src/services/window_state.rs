use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowBounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowState {
    pub bounds: WindowBounds,
    pub maximized: bool,
}

fn intersection_area(a: WindowBounds, b: WindowBounds) -> i64 {
    let left = a.x.max(b.x) as i64;
    let right = (a.x as i64 + a.width as i64).min(b.x as i64 + b.width as i64);
    let top = a.y.max(b.y) as i64;
    let bottom = (a.y as i64 + a.height as i64).min(b.y as i64 + b.height as i64);
    (right - left).max(0) * (bottom - top).max(0)
}

pub fn restore_window_bounds(
    stored: Option<WindowBounds>,
    work_areas: &[WindowBounds],
    primary: WindowBounds,
    min_width: u32,
    min_height: u32,
) -> Option<WindowBounds> {
    let stored = stored?;
    if stored.width == 0 || stored.height == 0 {
        return None;
    }
    let best = work_areas
        .iter()
        .copied()
        .map(|area| (area, intersection_area(stored, area)))
        .max_by_key(|(_, overlap)| *overlap);

    let (work_area, has_visible) = match best {
        Some((area, overlap)) if overlap > 0 => (area, true),
        _ => (primary, false),
    };

    let width = stored.width.max(min_width).min(work_area.width.max(1));
    let height = stored.height.max(min_height).min(work_area.height.max(1));

    if !has_visible {
        return Some(WindowBounds {
            x: work_area.x + ((work_area.width as i32 - width as i32) / 2),
            y: work_area.y + ((work_area.height as i32 - height as i32) / 2),
            width,
            height,
        });
    }

    let max_x = work_area.x + (work_area.width as i32 - width as i32).max(0);
    let max_y = work_area.y + (work_area.height as i32 - height as i32).max(0);
    Some(WindowBounds {
        x: stored.x.clamp(work_area.x, max_x),
        y: stored.y.clamp(work_area.y, max_y),
        width,
        height,
    })
}

pub struct WindowStateStore {
    path: PathBuf,
}

impl WindowStateStore {
    pub fn new(user_data_dir: &Path) -> Self {
        Self {
            path: user_data_dir.join("window-state.json"),
        }
    }

    pub fn load(&self) -> Option<WindowState> {
        let content = fs::read_to_string(&self.path).ok()?;
        let state: WindowState = serde_json::from_str(&content).ok()?;
        if state.bounds.width == 0 || state.bounds.height == 0 {
            return None;
        }
        Some(state)
    }

    pub fn save(&self, state: WindowState) {
        if let Some(parent) = self.path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let tmp = PathBuf::from(format!("{}.tmp", self.path.to_string_lossy()));
        if let Ok(json) = serde_json::to_string_pretty(&state) {
            if fs::write(&tmp, json).is_ok() {
                if fs::rename(&tmp, &self.path).is_err() {
                    let _ = fs::remove_file(&tmp);
                }
            }
        }
    }
}
