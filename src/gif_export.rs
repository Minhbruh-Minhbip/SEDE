//! Spine Image & Video Export engine: software triangle rasterizer (bilinear/nearest,
//! premultiplied Normal/Additive/Multiply/Screen blending, SSAA, bone/other overlays),
//! GIF89a + LZW encoder, and integrated PNG, APNG, layered PSD, JPEG, AVI, MOV, and MP4 output.

use crate::atlas_io::AtlasVersion;
use crate::loader::SpineAsset;
use crate::media_export::{self, AviEncoding, MovEncoding, Mp4Encoding, PsdLayer};
use crate::model::{AnimationState, BoneInfo, RenderBatch, Skeleton};
use crate::texture_packer::{self, SourceSprite, TexturePackSettings};
use crate::vfs as fs;
use image::RgbaImage;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub const MIN_GIF_FPS: u32 = 24;
pub const MAX_GIF_FPS: u32 = 90;
pub const DEFAULT_GIF_FPS: u32 = 50;
pub const MIN_MEDIA_FPS: u32 = 1;
pub const MAX_MEDIA_FPS: u32 = 120;
pub const DEFAULT_MEDIA_FPS: u32 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaExportFormat {
    Gif,
    Png,
    Apng,
    Psd,
    Jpeg,
    Avi,
    Mov,
    Mp4,
}

impl MediaExportFormat {
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "png" => Self::Png,
            "apng" => Self::Apng,
            "psd" => Self::Psd,
            "jpeg" | "jpg" => Self::Jpeg,
            "avi" => Self::Avi,
            "mov" | "quicktime" => Self::Mov,
            "mp4" | "h264" => Self::Mp4,
            _ => Self::Gif,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Gif => "GIF",
            Self::Png => "PNG",
            Self::Apng => "APNG",
            Self::Psd => "PSD",
            Self::Jpeg => "JPEG",
            Self::Avi => "AVI",
            Self::Mov => "MOV",
            Self::Mp4 => "MP4",
        }
    }

    pub fn default_extension(self) -> &'static str {
        match self {
            Self::Gif => "gif",
            Self::Png => "png",
            Self::Apng => "apng",
            Self::Psd => "psd",
            Self::Jpeg => "jpg",
            Self::Avi => "avi",
            Self::Mov => "mov",
            Self::Mp4 => "mp4",
        }
    }

    pub fn matches_extension(self, ext: &str) -> bool {
        match self {
            Self::Gif => ext.eq_ignore_ascii_case("gif"),
            Self::Png => ext.eq_ignore_ascii_case("png"),
            Self::Apng => ext.eq_ignore_ascii_case("apng") || ext.eq_ignore_ascii_case("png"),
            Self::Psd => ext.eq_ignore_ascii_case("psd"),
            Self::Jpeg => ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg"),
            Self::Avi => ext.eq_ignore_ascii_case("avi"),
            Self::Mov => ext.eq_ignore_ascii_case("mov"),
            Self::Mp4 => ext.eq_ignore_ascii_case("mp4"),
        }
    }

    pub fn is_sequence(self) -> bool {
        matches!(self, Self::Png | Self::Psd | Self::Jpeg)
    }

    pub fn fps_bounds(self) -> (u32, u32) {
        match self {
            Self::Gif => (MIN_GIF_FPS, MAX_GIF_FPS),
            _ => (MIN_MEDIA_FPS, MAX_MEDIA_FPS),
        }
    }

    pub fn supports_transparency(self, video_encoding: &str) -> bool {
        match self {
            Self::Gif | Self::Png | Self::Apng | Self::Psd => true,
            Self::Jpeg | Self::Mp4 => false,
            Self::Avi | Self::Mov => {
                !video_encoding.eq_ignore_ascii_case("jpeg")
                    && !video_encoding.eq_ignore_ascii_case("jpg")
                    && !video_encoding.eq_ignore_ascii_case("mjpeg")
            }
        }
    }
}

fn default_export_format() -> String {
    "gif".to_owned()
}
fn default_compression() -> u32 {
    6
}
fn default_media_quality() -> u32 {
    90
}
fn default_video_encoding() -> String {
    String::new()
}

fn default_animations_mode() -> String {
    "current".to_owned()
}
fn default_skins_mode() -> String {
    "current".to_owned()
}
fn default_output_type() -> String {
    "single_file".to_owned()
}
fn default_repeat() -> u32 {
    1
}
fn default_true() -> bool {
    true
}
fn default_aa() -> u32 {
    1
}
fn default_size_mode() -> String {
    "scale".to_owned()
}
fn default_size_value() -> f32 {
    100.0
}
fn default_colors() -> u32 {
    256
}
fn default_color_dither() -> u32 {
    50
}
fn default_alpha_threshold() -> u32 {
    8
}
fn default_alpha_dither() -> u32 {
    40
}
fn default_bg_color() -> String {
    "#19e09b".to_owned()
}
fn default_quality() -> u32 {
    10
}
fn default_fps() -> u32 {
    DEFAULT_GIF_FPS
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GifExportOptions {
    pub input: String,
    #[serde(default)]
    pub atlas: Option<String>,
    #[serde(default = "default_animations_mode", alias = "animations_mode")]
    pub animations_mode: String,
    #[serde(default, alias = "animation_name")]
    pub animation_name: Option<String>,
    #[serde(default, alias = "current_animation")]
    pub current_animation: Option<String>,
    #[serde(default = "default_skins_mode", alias = "skins_mode")]
    pub skins_mode: String,
    #[serde(default, alias = "skin_name")]
    pub skin_name: Option<String>,
    #[serde(default, alias = "current_skins")]
    pub current_skins: Vec<String>,
    #[serde(default = "default_output_type", alias = "output_type")]
    pub output_type: String,
    #[serde(default, alias = "output_path")]
    pub output_path: String,
    #[serde(default = "default_repeat", alias = "animation_repeat")]
    pub animation_repeat: u32,
    #[serde(default, alias = "pause_after")]
    pub pause_after: f32,
    #[serde(default, alias = "render_bones")]
    pub render_bones: bool,
    #[serde(default = "default_true", alias = "render_images")]
    pub render_images: bool,
    #[serde(default, alias = "render_others")]
    pub render_others: bool,
    #[serde(default = "default_true", alias = "linear_filtering")]
    pub linear_filtering: bool,
    #[serde(default = "default_aa", alias = "multisample_aa")]
    pub multisample_aa: u32,
    #[serde(default, alias = "crop_enabled")]
    pub crop_enabled: bool,
    #[serde(default, alias = "crop_x")]
    pub crop_x: f32,
    #[serde(default, alias = "crop_y")]
    pub crop_y: f32,
    #[serde(default, alias = "crop_width")]
    pub crop_width: f32,
    #[serde(default, alias = "crop_height")]
    pub crop_height: f32,
    #[serde(default = "default_size_mode", alias = "size_mode")]
    pub size_mode: String,
    #[serde(default = "default_size_value", alias = "size_value")]
    pub size_value: f32,
    #[serde(default, alias = "range_enabled")]
    pub range_enabled: bool,
    #[serde(default, alias = "range_start")]
    pub range_start: u32,
    #[serde(default, alias = "range_end")]
    pub range_end: u32,
    #[serde(default = "default_colors")]
    pub colors: u32,
    #[serde(default = "default_color_dither", alias = "color_dither")]
    pub color_dither: u32,
    #[serde(default = "default_alpha_threshold", alias = "alpha_threshold")]
    pub alpha_threshold: u32,
    #[serde(default = "default_alpha_dither", alias = "alpha_dither")]
    pub alpha_dither: u32,
    #[serde(default, alias = "transparent_bg")]
    pub transparent_bg: bool,
    #[serde(default = "default_bg_color", alias = "background_color")]
    pub background_color: String,
    #[serde(default = "default_quality")]
    pub quality: u32,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default = "default_true")]
    pub forever: bool,
    #[serde(default, alias = "include_last_frame")]
    pub include_last_frame: bool,
    #[serde(default, alias = "open_after_export")]
    pub open_after_export: bool,
    /// Target format: `"gif"`, `"png"`, `"apng"`, `"psd"`, `"jpeg"`, `"avi"`, `"mov"`, `"mp4"`.
    #[serde(default = "default_export_format", alias = "export_format")]
    pub export_format: String,
    /// Lossless compression level (0..=9) for PNG, APNG, AVI-PNG, MOV-PNG.
    #[serde(default = "default_compression")]
    pub compression: u32,
    /// Lossy quality (1..=100) for JPEG, AVI-JPEG, MOV-JPEG, MP4.
    #[serde(default = "default_media_quality", alias = "media_quality")]
    pub media_quality: u32,
    /// Video codec selector: AVI/MOV -> `"png"`, `"jpeg"`, `"raw"`; MP4 -> `"h264"`, `"mjpeg"`.
    #[serde(default = "default_video_encoding", alias = "video_encoding")]
    pub video_encoding: String,
    /// For PSD export: export each visible Spine slot as an individual Photoshop layer.
    #[serde(default = "default_true", alias = "psd_layered")]
    pub psd_layered: bool,
    /// For PNG export: pack rendered frames into a Spine texture atlas (.atlas + pages).
    #[serde(default, alias = "pack_atlas")]
    pub pack_atlas: bool,
    /// Optional Texture Packer settings when `pack_atlas` is enabled for PNG export.
    #[serde(default, alias = "pack_settings")]
    pub pack_settings: Option<TexturePackSettings>,
}

