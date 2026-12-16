use std::thread;

use serde_json::Value;

use crate::constants::default_concurrency_settings;
use crate::types::{ConcurrencyMode, ConcurrencySettings, TaskConcurrencyLimits};

pub const MAX_CONCURRENCY: TaskConcurrencyLimits = TaskConcurrencyLimits {
    image: 16,
    video: 2,
    sprite: 2,
    audio: 4,
    pdf: 2,
    font: 4,
};

pub fn available_parallelism_count() -> usize {
    thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .max(1)
}

pub fn is_valid_limits(limits: &TaskConcurrencyLimits) -> bool {
    limits.image >= 1
        && limits.image <= MAX_CONCURRENCY.image
        && limits.video >= 1
        && limits.video <= MAX_CONCURRENCY.video
        && limits.sprite >= 1
        && limits.sprite <= MAX_CONCURRENCY.sprite
        && limits.audio >= 1
        && limits.audio <= MAX_CONCURRENCY.audio
        && limits.pdf >= 1
        && limits.pdf <= MAX_CONCURRENCY.pdf
        && limits.font >= 1
        && limits.font <= MAX_CONCURRENCY.font
}

pub fn normalize_concurrency_settings(
    value: Option<&Value>,
    fallback: &ConcurrencySettings,
) -> ConcurrencySettings {
    let Some(val) = value else {
        return fallback.clone();
    };
    if let Some(num) = val.as_u64() {
        let legacy = (num as usize).clamp(1, 4);
        return ConcurrencySettings {
            mode: ConcurrencyMode::Custom,
            custom: TaskConcurrencyLimits {
                image: legacy,
                video: legacy.min(MAX_CONCURRENCY.video),
                sprite: legacy.min(MAX_CONCURRENCY.sprite),
                audio: legacy,
                pdf: legacy.min(MAX_CONCURRENCY.pdf),
                font: 1,
            },
        };
    }
    if let Ok(parsed) = serde_json::from_value::<ConcurrencySettings>(val.clone()) {
        if is_valid_limits(&parsed.custom) {
            return parsed;
        }
    }
    if let Some(obj) = val.as_object() {
        let mode = match obj.get("mode").and_then(|v| v.as_str()) {
            Some("auto") => Some(ConcurrencyMode::Auto),
            Some("custom") => Some(ConcurrencyMode::Custom),
            _ => None,
        };
        if let (Some(mode), Some(custom_obj)) = (mode, obj.get("custom").and_then(|v| v.as_object()))
        {
            let mut merged = serde_json::to_value(&fallback.custom).unwrap_or(Value::Null);
            if let Some(m) = merged.as_object_mut() {
                for (k, v) in custom_obj {
                    m.insert(k.clone(), v.clone());
                }
            }
            if let Ok(custom) = serde_json::from_value::<TaskConcurrencyLimits>(merged) {
                if is_valid_limits(&custom) {
                    return ConcurrencySettings { mode, custom };
                }
            }
        }
    }
    fallback.clone()
}

pub fn resolve_task_concurrency(
    settings: &ConcurrencySettings,
    parallelism: usize,
) -> TaskConcurrencyLimits {
    if settings.mode == ConcurrencyMode::Custom {
        return settings.custom.clone();
    }
    let processors = parallelism.max(1);
    TaskConcurrencyLimits {
        image: processors.min(16),
        video: if processors >= 8 { 2 } else { 1 },
        sprite: 1,
        audio: (processors / 4).clamp(1, 2),
        pdf: if processors >= 8 { 2 } else { 1 },
        font: processors.div_ceil(4).clamp(1, 4),
    }
}

pub fn default_or_normalized(value: Option<&Value>) -> ConcurrencySettings {
    normalize_concurrency_settings(value, &default_concurrency_settings())
}
