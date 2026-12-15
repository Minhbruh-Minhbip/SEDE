//! Spine-compatible Texture Atlas Packer & Unpacker.
//!
//! Implements Spine Texture Packer semantics:
//! - Packing algorithms: MaxRects (`rectangles`, `polygons`) and `grid`
//! - Region preprocessing: scale resampling, strip whitespace X/Y (`alpha_threshold`),
//!   ignore blank images, exact pixel `alias` deduplication, 90° rotation
//! - Page sizing: `min_width`/`max_width`, `min_height`/`max_height`, Power of Two (`pot`),
//!   `square`, `multiple_of_four`, multi-page overflow splitting
//! - Pixel postprocessing: `duplicate_padding`, iterative RGB `bleed`, `premultiply_alpha` (PMA),
//!   output format quantization (`RGBA8888`, `RGB888`, `RGBA4444`, `RGB565`, `Alpha`), debug outlines
//! - Output `.atlas` serialization in Spine `3.8` or Spine `4.x` (`4.1`/`4.3`) formats.

use crate::atlas_io::{AtlasDoc, AtlasPage, AtlasRegion, AtlasVersion};
use crate::vfs as fs;
use image::{imageops::FilterType, GenericImageView, ImageBuffer, Rgba, RgbaImage};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TexturePackSettings {
    /// Packing mode: `"rectangles"`, `"polygons"`, or `"grid"`.
    pub packing: String,
    /// Allow 90° counter-clockwise rotation of regions for tighter packing.
    pub rotation: bool,
    pub padding_x: u32,
    pub padding_y: u32,
    pub edge_padding: bool,
    pub duplicate_padding: bool,
    pub strip_whitespace_x: bool,
    pub strip_whitespace_y: bool,
    pub alpha_threshold: u8,
    pub alias: bool,
    pub ignore_blank_images: bool,
    pub fast: bool,
    pub min_width: u32,
    pub min_height: u32,
    pub max_width: u32,
    pub max_height: u32,
    pub pot: bool,
    pub multiple_of_four: bool,
    pub square: bool,
    /// `"RGBA8888"`, `"RGB888"`, `"RGBA4444"`, `"RGB565"`, `"Alpha"`.
    pub output_format: String,
    pub scale: f32,
    pub scale_suffix: String,
    /// `"bicubic"`, `"bilinear"`, or `"nearest"`.
    pub scale_resampling: String,
    pub filter_min: String,
    pub filter_mag: String,
    /// `"ClampToEdge"` or `"Repeat"`.
    pub wrap_x: String,
    /// `"ClampToEdge"` or `"Repeat"`.
    pub wrap_y: String,
    pub premultiply_alpha: bool,
    pub bleed: bool,
    pub bleed_iterations: u32,
    pub atlas_extension: String,
    pub flatten_paths: bool,
    pub combine_subdirectories: bool,
    pub use_indexes: bool,
    pub debug: bool,
    /// When exporting a loaded skeleton: repack atlas regions using these settings
    /// instead of copying source atlas pages verbatim.
    pub repack: bool,
}

