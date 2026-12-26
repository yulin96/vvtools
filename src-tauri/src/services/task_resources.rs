use sysinfo::System;

use crate::media::raster;
use crate::services::task_concurrency::available_parallelism_count;
use crate::types::{ImageOptions, MediaTask, TaskKind, VideoOptions};

const MIB: u64 = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskResourceBudget {
    pub cpu: usize,
    pub memory_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskResources {
    pub cpu: usize,
    pub memory_bytes: u64,
    pub threads: usize,
}

pub fn device_task_budget() -> TaskResourceBudget {
    let mut sys = System::new();
    sys.refresh_memory();
    device_task_budget_from(available_parallelism_count(), sys.total_memory())
}

pub fn device_task_budget_from(processors: usize, total_memory: u64) -> TaskResourceBudget {
    TaskResourceBudget {
        cpu: ((processors as f64) * 0.8).floor().max(1.0) as usize,
        memory_bytes: ((total_memory as f64) * 0.25)
            .floor()
            .max((256 * MIB) as f64) as u64,
    }
}

pub fn task_resources(
    task: &MediaTask,
    budget: TaskResourceBudget,
    parallel_jobs: usize,
    available_cpu: usize,
) -> TaskResources {
    let mut threads = (available_cpu / parallel_jobs.max(1)).max(1);
    let mut cpu = threads;
    let output_pixels =
        (task.source_width.unwrap_or(0) as u64) * (task.source_height.unwrap_or(0) as u64);
    let input_pixels = (task.input_width.or(task.source_width).unwrap_or(0) as u64)
        * (task.input_height.or(task.source_height).unwrap_or(0) as u64);
    let mut memory_bytes = 64 * MIB;

    match task.kind {
        TaskKind::Image => {
            memory_bytes = raster::image_bytes(task.source_size, input_pixels, output_pixels);
            if let Ok(opts) = serde_json::from_value::<ImageOptions>(task.options.clone()) {
                if opts.format == "avif" {
                    cpu = cpu.max(4);
                }
            }
        }
        TaskKind::Video => {
            let copies_video = serde_json::from_value::<VideoOptions>(task.options.clone())
                .map(|o| o.copies_video())
                .unwrap_or(false);
            if copies_video {
                threads = 1;
                cpu = 1;
            } else {
                memory_bytes += input_pixels * 64 + output_pixels * 8;
            }
        }
        TaskKind::Sprite => {
            memory_bytes += input_pixels * 64 + output_pixels * 12;
        }
        TaskKind::Pdf => {
            threads = threads.min(2);
            cpu = threads;
            // The first page can be smaller than later pages. Compression
            // dimensions are in points, not pixels, so use the preflight peak.
            let pixels = task.max_raster_pixels.unwrap_or_else(|| {
                if task.options["operation"] == "toImage" {
                    output_pixels
                } else {
                    0
                }
            });
            let pdf_overhead = (256 * MIB).saturating_add(task.source_size.saturating_mul(8));
            memory_bytes = pdf_overhead.max(raster::pdf_bytes(task.source_size, pixels, 0));
        }
        TaskKind::Font => {
            threads = 1;
            cpu = 1;
            memory_bytes += 128 * MIB + task.source_size * 12;
        }
        TaskKind::Audio => {
            threads = 1;
            cpu = 1;
        }
    }

    TaskResources {
        cpu: cpu.min(budget.cpu),
        threads,
        memory_bytes: memory_bytes.min(budget.memory_bytes),
    }
}