impl Default for GifExportOptions {
    fn default() -> Self {
        Self {
            input: String::new(),
            atlas: None,
            animations_mode: default_animations_mode(),
            animation_name: None,
            current_animation: None,
            skins_mode: default_skins_mode(),
            skin_name: None,
            current_skins: Vec::new(),
            output_type: default_output_type(),
            output_path: String::new(),
            animation_repeat: default_repeat(),
            pause_after: 0.0,
            render_bones: false,
            render_images: true,
            render_others: false,
            linear_filtering: true,
            multisample_aa: default_aa(),
            crop_enabled: false,
            crop_x: 0.0,
            crop_y: 0.0,
            crop_width: 0.0,
            crop_height: 0.0,
            size_mode: default_size_mode(),
            size_value: default_size_value(),
            range_enabled: false,
            range_start: 0,
            range_end: 0,
            colors: default_colors(),
            color_dither: default_color_dither(),
            alpha_threshold: default_alpha_threshold(),
            alpha_dither: default_alpha_dither(),
            transparent_bg: false,
            background_color: default_bg_color(),
            quality: default_quality(),
            fps: default_fps(),
            forever: true,
            include_last_frame: false,
            open_after_export: false,
            export_format: default_export_format(),
            compression: default_compression(),
            media_quality: default_media_quality(),
            video_encoding: default_video_encoding(),
            psd_layered: true,
            pack_atlas: false,
            pack_settings: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GifBoundsInfo {
    pub min_x: f32,
    pub min_y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GifPreviewFrame {
    pub frame_index: u32,
    pub time: f32,
    pub delay_cs: u16,
    pub batches: Vec<RenderBatch>,
    pub bones: Vec<BoneInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GifPreviewInit {
    pub animation: String,
    pub skin: String,
    pub fps: u32,
    pub duration: f32,
    pub total_frames: u32,
    pub start_frame: u32,
    pub end_frame: u32,
    pub auto_bounds: GifBoundsInfo,
    pub output_width: u32,
    pub output_height: u32,
    pub estimated_bytes: u64,
    pub bytes_per_pixel: f64,
    pub frame: GifPreviewFrame,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GifExportProgress {
    pub job_id: u64,
    pub status: String,
    pub label: String,
    pub current: u32,
    pub total: u32,
    pub percent: u32,
    pub files: Vec<String>,
    pub warnings: Vec<String>,
    pub open_target: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct GifExportOutcome {
    pub files: Vec<String>,
    pub warnings: Vec<String>,
    pub open_target: Option<PathBuf>,
}

const CANCELLED_SENTINEL: &str = "__GIF_EXPORT_CANCELLED__";

struct LoadedTexture {
    width: u32,
    height: u32,
    /// Straight RGBA8 pixels.
    rgba: Vec<u8>,
}

impl LoadedTexture {
    #[inline]
    fn sample_nearest(&self, u: f32, v: f32) -> [f32; 4] {
        let w = self.width as i32;
        let h = self.height as i32;
        let x = ((u * self.width as f32).floor() as i32).clamp(0, w - 1) as usize;
        let y = ((v * self.height as f32).floor() as i32).clamp(0, h - 1) as usize;
        let idx = (y * self.width as usize + x) * 4;
        [
            self.rgba[idx] as f32 * (1.0 / 255.0),
            self.rgba[idx + 1] as f32 * (1.0 / 255.0),
            self.rgba[idx + 2] as f32 * (1.0 / 255.0),
            self.rgba[idx + 3] as f32 * (1.0 / 255.0),
        ]
    }

    #[inline]
    fn sample_linear(&self, u: f32, v: f32) -> [f32; 4] {
        let wf = self.width as f32;
        let hf = self.height as f32;
        let fx = (u * wf - 0.5).clamp(0.0, (wf - 1.0).max(0.0));
        let fy = (v * hf - 0.5).clamp(0.0, (hf - 1.0).max(0.0));
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(self.width as usize - 1);
        let y1 = (y0 + 1).min(self.height as usize - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let itx = 1.0 - tx;
        let ity = 1.0 - ty;
        let w00 = itx * ity;
        let w10 = tx * ity;
        let w01 = itx * ty;
        let w11 = tx * ty;

        let stride = self.width as usize;
        let i00 = (y0 * stride + x0) * 4;
        let i10 = (y0 * stride + x1) * 4;
        let i01 = (y1 * stride + x0) * 4;
        let i11 = (y1 * stride + x1) * 4;

        let inv = 1.0 / 255.0;
        let r = (self.rgba[i00] as f32 * w00
            + self.rgba[i10] as f32 * w10
            + self.rgba[i01] as f32 * w01
            + self.rgba[i11] as f32 * w11)
            * inv;
        let g = (self.rgba[i00 + 1] as f32 * w00
            + self.rgba[i10 + 1] as f32 * w10
            + self.rgba[i01 + 1] as f32 * w01
            + self.rgba[i11 + 1] as f32 * w11)
            * inv;
        let b = (self.rgba[i00 + 2] as f32 * w00
            + self.rgba[i10 + 2] as f32 * w10
            + self.rgba[i01 + 2] as f32 * w01
            + self.rgba[i11 + 2] as f32 * w11)
            * inv;
        let a = (self.rgba[i00 + 3] as f32 * w00
            + self.rgba[i10 + 3] as f32 * w10
            + self.rgba[i01 + 3] as f32 * w01
            + self.rgba[i11 + 3] as f32 * w11)
            * inv;
        [r, g, b, a]
    }
}

#[derive(Clone)]
struct SkinSelection {
    label: String,
    skins: Vec<String>,
}

struct SampledStep {
    time: f32,
    batches: Vec<RenderBatch>,
    bones: Vec<BoneInfo>,
    delay_cs: u16,
}

struct GifPreviewCache {
    steps: Vec<SampledStep>,
}

static GIF_PREVIEW_CACHE: OnceLock<Mutex<Option<GifPreviewCache>>> = OnceLock::new();

fn gif_preview_cache() -> &'static Mutex<Option<GifPreviewCache>> {
    GIF_PREVIEW_CACHE.get_or_init(|| Mutex::new(None))
}

pub fn clear_gif_preview_cache() {
    if let Ok(mut guard) = gif_preview_cache().lock() {
        *guard = None;
    }
}

struct GifJobEntry {
    progress: GifExportProgress,
    cancel_flag: Arc<AtomicBool>,
    #[cfg(target_arch = "wasm32")]
    wasm_state: Option<WasmGifJobState>,
}

#[cfg(target_arch = "wasm32")]
struct WasmGifJobState {
    plan: GifExportPlan,
    next_task: usize,
    completed_sub: u64,
    written_files: Vec<String>,
}

struct GifJobRegistry {
    next_id: AtomicU64,
    jobs: Mutex<HashMap<u64, GifJobEntry>>,
}

static GIF_JOB_REGISTRY: OnceLock<GifJobRegistry> = OnceLock::new();

fn gif_job_registry() -> &'static GifJobRegistry {
    GIF_JOB_REGISTRY.get_or_init(|| GifJobRegistry {
        next_id: AtomicU64::new(1),
        jobs: Mutex::new(HashMap::new()),
    })
}

#[derive(Clone, Copy)]
struct WorldViewport {
    min_x: f32,
    min_y: f32,
    width: f32,
    height: f32,
}

fn sanitize_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches(['.', '_', ' ']);
    if trimmed.is_empty() {
        "export".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn parse_hex_rgb(hex: &str) -> [u8; 3] {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() >= 6 {
        let r = u8::from_str_radix(&clean[0..2], 16).unwrap_or(0x19);
        let g = u8::from_str_radix(&clean[2..4], 16).unwrap_or(0xe0);
        let b = u8::from_str_radix(&clean[4..6], 16).unwrap_or(0x9b);
        return [r, g, b];
    }
    if clean.len() == 3 {
        let r = u8::from_str_radix(&clean[0..1], 16).unwrap_or(1) * 17;
        let g = u8::from_str_radix(&clean[1..2], 16).unwrap_or(14) * 17;
        let b = u8::from_str_radix(&clean[2..3], 16).unwrap_or(9) * 17;
        return [r, g, b];
    }
    [0x19, 0xe0, 0x9b]
}

fn parse_bone_hex_rgba(hex: Option<&str>) -> [f32; 4] {
    let Some(raw) = hex else {
        return [0.61, 0.61, 0.61, 0.90];
    };
    let clean = raw.trim().trim_start_matches('#');
    if clean.len() >= 6 {
        let r = u8::from_str_radix(&clean[0..2], 16).unwrap_or(155) as f32 / 255.0;
        let g = u8::from_str_radix(&clean[2..4], 16).unwrap_or(155) as f32 / 255.0;
        let b = u8::from_str_radix(&clean[4..6], 16).unwrap_or(155) as f32 / 255.0;
        let a = if clean.len() >= 8 {
            u8::from_str_radix(&clean[6..8], 16).unwrap_or(230) as f32 / 255.0
        } else {
            0.90
        };
        return [r, g, b, a.clamp(0.15, 1.0)];
    }
    [0.61, 0.61, 0.61, 0.90]
}

fn resolve_animations(
    asset: &SpineAsset,
    options: &GifExportOptions,
) -> Result<Vec<(String, f32)>, String> {
    let all = asset.data.animations();
    let mode = options.animations_mode.trim().to_ascii_lowercase();
    match mode.as_str() {
        "all" => {
            if all.is_empty() {
                Ok(vec![(String::new(), 0.0)])
            } else {
                Ok(all
                    .into_iter()
                    .map(|a| (a.name, a.duration.max(0.0)))
                    .collect())
            }
        }
        "single" | "name" => {
            let target = options
                .animation_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    options
                        .current_animation
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                });
            if let Some(name) = target {
                if let Some(found) = all.iter().find(|a| a.name == name) {
                    return Ok(vec![(found.name.clone(), found.duration.max(0.0))]);
                }
                return Err(format!("Animation `{name}` not found for GIF export."));
            }
            if let Some(first) = all.first() {
                Ok(vec![(first.name.clone(), first.duration.max(0.0))])
            } else {
                Ok(vec![(String::new(), 0.0)])
            }
        }
        _ => {
            // "current"
            let cur = options
                .current_animation
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    options
                        .animation_name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                });
            if let Some(name) = cur {
                if let Some(found) = all.iter().find(|a| a.name == name) {
                    return Ok(vec![(found.name.clone(), found.duration.max(0.0))]);
                }
            }
            if let Some(first) = all.first() {
                Ok(vec![(first.name.clone(), first.duration.max(0.0))])
            } else {
                Ok(vec![(String::new(), 0.0)])
            }
        }
    }
}

fn resolve_skins(
    asset: &SpineAsset,
    options: &GifExportOptions,
    session_active_skins: &[String],
) -> Vec<SkinSelection> {
    let all_skins: Vec<String> = asset
        .data
        .skins()
        .into_iter()
        .map(|s| s.name)
        .filter(|n| !n.eq_ignore_ascii_case("default"))
        .collect();
    let mode = options.skins_mode.trim().to_ascii_lowercase();
    match mode.as_str() {
        "all" => {
            if all_skins.is_empty() {
                vec![SkinSelection {
                    label: "default".to_owned(),
                    skins: Vec::new(),
                }]
            } else {
                all_skins
                    .into_iter()
                    .map(|name| SkinSelection {
                        label: name.clone(),
                        skins: vec![name],
                    })
                    .collect()
            }
        }
        "all_plus_none" | "all+none" => {
            let mut out = vec![SkinSelection {
                label: "none".to_owned(),
                skins: Vec::new(),
            }];
            for name in all_skins {
                out.push(SkinSelection {
                    label: name.clone(),
                    skins: vec![name],
                });
            }
            out
        }
        "single" | "name" => {
            let picked = options.skin_name.as_deref().map(str::trim).unwrap_or("");
            if picked.is_empty() || picked == "<none>" || picked.eq_ignore_ascii_case("default") {
                vec![SkinSelection {
                    label: "none".to_owned(),
                    skins: Vec::new(),
                }]
            } else {
                vec![SkinSelection {
                    label: picked.to_owned(),
                    skins: vec![picked.to_owned()],
                }]
            }
        }
        _ => {
            // "current"
            let cur = if !options.current_skins.is_empty() {
                options.current_skins.clone()
            } else {
                session_active_skins.to_vec()
            };
            let label = if cur.is_empty() {
                "default".to_owned()
            } else {
                cur.join("_")
            };
            vec![SkinSelection { label, skins: cur }]
        }
    }
}

fn load_atlas_textures(asset: &SpineAsset) -> Result<Vec<LoadedTexture>, String> {
    let paths = asset.data.atlas_page_paths();
    let mut textures = Vec::with_capacity(paths.len());
    for path in paths {
        let img = fs::open_image(&path)
            .map_err(|e| format!("Failed to read texture `{path}` during GIF export: {e}"))?
            .to_rgba8();
        let (width, height) = img.dimensions();
        textures.push(LoadedTexture {
            width: width.max(1),
            height: height.max(1),
            rgba: img.into_raw(),
        });
    }
    Ok(textures)
}

struct IsolatedGifSampler {
    skel: Skeleton,
    anim: AnimationState,
}

impl IsolatedGifSampler {
    fn new(asset: &SpineAsset) -> Result<Self, String> {
        let skel = Skeleton::create(&asset.data)
            .map_err(|e| format!("Failed to create temporary skeleton for GIF: {e}"))?;
        let anim = AnimationState::create(&asset.data)
            .map_err(|e| format!("Failed to create temporary animation state for GIF: {e}"))?;
        Ok(Self { skel, anim })
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_sequence(
    asset: &SpineAsset,
    sampler: &IsolatedGifSampler,
    bone_colors: &HashMap<String, String>,
    anim_name: &str,
    duration: f32,
    skin: &SkinSelection,
    options: &GifExportOptions,
    fps: u32,
) -> Result<Vec<SampledStep>, String> {
    let fps_f = fps as f32;
    let total_frames_raw = if duration > 1e-5 {
        (duration * fps_f).round().max(1.0) as u32
    } else {
        0
    };

    let (start_frame, end_frame_inclusive) = if options.range_enabled {
        let s = options.range_start;
        let e = options.range_end.max(s);
        (s, e)
    } else if total_frames_raw == 0 {
        (0, 0)
    } else if options.include_last_frame {
        (0, total_frames_raw)
    } else {
        (0, total_frames_raw.saturating_sub(1))
    };

    let repeat = options.animation_repeat.clamp(1, 10);
    let pause_cs = (options.pause_after.clamp(0.0, 10.0) * 100.0).round() as u32;
    let base_cs_f = 100.0 / (fps as f64);

    let frame_count_per_loop = (end_frame_inclusive - start_frame + 1) as usize;
    let mut steps = Vec::with_capacity(frame_count_per_loop * repeat as usize);
    let mut cs_error = 0.0f64;

    let ik_flags = asset.data.ik_bone_flags(sampler.skel.bone_count());

    for _rep in 0..repeat {
        for frame_idx in start_frame..=end_frame_inclusive {
            let t = if duration > 1e-5 {
                (frame_idx as f32 / fps_f).min(duration)
            } else {
                0.0
            };

            sampler.skel.set_to_setup_pose();
            if !skin.skins.is_empty() {
                let skin_refs: Vec<&str> = skin.skins.iter().map(|s| s.as_str()).collect();
                let _ = sampler.skel.set_skins(&skin_refs);
            }
            if !anim_name.is_empty() {
                sampler
                    .anim
                    .set_time(&sampler.skel, anim_name, t)
                    .map_err(|e| format!("Failed to sample animation frame `{anim_name}`: {e}"))?;
            } else {
                sampler.skel.update_world_transform();
            }

            let batches = if options.render_images {
                crate::preview::sample_skeleton_frame(&sampler.skel)
            } else {
                Vec::new()
            };

            let bones = if options.render_bones || options.render_others {
                let mut list = sampler.skel.bones();
                for (idx, b) in list.iter_mut().enumerate() {
                    if b.color.is_none() {
                        if let Some(hex) = bone_colors.get(&b.name) {
                            b.color = Some(hex.clone());
                        }
                    }
                    b.ik = ik_flags.get(idx).copied().unwrap_or(false);
                }
                list
            } else {
                Vec::new()
            };

            let target = base_cs_f + cs_error;
            let cs = target.round().max(1.0);
            cs_error = target - cs;
            let mut delay_cs = (cs as u32).min(u16::MAX as u32);
            if frame_idx == end_frame_inclusive && pause_cs > 0 {
                delay_cs = (delay_cs + pause_cs).min(u16::MAX as u32);
            }

            steps.push(SampledStep {
                time: t,
                batches,
                bones,
                delay_cs: delay_cs as u16,
            });
        }
    }

    Ok(steps)
}

fn compute_viewport(steps: &[SampledStep], options: &GifExportOptions) -> WorldViewport {
    if options.crop_enabled
        && options.crop_width.is_finite()
        && options.crop_height.is_finite()
        && options.crop_width > 0.5
        && options.crop_height > 0.5
    {
        let cx = if options.crop_x.is_finite() {
            options.crop_x
        } else {
            0.0
        };
        let cy = if options.crop_y.is_finite() {
            options.crop_y
        } else {
            0.0
        };
        return WorldViewport {
            min_x: cx,
            min_y: cy,
            width: options.crop_width.max(1.0),
            height: options.crop_height.max(1.0),
        };
    }

    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;

    for step in steps {
        for batch in &step.batches {
            for v in &batch.vertices {
                if v.x < min_x {
                    min_x = v.x;
                }
                if v.x > max_x {
                    max_x = v.x;
                }
                if v.y < min_y {
                    min_y = v.y;
                }
                if v.y > max_y {
                    max_y = v.y;
                }
            }
        }
        if options.render_bones || options.render_others {
            for b in &step.bones {
                let x0 = b.world_x;
                let y0 = b.world_y;
                let x1 = x0 + b.a * b.length;
                let y1 = y0 + b.c * b.length;
                for (px, py) in [(x0, y0), (x1, y1)] {
                    if px < min_x {
                        min_x = px;
                    }
                    if px > max_x {
                        max_x = px;
                    }
                    if py < min_y {
                        min_y = py;
                    }
                    if py > max_y {
                        max_y = py;
                    }
                }
            }
        }
    }

    if !min_x.is_finite() || !min_y.is_finite() {
        return WorldViewport {
            min_x: -64.0,
            min_y: -64.0,
            width: 128.0,
            height: 128.0,
        };
    }

    let pad = 4.0f32;
    let w = (max_x - min_x).max(1.0) + pad * 2.0;
    let h = (max_y - min_y).max(1.0) + pad * 2.0;
    WorldViewport {
        min_x: min_x - pad,
        min_y: min_y - pad,
        width: w,
        height: h,
    }
}

fn compute_output_dimensions(vp: WorldViewport, options: &GifExportOptions) -> (u32, u32) {
    let val = if options.size_value.is_finite() && options.size_value > 0.0 {
        options.size_value
    } else {
        100.0
    };
    let mode = options.size_mode.trim().to_ascii_lowercase();
    let (w, h) = match mode.as_str() {
        "width" => {
            let ow = val;
            let oh = ow * (vp.height / vp.width.max(1e-4));
            (ow, oh)
        }
        "height" => {
            let oh = val;
            let ow = oh * (vp.width / vp.height.max(1e-4));
            (ow, oh)
        }
        "fit" => {
            let scale = (val / vp.width.max(1e-4)).min(val / vp.height.max(1e-4));
            (vp.width * scale, vp.height * scale)
        }
        _ => {
            // "scale" (percentage)
            let pct = (val / 100.0).clamp(0.05, 8.0);
            (vp.width * pct, vp.height * pct)
        }
    };
    (
        (w.round() as i32).clamp(1, 2048) as u32,
        (h.round() as i32).clamp(1, 2048) as u32,
    )
}

#[inline]
fn blend_premul_pixel(
    dst: &mut [f32; 4],
    src_r: f32,
    src_g: f32,
    src_b: f32,
    src_a: f32,
    mode: i32,
) {
    let sr = src_r * src_a;
    let sg = src_g * src_a;
    let sb = src_b * src_a;
    let sa = src_a;
    let inv_sa = 1.0 - sa;
    match mode {
        1 => {
            // Additive
            dst[0] = (dst[0] + sr).min(1.0);
            dst[1] = (dst[1] + sg).min(1.0);
            dst[2] = (dst[2] + sb).min(1.0);
            // Alpha stays unchanged (matching desktop_renderer & gpu-renderer)
        }
        2 => {
            // Multiply
            dst[0] = (sr * dst[0] + dst[0] * inv_sa).clamp(0.0, 1.0);
            dst[1] = (sg * dst[1] + dst[1] * inv_sa).clamp(0.0, 1.0);
            dst[2] = (sb * dst[2] + dst[2] * inv_sa).clamp(0.0, 1.0);
            dst[3] = (sa + dst[3] * inv_sa).clamp(0.0, 1.0);
        }
        3 => {
            // Screen
            dst[0] = (sr + dst[0] * (1.0 - sr)).clamp(0.0, 1.0);
            dst[1] = (sg + dst[1] * (1.0 - sg)).clamp(0.0, 1.0);
            dst[2] = (sb + dst[2] * (1.0 - sb)).clamp(0.0, 1.0);
            dst[3] = (sa + dst[3] * inv_sa).clamp(0.0, 1.0);
        }
        _ => {
            // Normal (premultiplied)
            dst[0] = sr + dst[0] * inv_sa;
            dst[1] = sg + dst[1] * inv_sa;
            dst[2] = sb + dst[2] * inv_sa;
            dst[3] = sa + dst[3] * inv_sa;
        }
    }
}

#[inline]
fn unpack_vertex_color(c: u32) -> [f32; 4] {
    let inv = 1.0 / 255.0;
    [
        (c & 0xff) as f32 * inv,
        ((c >> 8) & 0xff) as f32 * inv,
        ((c >> 16) & 0xff) as f32 * inv,
        ((c >> 24) & 0xff) as f32 * inv,
    ]
}

#[allow(clippy::too_many_arguments)]
fn rasterize_textured_triangle(
    buf: &mut [[f32; 4]],
    rw: usize,
    rh: usize,
    tex: Option<&LoadedTexture>,
    linear: bool,
    blend_mode: i32,
    p0: [f32; 2],
    p1: [f32; 2],
    p2: [f32; 2],
    uv0: [f32; 2],
    uv1: [f32; 2],
    uv2: [f32; 2],
    c0: [f32; 4],
    c1: [f32; 4],
    c2: [f32; 4],
) {
    let area = (p1[0] - p0[0]) * (p2[1] - p0[1]) - (p1[1] - p0[1]) * (p2[0] - p0[0]);
    if area.abs() < 1e-6 {
        return;
    }
    let inv_area = 1.0 / area;

    let min_x = p0[0].min(p1[0]).min(p2[0]).floor().max(0.0) as i32;
    let max_x = p0[0].max(p1[0]).max(p2[0]).ceil().min(rw as f32 - 1.0) as i32;
    let min_y = p0[1].min(p1[1]).min(p2[1]).floor().max(0.0) as i32;
    let max_y = p0[1].max(p1[1]).max(p2[1]).ceil().min(rh as f32 - 1.0) as i32;
    if min_x > max_x || min_y > max_y {
        return;
    }

    let uniform_color = (c0[0] - c1[0]).abs() < 1e-4
        && (c0[1] - c1[1]).abs() < 1e-4
        && (c0[2] - c1[2]).abs() < 1e-4
        && (c0[3] - c1[3]).abs() < 1e-4
        && (c0[0] - c2[0]).abs() < 1e-4
        && (c0[1] - c2[1]).abs() < 1e-4
        && (c0[2] - c2[2]).abs() < 1e-4
        && (c0[3] - c2[3]).abs() < 1e-4;

    for py in min_y..=max_y {
        let fy = py as f32 + 0.5;
        let row_off = (py as usize) * rw;
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let w0 = ((p1[0] - fx) * (p2[1] - fy) - (p1[1] - fy) * (p2[0] - fx)) * inv_area;
            let w1 = ((p2[0] - fx) * (p0[1] - fy) - (p2[1] - fy) * (p0[0] - fx)) * inv_area;
            let w2 = 1.0 - w0 - w1;
            if w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4 {
                continue;
            }
            let [tr, tg, tb, ta] = if let Some(t) = tex {
                let u = w0 * uv0[0] + w1 * uv1[0] + w2 * uv2[0];
                let v = w0 * uv0[1] + w1 * uv1[1] + w2 * uv2[1];
                if linear {
                    t.sample_linear(u, v)
                } else {
                    t.sample_nearest(u, v)
                }
            } else {
                [1.0, 1.0, 1.0, 1.0]
            };
            let (cr, cg, cb, ca) = if uniform_color {
                (c0[0], c0[1], c0[2], c0[3])
            } else {
                (
                    w0 * c0[0] + w1 * c1[0] + w2 * c2[0],
                    w0 * c0[1] + w1 * c1[1] + w2 * c2[1],
                    w0 * c0[2] + w1 * c1[2] + w2 * c2[2],
                    w0 * c0[3] + w1 * c1[3] + w2 * c2[3],
                )
            };
            let sa = ta * ca;
            if sa <= 1e-4 {
                continue;
            }
            blend_premul_pixel(
                &mut buf[row_off + px as usize],
                tr * cr,
                tg * cg,
                tb * cb,
                sa,
                blend_mode,
            );
        }
    }
}

fn fill_solid_triangle(
    buf: &mut [[f32; 4]],
    rw: usize,
    rh: usize,
    p0: [f32; 2],
    p1: [f32; 2],
    p2: [f32; 2],
    color: [f32; 4],
) {
    rasterize_textured_triangle(
        buf,
        rw,
        rh,
        None,
        false,
        0,
        p0,
        p1,
        p2,
        [0.0, 0.0],
        [0.0, 0.0],
        [0.0, 0.0],
        color,
        color,
        color,
    );
}

fn draw_thick_line(
    buf: &mut [[f32; 4]],
    rw: usize,
    rh: usize,
    p0: [f32; 2],
    p1: [f32; 2],
    half_width: f32,
    color: [f32; 4],
) {
    let dx = p1[0] - p0[0];
    let dy = p1[1] - p0[1];
    let len = (dx * dx + dy * dy).sqrt();
    if len < 1e-4 {
        return;
    }
    let nx = -dy / len * half_width;
    let ny = dx / len * half_width;
    let a = [p0[0] + nx, p0[1] + ny];
    let b = [p1[0] + nx, p1[1] + ny];
    let c = [p1[0] - nx, p1[1] - ny];
    let d = [p0[0] - nx, p0[1] - ny];
    fill_solid_triangle(buf, rw, rh, a, b, c, color);
    fill_solid_triangle(buf, rw, rh, a, c, d, color);
}

fn draw_disc(
    buf: &mut [[f32; 4]],
    rw: usize,
    rh: usize,
    cx: f32,
    cy: f32,
    radius: f32,
    color: [f32; 4],
) {
    let r2 = radius * radius;
    let min_x = (cx - radius - 1.0).floor().max(0.0) as i32;
    let max_x = (cx + radius + 1.0).ceil().min(rw as f32 - 1.0) as i32;
    let min_y = (cy - radius - 1.0).floor().max(0.0) as i32;
    let max_y = (cy + radius + 1.0).ceil().min(rh as f32 - 1.0) as i32;
    for py in min_y..=max_y {
        let dy = py as f32 + 0.5 - cy;
        let row = (py as usize) * rw;
        for px in min_x..=max_x {
            let dx = px as f32 + 0.5 - cx;
            if dx * dx + dy * dy <= r2 {
                blend_premul_pixel(
                    &mut buf[row + px as usize],
                    color[0],
                    color[1],
                    color[2],
                    color[3],
                    0,
                );
            }
        }
    }
}

fn draw_bones_overlay(
    buf: &mut [[f32; 4]],
    rw: usize,
    rh: usize,
    bones: &[BoneInfo],
    vp: WorldViewport,
    ss: f32,
) {
    let sx = rw as f32 / vp.width;
    let sy = rh as f32 / vp.height;
    let project =
        |wx: f32, wy: f32| -> [f32; 2] { [(wx - vp.min_x) * sx, (vp.min_y + vp.height - wy) * sy] };

    for bone in bones {
        let start = project(bone.world_x, bone.world_y);
        let end_wx = bone.world_x + bone.a * bone.length;
        let end_wy = bone.world_y + bone.c * bone.length;
        let end = project(end_wx, end_wy);
        let rgba = parse_bone_hex_rgba(bone.color.as_deref());
        let dx = end[0] - start[0];
        let dy = end[1] - start[1];
        let dist = (dx * dx + dy * dy).sqrt();
        let joint_r = 3.2 * ss;

        if bone.length > 0.5 && dist > 2.0 * ss {
            let ux = dx / dist;
            let uy = dy / dist;
            let px = -uy;
            let py = ux;
            let half_w = (dist * 0.20).clamp(1.8 * ss, 4.5 * ss);
            let base_d = (joint_r * 0.85).min(dist * 0.25);
            let sh_d = (base_d + half_w * 1.1).min(base_d + (dist - base_d) * 0.35);

            let p_base = [start[0] + ux * base_d, start[1] + uy * base_d];
            let p_left = [
                start[0] + ux * sh_d + px * half_w,
                start[1] + uy * sh_d + py * half_w,
            ];
            let p_right = [
                start[0] + ux * sh_d - px * half_w,
                start[1] + uy * sh_d - py * half_w,
            ];

            let outline = [0.06, 0.07, 0.09, 0.90];
            draw_thick_line(buf, rw, rh, p_base, p_left, 0.9 * ss, outline);
            draw_thick_line(buf, rw, rh, p_left, end, 0.9 * ss, outline);
            draw_thick_line(buf, rw, rh, end, p_right, 0.9 * ss, outline);
            draw_thick_line(buf, rw, rh, p_right, p_base, 0.9 * ss, outline);

            if !bone.ik {
                fill_solid_triangle(buf, rw, rh, p_base, p_left, end, rgba);
                fill_solid_triangle(buf, rw, rh, p_base, end, p_right, rgba);
            } else {
                draw_thick_line(buf, rw, rh, p_base, p_left, 0.7 * ss, rgba);
                draw_thick_line(buf, rw, rh, p_left, end, 0.7 * ss, rgba);
                draw_thick_line(buf, rw, rh, end, p_right, 0.7 * ss, rgba);
                draw_thick_line(buf, rw, rh, p_right, p_base, 0.7 * ss, rgba);
            }
        } else {
            let cross = 5.5 * ss;
            draw_thick_line(
                buf,
                rw,
                rh,
                [start[0] - cross, start[1]],
                [start[0] + cross, start[1]],
                0.8 * ss,
                rgba,
            );
            draw_thick_line(
                buf,
                rw,
                rh,
                [start[0], start[1] - cross],
                [start[0], start[1] + cross],
                0.8 * ss,
                rgba,
            );
        }

        draw_disc(
            buf,
            rw,
            rh,
            start[0],
            start[1],
            joint_r,
            [0.08, 0.09, 0.11, 0.92],
        );
        draw_disc(buf, rw, rh, start[0], start[1], joint_r * 0.65, rgba);
    }
}

fn draw_others_overlay(buf: &mut [[f32; 4]], rw: usize, rh: usize, vp: WorldViewport, ss: f32) {
    let sx = rw as f32 / vp.width;
    let sy = rh as f32 / vp.height;
    let ox = (0.0 - vp.min_x) * sx;
    let oy = (vp.min_y + vp.height) * sy;
    let axis_col = [0.08, 0.09, 0.10, 0.55];
    if ox >= 0.0 && ox <= rw as f32 {
        draw_thick_line(buf, rw, rh, [ox, 0.0], [ox, rh as f32], 0.55 * ss, axis_col);
    }
    if oy >= 0.0 && oy <= rh as f32 {
        draw_thick_line(buf, rw, rh, [0.0, oy], [rw as f32, oy], 0.55 * ss, axis_col);
    }
}

fn resolve_ssaa(out_w: u32, out_h: u32, multisample_aa: u32) -> u32 {
    let desired_ss: u32 = match multisample_aa {
        2 => 2,
        4 => 3,
        8 => 4,
        _ => 1,
    };
    let mut ss = desired_ss;
    while ss > 1
        && ((out_w * ss) > 2048 || (out_h * ss) > 2048 || (out_w * ss * out_h * ss) > 4_194_304)
    {
        ss -= 1;
    }
    ss
}

#[allow(clippy::too_many_arguments)]
fn rasterize_batch_into(
    scratch_hi: &mut [[f32; 4]],
    rw: usize,
    rh: usize,
    batch: &RenderBatch,
    textures: &[LoadedTexture],
    vp: WorldViewport,
    linear_filtering: bool,
    force_normal_blend: bool,
) {
    if batch.vertices.is_empty() || batch.indices.len() < 3 {
        return;
    }
    let sx = rw as f32 / vp.width;
    let sy = rh as f32 / vp.height;
    let top_y = vp.min_y + vp.height;
    let tex = if batch.page_index >= 0 {
        textures.get(batch.page_index as usize)
    } else {
        None
    };
    let blend_mode = if force_normal_blend {
        0
    } else {
        batch.blend_mode.clamp(0, 3)
    };
    let vc = batch.vertices.len();
    let mut i = 0;
    while i + 2 < batch.indices.len() {
        let i0 = batch.indices[i] as usize;
        let i1 = batch.indices[i + 1] as usize;
        let i2 = batch.indices[i + 2] as usize;
        i += 3;
        if i0 >= vc || i1 >= vc || i2 >= vc {
            continue;
        }
        let v0 = batch.vertices[i0];
        let v1 = batch.vertices[i1];
        let v2 = batch.vertices[i2];
        rasterize_textured_triangle(
            scratch_hi,
            rw,
            rh,
            tex,
            linear_filtering,
            blend_mode,
            [(v0.x - vp.min_x) * sx, (top_y - v0.y) * sy],
            [(v1.x - vp.min_x) * sx, (top_y - v1.y) * sy],
            [(v2.x - vp.min_x) * sx, (top_y - v2.y) * sy],
            [v0.u, v0.v],
            [v1.u, v1.v],
            [v2.u, v2.v],
            unpack_vertex_color(v0.color),
            unpack_vertex_color(v1.color),
            unpack_vertex_color(v2.color),
        );
    }
}

fn downsample_premul_to_rgba(
    scratch_hi: &[[f32; 4]],
    out_w: u32,
    out_h: u32,
    ss: u32,
    transparent_bg: bool,
    bg_rgb: [u8; 3],
    zero_empty_rgb: bool,
) -> Vec<u8> {
    let ow = out_w as usize;
    let oh = out_h as usize;
    let ss_u = ss as usize;
    let rw = ow * ss_u;
    let inv_samples = 1.0 / ((ss_u * ss_u) as f32);
    let bg_r = bg_rgb[0] as f32 / 255.0;
    let bg_g = bg_rgb[1] as f32 / 255.0;
    let bg_b = bg_rgb[2] as f32 / 255.0;

    let mut out = vec![0u8; ow * oh * 4];
    for y in 0..oh {
        for x in 0..ow {
            let [pr, pg, pb, pa] = if ss_u == 1 {
                scratch_hi[y * rw + x]
            } else {
                let mut acc = [0.0f32; 4];
                let by = y * ss_u;
                let bx = x * ss_u;
                for sy_i in 0..ss_u {
                    let row = (by + sy_i) * rw + bx;
                    for sx_i in 0..ss_u {
                        let p = scratch_hi[row + sx_i];
                        acc[0] += p[0];
                        acc[1] += p[1];
                        acc[2] += p[2];
                        acc[3] += p[3];
                    }
                }
                [
                    acc[0] * inv_samples,
                    acc[1] * inv_samples,
                    acc[2] * inv_samples,
                    acc[3] * inv_samples,
                ]
            };

            let dst = (y * ow + x) * 4;
            if transparent_bg {
                let a_clamped = pa.clamp(0.0, 1.0);
                if a_clamped > 1e-5 {
                    let inv_a = 1.0 / a_clamped;
                    out[dst] = ((pr * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                    out[dst + 1] = ((pg * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                    out[dst + 2] = ((pb * inv_a).clamp(0.0, 1.0) * 255.0).round() as u8;
                    out[dst + 3] = (a_clamped * 255.0).round() as u8;
                } else if zero_empty_rgb {
                    out[dst] = 0;
                    out[dst + 1] = 0;
                    out[dst + 2] = 0;
                    out[dst + 3] = 0;
                } else {
                    out[dst] = bg_rgb[0];
                    out[dst + 1] = bg_rgb[1];
                    out[dst + 2] = bg_rgb[2];
                    out[dst + 3] = 0;
                }
            } else {
                let inv_a = (1.0 - pa).clamp(0.0, 1.0);
                let r = (pr + bg_r * inv_a).clamp(0.0, 1.0);
                let g = (pg + bg_g * inv_a).clamp(0.0, 1.0);
                let b = (pb + bg_b * inv_a).clamp(0.0, 1.0);
                out[dst] = (r * 255.0).round() as u8;
                out[dst + 1] = (g * 255.0).round() as u8;
                out[dst + 2] = (b * 255.0).round() as u8;
                out[dst + 3] = 255;
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn render_step_rgba_mode(
    step: &SampledStep,
    textures: &[LoadedTexture],
    vp: WorldViewport,
    out_w: u32,
    out_h: u32,
    options: &GifExportOptions,
    bg_rgb: [u8; 3],
    transparent_bg: bool,
    zero_empty_rgb: bool,
    scratch_hi: &mut Vec<[f32; 4]>,
) -> Vec<u8> {
    let ss = resolve_ssaa(out_w, out_h, options.multisample_aa);
    let rw = (out_w * ss) as usize;
    let rh = (out_h * ss) as usize;
    scratch_hi.clear();
    scratch_hi.resize(rw * rh, [0.0, 0.0, 0.0, 0.0]);

    if options.render_others {
        draw_others_overlay(scratch_hi, rw, rh, vp, ss as f32);
    }

    if options.render_images {
        for batch in &step.batches {
            rasterize_batch_into(
                scratch_hi,
                rw,
                rh,
                batch,
                textures,
                vp,
                options.linear_filtering,
                false,
            );
        }
    }

    if options.render_bones && !step.bones.is_empty() {
        draw_bones_overlay(scratch_hi, rw, rh, &step.bones, vp, ss as f32);
    }

    downsample_premul_to_rgba(
        scratch_hi,
        out_w,
        out_h,
        ss,
        transparent_bg,
        bg_rgb,
        zero_empty_rgb,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_step_rgba(
    step: &SampledStep,
    textures: &[LoadedTexture],
    vp: WorldViewport,
    out_w: u32,
    out_h: u32,
    options: &GifExportOptions,
    bg_rgb: [u8; 3],
    scratch_hi: &mut Vec<[f32; 4]>,
) -> Vec<u8> {
    render_step_rgba_mode(
        step,
        textures,
        vp,
        out_w,
        out_h,
        options,
        bg_rgb,
        options.transparent_bg,
        false,
        scratch_hi,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_psd_layers_for_step(
    step: &SampledStep,
    textures: &[LoadedTexture],
    vp: WorldViewport,
    out_w: u32,
    out_h: u32,
    options: &GifExportOptions,
    bg_rgb: [u8; 3],
    composite_rgba: &[u8],
    scratch_hi: &mut Vec<[f32; 4]>,
) -> Vec<PsdLayer> {
    if !options.psd_layered {
        return vec![PsdLayer {
            name: "Composite".to_owned(),
            blend_mode: 0,
            left: 0,
            top: 0,
            width: out_w,
            height: out_h,
            rgba: composite_rgba.to_vec(),
        }];
    }

    let ss = resolve_ssaa(out_w, out_h, options.multisample_aa);
    let rw = (out_w * ss) as usize;
    let rh = (out_h * ss) as usize;
    let mut layers: Vec<PsdLayer> = Vec::new();

    if !options.transparent_bg {
        let mut bg = Vec::with_capacity((out_w * out_h * 4) as usize);
        for _ in 0..(out_w * out_h) {
            bg.extend_from_slice(&[bg_rgb[0], bg_rgb[1], bg_rgb[2], 255]);
        }
        layers.push(PsdLayer {
            name: "Background".to_owned(),
            blend_mode: 0,
            left: 0,
            top: 0,
            width: out_w,
            height: out_h,
            rgba: bg,
        });
    }

    if options.render_others {
        scratch_hi.clear();
        scratch_hi.resize(rw * rh, [0.0, 0.0, 0.0, 0.0]);
        draw_others_overlay(scratch_hi, rw, rh, vp, ss as f32);
        let rgba = downsample_premul_to_rgba(scratch_hi, out_w, out_h, ss, true, bg_rgb, true);
        if let Some(layer) =
            media_export::make_trimmed_psd_layer("Others".to_owned(), 0, &rgba, out_w, out_h)
        {
            layers.push(layer);
        }
    }

    if options.render_images {
        for (idx, batch) in step.batches.iter().enumerate() {
            if batch.vertices.is_empty() || batch.indices.len() < 3 {
                continue;
            }
            scratch_hi.clear();
            scratch_hi.resize(rw * rh, [0.0, 0.0, 0.0, 0.0]);
            // Render the isolated slot using normal blend onto empty alpha; Photoshop applies the
            // Spine blend mode (`norm`/`lddg`/`mul `/`scrn`) directly on the layer record!
            rasterize_batch_into(
                scratch_hi,
                rw,
                rh,
                batch,
                textures,
                vp,
                options.linear_filtering,
                true,
            );
            let rgba = downsample_premul_to_rgba(scratch_hi, out_w, out_h, ss, true, bg_rgb, true);
            let name = if !batch.slot_name.is_empty() {
                batch.slot_name.clone()
            } else if !batch.attachment_name.is_empty() {
                batch.attachment_name.clone()
            } else {
                format!("Slot {}", idx + 1)
            };
            if let Some(layer) = media_export::make_trimmed_psd_layer(
                name,
                batch.blend_mode.clamp(0, 3),
                &rgba,
                out_w,
                out_h,
            ) {
                layers.push(layer);
            }
        }
    }

    if options.render_bones && !step.bones.is_empty() {
        scratch_hi.clear();
        scratch_hi.resize(rw * rh, [0.0, 0.0, 0.0, 0.0]);
        draw_bones_overlay(scratch_hi, rw, rh, &step.bones, vp, ss as f32);
        let rgba = downsample_premul_to_rgba(scratch_hi, out_w, out_h, ss, true, bg_rgb, true);
        if let Some(layer) =
            media_export::make_trimmed_psd_layer("Bones".to_owned(), 0, &rgba, out_w, out_h)
        {
            layers.push(layer);
        }
    }

    if layers.is_empty() {
        layers.push(PsdLayer {
            name: "Layer 1".to_owned(),
            blend_mode: 0,
            left: 0,
            top: 0,
            width: out_w,
            height: out_h,
            rgba: composite_rgba.to_vec(),
        });
    }
    layers
}

// ── Color Quantization (Median-Cut + K-Means Refinement) ──────────────────────

const BAYER_4X4: [[f32; 4]; 4] = [
    [-0.46875, 0.03125, -0.34375, 0.15625],
    [0.28125, -0.21875, 0.40625, -0.09375],
    [-0.28125, 0.21875, -0.40625, 0.09375],
    [0.46875, -0.03125, 0.34375, -0.15625],
];

#[inline]
fn color_dist_sq(a: [u8; 3], b: [u8; 3]) -> u32 {
    // Perceptually weighted RGB distance (approx Rec.709 / redmean).
    let dr = a[0] as i32 - b[0] as i32;
    let dg = a[1] as i32 - b[1] as i32;
    let db = a[2] as i32 - b[2] as i32;
    (2 * dr * dr + 4 * dg * dg + db * db) as u32
}

fn build_palette(
    frames_rgba: &[Vec<u8>],
    max_colors: usize,
    transparent_bg: bool,
    alpha_threshold: u8,
    quality: u32,
) -> (Vec<[u8; 3]>, Option<u8>) {
    let target_opaque = if transparent_bg {
        max_colors.clamp(2, 256) - 1
    } else {
        max_colors.clamp(2, 256)
    };

    // Histogram quantized to 5-bit/channel (32768 bins) when quality <= 4,
    // or 6-bit/channel (262144 bins) for high quality (5..=10) -> super fast & sharp!
    let high_prec = quality >= 5;
    let shift = if high_prec { 2u8 } else { 3u8 };
    let stride_px: usize = match quality {
        1 => 8,
        2 => 4,
        3..=4 => 2,
        _ => 1,
    };

    let mut hist: HashMap<u32, (u64, u64, u64, u64)> = HashMap::with_capacity(4096);
    for rgba in frames_rgba {
        let mut idx = 0usize;
        let len = rgba.len();
        while idx + 3 < len {
            let a = rgba[idx + 3];
            if !transparent_bg || a >= alpha_threshold.max(1) {
                let r = rgba[idx];
                let g = rgba[idx + 1];
                let b = rgba[idx + 2];
                let key =
                    ((r >> shift) as u32) << 16 | ((g >> shift) as u32) << 8 | (b >> shift) as u32;
                let entry = hist.entry(key).or_insert((0, 0, 0, 0));
                entry.0 += r as u64;
                entry.1 += g as u64;
                entry.2 += b as u64;
                entry.3 += 1;
            }
            idx += 4 * stride_px;
        }
    }

    let mut samples: Vec<([u8; 3], u64)> = hist
        .into_values()
        .filter(|e| e.3 > 0)
        .map(|(sr, sg, sb, c)| {
            (
                [
                    ((sr + c / 2) / c) as u8,
                    ((sg + c / 2) / c) as u8,
                    ((sb + c / 2) / c) as u8,
                ],
                c,
            )
        })
        .collect();

    if samples.is_empty() {
        let mut pal = vec![[0, 0, 0]];
        let trans_idx = if transparent_bg {
            pal.push([0, 0, 0]);
            Some(1u8)
        } else {
            pal.push([255, 255, 255]);
            None
        };
        return (pal, trans_idx);
    }

    let mut palette: Vec<[u8; 3]>;
    if samples.len() <= target_opaque {
        palette = samples.iter().map(|(c, _)| *c).collect();
    } else {
        // Median-Cut splitting on channel with largest weighted range.
        let mut boxes: Vec<Vec<([u8; 3], u64)>> = vec![samples.clone()];
        while boxes.len() < target_opaque {
            // Find splittable box with maximum weighted span * sqrt(count).
            let mut best_idx = None;
            let mut best_score = 0.0f64;
            let mut best_ch = 0usize;

            for (bi, bx) in boxes.iter().enumerate() {
                if bx.len() <= 1 {
                    continue;
                }
                let mut lo = [255u8; 3];
                let mut hi = [0u8; 3];
                let mut total_w = 0u64;
                for &(c, w) in bx {
                    for ch in 0..3 {
                        if c[ch] < lo[ch] {
                            lo[ch] = c[ch];
                        }
                        if c[ch] > hi[ch] {
                            hi[ch] = c[ch];
                        }
                    }
                    total_w += w;
                }
                let ranges = [
                    (hi[0] - lo[0]) as f64 * 1.414,
                    (hi[1] - lo[1]) as f64 * 2.0,
                    (hi[2] - lo[2]) as f64 * 1.0,
                ];
                let (ch, span) = if ranges[1] >= ranges[0] && ranges[1] >= ranges[2] {
                    (1, ranges[1])
                } else if ranges[0] >= ranges[2] {
                    (0, ranges[0])
                } else {
                    (2, ranges[2])
                };
                if span <= 0.0 {
                    continue;
                }
                let score = span * (total_w as f64).powf(0.45);
                if score > best_score {
                    best_score = score;
                    best_idx = Some(bi);
                    best_ch = ch;
                }
            }

            let Some(bi) = best_idx else {
                break;
            };
            let mut bx = boxes.swap_remove(bi);
            bx.sort_unstable_by_key(|(c, _)| c[best_ch]);
            let total_w: u64 = bx.iter().map(|(_, w)| *w).sum();
            let half = total_w / 2;
            let mut acc = 0u64;
            let mut split_at = 1usize;
            for (i, &(_, w)) in bx.iter().enumerate() {
                acc += w;
                if acc >= half {
                    split_at = (i + 1).clamp(1, bx.len() - 1);
                    break;
                }
            }
            let right = bx.split_off(split_at);
            boxes.push(bx);
            boxes.push(right);
        }

        palette = boxes
            .iter()
            .map(|bx| {
                let mut sr = 0u64;
                let mut sg = 0u64;
                let mut sb = 0u64;
                let mut sw = 0u64;
                for &(c, w) in bx {
                    sr += c[0] as u64 * w;
                    sg += c[1] as u64 * w;
                    sb += c[2] as u64 * w;
                    sw += w;
                }
                let half = sw / 2;
                [
                    (sr + half).checked_div(sw).unwrap_or(0) as u8,
                    (sg + half).checked_div(sw).unwrap_or(0) as u8,
                    (sb + half).checked_div(sw).unwrap_or(0) as u8,
                ]
            })
            .collect();

        // K-Means refinement passes scaled by Quality (4..=10) over unique histogram bins.
        let refine_iters: usize = match quality {
            1..=3 => 0,
            4..=6 => 1,
            7..=8 => 2,
            9 => 3,
            _ => 4,
        };
        if refine_iters > 0 && samples.len() <= 32768 {
            let k = palette.len();
            let mut sums = vec![[0u64; 4]; k];
            for _ in 0..refine_iters {
                sums.fill([0; 4]);
                for &(col, w) in &samples {
                    let mut best = 0usize;
                    let mut best_d = u32::MAX;
                    for (pi, &pc) in palette.iter().enumerate() {
                        let d = color_dist_sq(col, pc);
                        if d < best_d {
                            best_d = d;
                            best = pi;
                            if d == 0 {
                                break;
                            }
                        }
                    }
                    sums[best][0] += col[0] as u64 * w;
                    sums[best][1] += col[1] as u64 * w;
                    sums[best][2] += col[2] as u64 * w;
                    sums[best][3] += w;
                }
                for (pi, s) in sums.iter().enumerate() {
                    if let Some(r) = (s[0] + s[3] / 2).checked_div(s[3]) {
                        palette[pi] = [
                            r as u8,
                            ((s[1] + s[3] / 2) / s[3]) as u8,
                            ((s[2] + s[3] / 2) / s[3]) as u8,
                        ];
                    }
                }
            }
        }
        // Suppress unused warning on samples in release
        samples.clear();
    }

    let trans_idx = if transparent_bg {
        let idx = palette.len().min(255) as u8;
        if palette.len() < 256 {
            palette.push([0, 0, 0]);
        } else {
            palette[255] = [0, 0, 0];
        }
        Some(idx)
    } else {
        if palette.len() < 2 {
            palette.push([0, 0, 0]);
        }
        None
    };

    (palette, trans_idx)
}

struct PaletteLookup {
    palette: Vec<[u8; 3]>,
    opaque_len: usize,
    /// 5-bit-per-channel cache (32x32x32 = 32768 entries) -> O(1) nearest palette index!
    lut: Vec<u8>,
}

impl PaletteLookup {
    fn new(palette: Vec<[u8; 3]>, trans_idx: Option<u8>) -> Self {
        let opaque_len = match trans_idx {
            Some(ti) => ti as usize,
            None => palette.len(),
        }
        .max(1)
        .min(palette.len());
        Self {
            palette,
            opaque_len,
            lut: vec![255u8; 32 * 32 * 32],
        }
    }

    #[inline]
    fn nearest(&mut self, r: u8, g: u8, b: u8) -> u8 {
        let key = (((r as usize) >> 3) << 10) | (((g as usize) >> 3) << 5) | ((b as usize) >> 3);
        let cached = self.lut[key];
        if cached != 255 {
            return cached;
        }
        let target = [r, g, b];
        let mut best = 0usize;
        let mut best_d = u32::MAX;
        for (i, &pc) in self.palette[..self.opaque_len].iter().enumerate() {
            let d = color_dist_sq(target, pc);
            if d < best_d {
                best_d = d;
                best = i;
                if d == 0 {
                    break;
                }
            }
        }
        let res = best as u8;
        if res != 255 {
            self.lut[key] = res;
        }
        res
    }
}

fn map_frame_to_indices(
    rgba: &[u8],
    width: usize,
    height: usize,
    lookup: &mut PaletteLookup,
    trans_idx: Option<u8>,
    options: &GifExportOptions,
) -> Vec<u8> {
    let mut indices = vec![0u8; width * height];
    let dither_strength = (options.color_dither.min(100) as f32) * 0.01;
    let alpha_thresh = options.alpha_threshold.min(255) as f32;
    let alpha_dither_amp = (options.alpha_dither.min(100) as f32) * 0.01 * 255.0;

    if dither_strength <= 0.001 {
        for y in 0..height {
            for x in 0..width {
                let p = y * width + x;
                let off = p * 4;
                if let Some(ti) = trans_idx {
                    let a = rgba[off + 3] as f32;
                    let eff_a = if alpha_dither_amp > 0.5 && a > 0.0 && a < 255.0 {
                        a + BAYER_4X4[y & 3][x & 3] * alpha_dither_amp
                    } else {
                        a
                    };
                    if eff_a < alpha_thresh {
                        indices[p] = ti;
                        continue;
                    }
                }
                indices[p] = lookup.nearest(rgba[off], rgba[off + 1], rgba[off + 2]);
            }
        }
        return indices;
    }

    // Floyd-Steinberg color error diffusion (2 rolling rows of RGB error).
    let mut err_cur = vec![[0.0f32; 3]; width + 2];
    let mut err_nxt = vec![[0.0f32; 3]; width + 2];

    for y in 0..height {
        err_nxt.fill([0.0; 3]);
        for x in 0..width {
            let p = y * width + x;
            let off = p * 4;
            if let Some(ti) = trans_idx {
                let a = rgba[off + 3] as f32;
                let eff_a = if alpha_dither_amp > 0.5 && a > 0.0 && a < 255.0 {
                    a + BAYER_4X4[y & 3][x & 3] * alpha_dither_amp
                } else {
                    a
                };
                if eff_a < alpha_thresh {
                    indices[p] = ti;
                    continue;
                }
            }
            let e = err_cur[x + 1];
            let r = (rgba[off] as f32 + e[0]).clamp(0.0, 255.0);
            let g = (rgba[off + 1] as f32 + e[1]).clamp(0.0, 255.0);
            let b = (rgba[off + 2] as f32 + e[2]).clamp(0.0, 255.0);

            let idx = lookup.nearest(r.round() as u8, g.round() as u8, b.round() as u8);
            indices[p] = idx;
            let chosen = lookup.palette[idx as usize];
            let dr = (r - chosen[0] as f32) * dither_strength;
            let dg = (g - chosen[1] as f32) * dither_strength;
            let db = (b - chosen[2] as f32) * dither_strength;

            // 7/16 right, 3/16 down-left, 5/16 down, 1/16 down-right
            let w7 = 7.0 / 16.0;
            let w3 = 3.0 / 16.0;
            let w5 = 5.0 / 16.0;
            let w1 = 1.0 / 16.0;

            err_cur[x + 2][0] += dr * w7;
            err_cur[x + 2][1] += dg * w7;
            err_cur[x + 2][2] += db * w7;

            err_nxt[x][0] += dr * w3;
            err_nxt[x][1] += dg * w3;
            err_nxt[x][2] += db * w3;

            err_nxt[x + 1][0] += dr * w5;
            err_nxt[x + 1][1] += dg * w5;
            err_nxt[x + 1][2] += db * w5;

            err_nxt[x + 2][0] += dr * w1;
            err_nxt[x + 2][1] += dg * w1;
            err_nxt[x + 2][2] += db * w1;
        }
        std::mem::swap(&mut err_cur, &mut err_nxt);
    }

    indices
}

// ── Pure-Rust GIF89a + Variable-Width LZW Encoder ─────────────────────────────

struct LzwBitWriter<'a> {
    out: &'a mut Vec<u8>,
    sub_block: [u8; 255],
    sub_len: usize,
    bit_buf: u32,
    bit_count: u32,
}

impl<'a> LzwBitWriter<'a> {
    fn new(out: &'a mut Vec<u8>) -> Self {
        Self {
            out,
            sub_block: [0u8; 255],
            sub_len: 0,
            bit_buf: 0,
            bit_count: 0,
        }
    }

    #[inline]
    fn write_code(&mut self, code: u16, bits: u32) {
        self.bit_buf |= (code as u32) << self.bit_count;
        self.bit_count += bits;
        while self.bit_count >= 8 {
            self.sub_block[self.sub_len] = (self.bit_buf & 0xff) as u8;
            self.sub_len += 1;
            if self.sub_len == 255 {
                self.flush_sub_block();
            }
            self.bit_buf >>= 8;
            self.bit_count -= 8;
        }
    }

    #[inline]
    fn flush_sub_block(&mut self) {
        if self.sub_len > 0 {
            self.out.push(self.sub_len as u8);
            self.out.extend_from_slice(&self.sub_block[..self.sub_len]);
            self.sub_len = 0;
        }
    }

    fn finish(mut self) {
        if self.bit_count > 0 {
            self.sub_block[self.sub_len] = (self.bit_buf & 0xff) as u8;
            self.sub_len += 1;
        }
        self.flush_sub_block();
        self.out.push(0x00); // Block Terminator
    }
}

/// Open-addressed hash table for fast GIF LZW compression (O(1) clear via generation counter).
struct LzwTable {
    keys: Vec<u32>,
    codes: Vec<u16>,
    gens: Vec<u32>,
    gen: u32,
}

impl LzwTable {
    const SIZE: usize = 8192;
    const MASK: usize = Self::SIZE - 1;

    fn new() -> Self {
        Self {
            keys: vec![0; Self::SIZE],
            codes: vec![0; Self::SIZE],
            gens: vec![0; Self::SIZE],
            gen: 1,
        }
    }

    #[inline]
    fn clear(&mut self) {
        self.gen = self.gen.wrapping_add(1);
        if self.gen == 0 {
            self.gens.fill(0);
            self.gen = 1;
        }
    }

    #[inline]
    fn hash(key: u32) -> usize {
        ((key.wrapping_mul(2654435761)) >> 19) as usize & Self::MASK
    }

    #[inline]
    fn lookup_or_insert(&mut self, prefix: u16, k: u8, new_code: u16) -> Option<u16> {
        let key = ((prefix as u32) << 8) | (k as u32);
        let mut slot = Self::hash(key);
        loop {
            if self.gens[slot] != self.gen {
                if new_code < 4096 {
                    self.gens[slot] = self.gen;
                    self.keys[slot] = key;
                    self.codes[slot] = new_code;
                }
                return None;
            }
            if self.keys[slot] == key {
                return Some(self.codes[slot]);
            }
            slot = (slot + 1) & Self::MASK;
        }
    }
}

fn encode_lzw_frame(out: &mut Vec<u8>, indices: &[u8], min_code_size: u8, table: &mut LzwTable) {
    let min_cs = min_code_size.clamp(2, 8);
    out.push(min_cs);
    let clear_code: u16 = 1u16 << min_cs;
    let eoi_code: u16 = clear_code + 1;

    let mut bw = LzwBitWriter::new(out);
    table.clear();
    let mut code_size: u32 = min_cs as u32 + 1;
    let mut next_code: u16 = eoi_code + 1;

    bw.write_code(clear_code, code_size);

    if indices.is_empty() {
        bw.write_code(eoi_code, code_size);
        bw.finish();
        return;
    }

    let mask_val = (1u16 << min_cs) - 1;
    let mut prefix: u16 = (indices[0] as u16) & mask_val;

    for &raw_k in &indices[1..] {
        let k = (raw_k as u16 & mask_val) as u8;
        if let Some(found) = table.lookup_or_insert(prefix, k, next_code) {
            prefix = found;
        } else {
            bw.write_code(prefix, code_size);
            if next_code < 4096 {
                let inserted = next_code;
                next_code += 1;
                if inserted == (1u16 << code_size) && code_size < 12 {
                    code_size += 1;
                }
            } else {
                bw.write_code(clear_code, code_size);
                table.clear();
                code_size = min_cs as u32 + 1;
                next_code = eoi_code + 1;
            }
            prefix = k as u16;
        }
    }

    bw.write_code(prefix, code_size);
    bw.write_code(eoi_code, code_size);
    bw.finish();
}

pub fn encode_gif89a(
    width: u16,
    height: u16,
    palette: &[[u8; 3]],
    trans_idx: Option<u8>,
    forever: bool,
    frames: &[(Vec<u8>, u16)],
) -> Vec<u8> {
    let color_count = palette.len().clamp(2, 256);
    let mut gct_bits = 1u8;
    while (1usize << gct_bits) < color_count && gct_bits < 8 {
        gct_bits += 1;
    }
    let gct_entries = 1usize << gct_bits;
    let min_code_size = gct_bits.max(2);

    let mut out = Vec::with_capacity(1024 + frames.len() * (width as usize * height as usize / 3));

    // 1. Header: GIF89a
    out.extend_from_slice(b"GIF89a");

    // 2. Logical Screen Descriptor
    out.extend_from_slice(&width.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    // Packed: GCT flag (1) | color res (7 << 4) | sort (0) | GCT size (gct_bits - 1)
    let packed = 0x80 | (0x07 << 4) | ((gct_bits - 1) & 0x07);
    out.push(packed);
    out.push(trans_idx.unwrap_or(0)); // Background Color Index
    out.push(0); // Pixel Aspect Ratio

    // 3. Global Color Table
    for i in 0..gct_entries {
        if let Some(&rgb) = palette.get(i) {
            out.extend_from_slice(&rgb);
        } else {
            out.extend_from_slice(&[0, 0, 0]);
        }
    }

    // 4. NETSCAPE2.0 Application Extension (for looping forever)
    if forever && frames.len() > 1 {
        out.extend_from_slice(&[
            0x21, 0xFF, 0x0B, // Extension Introducer, App Label, Block Size 11
            b'N', b'E', b'T', b'S', b'C', b'A', b'P', b'E', b'2', b'.', b'0', 0x03, 0x01, 0x00,
            0x00, // Sub-block len 3, sub-block ID 1, loop count = 0 (infinite)
            0x00, // Terminator
        ]);
    }

    let mut lzw_table = LzwTable::new();
    let disposal_bits: u8 = if trans_idx.is_some() { 2 << 2 } else { 1 << 2 };

    // 5. Frames
    for (indices, delay_cs) in frames {
        // Graphic Control Extension
        out.push(0x21);
        out.push(0xF9);
        out.push(0x04);
        let gce_packed = disposal_bits | if trans_idx.is_some() { 0x01 } else { 0x00 };
        out.push(gce_packed);
        out.extend_from_slice(&delay_cs.to_le_bytes());
        out.push(trans_idx.unwrap_or(0));
        out.push(0x00);

        // Image Descriptor
        out.push(0x2C);
        out.extend_from_slice(&0u16.to_le_bytes()); // left
        out.extend_from_slice(&0u16.to_le_bytes()); // top
        out.extend_from_slice(&width.to_le_bytes());
        out.extend_from_slice(&height.to_le_bytes());
        out.push(0x00); // No Local Color Table, not interlaced

        // Image Data (LZW)
        encode_lzw_frame(&mut out, indices, min_code_size, &mut lzw_table);
    }

    // 6. GIF Trailer
    out.push(0x3B);
    out
}

fn sequence_frame_path(
    dest_dir: &Path,
    label: &str,
    idx: usize,
    total: usize,
    ext: &str,
) -> PathBuf {
    if total <= 1 {
        dest_dir.join(format!("{label}.{ext}"))
    } else {
        let digits = total.saturating_sub(1).to_string().len().max(4);
        dest_dir.join(format!("{label}_{idx:0digits$}.{ext}"))
    }
}

fn expand_video_pause_frames(
    frames_rgba: Vec<Vec<u8>>,
    steps: &[SampledStep],
    fps: u32,
    pause_after: f32,
) -> Vec<Vec<u8>> {
    if pause_after <= 1e-4 || frames_rgba.is_empty() {
        return frames_rgba;
    }
    let base_cs = (100.0 / (fps.max(1) as f64)).ceil() as u16;
    let mut expanded = Vec::with_capacity(frames_rgba.len());
    for (rgba, step) in frames_rgba.into_iter().zip(steps.iter()) {
        let extra_cs = step.delay_cs.saturating_sub(base_cs);
        let extra_frames = if extra_cs >= 2 {
            ((extra_cs as f32 / 100.0) * (fps.max(1) as f32))
                .round()
                .clamp(0.0, 600.0) as usize
        } else {
            0
        };
        for _ in 0..extra_frames {
            expanded.push(rgba.clone());
        }
        expanded.push(rgba);
    }
    expanded
}

#[allow(clippy::too_many_arguments)]
fn write_media_from_steps(
    fmt: MediaExportFormat,
    dest_path: &Path,
    label: &str,
    steps: &[SampledStep],
    textures: &[LoadedTexture],
    options: &GifExportOptions,
    fps: u32,
    cancel_flag: Option<&AtomicBool>,
    mut on_sub_progress: impl FnMut(u32),
) -> Result<(Vec<String>, Vec<String>), String> {
    let is_cancelled = || cancel_flag.is_some_and(|f| f.load(Ordering::Relaxed));
    if is_cancelled() {
        return Err(CANCELLED_SENTINEL.to_owned());
    }
    if steps.is_empty() {
        return Err(format!("No frames to export for {}.", fmt.display_name()));
    }
    let vp = compute_viewport(steps, options);
    let (mut out_w, mut out_h) = compute_output_dimensions(vp, options);
    if !fmt.is_sequence() || options.pack_atlas {
        if let Some(limit_mb) = crate::app_backend::active_memory_limit_mb() {
            // Reserve at most 25% of configured Memory Limit for buffered RGBA frames.
            let max_bytes = (u64::from(limit_mb) * 1024 * 1024) / 4;
            let frame_count = (steps.len() as u64).max(1);
            let needed_bytes = frame_count
                .saturating_mul(u64::from(out_w))
                .saturating_mul(u64::from(out_h))
                .saturating_mul(4);
            if needed_bytes > max_bytes && max_bytes > 0 {
                let scale = ((max_bytes as f64) / (needed_bytes as f64)).sqrt();
                out_w = ((f64::from(out_w) * scale).floor() as u32).max(1);
                out_h = ((f64::from(out_h) * scale).floor() as u32).max(1);
            }
        }
    }
    let bg_rgb = parse_hex_rgb(&options.background_color);
    let effective_transparent =
        fmt.supports_transparency(&options.video_encoding) && options.transparent_bg;
    let step_count = steps.len() as u32;
    let mut scratch_hi = Vec::new();
    let mut written_files: Vec<String> = Vec::new();
    let mut extra_warnings: Vec<String> = Vec::new();

    match fmt {
        MediaExportFormat::Gif => {
            let mut frames_rgba = Vec::with_capacity(steps.len());
            for (idx, step) in steps.iter().enumerate() {
                if is_cancelled() {
                    return Err(CANCELLED_SENTINEL.to_owned());
                }
                frames_rgba.push(render_step_rgba(
                    step,
                    textures,
                    vp,
                    out_w,
                    out_h,
                    options,
                    bg_rgb,
                    &mut scratch_hi,
                ));
                on_sub_progress(((idx as u32 + 1) * 60).min(step_count * 60));
            }

            if is_cancelled() {
                return Err(CANCELLED_SENTINEL.to_owned());
            }
            let max_colors = options.colors.clamp(2, 256) as usize;
            let alpha_threshold = options.alpha_threshold.min(255) as u8;
            let quality = options.quality.clamp(1, 10);
            let (palette, trans_idx) = build_palette(
                &frames_rgba,
                max_colors,
                options.transparent_bg,
                alpha_threshold,
                quality,
            );
            on_sub_progress(step_count * 70);

            let mut lookup = PaletteLookup::new(palette.clone(), trans_idx);
            let mut indexed_frames = Vec::with_capacity(frames_rgba.len());
            for (idx, (rgba, step)) in frames_rgba.iter().zip(steps.iter()).enumerate() {
                if is_cancelled() {
                    return Err(CANCELLED_SENTINEL.to_owned());
                }
                let mapped = map_frame_to_indices(
                    rgba,
                    out_w as usize,
                    out_h as usize,
                    &mut lookup,
                    trans_idx,
                    options,
                );
                indexed_frames.push((mapped, step.delay_cs));
                on_sub_progress(step_count * 70 + ((idx as u32 + 1) * 20));
            }

            if is_cancelled() {
                return Err(CANCELLED_SENTINEL.to_owned());
            }
            let bytes = encode_gif89a(
                out_w as u16,
                out_h as u16,
                &palette,
                trans_idx,
                options.forever,
                &indexed_frames,
            );
            on_sub_progress(step_count * 98);

            if is_cancelled() {
                return Err(CANCELLED_SENTINEL.to_owned());
            }
            if let Some(parent) = dest_path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent).map_err(|e| {
                        format!(
                            "Failed to create output directory `{}`: {e}",
                            parent.display()
                        )
                    })?;
                }
            }
            fs::write(dest_path, bytes)
                .map_err(|e| format!("Failed to write GIF file `{}`: {e}", dest_path.display()))?;
            written_files.push(dest_path.to_string_lossy().into_owned());
            on_sub_progress(step_count * 100);
        }

        MediaExportFormat::Png => {
            fs::create_dir_all(dest_path).map_err(|e| {
                format!(
                    "Failed to create output directory `{}`: {e}",
                    dest_path.display()
                )
            })?;
            if options.pack_atlas {
                let pack_cfg = options.pack_settings.clone().unwrap_or_default();
                let mut sprites = Vec::with_capacity(steps.len());
                let digits = steps.len().saturating_sub(1).to_string().len().max(4);
                for (idx, step) in steps.iter().enumerate() {
                    if is_cancelled() {
                        return Err(CANCELLED_SENTINEL.to_owned());
                    }
                    let rgba = render_step_rgba_mode(
                        step,
                        textures,
                        vp,
                        out_w,
                        out_h,
                        options,
                        bg_rgb,
                        effective_transparent,
                        true,
                        &mut scratch_hi,
                    );
                    let img = RgbaImage::from_raw(out_w, out_h, rgba).ok_or_else(|| {
                        "Failed to construct RGBA frame buffer for PNG atlas pack.".to_owned()
                    })?;
                    let (name, frame_index) = if steps.len() <= 1 {
                        (label.to_owned(), -1)
                    } else if pack_cfg.use_indexes {
                        (label.to_owned(), idx as i32)
                    } else {
                        (format!("{label}_{idx:0digits$}"), -1)
                    };
                    sprites.push(SourceSprite {
                        name,
                        index: frame_index,
                        image: img,
                        split: None,
                        pad: None,
                    });
                    on_sub_progress(((idx as u32 + 1) * 75).min(step_count * 75));
                }
                if is_cancelled() {
                    return Err(CANCELLED_SENTINEL.to_owned());
                }
                let report = texture_packer::pack_sprites(
                    sprites,
                    dest_path,
                    label,
                    &pack_cfg,
                    AtlasVersion::V43,
                )?;
                written_files.extend(report.files);
                extra_warnings.extend(report.warnings);
                on_sub_progress(step_count * 100);
            } else {
                for (idx, step) in steps.iter().enumerate() {
                    if is_cancelled() {
                        for f in &written_files {
                            let _ = fs::remove_file(f);
                        }
                        return Err(CANCELLED_SENTINEL.to_owned());
                    }
                    let rgba = render_step_rgba_mode(
                        step,
                        textures,
                        vp,
                        out_w,
                        out_h,
                        options,
                        bg_rgb,
                        effective_transparent,
                        true,
                        &mut scratch_hi,
                    );
                    let bytes = media_export::encode_png(
                        &rgba,
                        out_w,
                        out_h,
                        effective_transparent,
                        options.compression,
                    )?;
                    let file_path = sequence_frame_path(dest_path, label, idx, steps.len(), "png");
                    if let Err(e) = fs::write(&file_path, bytes) {
                        for f in &written_files {
                            let _ = fs::remove_file(f);
                        }
                        return Err(format!(
                            "Failed to write PNG file `{}`: {e}",
                            file_path.display()
                        ));
                    }
                    written_files.push(file_path.to_string_lossy().into_owned());
                    on_sub_progress(((idx as u32 + 1) * 100).min(step_count * 100));
                }
            }
        }

        MediaExportFormat::Jpeg => {
            fs::create_dir_all(dest_path).map_err(|e| {
                format!(
                    "Failed to create output directory `{}`: {e}",
                    dest_path.display()
                )
            })?;
            for (idx, step) in steps.iter().enumerate() {
                if is_cancelled() {
                    for f in &written_files {
                        let _ = fs::remove_file(f);
                    }
                    return Err(CANCELLED_SENTINEL.to_owned());
                }
                let rgba = render_step_rgba_mode(
                    step,
                    textures,
                    vp,
                    out_w,
                    out_h,
                    options,
                    bg_rgb,
                    false,
                    false,
                    &mut scratch_hi,
                );
                let bytes = media_export::encode_jpeg(
                    &rgba,
                    out_w,
                    out_h,
                    options.media_quality.clamp(1, 100),
                )?;
                let file_path = sequence_frame_path(dest_path, label, idx, steps.len(), "jpg");
                if let Err(e) = fs::write(&file_path, bytes) {
                    for f in &written_files {
                        let _ = fs::remove_file(f);
                    }
                    return Err(format!(
                        "Failed to write JPEG file `{}`: {e}",
                        file_path.display()
                    ));
                }
                written_files.push(file_path.to_string_lossy().into_owned());
                on_sub_progress(((idx as u32 + 1) * 100).min(step_count * 100));
            }
        }

        MediaExportFormat::Psd => {
            fs::create_dir_all(dest_path).map_err(|e| {
                format!(
                    "Failed to create output directory `{}`: {e}",
                    dest_path.display()
                )
            })?;
            for (idx, step) in steps.iter().enumerate() {
                if is_cancelled() {
                    for f in &written_files {
                        let _ = fs::remove_file(f);
                    }
                    return Err(CANCELLED_SENTINEL.to_owned());
                }
                let composite = render_step_rgba_mode(
                    step,
                    textures,
                    vp,
                    out_w,
                    out_h,
                    options,
                    bg_rgb,
                    effective_transparent,
                    true,
                    &mut scratch_hi,
                );
                let layers = render_psd_layers_for_step(
                    step,
                    textures,
                    vp,
                    out_w,
                    out_h,
                    options,
                    bg_rgb,
                    &composite,
                    &mut scratch_hi,
                );
                let bytes = media_export::encode_psd(out_w, out_h, &layers, &composite)?;
                let file_path = sequence_frame_path(dest_path, label, idx, steps.len(), "psd");
                if let Err(e) = fs::write(&file_path, bytes) {
                    for f in &written_files {
                        let _ = fs::remove_file(f);
                    }
                    return Err(format!(
                        "Failed to write PSD file `{}`: {e}",
                        file_path.display()
                    ));
                }
                written_files.push(file_path.to_string_lossy().into_owned());
                on_sub_progress(((idx as u32 + 1) * 100).min(step_count * 100));
            }
        }

        MediaExportFormat::Apng => {
            let base_cs_ceil = (100.0 / (fps.max(1) as f64)).ceil() as u16;
            let mut apng_frames = Vec::with_capacity(steps.len());
            for (idx, step) in steps.iter().enumerate() {
                if is_cancelled() {
                    return Err(CANCELLED_SENTINEL.to_owned());
                }
                let rgba = render_step_rgba_mode(
                    step,
                    textures,
                    vp,
                    out_w,
                    out_h,
                    options,
                    bg_rgb,
                    effective_transparent,
                    true,
                    &mut scratch_hi,
                );
                let (delay_num, delay_den) = if options.pause_after > 1e-4
                    && step.delay_cs > base_cs_ceil.saturating_add(1)
                {
                    (step.delay_cs, 100u16)
                } else {
                    (1u16, fps.clamp(1, u16::MAX as u32) as u16)
                };
                apng_frames.push((rgba, delay_num, delay_den));
                on_sub_progress(((idx as u32 + 1) * 65).min(step_count * 65));
            }
            if is_cancelled() {
                return Err(CANCELLED_SENTINEL.to_owned());
            }
            let bytes = media_export::encode_apng(
                &apng_frames,
                out_w,
                out_h,
                effective_transparent,
                options.compression,
                options.forever,
            )?;
            on_sub_progress(step_count * 98);
            if is_cancelled() {
                return Err(CANCELLED_SENTINEL.to_owned());
            }
            if let Some(parent) = dest_path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent).map_err(|e| {
                        format!(
                            "Failed to create output directory `{}`: {e}",
                            parent.display()
                        )
                    })?;
                }
            }
            fs::write(dest_path, bytes)
                .map_err(|e| format!("Failed to write APNG file `{}`: {e}", dest_path.display()))?;
            written_files.push(dest_path.to_string_lossy().into_owned());
            on_sub_progress(step_count * 100);
        }

        MediaExportFormat::Avi | MediaExportFormat::Mov | MediaExportFormat::Mp4 => {
            let mut frames_rgba = Vec::with_capacity(steps.len());
            for (idx, step) in steps.iter().enumerate() {
                if is_cancelled() {
                    return Err(CANCELLED_SENTINEL.to_owned());
                }
                frames_rgba.push(render_step_rgba_mode(
                    step,
                    textures,
                    vp,
                    out_w,
                    out_h,
                    options,
                    bg_rgb,
                    effective_transparent,
                    true,
                    &mut scratch_hi,
                ));
                on_sub_progress(((idx as u32 + 1) * 65).min(step_count * 65));
            }
            if is_cancelled() {
                return Err(CANCELLED_SENTINEL.to_owned());
            }
            let frames_rgba =
                expand_video_pause_frames(frames_rgba, steps, fps, options.pause_after);
            let bytes = match fmt {
                MediaExportFormat::Avi => media_export::encode_avi(
                    &frames_rgba,
                    out_w,
                    out_h,
                    fps,
                    AviEncoding::parse(&options.video_encoding),
                    effective_transparent,
                    options.media_quality.clamp(1, 100),
                    options.compression,
                )?,
                MediaExportFormat::Mov => media_export::encode_mov(
                    &frames_rgba,
                    out_w,
                    out_h,
                    fps,
                    MovEncoding::parse(&options.video_encoding),
                    effective_transparent,
                    options.media_quality.clamp(1, 100),
                    options.compression,
                )?,
                MediaExportFormat::Mp4 => media_export::encode_mp4(
                    &frames_rgba,
                    out_w,
                    out_h,
                    fps,
                    Mp4Encoding::parse(&options.video_encoding),
                    options.media_quality.clamp(1, 100),
                )?,
                _ => unreachable!(),
            };
            on_sub_progress(step_count * 98);
            if is_cancelled() {
                return Err(CANCELLED_SENTINEL.to_owned());
            }
            if let Some(parent) = dest_path.parent() {
                if !parent.as_os_str().is_empty() {
                    fs::create_dir_all(parent).map_err(|e| {
                        format!(
                            "Failed to create output directory `{}`: {e}",
                            parent.display()
                        )
                    })?;
                }
            }
            fs::write(dest_path, bytes).map_err(|e| {
                format!(
                    "Failed to write {} file `{}`: {e}",
                    fmt.display_name(),
                    dest_path.display()
                )
            })?;
            written_files.push(dest_path.to_string_lossy().into_owned());
            on_sub_progress(step_count * 100);
        }
    }

    Ok((written_files, extra_warnings))
}

struct GifExportTask {
    dest_path: PathBuf,
    label: String,
    steps: Vec<SampledStep>,
}

pub struct GifExportPlan {
    format: MediaExportFormat,
    fps: u32,
    tasks: Vec<GifExportTask>,
    textures: Vec<LoadedTexture>,
    options: GifExportOptions,
    warnings: Vec<String>,
    open_target: Option<PathBuf>,
    total_frames: u32,
    initial_label: String,
}

/// Prepare and sample all animation frames for an image/video export (releases `SpineAsset`
/// afterwards so heavy rasterization & encoding run asynchronously with live progress/cancel).
pub fn prepare_gif_export_plan(
    asset: &SpineAsset,
    bone_colors: &HashMap<String, String>,
    session_active_skins: &[String],
    options: &GifExportOptions,
) -> Result<GifExportPlan, String> {
    let fmt = MediaExportFormat::from_str_lossy(&options.export_format);
    let raw_out = options.output_path.trim();
    if raw_out.is_empty() {
        return Err(format!(
            "Please select an output file or folder for {} export.",
            fmt.display_name()
        ));
    }
    if !options.render_images && !options.render_bones && !options.render_others {
        return Err("Enable at least one Render layer (Images, Bones, or Others).".to_owned());
    }

    let (min_fps, max_fps) = fmt.fps_bounds();
    let fps = options.fps.clamp(min_fps, max_fps);
    let animations = resolve_animations(asset, options)?;
    let skins = resolve_skins(asset, options, session_active_skins);
    let textures = if options.render_images {
        load_atlas_textures(asset)?
    } else {
        Vec::new()
    };
    // Use an isolated Skeleton + AnimationState so the live workspace playback track is never disturbed!
    let sampler = IsolatedGifSampler::new(asset)?;

    let input_stem = Path::new(&options.input)
        .file_stem()
        .and_then(|s| s.to_str())
        .map(sanitize_filename)
        .unwrap_or_else(|| "spine".to_owned());

    let ext = fmt.default_extension();
    let is_seq = fmt.is_sequence();
    let out_type = options.output_type.trim().to_ascii_lowercase();
    let mut tasks = Vec::new();
    let mut warnings = Vec::new();
    let open_target: Option<PathBuf>;

    match out_type.as_str() {
        "per_animation" => {
            let folder = resolve_output_folder_for_format(raw_out, fmt);
            open_target = Some(folder.clone());
            for (anim_name, duration) in &animations {
                let mut combined = Vec::new();
                for skin in &skins {
                    let mut seq = sample_sequence(
                        asset,
                        &sampler,
                        bone_colors,
                        anim_name,
                        *duration,
                        skin,
                        options,
                        fps,
                    )?;
                    combined.append(&mut seq);
                }
                let anim_part = if anim_name.is_empty() {
                    "setup".to_owned()
                } else {
                    sanitize_filename(anim_name)
                };
                let label = format!("{input_stem}-{anim_part}");
                let dest = if is_seq {
                    folder.join(&anim_part)
                } else {
                    folder.join(format!("{label}.{ext}"))
                };
                tasks.push(GifExportTask {
                    dest_path: dest,
                    label,
                    steps: combined,
                });
            }
        }
        "per_skin" => {
            let folder = resolve_output_folder_for_format(raw_out, fmt);
            open_target = Some(folder.clone());
            for skin in &skins {
                let mut combined = Vec::new();
                for (anim_name, duration) in &animations {
                    let mut seq = sample_sequence(
                        asset,
                        &sampler,
                        bone_colors,
                        anim_name,
                        *duration,
                        skin,
                        options,
                        fps,
                    )?;
                    combined.append(&mut seq);
                }
                let skin_part = sanitize_filename(&skin.label);
                let label = format!("{input_stem}-{skin_part}");
                let dest = if is_seq {
                    folder.join(&skin_part)
                } else {
                    folder.join(format!("{label}.{ext}"))
                };
                tasks.push(GifExportTask {
                    dest_path: dest,
                    label,
                    steps: combined,
                });
            }
        }
        "per_animation_and_skin" => {
            let folder = resolve_output_folder_for_format(raw_out, fmt);
            open_target = Some(folder.clone());
            for skin in &skins {
                let skin_part = sanitize_filename(&skin.label);
                for (anim_name, duration) in &animations {
                    let seq = sample_sequence(
                        asset,
                        &sampler,
                        bone_colors,
                        anim_name,
                        *duration,
                        skin,
                        options,
                        fps,
                    )?;
                    let anim_part = if anim_name.is_empty() {
                        "setup".to_owned()
                    } else {
                        sanitize_filename(anim_name)
                    };
                    let label = format!("{input_stem}-{skin_part}-{anim_part}");
                    let dest = if is_seq {
                        folder.join(&skin_part).join(&anim_part)
                    } else {
                        folder.join(format!("{label}.{ext}"))
                    };
                    tasks.push(GifExportTask {
                        dest_path: dest,
                        label,
                        steps: seq,
                    });
                }
            }
        }
        _ => {
            // "single_file" (or single output folder for image sequences)
            let (dest, label, open_dir) = if is_seq {
                let p = PathBuf::from(raw_out);
                let has_fmt_ext = p
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| fmt.matches_extension(e));
                if has_fmt_ext {
                    let dir = p
                        .parent()
                        .filter(|par| !par.as_os_str().is_empty())
                        .map(Path::to_path_buf)
                        .unwrap_or_else(|| PathBuf::from("."));
                    let stem = p
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .filter(|s| !s.is_empty())
                        .map(sanitize_filename)
                        .unwrap_or_else(|| input_stem.clone());
                    (dir.clone(), stem, Some(dir))
                } else {
                    (p.clone(), input_stem.clone(), Some(p))
                }
            } else {
                let dest = resolve_single_file_path_for_format(raw_out, &input_stem, fmt);
                let open_dir = dest.parent().map(Path::to_path_buf);
                let label = dest
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| input_stem.clone());
                (dest, label, open_dir)
            };
            open_target = open_dir;
            let mut combined = Vec::new();
            for skin in &skins {
                for (anim_name, duration) in &animations {
                    let mut seq = sample_sequence(
                        asset,
                        &sampler,
                        bone_colors,
                        anim_name,
                        *duration,
                        skin,
                        options,
                        fps,
                    )?;
                    combined.append(&mut seq);
                }
            }
            tasks.push(GifExportTask {
                dest_path: dest,
                label,
                steps: combined,
            });
        }
    }

    if options.fps < min_fps || options.fps > max_fps {
        warnings.push(format!(
            "FPS {} was clamped to {} (supported range {min_fps}–{max_fps} for {}).",
            options.fps,
            fps,
            fmt.display_name()
        ));
    }

    let total_frames: u32 = tasks.iter().map(|t| t.steps.len() as u32).sum();
    let initial_label = tasks
        .first()
        .map(|t| t.label.clone())
        .unwrap_or_else(|| input_stem.clone());

    Ok(GifExportPlan {
        format: fmt,
        fps,
        tasks,
        textures,
        options: options.clone(),
        warnings,
        open_target,
        total_frames: total_frames.max(1),
        initial_label,
    })
}

fn execute_gif_export_plan(
    mut plan: GifExportPlan,
    cancel_flag: Option<&AtomicBool>,
    mut on_progress: impl FnMut(&str, u32, u32, u32),
) -> Result<GifExportOutcome, String> {
    let total_frames = plan.total_frames.max(1);
    let total_sub: u64 = u64::from(total_frames) * 100;
    let mut completed_sub: u64 = 0;
    let mut written_files = Vec::new();

    for task in &plan.tasks {
        let task_frames = task.steps.len() as u32;
        let label = task.label.clone();
        let res = write_media_from_steps(
            plan.format,
            &task.dest_path,
            &task.label,
            &task.steps,
            &plan.textures,
            &plan.options,
            plan.fps,
            cancel_flag,
            |task_sub| {
                let done_sub = completed_sub + u64::from(task_sub);
                let pct = ((done_sub * 100) / total_sub).min(99) as u32;
                let cur = ((done_sub / 100) as u32).min(total_frames);
                on_progress(&label, cur, total_frames, pct);
            },
        );
        match res {
            Ok((mut files, mut task_warnings)) => {
                written_files.append(&mut files);
                plan.warnings.append(&mut task_warnings);
            }
            Err(err) => {
                // Remove any files written during a cancelled/failed multi-file export
                for written in &written_files {
                    let _ = fs::remove_file(written);
                }
                if !plan.format.is_sequence() {
                    let _ = fs::remove_file(&task.dest_path);
                }
                return Err(err);
            }
        }
        completed_sub += u64::from(task_frames) * 100;
    }

    on_progress(&plan.initial_label, total_frames, total_frames, 100);
    Ok(GifExportOutcome {
        files: written_files,
        warnings: plan.warnings,
        open_target: plan.open_target,
    })
}

/// Spawn a background worker thread for a prepared media export plan so the UI can display
/// real-time progress and cancel cleanly at any point.
pub fn start_gif_export_job(plan: GifExportPlan) -> GifExportProgress {
    let reg = gif_job_registry();
    let job_id = reg.next_id.fetch_add(1, Ordering::Relaxed);
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let initial = GifExportProgress {
        job_id,
        status: "running".to_owned(),
        label: plan.initial_label.clone(),
        current: 0,
        total: plan.total_frames,
        percent: 0,
        files: Vec::new(),
        warnings: plan.warnings.clone(),
        open_target: plan
            .open_target
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        error: None,
    };

    #[cfg(target_arch = "wasm32")]
    {
        if let Ok(mut jobs) = reg.jobs.lock() {
            if jobs.len() > 12 {
                let mut old_ids: Vec<u64> = jobs
                    .iter()
                    .filter(|(_, e)| e.progress.status != "running")
                    .map(|(&id, _)| id)
                    .collect();
                old_ids.sort_unstable();
                for id in old_ids.into_iter().take(6) {
                    jobs.remove(&id);
                }
            }
            jobs.insert(
                job_id,
                GifJobEntry {
                    progress: initial.clone(),
                    cancel_flag,
                    wasm_state: Some(WasmGifJobState {
                        plan,
                        next_task: 0,
                        completed_sub: 0,
                        written_files: Vec::new(),
                    }),
                },
            );
        }
        initial
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        if let Ok(mut jobs) = reg.jobs.lock() {
            // Keep registry bounded to the most recent completed jobs
            if jobs.len() > 12 {
                let mut old_ids: Vec<u64> = jobs
                    .iter()
                    .filter(|(_, e)| e.progress.status != "running")
                    .map(|(&id, _)| id)
                    .collect();
                old_ids.sort_unstable();
                for id in old_ids.into_iter().take(6) {
                    jobs.remove(&id);
                }
            }
            jobs.insert(
                job_id,
                GifJobEntry {
                    progress: initial.clone(),
                    cancel_flag: Arc::clone(&cancel_flag),
                },
            );
        }

        let open_after = plan.options.open_after_export;
        let dest_log = plan.options.output_path.clone();
        let fmt_name = plan.format.display_name();
        std::thread::spawn(move || {
            let result =
                execute_gif_export_plan(plan, Some(&cancel_flag), |label, cur, total, pct| {
                    if let Ok(mut jobs) = gif_job_registry().jobs.lock() {
                        if let Some(entry) = jobs.get_mut(&job_id) {
                            entry.progress.label = label.to_owned();
                            entry.progress.current = cur;
                            entry.progress.total = total;
                            entry.progress.percent = pct;
                        }
                    }
                });

            match result {
                Ok(outcome) => {
                    if open_after {
                        if let Some(ref target) = outcome.open_target {
                            crate::app_backend::open_folder_in_explorer(target);
                        }
                    }
                    crate::app_backend::append_app_log(
                        "INFO",
                        &format!("Exported {fmt_name} -> {dest_log}"),
                    );
                    if let Ok(mut jobs) = gif_job_registry().jobs.lock() {
                        if let Some(entry) = jobs.get_mut(&job_id) {
                            entry.progress.status = "done".to_owned();
                            entry.progress.current = entry.progress.total;
                            entry.progress.percent = 100;
                            entry.progress.files = outcome.files;
                            entry.progress.warnings = outcome.warnings;
                            entry.progress.open_target = outcome
                                .open_target
                                .map(|p| p.to_string_lossy().into_owned());
                            entry.progress.error = None;
                        }
                    }
                }
                Err(err) if err == CANCELLED_SENTINEL => {
                    crate::app_backend::append_app_log(
                        "INFO",
                        &format!("Export {fmt_name} cancelled by user"),
                    );
                    if let Ok(mut jobs) = gif_job_registry().jobs.lock() {
                        if let Some(entry) = jobs.get_mut(&job_id) {
                            entry.progress.status = "cancelled".to_owned();
                            entry.progress.error = None;
                        }
                    }
                }
                Err(err) => {
                    crate::app_backend::append_app_log(
                        "ERROR",
                        &format!("Export {fmt_name} failed: {err}"),
                    );
                    if let Ok(mut jobs) = gif_job_registry().jobs.lock() {
                        if let Some(entry) = jobs.get_mut(&job_id) {
                            entry.progress.status = "error".to_owned();
                            entry.progress.error = Some(err);
                        }
                    }
                }
            }
        });

        initial
    }
}

pub fn get_gif_export_job(job_id: u64) -> Result<GifExportProgress, String> {
    #[cfg(target_arch = "wasm32")]
    {
        let mut jobs = gif_job_registry()
            .jobs
            .lock()
            .map_err(|_| "GIF job registry is unavailable".to_owned())?;
        let entry = jobs
            .get_mut(&job_id)
            .ok_or_else(|| format!("GIF export job #{job_id} not found."))?;
        if entry.progress.status == "running" {
            if let Some(mut st) = entry.wasm_state.take() {
                if entry.cancel_flag.load(Ordering::Relaxed) {
                    for f in &st.written_files {
                        let _ = fs::remove_file(f);
                    }
                    entry.progress.status = "cancelled".to_owned();
                    entry.progress.error = None;
                    return Ok(entry.progress.clone());
                }
                if st.next_task < st.plan.tasks.len() {
                    let task = &st.plan.tasks[st.next_task];
                    let task_frames = task.steps.len() as u32;
                    let total_frames = st.plan.total_frames.max(1);
                    let total_sub = u64::from(total_frames) * 100;
                    let res = write_media_from_steps(
                        st.plan.format,
                        &task.dest_path,
                        &task.label,
                        &task.steps,
                        &st.plan.textures,
                        &st.plan.options,
                        st.plan.fps,
                        Some(&entry.cancel_flag),
                        |_| {},
                    );
                    match res {
                        Ok((mut files, mut warns)) => {
                            st.written_files.append(&mut files);
                            st.plan.warnings.append(&mut warns);
                            st.completed_sub += u64::from(task_frames) * 100;
                            st.next_task += 1;
                            if st.next_task >= st.plan.tasks.len() {
                                entry.progress.status = "done".to_owned();
                                entry.progress.current = total_frames;
                                entry.progress.percent = 100;
                                entry.progress.files = st.written_files;
                                entry.progress.warnings = st.plan.warnings;
                                entry.progress.open_target = st
                                    .plan
                                    .open_target
                                    .map(|p| p.to_string_lossy().into_owned());
                                entry.progress.error = None;
                            } else {
                                let pct = ((st.completed_sub * 100) / total_sub).min(99) as u32;
                                let cur = ((st.completed_sub / 100) as u32).min(total_frames);
                                entry.progress.label = st.plan.tasks[st.next_task].label.clone();
                                entry.progress.current = cur;
                                entry.progress.percent = pct;
                                entry.wasm_state = Some(st);
                            }
                        }
                        Err(err) if err == CANCELLED_SENTINEL => {
                            for f in &st.written_files {
                                let _ = fs::remove_file(f);
                            }
                            if !st.plan.format.is_sequence() {
                                let _ = fs::remove_file(&task.dest_path);
                            }
                            entry.progress.status = "cancelled".to_owned();
                            entry.progress.error = None;
                        }
                        Err(err) => {
                            for f in &st.written_files {
                                let _ = fs::remove_file(f);
                            }
                            if !st.plan.format.is_sequence() {
                                let _ = fs::remove_file(&task.dest_path);
                            }
                            entry.progress.status = "error".to_owned();
                            entry.progress.error = Some(err);
                        }
                    }
                } else {
                    entry.progress.status = "done".to_owned();
                    entry.progress.current = entry.progress.total;
                    entry.progress.percent = 100;
                    entry.progress.files = st.written_files;
                    entry.progress.warnings = st.plan.warnings;
                }
            }
        }
        Ok(entry.progress.clone())
    }

    #[cfg(not(target_arch = "wasm32"))]
    {
        let jobs = gif_job_registry()
            .jobs
            .lock()
            .map_err(|_| "GIF job registry is unavailable".to_owned())?;
        jobs.get(&job_id)
            .map(|entry| entry.progress.clone())
            .ok_or_else(|| format!("GIF export job #{job_id} not found."))
    }
}

pub fn cancel_gif_export_job(job_id: u64) -> Result<GifExportProgress, String> {
    let jobs = gif_job_registry()
        .jobs
        .lock()
        .map_err(|_| "GIF job registry is unavailable".to_owned())?;
    if let Some(entry) = jobs.get(&job_id) {
        entry.cancel_flag.store(true, Ordering::Relaxed);
        Ok(entry.progress.clone())
    } else {
        Err(format!("GIF export job #{job_id} not found."))
    }
}

/// Sample frames and estimate media output dimensions + file size for the interactive Preview pane.
pub fn prepare_gif_preview(
    asset: &SpineAsset,
    bone_colors: &HashMap<String, String>,
    session_active_skins: &[String],
    options: &GifExportOptions,
) -> Result<GifPreviewInit, String> {
    let fmt = MediaExportFormat::from_str_lossy(&options.export_format);
    let (min_fps, max_fps) = fmt.fps_bounds();
    let fps = options.fps.clamp(min_fps, max_fps);
    let animations = resolve_animations(asset, options)?;
    let skins = resolve_skins(asset, options, session_active_skins);

    let mut preview_opts = options.clone();
    // Preview shows 1 clean pass (not repeated N times) while still honoring Range & Include Last Frame
    preview_opts.animation_repeat = 1;
    preview_opts.render_images = true; // always include geometry for accurate auto-bounds
    preview_opts.render_bones = true; // always include bones so toggling Render: Bones is instant in JS!

    let first_skin = skins.first().cloned().unwrap_or_else(|| SkinSelection {
        label: "default".to_owned(),
        skins: Vec::new(),
    });

    let mut steps = Vec::new();
    let mut anim_label = String::new();
    let mut total_duration = 0.0f32;
    let preview_anims: Vec<(String, f32)> = if options.animations_mode.eq_ignore_ascii_case("all") {
        animations.clone()
    } else {
        animations.into_iter().take(1).collect()
    };
    // Sample on an isolated Skeleton + AnimationState so active workspace playback is never cleared!
    let sampler = IsolatedGifSampler::new(asset)?;

    for (anim_name, duration) in &preview_anims {
        if anim_label.is_empty() {
            anim_label = anim_name.clone();
        }
        total_duration += *duration;
        let mut seq = sample_sequence(
            asset,
            &sampler,
            bone_colors,
            anim_name,
            *duration,
            &first_skin,
            &preview_opts,
            fps,
        )?;
        steps.append(&mut seq);
        if steps.len() >= 600 {
            steps.truncate(600);
            break;
        }
    }

    if steps.is_empty() {
        return Err(format!(
            "No frames available for {} preview.",
            fmt.display_name()
        ));
    }

    // Compute auto bounds using exact options (respecting user's Render Images/Bones/Others flags)
    let mut auto_opts = options.clone();
    auto_opts.crop_enabled = false;
    let auto_vp = compute_viewport(&steps, &auto_opts);
    let eff_vp = compute_viewport(&steps, options);
    let (out_w, out_h) = compute_output_dimensions(eff_vp, options);

    // Quick 1-frame format probe to estimate realistic bytes-per-pixel compression ratio
    let mut bytes_per_pixel = match fmt {
        MediaExportFormat::Gif => 0.22f64,
        MediaExportFormat::Png | MediaExportFormat::Apng => 0.55f64,
        MediaExportFormat::Psd => 1.85f64,
        MediaExportFormat::Jpeg => 0.25f64,
        MediaExportFormat::Avi | MediaExportFormat::Mov => {
            if options.video_encoding.eq_ignore_ascii_case("raw") {
                if fmt.supports_transparency(&options.video_encoding) && options.transparent_bg {
                    4.0
                } else {
                    3.0
                }
            } else if options.video_encoding.eq_ignore_ascii_case("jpeg") {
                0.28
            } else {
                0.58
            }
        }
        MediaExportFormat::Mp4 => {
            if options.video_encoding.eq_ignore_ascii_case("mjpeg") {
                0.28
            } else {
                0.45
            }
        }
    };
    if let Ok(textures) = load_atlas_textures(asset) {
        let probe_idx = steps.len() / 2;
        let max_probe_dim = 280.0f32;
        let scale = (max_probe_dim / (out_w.max(out_h).max(1) as f32)).min(1.0);
        let pw = ((out_w as f32 * scale).round() as u32).clamp(8, 280);
        let ph = ((out_h as f32 * scale).round() as u32).clamp(8, 280);
        let bg_rgb = parse_hex_rgb(&options.background_color);
        let eff_trans =
            fmt.supports_transparency(&options.video_encoding) && options.transparent_bg;
        let mut scratch = Vec::new();
        let mut probe_opts = options.clone();
        probe_opts.multisample_aa = 1; // fast probe
        let rgba = render_step_rgba_mode(
            &steps[probe_idx],
            &textures,
            eff_vp,
            pw,
            ph,
            &probe_opts,
            bg_rgb,
            eff_trans,
            fmt != MediaExportFormat::Gif,
            &mut scratch,
        );
        let px_area = f64::from(pw * ph).max(1.0);
        match fmt {
            MediaExportFormat::Gif => {
                let max_colors = options.colors.clamp(2, 256) as usize;
                let alpha_threshold = options.alpha_threshold.min(255) as u8;
                let (palette, trans_idx) = build_palette(
                    std::slice::from_ref(&rgba),
                    max_colors,
                    options.transparent_bg,
                    alpha_threshold,
                    options.quality.clamp(1, 3),
                );
                let mut lookup = PaletteLookup::new(palette.clone(), trans_idx);
                let indices = map_frame_to_indices(
                    &rgba,
                    pw as usize,
                    ph as usize,
                    &mut lookup,
                    trans_idx,
                    options,
                );
                let single_gif = encode_gif89a(
                    pw as u16,
                    ph as u16,
                    &palette,
                    trans_idx,
                    false,
                    &[(indices, steps[probe_idx].delay_cs)],
                );
                let payload = single_gif.len().saturating_sub(800) as f64;
                if payload > 16.0 {
                    bytes_per_pixel = (payload / px_area).clamp(0.03, 1.35);
                }
            }
            MediaExportFormat::Png
            | MediaExportFormat::Apng
            | MediaExportFormat::Avi
            | MediaExportFormat::Mov
                if !options.video_encoding.eq_ignore_ascii_case("jpeg")
                    && !options.video_encoding.eq_ignore_ascii_case("raw") =>
            {
                if let Ok(png) =
                    media_export::encode_png(&rgba, pw, ph, eff_trans, options.compression)
                {
                    bytes_per_pixel = (png.len() as f64 / px_area).clamp(0.03, 4.2);
                }
            }
            MediaExportFormat::Jpeg | MediaExportFormat::Avi | MediaExportFormat::Mov
                if options.video_encoding.eq_ignore_ascii_case("jpeg")
                    || fmt == MediaExportFormat::Jpeg =>
            {
                if let Ok(jpg) =
                    media_export::encode_jpeg(&rgba, pw, ph, options.media_quality.clamp(1, 100))
                {
                    bytes_per_pixel = (jpg.len() as f64 / px_area).clamp(0.03, 3.0);
                }
            }
            MediaExportFormat::Mp4 => {
                if options.video_encoding.eq_ignore_ascii_case("mjpeg") {
                    if let Ok(jpg) = media_export::encode_jpeg(
                        &rgba,
                        pw,
                        ph,
                        options.media_quality.clamp(1, 100),
                    ) {
                        bytes_per_pixel = (jpg.len() as f64 / px_area).clamp(0.03, 3.0);
                    }
                } else {
                    // Pure-Rust H.264 I_PCM = ~1.5 bytes/px (YUV 4:2:0) unless ffmpeg compresses much smaller
                    bytes_per_pixel = 1.52;
                }
            }
            MediaExportFormat::Psd => {
                let layer_mult = if options.psd_layered {
                    (steps[probe_idx].batches.len().clamp(1, 12) as f64 * 0.25 + 1.0).min(3.5)
                } else {
                    1.15
                };
                if let Ok(png) = media_export::encode_png(&rgba, pw, ph, eff_trans, 1) {
                    bytes_per_pixel = ((png.len() as f64 / px_area) * layer_mult).clamp(0.15, 8.0);
                }
            }
            _ => {}
        }
    }

    let total_frames = steps.len() as u32;
    let repeat_factor = options.animation_repeat.clamp(1, 10) as f64;
    let overhead = match fmt {
        MediaExportFormat::Gif => 781.0,
        MediaExportFormat::Avi | MediaExportFormat::Mov | MediaExportFormat::Mp4 => 4096.0,
        _ => 256.0,
    };
    let interframe_scale = if fmt == MediaExportFormat::Gif {
        0.85
    } else {
        1.0
    };
    let estimated_bytes = (overhead
        + bytes_per_pixel
            * f64::from(out_w)
            * f64::from(out_h)
            * f64::from(total_frames)
            * repeat_factor
            * interframe_scale)
        .round()
        .max(512.0) as u64;

    let first_frame = GifPreviewFrame {
        frame_index: 0,
        time: steps[0].time,
        delay_cs: steps[0].delay_cs,
        batches: steps[0].batches.clone(),
        bones: steps[0].bones.clone(),
    };

    let start_frame = if options.range_enabled {
        options.range_start
    } else {
        0
    };
    let end_frame = start_frame + total_frames.saturating_sub(1);

    if let Ok(mut cache) = gif_preview_cache().lock() {
        *cache = Some(GifPreviewCache { steps });
    }

    Ok(GifPreviewInit {
        animation: anim_label,
        skin: first_skin.label,
        fps,
        duration: total_duration,
        total_frames,
        start_frame,
        end_frame,
        auto_bounds: GifBoundsInfo {
            min_x: auto_vp.min_x,
            min_y: auto_vp.min_y,
            width: auto_vp.width,
            height: auto_vp.height,
        },
        output_width: out_w,
        output_height: out_h,
        estimated_bytes,
        bytes_per_pixel,
        frame: first_frame,
    })
}

pub fn get_cached_gif_preview_frame(frame_index: u32) -> Result<GifPreviewFrame, String> {
    let guard = gif_preview_cache()
        .lock()
        .map_err(|_| "GIF preview cache is unavailable".to_owned())?;
    let cache = guard
        .as_ref()
        .ok_or_else(|| "GIF preview has not been initialized.".to_owned())?;
    if cache.steps.is_empty() {
        return Err("GIF preview has no frames.".to_owned());
    }
    let idx = (frame_index as usize).min(cache.steps.len() - 1);
    let step = &cache.steps[idx];
    Ok(GifPreviewFrame {
        frame_index: idx as u32,
        time: step.time,
        delay_cs: step.delay_cs,
        batches: step.batches.clone(),
        bones: step.bones.clone(),
    })
}

/// Execute a full Spine GIF export according to `options` synchronously.
pub fn export_spine_gif(
    asset: &SpineAsset,
    bone_colors: &HashMap<String, String>,
    session_active_skins: &[String],
    options: &GifExportOptions,
) -> Result<GifExportOutcome, String> {
    let plan = prepare_gif_export_plan(asset, bone_colors, session_active_skins, options)?;
    execute_gif_export_plan(plan, None, |_, _, _, _| {})
}

fn resolve_single_file_path_for_format(
    raw: &str,
    default_stem: &str,
    fmt: MediaExportFormat,
) -> PathBuf {
    let ext = fmt.default_extension();
    let p = PathBuf::from(raw);
    if fs::is_dir(&p) || raw.ends_with('\\') || raw.ends_with('/') {
        return p.join(format!("{default_stem}.{ext}"));
    }
    if p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| fmt.matches_extension(e))
    {
        p
    } else {
        let mut s = p.into_os_string();
        s.push(".");
        s.push(ext);
        PathBuf::from(s)
    }
}

fn resolve_output_folder_for_format(raw: &str, fmt: MediaExportFormat) -> PathBuf {
    let p = PathBuf::from(raw);
    let is_known_media_ext = p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        fmt.matches_extension(e)
            || matches!(
                e.to_ascii_lowercase().as_str(),
                "gif" | "png" | "apng" | "psd" | "jpg" | "jpeg" | "avi" | "mov" | "mp4"
            )
    });
    if is_known_media_ext {
        p.parent()
            .filter(|par| !par.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."))
    } else {
        p
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strict GIF89a + LZW verifier used in unit tests to guarantee byte-exact
    /// specification compliance across clear codes, 9..12-bit code growth, and sub-blocks.
    fn decode_lzw_subblocks(data: &[u8], min_code_size: u8) -> Result<Vec<u8>, String> {
        let clear = 1u16 << min_code_size;
        let eoi = clear + 1;

        // Unpack sub-blocks
        let mut packed = Vec::new();
        let mut pos = 0usize;
        while pos < data.len() {
            let len = data[pos] as usize;
            pos += 1;
            if len == 0 {
                break;
            }
            if pos + len > data.len() {
                return Err("Truncated LZW sub-block".to_owned());
            }
            packed.extend_from_slice(&data[pos..pos + len]);
            pos += len;
        }

        let mut bit_pos = 0usize;
        let read_code = |bit_pos: &mut usize, bits: usize| -> Option<u16> {
            let mut val = 0u32;
            for i in 0..bits {
                let b_idx = (*bit_pos + i) >> 3;
                if b_idx >= packed.len() {
                    return None;
                }
                let bit = (packed[b_idx] >> ((*bit_pos + i) & 7)) & 1;
                val |= (bit as u32) << i;
            }
            *bit_pos += bits;
            Some(val as u16)
        };

        let mut dict: Vec<Vec<u8>> = Vec::with_capacity(4096);
        let reset_dict = |dict: &mut Vec<Vec<u8>>| {
            dict.clear();
            for i in 0..clear {
                dict.push(vec![i as u8]);
            }
            dict.push(Vec::new()); // clear
            dict.push(Vec::new()); // eoi
        };
        reset_dict(&mut dict);
        let mut code_size = min_code_size as usize + 1;
        let mut prev: Option<Vec<u8>> = None;
        let mut out = Vec::new();

        while let Some(code) = read_code(&mut bit_pos, code_size) {
            if code == clear {
                reset_dict(&mut dict);
                code_size = min_code_size as usize + 1;
                prev = None;
                continue;
            }
            if code == eoi {
                break;
            }
            let entry = if (code as usize) < dict.len() {
                dict[code as usize].clone()
            } else if code as usize == dict.len() {
                let mut e = prev.clone().ok_or("Invalid KwKwK before first code")?;
                e.push(e[0]);
                e
            } else {
                return Err(format!(
                    "Out-of-range LZW code {code} (dict len {}, bits {code_size})",
                    dict.len()
                ));
            };
            out.extend_from_slice(&entry);
            if let Some(mut p) = prev {
                if dict.len() < 4096 {
                    p.push(entry[0]);
                    dict.push(p);
                    if dict.len() == (1 << code_size) && code_size < 12 {
                        code_size += 1;
                    }
                }
            }
            prev = Some(entry);
        }
        Ok(out)
    }

    #[test]
    fn gif_lzw_roundtrip_handles_code_growth_and_dictionary_reset() {
        // Large non-repetitive gradient + noise pattern forcing > 4096 LZW codes (dictionary resets!)
        let w = 128usize;
        let h = 128usize;
        let mut input = Vec::with_capacity(w * h);
        let mut seed = 0x1234_5678u32;
        for y in 0..h {
            for x in 0..w {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let v = if y < 64 {
                    ((x * 3 + y * 5) & 0xFF) as u8
                } else {
                    (seed >> 24) as u8
                };
                input.push(v);
            }
        }
        let mut table = LzwTable::new();
        let mut encoded = Vec::new();
        encode_lzw_frame(&mut encoded, &input, 8, &mut table);
        assert_eq!(encoded[0], 8);
        let decoded = decode_lzw_subblocks(&encoded[1..], 8).expect("LZW decode must succeed");
        assert_eq!(
            decoded, input,
            "LZW decoded pixels must match input byte-for-byte"
        );
    }

    #[test]
    fn gif89a_container_has_valid_headers_loop_and_trailer() {
        let palette = vec![[25, 224, 155], [255, 64, 64], [0, 0, 0]];
        let f1 = (vec![0u8, 1, 1, 0, 2, 2, 0, 1, 1], 2u16);
        let f2 = (vec![1u8, 0, 0, 1, 2, 2, 1, 0, 0], 2u16);
        let gif = encode_gif89a(3, 3, &palette, Some(2), true, &[f1, f2]);
        assert_eq!(&gif[0..6], b"GIF89a");
        assert_eq!(u16::from_le_bytes([gif[6], gif[7]]), 3);
        assert_eq!(u16::from_le_bytes([gif[8], gif[9]]), 3);
        assert!(gif.windows(11).any(|w| w == b"NETSCAPE2.0"));
        assert_eq!(*gif.last().unwrap(), 0x3B);
    }

    #[test]
    fn gif_export_works_for_spine_38_41_and_43_fixtures() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let tmp = std::env::temp_dir().join(format!("spine_gif_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        // 1) Spine 4.1 fixture (Hell_Fist)
        let dir41 = root.join("4.1.x export data test").join("Hell_Fist");
        if dir41.is_dir() {
            let skel = dir41.join("Hell_Fist.skel");
            let atlas = dir41.join("Hell_Fist.atlas");
            if skel.is_file() && atlas.is_file() {
                let asset = SpineAsset::load(&skel, Some(atlas.to_str().unwrap()))
                    .expect("load 4.1 fixture");
                let out_file = tmp.join("hell_fist_solid.gif");
                let opts = GifExportOptions {
                    input: skel.to_string_lossy().into_owned(),
                    atlas: Some(atlas.to_string_lossy().into_owned()),
                    animations_mode: "current".to_owned(),
                    animation_name: None,
                    current_animation: asset.data.animations().first().map(|a| a.name.clone()),
                    skins_mode: "current".to_owned(),
                    skin_name: None,
                    current_skins: Vec::new(),
                    output_type: "single_file".to_owned(),
                    output_path: out_file.to_string_lossy().into_owned(),
                    animation_repeat: 1,
                    pause_after: 0.0,
                    render_bones: true,
                    render_images: true,
                    render_others: true,
                    linear_filtering: true,
                    multisample_aa: 2,
                    crop_enabled: false,
                    crop_x: 0.0,
                    crop_y: 0.0,
                    crop_width: 0.0,
                    crop_height: 0.0,
                    size_mode: "fit".to_owned(),
                    size_value: 120.0,
                    range_enabled: true,
                    range_start: 0,
                    range_end: 4,
                    colors: 128,
                    color_dither: 50,
                    alpha_threshold: 8,
                    alpha_dither: 40,
                    transparent_bg: false,
                    background_color: "#19e09b".to_owned(),
                    quality: 8,
                    fps: 50,
                    forever: true,
                    include_last_frame: false,
                    open_after_export: false,
                    ..Default::default()
                };
                let res =
                    export_spine_gif(&asset, &HashMap::new(), &[], &opts).expect("export 4.1 GIF");
                assert_eq!(res.files.len(), 1);
                let data = fs::read(&out_file).expect("read gif");
                assert_eq!(&data[0..6], b"GIF89a");
                assert_eq!(*data.last().unwrap(), 0x3B);
                assert!(data.len() > 200);

                // Transparent + Crop enabled + FPS clamp warning check
                let out_crop = tmp.join("hell_fist_crop.gif");
                let mut opts_crop = opts.clone();
                opts_crop.output_path = out_crop.to_string_lossy().into_owned();
                opts_crop.transparent_bg = true;
                opts_crop.crop_enabled = true;
                opts_crop.crop_x = -120.0;
                opts_crop.crop_y = -40.0;
                opts_crop.crop_width = 240.0;
                opts_crop.crop_height = 200.0;
                opts_crop.size_mode = "scale".to_owned();
                opts_crop.size_value = 50.0;
                opts_crop.fps = 12; // below 24 -> should clamp to 24 with warning
                let res2 = export_spine_gif(&asset, &HashMap::new(), &[], &opts_crop)
                    .expect("export 4.1 cropped transparent GIF");
                assert!(!res2.warnings.is_empty());
                let data2 = fs::read(&out_crop).expect("read crop gif");
                assert_eq!(&data2[0..6], b"GIF89a");
                // 240 * 50% = 120, 200 * 50% = 100
                assert_eq!(u16::from_le_bytes([data2[6], data2[7]]), 120);
                assert_eq!(u16::from_le_bytes([data2[8], data2[9]]), 100);
            }
        }

        // 2) Spine 3.8 fixture
        let dir38 = root.join("3.8.75 export data test");
        if dir38.is_dir() {
            let entries: Vec<PathBuf> = fs::read_dir(&dir38)
                .unwrap()
                .into_iter()
                .map(|e| e.path())
                .collect();
            let skel = entries
                .iter()
                .find(|p| p.extension().is_some_and(|e| e == "skel" || e == "json"));
            let atlas = entries
                .iter()
                .find(|p| p.extension().is_some_and(|e| e == "atlas"));
            if let (Some(skel), Some(atlas)) = (skel, atlas) {
                let asset = SpineAsset::load(skel, Some(atlas.to_str().unwrap()))
                    .expect("load 3.8 fixture");
                let out_dir = tmp.join("per_anim");
                let opts = GifExportOptions {
                    input: skel.to_string_lossy().into_owned(),
                    atlas: Some(atlas.to_string_lossy().into_owned()),
                    animations_mode: "current".to_owned(),
                    animation_name: None,
                    current_animation: asset.data.animations().first().map(|a| a.name.clone()),
                    skins_mode: "current".to_owned(),
                    skin_name: None,
                    current_skins: Vec::new(),
                    output_type: "per_animation".to_owned(),
                    output_path: out_dir.to_string_lossy().into_owned(),
                    animation_repeat: 1,
                    pause_after: 0.1,
                    render_bones: false,
                    render_images: true,
                    render_others: false,
                    linear_filtering: false,
                    multisample_aa: 1,
                    crop_enabled: false,
                    crop_x: 0.0,
                    crop_y: 0.0,
                    crop_width: 0.0,
                    crop_height: 0.0,
                    size_mode: "width".to_owned(),
                    size_value: 96.0,
                    range_enabled: true,
                    range_start: 0,
                    range_end: 2,
                    colors: 64,
                    color_dither: 0,
                    alpha_threshold: 8,
                    alpha_dither: 0,
                    transparent_bg: true,
                    background_color: "#19e09b".to_owned(),
                    quality: 5,
                    fps: 50,
                    forever: true,
                    include_last_frame: true,
                    open_after_export: false,
                    ..Default::default()
                };
                let res =
                    export_spine_gif(&asset, &HashMap::new(), &[], &opts).expect("export 3.8 GIF");
                assert_eq!(res.files.len(), 1);
                let data = fs::read(&res.files[0]).expect("read 3.8 gif");
                assert_eq!(&data[0..6], b"GIF89a");
                assert_eq!(u16::from_le_bytes([data[6], data[7]]), 96);
            }
        }

        // 3) Preview init + cached frame + async job progress & cancel check on Crawler 4.1.17 JSON
        let crawler_dir = root.join("4.1.x export data test").join("Crawler");
        if crawler_dir.is_dir() {
            let skel = crawler_dir.join("crawler.json");
            let atlas = crawler_dir.join("crawler.atlas");
            if skel.is_file() && atlas.is_file() {
                let asset = SpineAsset::load(&skel, Some(atlas.to_str().unwrap()))
                    .expect("load Crawler 4.1.17 JSON fixture");
                let out_async = tmp.join("crawler_async.gif");
                let opts = GifExportOptions {
                    input: skel.to_string_lossy().into_owned(),
                    atlas: Some(atlas.to_string_lossy().into_owned()),
                    animations_mode: "current".to_owned(),
                    animation_name: None,
                    current_animation: asset.data.animations().first().map(|a| a.name.clone()),
                    skins_mode: "current".to_owned(),
                    skin_name: None,
                    current_skins: Vec::new(),
                    output_type: "single_file".to_owned(),
                    output_path: out_async.to_string_lossy().into_owned(),
                    animation_repeat: 1,
                    pause_after: 0.0,
                    render_bones: false,
                    render_images: true,
                    render_others: false,
                    linear_filtering: true,
                    multisample_aa: 1,
                    crop_enabled: false,
                    crop_x: 0.0,
                    crop_y: 0.0,
                    crop_width: 0.0,
                    crop_height: 0.0,
                    size_mode: "fit".to_owned(),
                    size_value: 120.0,
                    range_enabled: true,
                    range_start: 0,
                    range_end: 5,
                    colors: 64,
                    color_dither: 25,
                    alpha_threshold: 8,
                    alpha_dither: 20,
                    transparent_bg: true,
                    background_color: "#19e09b".to_owned(),
                    quality: 4,
                    fps: 50,
                    forever: true,
                    include_last_frame: false,
                    open_after_export: false,
                    ..Default::default()
                };

                let prev = prepare_gif_preview(&asset, &HashMap::new(), &[], &opts)
                    .expect("prepare gif preview on Crawler");
                assert_eq!(prev.total_frames, 6);
                assert!(prev.auto_bounds.width > 10.0 && prev.auto_bounds.height > 10.0);
                assert!(prev.estimated_bytes >= 512);
                let f2 = get_cached_gif_preview_frame(2).expect("cached preview frame 2");
                assert_eq!(f2.frame_index, 2);
                assert!(!f2.batches.is_empty());

                // Async job -> poll until done
                let plan = prepare_gif_export_plan(&asset, &HashMap::new(), &[], &opts)
                    .expect("prepare async plan");
                let started = start_gif_export_job(plan);
                assert_eq!(started.total, 6);
                let mut final_prog = started.clone();
                for _ in 0..200 {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    final_prog = get_gif_export_job(started.job_id).expect("poll progress");
                    if final_prog.status != "running" {
                        break;
                    }
                }
                assert_eq!(final_prog.status, "done");
                assert_eq!(final_prog.percent, 100);
                assert_eq!(final_prog.current, final_prog.total);
                assert!(out_async.is_file());

                // Cancel job test
                let out_cancel = tmp.join("crawler_cancelled.gif");
                let mut cancel_opts = opts.clone();
                cancel_opts.output_path = out_cancel.to_string_lossy().into_owned();
                cancel_opts.range_end = 40;
                cancel_opts.size_value = 320.0;
                cancel_opts.multisample_aa = 2;
                let plan_cancel =
                    prepare_gif_export_plan(&asset, &HashMap::new(), &[], &cancel_opts)
                        .expect("prepare cancel plan");
                let started_c = start_gif_export_job(plan_cancel);
                let _ = cancel_gif_export_job(started_c.job_id);
                let mut final_c = started_c.clone();
                for _ in 0..200 {
                    std::thread::sleep(std::time::Duration::from_millis(15));
                    final_c = get_gif_export_job(started_c.job_id).expect("poll cancelled");
                    if final_c.status != "running" {
                        break;
                    }
                }
                assert!(
                    final_c.status == "cancelled" || final_c.status == "done",
                    "Unexpected status: {}",
                    final_c.status
                );
                if final_c.status == "cancelled" {
                    assert!(
                        !out_cancel.exists(),
                        "Cancelled export must clean up partial file"
                    );
                }
            }
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn media_export_all_formats_end_to_end() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let crawler_dir = root.join("4.1.x export data test").join("Crawler");
        if !crawler_dir.is_dir() {
            return;
        }
        let skel = crawler_dir.join("crawler.json");
        let atlas = crawler_dir.join("crawler.atlas");
        if !skel.is_file() || !atlas.is_file() {
            return;
        }
        let asset =
            SpineAsset::load(&skel, Some(atlas.to_str().unwrap())).expect("load Crawler fixture");
        let first_anim = asset.data.animations().first().map(|a| a.name.clone());
        let tmp = std::env::temp_dir().join(format!("spine_media_all_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let base = GifExportOptions {
            input: skel.to_string_lossy().into_owned(),
            atlas: Some(atlas.to_string_lossy().into_owned()),
            current_animation: first_anim,
            size_mode: "fit".to_owned(),
            size_value: 64.0,
            range_enabled: true,
            range_start: 0,
            range_end: 2,
            transparent_bg: true,
            fps: 30,
            compression: 4,
            media_quality: 85,
            ..Default::default()
        };

        // 1. PNG sequence
        let mut png_opts = base.clone();
        png_opts.export_format = "png".to_owned();
        png_opts.output_path = tmp.join("png_seq").to_string_lossy().into_owned();
        let png_res = export_spine_gif(&asset, &HashMap::new(), &[], &png_opts).expect("PNG seq");
        assert_eq!(png_res.files.len(), 3);
        for f in &png_res.files {
            let b = fs::read(f).expect("read png");
            assert_eq!(&b[0..8], b"\x89PNG\r\n\x1a\n");
        }

        // 2. PNG + Texture Atlas Pack
        let mut pack_opts = base.clone();
        pack_opts.export_format = "png".to_owned();
        pack_opts.pack_atlas = true;
        pack_opts.output_path = tmp.join("png_packed").to_string_lossy().into_owned();
        let pack_res =
            export_spine_gif(&asset, &HashMap::new(), &[], &pack_opts).expect("PNG pack");
        assert!(pack_res.files.iter().any(|f| f.ends_with(".atlas")));
        assert!(pack_res.files.iter().any(|f| f.ends_with(".png")));

        // 3. APNG
        let mut apng_opts = base.clone();
        apng_opts.export_format = "apng".to_owned();
        apng_opts.output_path = tmp.join("anim.apng").to_string_lossy().into_owned();
        let apng_res = export_spine_gif(&asset, &HashMap::new(), &[], &apng_opts).expect("APNG");
        assert_eq!(apng_res.files.len(), 1);
        let apng_bytes = fs::read(&apng_res.files[0]).expect("read apng");
        assert_eq!(&apng_bytes[0..8], b"\x89PNG\r\n\x1a\n");
        assert!(apng_bytes.windows(4).any(|w| w == b"acTL"));
        assert!(apng_bytes.windows(4).any(|w| w == b"fdAT"));

        // 4. Layered PSD
        let mut psd_opts = base.clone();
        psd_opts.export_format = "psd".to_owned();
        psd_opts.psd_layered = true;
        psd_opts.range_end = 1;
        psd_opts.output_path = tmp.join("psd_seq").to_string_lossy().into_owned();
        let psd_res = export_spine_gif(&asset, &HashMap::new(), &[], &psd_opts).expect("PSD");
        assert_eq!(psd_res.files.len(), 2);
        let psd_bytes = fs::read(&psd_res.files[0]).expect("read psd");
        assert_eq!(&psd_bytes[0..4], b"8BPS");

        // 5. JPEG sequence
        let mut jpg_opts = base.clone();
        jpg_opts.export_format = "jpeg".to_owned();
        jpg_opts.output_path = tmp.join("jpg_seq").to_string_lossy().into_owned();
        let jpg_res = export_spine_gif(&asset, &HashMap::new(), &[], &jpg_opts).expect("JPEG");
        assert_eq!(jpg_res.files.len(), 3);
        let jpg_bytes = fs::read(&jpg_res.files[0]).expect("read jpg");
        assert_eq!(&jpg_bytes[0..2], &[0xFF, 0xD8]);

        // 6. AVI (PNG, JPEG, RAW)
        for enc in ["png", "jpeg", "raw"] {
            let mut avi_opts = base.clone();
            avi_opts.export_format = "avi".to_owned();
            avi_opts.video_encoding = enc.to_owned();
            avi_opts.output_path = tmp
                .join(format!("out_{enc}.avi"))
                .to_string_lossy()
                .into_owned();
            let res = export_spine_gif(&asset, &HashMap::new(), &[], &avi_opts)
                .unwrap_or_else(|e| panic!("AVI {enc} failed: {e}"));
            let b = fs::read(&res.files[0]).expect("read avi");
            assert_eq!(&b[0..4], b"RIFF");
            assert_eq!(&b[8..12], b"AVI ");
        }

        // 7. MOV (PNG, JPEG, RAW)
        for enc in ["png", "jpeg", "raw"] {
            let mut mov_opts = base.clone();
            mov_opts.export_format = "mov".to_owned();
            mov_opts.video_encoding = enc.to_owned();
            mov_opts.output_path = tmp
                .join(format!("out_{enc}.mov"))
                .to_string_lossy()
                .into_owned();
            let res = export_spine_gif(&asset, &HashMap::new(), &[], &mov_opts)
                .unwrap_or_else(|e| panic!("MOV {enc} failed: {e}"));
            let b = fs::read(&res.files[0]).expect("read mov");
            assert_eq!(&b[4..8], b"ftyp");
            assert!(b.windows(4).any(|w| w == b"moov"));
        }

        // 8. MP4 (H264 & MJPEG) + Preview FPS check (12 FPS allowed for non-GIF)
        for enc in ["h264", "mjpeg"] {
            let mut mp4_opts = base.clone();
            mp4_opts.export_format = "mp4".to_owned();
            mp4_opts.video_encoding = enc.to_owned();
            mp4_opts.fps = 12;
            mp4_opts.output_path = tmp
                .join(format!("out_{enc}.mp4"))
                .to_string_lossy()
                .into_owned();
            let prev = prepare_gif_preview(&asset, &HashMap::new(), &[], &mp4_opts)
                .expect("preview mp4 at 12fps");
            assert_eq!(prev.fps, 12);
            let res = export_spine_gif(&asset, &HashMap::new(), &[], &mp4_opts)
                .unwrap_or_else(|e| panic!("MP4 {enc} failed: {e}"));
            let b = fs::read(&res.files[0]).expect("read mp4");
            assert_eq!(&b[4..8], b"ftyp");
            assert!(b.windows(4).any(|w| w == b"moov"));
        }

        let _ = fs::remove_dir_all(&tmp);
    }
}