impl Default for TexturePackSettings {
    fn default() -> Self {
        Self {
            packing: "rectangles".to_owned(),
            rotation: true,
            padding_x: 2,
            padding_y: 2,
            edge_padding: true,
            duplicate_padding: false,
            strip_whitespace_x: false,
            strip_whitespace_y: false,
            alpha_threshold: 0,
            alias: true,
            ignore_blank_images: true,
            fast: false,
            min_width: 16,
            min_height: 16,
            max_width: 2048,
            max_height: 2048,
            pot: false,
            multiple_of_four: false,
            square: false,
            output_format: "RGBA8888".to_owned(),
            scale: 1.0,
            scale_suffix: String::new(),
            scale_resampling: "bicubic".to_owned(),
            filter_min: "Linear".to_owned(),
            filter_mag: "Linear".to_owned(),
            wrap_x: "ClampToEdge".to_owned(),
            wrap_y: "ClampToEdge".to_owned(),
            premultiply_alpha: false,
            bleed: true,
            bleed_iterations: 2,
            atlas_extension: ".atlas".to_owned(),
            flatten_paths: false,
            combine_subdirectories: false,
            use_indexes: true,
            debug: false,
            repack: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PackReport {
    pub files: Vec<String>,
    pub page_count: usize,
    pub page_sizes: Vec<[u32; 2]>,
    pub region_count: usize,
    pub aliased_count: usize,
    pub skipped_blank_count: usize,
    pub warnings: Vec<String>,
}

/// An unpacked, unrotated, straight-alpha sprite ready to be processed and packed.
#[derive(Debug, Clone)]
pub struct SourceSprite {
    pub name: String,
    pub index: i32,
    pub image: RgbaImage,
    pub split: Option<[i32; 4]>,
    pub pad: Option<[i32; 4]>,
}

#[derive(Debug, Clone)]
struct PreparedSprite {
    name: String,
    index: i32,
    /// Trimmed (and optionally scaled) RGBA image.
    image: RgbaImage,
    orig_w: u32,
    orig_h: u32,
    /// Left offset in original canvas.
    offset_x: u32,
    /// Bottom offset in original canvas (Spine atlas convention).
    offset_y: u32,
    split: Option<[i32; 4]>,
    pad: Option<[i32; 4]>,
    #[allow(dead_code)]
    pixel_hash: u64,
    aliases: Vec<AliasEntry>,
}

#[derive(Debug, Clone)]
struct AliasEntry {
    name: String,
    index: i32,
    orig_w: u32,
    orig_h: u32,
    offset_x: u32,
    offset_y: u32,
    split: Option<[i32; 4]>,
    pad: Option<[i32; 4]>,
}

#[derive(Debug, Clone, Copy)]
struct Rect {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

#[derive(Debug, Clone)]
struct PlacedRect {
    sprite_idx: usize,
    x: u32,
    y: u32,
    /// Packed width on the page (if rotated 90°, equals sprite height).
    packed_w: u32,
    /// Packed height on the page (if rotated 90°, equals sprite width).
    packed_h: u32,
    rotated: bool,
}

#[derive(Debug, Clone)]
struct PackedPage {
    width: u32,
    height: u32,
    placements: Vec<PlacedRect>,
}

fn fnv1a_rgba(img: &RgbaImage) -> u64 {
    let mut h: u64 = 14695981039346656037;
    h ^= img.width() as u64;
    h = h.wrapping_mul(1099511628211);
    h ^= img.height() as u64;
    h = h.wrapping_mul(1099511628211);
    for &b in img.as_raw() {
        h ^= b as u64;
        h = h.wrapping_mul(1099511628211);
    }
    h
}

fn unpremultiply_pixel(p: Rgba<u8>) -> Rgba<u8> {
    let a = p.0[3] as u32;
    if a == 0 {
        return Rgba([0, 0, 0, 0]);
    }
    if a == 255 {
        return p;
    }
    let r = ((p.0[0] as u32 * 255 + a / 2) / a).min(255) as u8;
    let g = ((p.0[1] as u32 * 255 + a / 2) / a).min(255) as u8;
    let b = ((p.0[2] as u32 * 255 + a / 2) / a).min(255) as u8;
    Rgba([r, g, b, p.0[3]])
}

/// Unpack every region from an existing Spine `.atlas` and its companion PNG page(s)
/// into full unrotated straight-alpha `SourceSprite`s (restoring original canvas dimensions).
pub fn unpack_atlas_to_sprites(atlas_path: &Path) -> Result<Vec<SourceSprite>, String> {
    let atlas_text = fs::read_to_string(atlas_path)
        .map_err(|e| format!("Failed to read atlas `{}`: {e}", atlas_path.display()))?;
    let doc = AtlasDoc::parse(&atlas_text)
        .map_err(|e| format!("Failed to parse atlas `{}`: {e}", atlas_path.display()))?;
    let atlas_dir = atlas_path.parent().unwrap_or_else(|| Path::new("."));
    let mut sprites = Vec::new();

    for page in &doc.pages {
        let page_path = atlas_dir.join(&page.image);
        let dyn_img = fs::open_image(&page_path).map_err(|e| {
            format!(
                "Failed to open atlas texture `{}`: {e}",
                page_path.display()
            )
        })?;
        let rgba = dyn_img.to_rgba8();
        let (pw, ph) = rgba.dimensions();

        for region in &page.regions {
            let rw = region.width.max(0) as u32;
            let rh = region.height.max(0) as u32;
            if rw == 0 || rh == 0 {
                continue;
            }
            let norm_rot = ((region.rotate % 360) + 360) % 360;
            let orig_w = (region.orig_width.max(region.width)).max(1) as u32;
            let orig_h = (region.orig_height.max(region.height)).max(1) as u32;
            let ox = region.offset_x.max(0) as u32;
            // Spine offset_y is distance from BOTTOM edge; convert to top-left offset.
            let top_y = orig_h
                .saturating_sub(region.offset_y.max(0) as u32)
                .saturating_sub(rh);

            let mut out = RgbaImage::from_pixel(orig_w, orig_h, Rgba([0, 0, 0, 0]));
            let rx = region.x.max(0) as u32;
            let ry = region.y.max(0) as u32;

            for py in 0..rh {
                for px in 0..rw {
                    let (ax, ay) = match norm_rot {
                        // Spine 90° CCW packed: packed footprint is (rh wide × rw tall).
                        90 => (rx + py, ry + (rw - 1 - px)),
                        180 => (rx + (rw - 1 - px), ry + (rh - 1 - py)),
                        270 => (rx + (rh - 1 - py), ry + px),
                        _ => (rx + px, ry + py),
                    };
                    if ax < pw && ay < ph {
                        let mut pixel = *rgba.get_pixel(ax, ay);
                        if page.pma {
                            pixel = unpremultiply_pixel(pixel);
                        }
                        let dst_x = ox + px;
                        let dst_y = top_y + py;
                        if dst_x < orig_w && dst_y < orig_h {
                            out.put_pixel(dst_x, dst_y, pixel);
                        }
                    }
                }
            }

            sprites.push(SourceSprite {
                name: region.name.clone(),
                index: region.index,
                image: out,
                split: region.split,
                pad: region.pad,
            });
        }
    }

    Ok(sprites)
}

/// Unpack a Spine `.atlas` into individual PNG files inside `out_dir`.
pub fn unpack_atlas_to_folder(atlas_path: &Path, out_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let sprites = unpack_atlas_to_sprites(atlas_path)?;
    fs::create_dir_all(out_dir).map_err(|e| {
        format!(
            "Failed to create output directory `{}`: {e}",
            out_dir.display()
        )
    })?;
    let mut written = Vec::with_capacity(sprites.len());
    for sp in sprites {
        let rel = if sp.index >= 0 {
            format!("{}_{}.png", sp.name, sp.index)
        } else {
            format!("{}.png", sp.name)
        };
        let dest = out_dir.join(rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create folder `{}`: {e}", parent.display()))?;
        }
        fs::save_png(&dest, &sp.image)
            .map_err(|e| format!("Failed to write unpacked PNG `{}`: {e}", dest.display()))?;
        written.push(dest);
    }
    Ok(written)
}

fn parse_name_and_index(raw_name: &str, use_indexes: bool) -> (String, i32) {
    if !use_indexes {
        return (raw_name.to_owned(), -1);
    }
    if let Some((prefix, suffix)) = raw_name.rsplit_once('_') {
        if !prefix.is_empty() && !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(idx) = suffix.parse::<i32>() {
                return (prefix.to_owned(), idx);
            }
        }
    }
    (raw_name.to_owned(), -1)
}

fn collect_png_files_recursive(
    _root: &Path,
    dir: &Path,
    combine_subdirs: bool,
    out: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|e| format!("Failed to read image folder `{}`: {e}", dir.display()))?;
    let mut paths: Vec<PathBuf> = entries.into_iter().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if fs::is_dir(&path) {
            if combine_subdirs {
                collect_png_files_recursive(_root, &path, true, out)?;
            }
        } else if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
        {
            out.push(path);
        }
    }
    Ok(())
}

/// Collect loose PNG images from `input_dir` as `SourceSprite`s.
pub fn load_folder_sprites(
    input_dir: &Path,
    settings: &TexturePackSettings,
) -> Result<Vec<SourceSprite>, String> {
    if !fs::is_dir(input_dir) {
        return Err(format!(
            "Image folder does not exist: {}",
            input_dir.display()
        ));
    }
    let mut files = Vec::new();
    collect_png_files_recursive(
        input_dir,
        input_dir,
        settings.combine_subdirectories,
        &mut files,
    )?;
    if files.is_empty() {
        return Err(format!("No PNG images found in `{}`.", input_dir.display()));
    }
    let mut sprites = Vec::with_capacity(files.len());
    for file in files {
        let img = fs::open_image(&file)
            .map_err(|e| format!("Failed to load PNG `{}`: {e}", file.display()))?
            .to_rgba8();
        let rel = if settings.flatten_paths {
            file.file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("image")
                .to_owned()
        } else {
            let rel_path = file.strip_prefix(input_dir).unwrap_or(&file);
            let no_ext = rel_path.with_extension("");
            no_ext.to_string_lossy().replace('\\', "/")
        };
        let (name, index) = parse_name_and_index(&rel, settings.use_indexes);
        sprites.push(SourceSprite {
            name,
            index,
            image: img,
            split: None,
            pad: None,
        });
    }
    Ok(sprites)
}

fn strip_whitespace(
    img: &RgbaImage,
    strip_x: bool,
    strip_y: bool,
    alpha_threshold: u8,
) -> Option<(RgbaImage, u32, u32, u32, u32)> {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let mut min_x = w;
    let mut max_x = 0u32;
    let mut min_y = h;
    let mut max_y = 0u32;
    let mut any_opaque = false;

    for y in 0..h {
        for x in 0..w {
            if img.get_pixel(x, y).0[3] > alpha_threshold {
                any_opaque = true;
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }

    if !any_opaque {
        return None;
    }

    let left = if strip_x { min_x } else { 0 };
    let right = if strip_x { max_x } else { w - 1 };
    let top = if strip_y { min_y } else { 0 };
    let bottom = if strip_y { max_y } else { h - 1 };
    let crop_w = right - left + 1;
    let crop_h = bottom - top + 1;

    let cropped = if left == 0 && top == 0 && crop_w == w && crop_h == h {
        img.clone()
    } else {
        img.view(left, top, crop_w, crop_h).to_image()
    };
    let offset_x = left;
    let offset_y = h - top - crop_h;
    Some((cropped, w, h, offset_x, offset_y))
}

fn resample_sprite(img: &RgbaImage, scale: f32, mode: &str) -> RgbaImage {
    if (scale - 1.0).abs() <= 1e-4 {
        return img.clone();
    }
    let nw = ((img.width() as f32 * scale).round() as u32).max(1);
    let nh = ((img.height() as f32 * scale).round() as u32).max(1);
    let filter = match mode.to_ascii_lowercase().as_str() {
        "nearest" => FilterType::Nearest,
        "bilinear" => FilterType::Triangle,
        _ => FilterType::Lanczos3,
    };
    image::imageops::resize(img, nw, nh, filter)
}

fn round_page_dim(val: u32, min_dim: u32, max_dim: u32, pot: bool, mult4: bool) -> u32 {
    let mut d = val.max(min_dim).max(1);
    if pot {
        d = d.next_power_of_two();
    } else if mult4 {
        d = (d + 3) & !3;
    }
    d.min(max_dim.max(min_dim).max(1))
}

// ── MaxRects Bin Packer ───────────────────────────────────────────────────────

struct MaxRectsBin {
    #[allow(dead_code)]
    width: u32,
    #[allow(dead_code)]
    height: u32,
    free_rects: Vec<Rect>,
}

impl MaxRectsBin {
    fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            free_rects: vec![Rect {
                x: 0,
                y: 0,
                w: width,
                h: height,
            }],
        }
    }

    fn find_best(
        &self,
        req_w: u32,
        req_h: u32,
        allow_rotate: bool,
        fast: bool,
    ) -> Option<(Rect, bool)> {
        let mut best_rect: Option<Rect> = None;
        let mut best_rot = false;
        let mut best_primary = u64::MAX;
        let mut best_secondary = u64::MAX;

        for fr in &self.free_rects {
            // Unrotated
            if req_w <= fr.w && req_h <= fr.h {
                let left_w = (fr.w - req_w) as u64;
                let left_h = (fr.h - req_h) as u64;
                let short_side = left_w.min(left_h);
                let long_side = left_w.max(left_h);
                let area_fit = (fr.w as u64 * fr.h as u64) - (req_w as u64 * req_h as u64);
                let (p, s) = if fast {
                    (short_side, long_side)
                } else {
                    (short_side, area_fit)
                };
                if p < best_primary || (p == best_primary && s < best_secondary) {
                    best_primary = p;
                    best_secondary = s;
                    best_rect = Some(Rect {
                        x: fr.x,
                        y: fr.y,
                        w: req_w,
                        h: req_h,
                    });
                    best_rot = false;
                }
            }
            // Rotated 90° CCW (footprint req_h × req_w)
            if allow_rotate && req_w != req_h && req_h <= fr.w && req_w <= fr.h {
                let left_w = (fr.w - req_h) as u64;
                let left_h = (fr.h - req_w) as u64;
                let short_side = left_w.min(left_h);
                let long_side = left_w.max(left_h);
                let area_fit = (fr.w as u64 * fr.h as u64) - (req_w as u64 * req_h as u64);
                let (p, s) = if fast {
                    (short_side, long_side)
                } else {
                    (short_side, area_fit)
                };
                if p < best_primary || (p == best_primary && s < best_secondary) {
                    best_primary = p;
                    best_secondary = s;
                    best_rect = Some(Rect {
                        x: fr.x,
                        y: fr.y,
                        w: req_h,
                        h: req_w,
                    });
                    best_rot = true;
                }
            }
        }
        best_rect.map(|r| (r, best_rot))
    }

    fn place(&mut self, used: Rect) {
        let mut next_free = Vec::with_capacity(self.free_rects.len() + 4);
        for fr in &self.free_rects {
            if !rects_intersect(*fr, used) {
                next_free.push(*fr);
                continue;
            }
            if used.x < fr.x + fr.w && used.x + used.w > fr.x {
                if used.y > fr.y && used.y < fr.y + fr.h {
                    next_free.push(Rect {
                        x: fr.x,
                        y: fr.y,
                        w: fr.w,
                        h: used.y - fr.y,
                    });
                }
                if used.y + used.h < fr.y + fr.h {
                    next_free.push(Rect {
                        x: fr.x,
                        y: used.y + used.h,
                        w: fr.w,
                        h: (fr.y + fr.h) - (used.y + used.h),
                    });
                }
            }
            if used.y < fr.y + fr.h && used.y + used.h > fr.y {
                if used.x > fr.x && used.x < fr.x + fr.w {
                    next_free.push(Rect {
                        x: fr.x,
                        y: fr.y,
                        w: used.x - fr.x,
                        h: fr.h,
                    });
                }
                if used.x + used.w < fr.x + fr.w {
                    next_free.push(Rect {
                        x: used.x + used.w,
                        y: fr.y,
                        w: (fr.x + fr.w) - (used.x + used.w),
                        h: fr.h,
                    });
                }
            }
        }
        // Prune any free rectangle completely contained inside another free rectangle.
        let mut pruned = Vec::with_capacity(next_free.len());
        'outer: for (i, a) in next_free.iter().enumerate() {
            if a.w == 0 || a.h == 0 {
                continue;
            }
            for (j, b) in next_free.iter().enumerate() {
                if i != j && rect_contains(*b, *a) {
                    continue 'outer;
                }
            }
            pruned.push(*a);
        }
        self.free_rects = pruned;
    }
}

