use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskKind {
    Image,
    Video,
    Sprite,
    Audio,
    Pdf,
    Font,
}

impl TaskKind {
    pub const ALL: [TaskKind; 6] = [
        TaskKind::Image,
        TaskKind::Video,
        TaskKind::Sprite,
        TaskKind::Audio,
        TaskKind::Pdf,
        TaskKind::Font,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TaskStatus {
    Pending,
    Processing,
    Completed,
    Skipped,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeMode {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConcurrencyMode {
    Auto,
    Custom,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskConcurrencyLimits {
    pub image: usize,
    pub video: usize,
    pub sprite: usize,
    pub audio: usize,
    pub pdf: usize,
    pub font: usize,
}

impl TaskConcurrencyLimits {
    pub fn get(&self, kind: TaskKind) -> usize {
        match kind {
            TaskKind::Image => self.image,
            TaskKind::Video => self.video,
            TaskKind::Sprite => self.sprite,
            TaskKind::Audio => self.audio,
            TaskKind::Pdf => self.pdf,
            TaskKind::Font => self.font,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConcurrencySettings {
    pub mode: ConcurrencyMode,
    pub custom: TaskConcurrencyLimits,
}

fn convert_operation() -> String {
    "convert".into()
}
fn default_animation_width() -> u32 {
    640
}
fn default_animation_fps() -> u32 {
    12
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoOptions {
    #[serde(default = "convert_operation")]
    pub operation: String,
    #[serde(default)]
    pub start_time_seconds: f64,
    #[serde(default)]
    pub end_time_seconds: f64,
    #[serde(default = "default_animation_width")]
    pub animation_width: u32,
    #[serde(default = "default_animation_fps")]
    pub animation_fps: u32,
    pub encoder_mode: String,
    pub quality: String,
    pub resolution: String,
    pub custom_resolution_height: u32,
    pub format: String,
    pub codec: String,
    pub rate_control: String,
    pub bitrate_mbps: f64,
    pub frame_rate: String,
    pub custom_frame_rate: f64,
    pub audio_mode: String,
    pub audio_bitrate_kbps: u32,
}

impl VideoOptions {
    pub fn copies_video(&self) -> bool {
        self.operation == "trim"
            || (self.operation == "convert"
                && self.codec == "source"
                && self.resolution == "source"
                && self.frame_rate == "source")
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpriteOptions {
    pub sampling_mode: String,
    pub interval_seconds: f64,
    pub frame_count: u32,
    pub frame_step: u32,
    pub start_time_seconds: f64,
    pub end_time_seconds: f64,
    pub frame_width: u32,
    pub columns: u32,
    pub export_mode: String,
    pub frames_per_sheet: u32,
    pub padding: u32,
    pub margin: u32,
    pub background_color: String,
    pub image_format: String,
    pub quality: u32,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SplitDirection {
    Columns,
    Rows,
    #[default]
    Grid,
}

fn default_split_count() -> u32 {
    3
}

fn default_tile_size() -> u32 {
    512
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageOptions {
    #[serde(default)]
    pub split_enabled: bool,
    #[serde(default)]
    pub split_by_pixels: bool,
    #[serde(default)]
    pub split_direction: SplitDirection,
    #[serde(default = "default_split_count")]
    pub split_columns: u32,
    #[serde(default = "default_split_count")]
    pub split_rows: u32,
    #[serde(default = "default_tile_size")]
    pub split_width: u32,
    #[serde(default = "default_tile_size")]
    pub split_height: u32,
    pub compression_mode: String,
    pub quality: u32,
    pub target_size_kb: u32,
    pub resize_mode: String,
    pub width: u32,
    pub height: u32,
    pub percentage: u32,
    pub allow_enlargement: bool,
    pub format: String,
    pub preserve_structure: bool,
    pub metadata_mode: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioOptions {
    pub format: String,
    pub bitrate_kbps: u32,
    pub channels: String,
    pub normalize_loudness: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdfOptions {
    #[serde(default)]
    pub page_range: String,
    pub operation: String,
    pub compression_mode: String,
    pub compression_dpi: u32,
    pub compression_quality: u32,
    pub image_format: String,
    pub dpi: u32,
    pub image_quality: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontInstance {
    pub name: String,
    pub axes: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FontOptions {
    pub operation: String,
    pub output_format: String,
    pub variable_instance_mode: String,
    pub subset_mode: String,
    pub subset_chinese_level: String,
    pub subset_include_latin: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subset_extra_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subset_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subset_text_file: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommonSettings {
    pub concurrency: ConcurrencySettings,
    pub close_behavior: String,
    pub output_mode: String,
    pub output_directory: String,
    pub output_name_template: String,
    pub output_conflict_policy: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSettings<T> {
    pub output_suffix: String,
    pub last_options: T,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameSettings {
    pub mode: String,
    pub base_mode: String,
    pub custom_name: String,
    pub prefix: String,
    pub suffix: String,
    pub find_text: String,
    pub replace_text: String,
    pub case_mode: String,
    pub sequence_enabled: bool,
    pub sequence_position: String,
    pub sequence_start: i64,
    pub sequence_step: i64,
    pub sequence_padding: i64,
    pub separator: String,
    pub date_source: String,
    pub date_position: String,
    pub date_format: String,
    pub sort_field: String,
    pub sort_direction: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopQuickAction {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub options: ImageOptions,
    pub output_mode: String,
    pub output_directory: String,
    pub output_suffix: String,
    pub output_conflict_policy: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopSettings {
    pub context_menu_enabled: bool,
    pub notify_on_complete: bool,
    pub reveal_on_complete: bool,
    pub actions: Vec<DesktopQuickAction>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedImagePreset {
    pub id: String,
    pub name: String,
    pub options: ImageOptions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    #[serde(default)]
    pub image_presets: Vec<SavedImagePreset>,
    pub desktop: DesktopSettings,
    pub common: CommonSettings,
    pub image: WorkspaceSettings<ImageOptions>,
    pub video: WorkspaceSettings<VideoOptions>,
    pub sprite: WorkspaceSettings<SpriteOptions>,
    pub audio: WorkspaceSettings<AudioOptions>,
    pub pdf: WorkspaceSettings<PdfOptions>,
    pub font: WorkspaceSettings<FontOptions>,
    pub rename: RenameSettings,
}