fn rects_intersect(a: Rect, b: Rect) -> bool {
    a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y
}

fn rect_contains(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.x + inner.w <= outer.x + outer.w
        && inner.y + inner.h <= outer.y + outer.h
}

fn try_pack_single_page_maxrects(
    sprites: &[PreparedSprite],
    order: &[usize],
    page_w: u32,
    page_h: u32,
    settings: &TexturePackSettings,
) -> (Vec<PlacedRect>, Vec<usize>) {
    let edge_x = if settings.edge_padding {
        settings.padding_x
    } else {
        0
    };
    let edge_y = if settings.edge_padding {
        settings.padding_y
    } else {
        0
    };
    let dup = if settings.duplicate_padding { 1 } else { 0 };
    let usable_w = page_w.saturating_sub(edge_x * 2);
    let usable_h = page_h.saturating_sub(edge_y * 2);
    let mut bin = MaxRectsBin::new(usable_w + settings.padding_x, usable_h + settings.padding_y);

    let mut placed = Vec::with_capacity(order.len());
    let mut remaining = Vec::new();
    for &idx in order {
        let sp = &sprites[idx];
        let req_w = sp.image.width() + dup * 2 + settings.padding_x;
        let req_h = sp.image.height() + dup * 2 + settings.padding_y;
        if let Some((rect, rotated)) = bin.find_best(req_w, req_h, settings.rotation, settings.fast)
        {
            bin.place(rect);
            let packed_w = if rotated {
                sp.image.height()
            } else {
                sp.image.width()
            };
            let packed_h = if rotated {
                sp.image.width()
            } else {
                sp.image.height()
            };
            placed.push(PlacedRect {
                sprite_idx: idx,
                x: edge_x + rect.x + dup,
                y: edge_y + rect.y + dup,
                packed_w,
                packed_h,
                rotated,
            });
        } else {
            remaining.push(idx);
        }
    }
    (placed, remaining)
}

fn pack_pages_grid(
    sprites: &[PreparedSprite],
    order: &[usize],
    settings: &TexturePackSettings,
) -> Result<Vec<PackedPage>, String> {
    let max_w = settings.max_width.max(settings.min_width).max(16);
    let max_h = settings.max_height.max(settings.min_height).max(16);
    let edge_x = if settings.edge_padding {
        settings.padding_x
    } else {
        0
    };
    let edge_y = if settings.edge_padding {
        settings.padding_y
    } else {
        0
    };
    let dup = if settings.duplicate_padding { 1 } else { 0 };

    let cell_w =
        sprites.iter().map(|s| s.image.width()).max().unwrap_or(1) + dup * 2 + settings.padding_x;
    let cell_h =
        sprites.iter().map(|s| s.image.height()).max().unwrap_or(1) + dup * 2 + settings.padding_y;
    let cols = ((max_w.saturating_sub(edge_x * 2) + settings.padding_x) / cell_w.max(1)).max(1);
    let rows = ((max_h.saturating_sub(edge_y * 2) + settings.padding_y) / cell_h.max(1)).max(1);
    let per_page = (cols * rows) as usize;

    let mut pages = Vec::new();
    for chunk in order.chunks(per_page) {
        let used_cols = (chunk.len() as u32).min(cols);
        let used_rows = (chunk.len() as u32).div_ceil(cols);
        let raw_w = edge_x * 2 + used_cols * cell_w - settings.padding_x;
        let raw_h = edge_y * 2 + used_rows * cell_h - settings.padding_y;
        let mut pw = round_page_dim(
            raw_w,
            settings.min_width,
            max_w,
            settings.pot,
            settings.multiple_of_four,
        );
        let mut ph = round_page_dim(
            raw_h,
            settings.min_height,
            max_h,
            settings.pot,
            settings.multiple_of_four,
        );
        if settings.square {
            let side = pw.max(ph).min(max_w.min(max_h));
            pw = side;
            ph = side;
        }
        let mut placements = Vec::with_capacity(chunk.len());
        for (i, &idx) in chunk.iter().enumerate() {
            let c = (i as u32) % cols;
            let r = (i as u32) / cols;
            let sp = &sprites[idx];
            placements.push(PlacedRect {
                sprite_idx: idx,
                x: edge_x + c * cell_w + dup,
                y: edge_y + r * cell_h + dup,
                packed_w: sp.image.width(),
                packed_h: sp.image.height(),
                rotated: false,
            });
        }
        pages.push(PackedPage {
            width: pw,
            height: ph,
            placements,
        });
    }
    Ok(pages)
}

fn pack_pages_maxrects(
    sprites: &[PreparedSprite],
    order: &[usize],
    settings: &TexturePackSettings,
) -> Result<Vec<PackedPage>, String> {
    let max_w = settings.max_width.max(settings.min_width).max(16);
    let max_h = settings.max_height.max(settings.min_height).max(16);
    let edge_x = if settings.edge_padding {
        settings.padding_x
    } else {
        0
    };
    let edge_y = if settings.edge_padding {
        settings.padding_y
    } else {
        0
    };
    let dup = if settings.duplicate_padding { 1 } else { 0 };

    // Verify every single sprite fits within max page size.
    for &idx in order {
        let sp = &sprites[idx];
        let need_w = sp.image.width() + dup * 2 + edge_x * 2;
        let need_h = sp.image.height() + dup * 2 + edge_y * 2;
        let fits_normal = need_w <= max_w && need_h <= max_h;
        let fits_rot = settings.rotation && need_h <= max_w && need_w <= max_h;
        if !fits_normal && !fits_rot {
            return Err(format!(
                "Image `{}` ({}x{}) exceeds Max Page Size ({max_w}x{max_h}). Increase Max Width/Height or reduce Scale.",
                sp.name,
                sp.image.width(),
                sp.image.height()
            ));
        }
    }

    let mut pages = Vec::new();
    let mut pending: Vec<usize> = order.to_vec();

    while !pending.is_empty() {
        // First pack on max canvas to see what fits on this page, then shrink to tightest valid dimensions.
        let (max_placed, remaining) =
            try_pack_single_page_maxrects(sprites, &pending, max_w, max_h, settings);
        if max_placed.is_empty() {
            return Err("Texture Packer failed to place remaining sprites on page.".to_owned());
        }

        let mut best_placed = max_placed;

        // Shrink tightly to used bounds first (or search candidate POT / tight sizes).
        let shrink_to_used = |placements: &[PlacedRect]| -> (u32, u32) {
            let mut used_w = 0u32;
            let mut used_h = 0u32;
            for p in placements {
                used_w = used_w.max(p.x + p.packed_w + dup + edge_x);
                used_h = used_h.max(p.y + p.packed_h + dup + edge_y);
            }
            let mut w = round_page_dim(
                used_w,
                settings.min_width,
                max_w,
                settings.pot,
                settings.multiple_of_four,
            );
            let mut h = round_page_dim(
                used_h,
                settings.min_height,
                max_h,
                settings.pot,
                settings.multiple_of_four,
            );
            if settings.square {
                let side = w.max(h).min(max_w.min(max_h));
                w = side;
                h = side;
            }
            (w, h)
        };

        let (mut best_w, mut best_h) = shrink_to_used(&best_placed);

        // If all pending items fit on this page, also test compact power-of-two / area-minimizing candidates!
        if remaining.is_empty() && !settings.fast {
            let page_indices: Vec<usize> = best_placed.iter().map(|p| p.sprite_idx).collect();
            let total_area: u64 = page_indices
                .iter()
                .map(|&i| {
                    (sprites[i].image.width() + settings.padding_x + dup * 2) as u64
                        * (sprites[i].image.height() + settings.padding_y + dup * 2) as u64
                })
                .sum();
            let best_area = best_w as u64 * best_h as u64;
            let mut cand_dims = Vec::new();
            if settings.pot {
                let mut w = settings.min_width.max(16).next_power_of_two();
                while w <= max_w {
                    let mut h = settings.min_height.max(16).next_power_of_two();
                    while h <= max_h {
                        if (!settings.square || w == h)
                            && (w as u64 * h as u64) >= total_area
                            && (w as u64 * h as u64) < best_area
                        {
                            cand_dims.push((w, h));
                        }
                        if h == max_h {
                            break;
                        }
                        h = (h * 2).min(max_h);
                    }
                    if w == max_w {
                        break;
                    }
                    w = (w * 2).min(max_w);
                }
            } else {
                let side = ((total_area as f64).sqrt().ceil() as u32).max(settings.min_width);
                for &(fw, fh) in &[(1.0, 1.0), (1.25, 0.9), (0.9, 1.25), (1.5, 0.8), (0.8, 1.5)] {
                    let cw = round_page_dim(
                        ((side as f64 * fw).ceil() as u32).min(max_w),
                        settings.min_width,
                        max_w,
                        false,
                        settings.multiple_of_four,
                    );
                    let ch = round_page_dim(
                        ((side as f64 * fh).ceil() as u32).min(max_h),
                        settings.min_height,
                        max_h,
                        false,
                        settings.multiple_of_four,
                    );
                    if !settings.square || cw == ch {
                        cand_dims.push((cw, ch));
                    }
                }
            }
            cand_dims.sort_by_key(|&(w, h)| w as u64 * h as u64);
            for (cw, ch) in cand_dims {
                if (cw as u64 * ch as u64) >= best_area {
                    break;
                }
                let (trial_placed, trial_rem) =
                    try_pack_single_page_maxrects(sprites, &pending, cw, ch, settings);
                if trial_rem.is_empty() {
                    let (sw, sh) = shrink_to_used(&trial_placed);
                    let area = sw as u64 * sh as u64;
                    if area < best_area {
                        best_w = sw;
                        best_h = sh;
                        best_placed = trial_placed;
                        break;
                    }
                }
            }
        }

        pages.push(PackedPage {
            width: best_w,
            height: best_h,
            placements: best_placed,
        });
        pending = remaining;
    }

    Ok(pages)
}

/// Iterative RGB color bleed into transparent pixels to prevent dark filtering fringes.
fn apply_bleed(img: &mut RgbaImage, iterations: u32) {
    let iters = iterations.clamp(1, 8);
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return;
    }
    let len = (w * h) as usize;
    let mut solid: Vec<bool> = Vec::with_capacity(len);
    for p in img.pixels() {
        solid.push(p.0[3] > 0);
    }

    for _ in 0..iters {
        let prev_raw = img.as_raw().to_vec();
        let prev_solid = solid.clone();
        let mut changed = false;

        for y in 0..h {
            for x in 0..w {
                let idx = (y * w + x) as usize;
                if prev_solid[idx] {
                    continue;
                }
                let mut r_sum = 0u32;
                let mut g_sum = 0u32;
                let mut b_sum = 0u32;
                let mut count = 0u32;

                let y0 = y.saturating_sub(1);
                let y1 = (y + 1).min(h - 1);
                let x0 = x.saturating_sub(1);
                let x1 = (x + 1).min(w - 1);
                for ny in y0..=y1 {
                    for nx in x0..=x1 {
                        if nx == x && ny == y {
                            continue;
                        }
                        let nidx = (ny * w + nx) as usize;
                        if prev_solid[nidx] {
                            let off = nidx * 4;
                            r_sum += prev_raw[off] as u32;
                            g_sum += prev_raw[off + 1] as u32;
                            b_sum += prev_raw[off + 2] as u32;
                            count += 1;
                        }
                    }
                }
                if let Some(r_avg) = r_sum.checked_div(count) {
                    let p = img.get_pixel_mut(x, y);
                    p.0[0] = r_avg as u8;
                    p.0[1] = (g_sum / count) as u8;
                    p.0[2] = (b_sum / count) as u8;
                    solid[idx] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

fn apply_premultiply_alpha(img: &mut RgbaImage) {
    for p in img.pixels_mut() {
        let a = p.0[3] as u32;
        p.0[0] = ((p.0[0] as u32 * a + 127) / 255) as u8;
        p.0[1] = ((p.0[1] as u32 * a + 127) / 255) as u8;
        p.0[2] = ((p.0[2] as u32 * a + 127) / 255) as u8;
    }
}

fn apply_output_format(img: &mut RgbaImage, format: &str) {
    match format {
        "RGB888" => {
            for p in img.pixels_mut() {
                p.0[3] = 255;
            }
        }
        "RGBA4444" => {
            for p in img.pixels_mut() {
                for ch in &mut p.0 {
                    *ch = (*ch & 0xF0) | (*ch >> 4);
                }
            }
        }
        "RGB565" => {
            for p in img.pixels_mut() {
                p.0[0] = (p.0[0] & 0xF8) | (p.0[0] >> 5);
                p.0[1] = (p.0[1] & 0xFC) | (p.0[1] >> 6);
                p.0[2] = (p.0[2] & 0xF8) | (p.0[2] >> 5);
                p.0[3] = 255;
            }
        }
        "Alpha" => {
            for p in img.pixels_mut() {
                p.0[0] = 255;
                p.0[1] = 255;
                p.0[2] = 255;
            }
        }
        _ => {} // RGBA8888
    }
}

fn draw_debug_rect(img: &mut RgbaImage, x: u32, y: u32, w: u32, h: u32) {
    if w == 0 || h == 0 {
        return;
    }
    let (pw, ph) = img.dimensions();
    let mag = Rgba([255, 0, 255, 255]);
    for dx in 0..w {
        let px = x + dx;
        if px < pw {
            if y < ph {
                img.put_pixel(px, y, mag);
            }
            if y + h - 1 < ph {
                img.put_pixel(px, y + h - 1, mag);
            }
        }
    }
    for dy in 0..h {
        let py = y + dy;
        if py < ph {
            if x < pw {
                img.put_pixel(x, py, mag);
            }
            if x + w - 1 < pw {
                img.put_pixel(x + w - 1, py, mag);
            }
        }
    }
}

fn repeat_string(wrap_x: &str, wrap_y: &str) -> String {
    match (
        wrap_x.eq_ignore_ascii_case("Repeat"),
        wrap_y.eq_ignore_ascii_case("Repeat"),
    ) {
        (true, true) => "xy".to_owned(),
        (true, false) => "x".to_owned(),
        (false, true) => "y".to_owned(),
        (false, false) => "none".to_owned(),
    }
}

/// Core Spine Texture Packer pipeline.
pub fn pack_sprites(
    sprites: Vec<SourceSprite>,
    out_dir: &Path,
    atlas_base_name: &str,
    settings: &TexturePackSettings,
    target_version: AtlasVersion,
) -> Result<PackReport, String> {
    if sprites.is_empty() {
        return Err("No images to pack into texture atlas.".to_owned());
    }
    fs::create_dir_all(out_dir).map_err(|e| {
        format!(
            "Failed to create output folder `{}`: {e}",
            out_dir.display()
        )
    })?;

    let scale = settings.scale.clamp(0.05, 8.0);
    let mut prepared: Vec<PreparedSprite> = Vec::new();
    let mut hash_buckets: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut aliased_count = 0usize;
    let mut skipped_blank_count = 0usize;
    let mut warnings = Vec::new();

    for sp in sprites {
        let scaled_img = resample_sprite(&sp.image, scale, &settings.scale_resampling);
        let stripped = strip_whitespace(
            &scaled_img,
            settings.strip_whitespace_x,
            settings.strip_whitespace_y,
            settings.alpha_threshold,
        );
        let (trimmed, orig_w, orig_h, offset_x, offset_y) = match stripped {
            Some(v) => v,
            None => {
                if settings.ignore_blank_images {
                    skipped_blank_count += 1;
                    continue;
                }
                let (w, h) = scaled_img.dimensions();
                (scaled_img, w.max(1), h.max(1), 0, 0)
            }
        };

        let hash = fnv1a_rgba(&trimmed);
        if settings.alias {
            if let Some(bucket) = hash_buckets.get(&hash) {
                if let Some(&existing_idx) = bucket.iter().find(|&&i| {
                    prepared[i].image.dimensions() == trimmed.dimensions()
                        && prepared[i].image.as_raw() == trimmed.as_raw()
                }) {
                    prepared[existing_idx].aliases.push(AliasEntry {
                        name: sp.name,
                        index: sp.index,
                        orig_w,
                        orig_h,
                        offset_x,
                        offset_y,
                        split: sp.split,
                        pad: sp.pad,
                    });
                    aliased_count += 1;
                    continue;
                }
            }
        }

        let new_idx = prepared.len();
        prepared.push(PreparedSprite {
            name: sp.name,
            index: sp.index,
            image: trimmed,
            orig_w,
            orig_h,
            offset_x,
            offset_y,
            split: sp.split,
            pad: sp.pad,
            pixel_hash: hash,
            aliases: Vec::new(),
        });
        hash_buckets.entry(hash).or_default().push(new_idx);
    }

    if prepared.is_empty() {
        return Err("All input images were blank and skipped by Ignore Blank Images.".to_owned());
    }

    // Sort descending by max side / area for optimal MaxRects packing (or alphabetical for Grid).
    let mut order: Vec<usize> = (0..prepared.len()).collect();
    if settings.packing.eq_ignore_ascii_case("grid") {
        order.sort_by(|&a, &b| {
            prepared[a]
                .name
                .cmp(&prepared[b].name)
                .then_with(|| prepared[a].index.cmp(&prepared[b].index))
        });
    } else {
        order.sort_by(|&a, &b| {
            let sa = &prepared[a].image;
            let sb = &prepared[b].image;
            let max_a = sa.width().max(sa.height());
            let max_b = sb.width().max(sb.height());
            let area_a = sa.width() as u64 * sa.height() as u64;
            let area_b = sb.width() as u64 * sb.height() as u64;
            max_b
                .cmp(&max_a)
                .then_with(|| area_b.cmp(&area_a))
                .then_with(|| prepared[a].name.cmp(&prepared[b].name))
        });
    }

    let pages = if settings.packing.eq_ignore_ascii_case("grid") {
        pack_pages_grid(&prepared, &order, settings)?
    } else {
        pack_pages_maxrects(&prepared, &order, settings)?
    };

    if pages.len() > 1 {
        warnings.push(format!(
            "Texture atlas split across {} pages (max {}x{}).",
            pages.len(),
            settings.max_width,
            settings.max_height
        ));
    }

    let clean_base = format!("{}{}", atlas_base_name, settings.scale_suffix);
    let mut atlas_ext = settings.atlas_extension.trim().to_owned();
    if atlas_ext.is_empty() {
        atlas_ext = ".atlas".to_owned();
    } else if !atlas_ext.starts_with('.') {
        atlas_ext.insert(0, '.');
    }

    let mut atlas_pages = Vec::with_capacity(pages.len());
    let mut page_sizes = Vec::with_capacity(pages.len());
    let mut written_files = Vec::with_capacity(pages.len() + 1);
    let mut total_regions = 0usize;
    let repeat_str = repeat_string(&settings.wrap_x, &settings.wrap_y);

    for (page_idx, page) in pages.iter().enumerate() {
        let png_name = if page_idx == 0 {
            format!("{clean_base}.png")
        } else {
            format!("{clean_base}{}.png", page_idx + 1)
        };
        let mut canvas: RgbaImage =
            ImageBuffer::from_pixel(page.width, page.height, Rgba([0, 0, 0, 0]));
        let mut regions = Vec::new();

        for pl in &page.placements {
            let sp = &prepared[pl.sprite_idx];
            let sw = sp.image.width();
            let sh = sp.image.height();

            for py in 0..sh {
                for px in 0..sw {
                    let pixel = *sp.image.get_pixel(px, py);
                    let (dx, dy) = if pl.rotated {
                        (pl.x + py, pl.y + (sw - 1 - px))
                    } else {
                        (pl.x + px, pl.y + py)
                    };
                    if dx < page.width && dy < page.height {
                        canvas.put_pixel(dx, dy, pixel);
                    }
                }
            }

            if settings.duplicate_padding {
                // Extrude 1px perimeter outward into padding border.
                let x0 = pl.x;
                let y0 = pl.y;
                let x1 = pl.x + pl.packed_w - 1;
                let y1 = pl.y + pl.packed_h - 1;
                if y0 > 0 {
                    for x in x0..=x1 {
                        let p = *canvas.get_pixel(x, y0);
                        canvas.put_pixel(x, y0 - 1, p);
                    }
                }
                if y1 + 1 < page.height {
                    for x in x0..=x1 {
                        let p = *canvas.get_pixel(x, y1);
                        canvas.put_pixel(x, y1 + 1, p);
                    }
                }
                if x0 > 0 {
                    for y in y0.saturating_sub(1)..=(y1 + 1).min(page.height - 1) {
                        let p = *canvas.get_pixel(x0, y);
                        canvas.put_pixel(x0 - 1, y, p);
                    }
                }
                if x1 + 1 < page.width {
                    for y in y0.saturating_sub(1)..=(y1 + 1).min(page.height - 1) {
                        let p = *canvas.get_pixel(x1, y);
                        canvas.put_pixel(x1 + 1, y, p);
                    }
                }
            }

            let rot_deg = if pl.rotated { 90 } else { 0 };
            regions.push(AtlasRegion {
                name: sp.name.clone(),
                rotate: rot_deg,
                x: pl.x as i32,
                y: pl.y as i32,
                width: sw as i32,
                height: sh as i32,
                orig_width: sp.orig_w as i32,
                orig_height: sp.orig_h as i32,
                offset_x: sp.offset_x as i32,
                offset_y: sp.offset_y as i32,
                index: sp.index,
                split: sp.split,
                pad: sp.pad,
            });
            total_regions += 1;

            for alias in &sp.aliases {
                regions.push(AtlasRegion {
                    name: alias.name.clone(),
                    rotate: rot_deg,
                    x: pl.x as i32,
                    y: pl.y as i32,
                    width: sw as i32,
                    height: sh as i32,
                    orig_width: alias.orig_w as i32,
                    orig_height: alias.orig_h as i32,
                    offset_x: alias.offset_x as i32,
                    offset_y: alias.offset_y as i32,
                    index: alias.index,
                    split: alias.split,
                    pad: alias.pad,
                });
                total_regions += 1;
            }
        }

        if settings.bleed && !settings.premultiply_alpha {
            apply_bleed(&mut canvas, settings.bleed_iterations);
        }
        if settings.premultiply_alpha {
            apply_premultiply_alpha(&mut canvas);
        }
        apply_output_format(&mut canvas, &settings.output_format);
        if settings.debug {
            for pl in &page.placements {
                draw_debug_rect(&mut canvas, pl.x, pl.y, pl.packed_w, pl.packed_h);
            }
        }

        let png_path = out_dir.join(&png_name);
        fs::save_png(&png_path, &canvas)
            .map_err(|e| format!("Failed to save packed PNG `{}`: {e}", png_path.display()))?;
        written_files.push(png_path.to_string_lossy().into_owned());
        page_sizes.push([page.width, page.height]);

        atlas_pages.push(AtlasPage {
            image: png_name,
            width: page.width,
            height: page.height,
            format: Some(settings.output_format.clone()),
            filter_min: settings.filter_min.clone(),
            filter_mag: settings.filter_mag.clone(),
            repeat: Some(repeat_str.clone()),
            pma: settings.premultiply_alpha,
            scale: if (scale - 1.0).abs() > 1e-4 {
                Some(scale)
            } else {
                None
            },
            regions,
        });
    }

    let doc = AtlasDoc {
        version: target_version,
        pages: atlas_pages,
    };
    let atlas_text = doc.render(target_version);
    let atlas_path = out_dir.join(format!("{clean_base}{atlas_ext}"));
    fs::write(&atlas_path, atlas_text.as_bytes())
        .map_err(|e| format!("Failed to write atlas `{}`: {e}", atlas_path.display()))?;
    written_files.insert(0, atlas_path.to_string_lossy().into_owned());

    Ok(PackReport {
        files: written_files,
        page_count: pages.len(),
        page_sizes,
        region_count: total_regions,
        aliased_count,
        skipped_blank_count,
        warnings,
    })
}

/// Unpack an existing Spine `.atlas` and repack all (or filtered) regions with `settings`.
pub fn repack_atlas(
    atlas_src: &Path,
    out_dir: &Path,
    atlas_stem: &str,
    used_region_names: Option<&HashSet<String>>,
    settings: &TexturePackSettings,
    target_version: AtlasVersion,
) -> Result<PackReport, String> {
    let mut sprites = unpack_atlas_to_sprites(atlas_src)?;
    if let Some(used) = used_region_names {
        if !used.is_empty() {
            let filtered: Vec<SourceSprite> = sprites
                .iter()
                .filter(|sp| used.contains(&sp.name))
                .cloned()
                .collect();
            if !filtered.is_empty() {
                sprites = filtered;
            }
        }
    }
    if settings.flatten_paths {
        for sp in &mut sprites {
            if let Some((_, tail)) = sp.name.rsplit_once('/') {
                sp.name = tail.to_owned();
            }
        }
    }
    pack_sprites(sprites, out_dir, atlas_stem, settings, target_version)
}

/// Pack a folder of loose PNG images directly into a Spine `.atlas` + PNG page(s).
pub fn pack_image_folder(
    input_dir: &Path,
    out_dir: &Path,
    atlas_stem: &str,
    settings: &TexturePackSettings,
    target_version: AtlasVersion,
) -> Result<PackReport, String> {
    let sprites = load_folder_sprites(input_dir, settings)?;
    pack_sprites(sprites, out_dir, atlas_stem, settings, target_version)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_solid_sprite(name: &str, w: u32, h: u32, color: [u8; 4]) -> SourceSprite {
        SourceSprite {
            name: name.to_owned(),
            index: -1,
            image: RgbaImage::from_pixel(w, h, Rgba(color)),
            split: None,
            pad: None,
        }
    }

    #[test]
    fn pack_maxrects_alias_strip_bleed_pma_and_unpack_roundtrip() {
        let temp = tempfile::tempdir().unwrap();
        let mut padded_img = RgbaImage::from_pixel(40, 30, Rgba([0, 0, 0, 0]));
        for y in 6..20 {
            for x in 10..26 {
                padded_img.put_pixel(x, y, Rgba([200, 90, 40, 255]));
            }
        }
        let s1 = SourceSprite {
            name: "hero/arm".to_owned(),
            index: -1,
            image: padded_img.clone(),
            split: None,
            pad: None,
        };
        let s2 = SourceSprite {
            name: "hero/arm_clone".to_owned(),
            index: -1,
            image: padded_img,
            split: None,
            pad: None,
        };
        let s3 = make_solid_sprite("hero/sword", 64, 14, [80, 180, 240, 255]);
        let blank = make_solid_sprite("hero/empty", 16, 16, [0, 0, 0, 0]);

        let settings = TexturePackSettings {
            strip_whitespace_x: true,
            strip_whitespace_y: true,
            alias: true,
            ignore_blank_images: true,
            rotation: true,
            pot: true,
            bleed: true,
            bleed_iterations: 2,
            premultiply_alpha: false,
            ..TexturePackSettings::default()
        };

        let report = pack_sprites(
            vec![s1, s2, s3, blank],
            temp.path(),
            "packed",
            &settings,
            AtlasVersion::V43,
        )
        .expect("pack_sprites");
        assert_eq!(report.page_count, 1);
        assert_eq!(report.region_count, 3);
        assert_eq!(report.aliased_count, 1);
        assert_eq!(report.skipped_blank_count, 1);
        assert!(report.page_sizes[0][0].is_power_of_two());
        assert!(report.page_sizes[0][1].is_power_of_two());

        // Verify unpack restores exact original dimensions and pixel values!
        let atlas_file = temp.path().join("packed.atlas");
        let unpacked = unpack_atlas_to_sprites(&atlas_file).expect("unpack");
        assert_eq!(unpacked.len(), 3);
        let arm = unpacked.iter().find(|s| s.name == "hero/arm").unwrap();
        assert_eq!(arm.image.dimensions(), (40, 30));
        assert_eq!(arm.image.get_pixel(12, 10).0, [200, 90, 40, 255]);
        assert_eq!(arm.image.get_pixel(0, 0).0[3], 0);
        let sword = unpacked.iter().find(|s| s.name == "hero/sword").unwrap();
        assert_eq!(sword.image.dimensions(), (64, 14));
        assert_eq!(sword.image.get_pixel(30, 7).0, [80, 180, 240, 255]);
    }
}
