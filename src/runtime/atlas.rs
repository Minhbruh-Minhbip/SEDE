//! Pure Rust Spine `.atlas` runtime loader (supports both Spine 3.8 and Spine 4.x formats).

use crate::atlas_io::AtlasDoc;
use crate::model::AtlasRegionInfo;
use crate::vfs as fs;
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A single texture page inside a loaded [`RuntimeAtlas`].
#[derive(Debug, Clone)]
pub struct RuntimeAtlasPage {
    pub name: String,
    pub path: String,
    pub width: i32,
    pub height: i32,
    pub pma: bool,
}

/// A resolved region inside a loaded [`RuntimeAtlas`], with precomputed texture UVs.
#[derive(Debug, Clone)]
pub struct RuntimeAtlasRegion {
    pub name: String,
    pub page_index: usize,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub degrees: i32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub original_width: i32,
    pub original_height: i32,
    pub index: i32,
    pub u: f32,
    pub v: f32,
    pub u2: f32,
    pub v2: f32,
}

impl RuntimeAtlasRegion {
    pub fn to_info(&self) -> AtlasRegionInfo {
        AtlasRegionInfo {
            page_index: self.page_index,
            x: self.x,
            y: self.y,
            width: self.width,
            height: self.height,
            degrees: self.degrees,
            offset_x: self.offset_x,
            offset_y: self.offset_y,
            original_width: self.original_width,
            original_height: self.original_height,
            u: self.u,
            v: self.v,
            u2: self.u2,
            v2: self.v2,
        }
    }
}

/// Pure Rust Spine texture atlas containing validated pages and O(1)-indexed regions.
#[derive(Debug, Clone)]
pub struct RuntimeAtlas {
    pub pages: Vec<RuntimeAtlasPage>,
    pub regions: Vec<RuntimeAtlasRegion>,
    region_index: HashMap<String, usize>,
}

impl RuntimeAtlas {
    /// Parse a Spine 3.8 or 4.x `.atlas` file from disk and validate its referenced PNG pages.
    pub fn load(path: &str) -> Result<Self> {
        let atlas_path = Path::new(path);
        let raw_text = fs::read_to_string(atlas_path)
            .with_context(|| format!("Failed to load atlas: {path}"))?;
        let trimmed = raw_text.strip_prefix('\u{feff}').unwrap_or(&raw_text);
        let doc =
            AtlasDoc::parse(trimmed).with_context(|| format!("Failed to parse atlas: {path}"))?;

        if doc.pages.is_empty() {
            return Err(anyhow!("Atlas contains no texture pages: {path}"));
        }

        let base_dir = atlas_path.parent().unwrap_or_else(|| Path::new(""));
        let mut pages = Vec::with_capacity(doc.pages.len());
        let mut regions = Vec::new();
        let mut region_index = HashMap::new();

        for (page_idx, page) in doc.pages.iter().enumerate() {
            let page_path = resolve_page_path(base_dir, &page.image);
            let page_path_str = page_path.to_string_lossy().into_owned();
            let (png_width, png_height) = validate_and_measure_png(&page_path_str)?;
            let width = if page.width > 0 {
                page.width as i32
            } else {
                png_width
            };
            let height = if page.height > 0 {
                page.height as i32
            } else {
                png_height
            };
            let pw = width.max(1) as f32;
            let ph = height.max(1) as f32;

            pages.push(RuntimeAtlasPage {
                name: page.image.clone(),
                path: page_path_str,
                width,
                height,
                pma: page.pma,
            });

            for reg in &page.regions {
                let degrees = ((reg.rotate % 360) + 360) % 360;
                let u = reg.x as f32 / pw;
                let v = reg.y as f32 / ph;
                let (u2, v2) = if degrees == 90 || degrees == 270 {
                    (
                        (reg.x + reg.height) as f32 / pw,
                        (reg.y + reg.width) as f32 / ph,
                    )
                } else {
                    (
                        (reg.x + reg.width) as f32 / pw,
                        (reg.y + reg.height) as f32 / ph,
                    )
                };
                let orig_w = if reg.orig_width > 0 {
                    reg.orig_width
                } else {
                    reg.width
                };
                let orig_h = if reg.orig_height > 0 {
                    reg.orig_height
                } else {
                    reg.height
                };

                let idx = regions.len();
                region_index.entry(reg.name.clone()).or_insert(idx);
                regions.push(RuntimeAtlasRegion {
                    name: reg.name.clone(),
                    page_index: page_idx,
                    x: reg.x,
                    y: reg.y,
                    width: reg.width,
                    height: reg.height,
                    degrees,
                    offset_x: reg.offset_x as f32,
                    offset_y: reg.offset_y as f32,
                    original_width: orig_w,
                    original_height: orig_h,
                    index: reg.index,
                    u,
                    v,
                    u2,
                    v2,
                });
            }
        }

        Ok(Self {
            pages,
            regions,
            region_index,
        })
    }

    pub fn page_paths(&self) -> Vec<String> {
        self.pages.iter().map(|p| p.path.clone()).collect()
    }

    /// Find an atlas region by name, falling back to stripping a trailing `.png` suffix.
    pub fn find_region(&self, name: &str) -> Option<&RuntimeAtlasRegion> {
        if let Some(&idx) = self.region_index.get(name) {
            return self.regions.get(idx);
        }
        if name.len() > 4 {
            let split = name.len() - 4;
            if name.is_char_boundary(split) && name[split..].eq_ignore_ascii_case(".png") {
                if let Some(&idx) = self.region_index.get(&name[..split]) {
                    return self.regions.get(idx);
                }
            }
        }
        None
    }

    /// Return a map of region name -> `(original_width, original_height)` for Spine 3.8 mesh export.
    pub fn region_sizes(&self) -> HashMap<String, (f32, f32)> {
        let mut map = HashMap::with_capacity(self.regions.len());
        for r in &self.regions {
            let w = if r.original_width > 0 {
                r.original_width as f32
            } else {
                r.width as f32
            };
            let h = if r.original_height > 0 {
                r.original_height as f32
            } else {
                r.height as f32
            };
            map.entry(r.name.clone()).or_insert((w, h));
        }
        map
    }
}

fn resolve_page_path(base_dir: &Path, image_name: &str) -> PathBuf {
    let img_path = Path::new(image_name);
    if img_path.is_absolute() || base_dir.as_os_str().is_empty() {
        img_path.to_path_buf()
    } else {
        base_dir.join(img_path)
    }
}

fn validate_and_measure_png(page_path: &str) -> Result<(i32, i32)> {
    if !Path::new(page_path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
    {
        return Err(anyhow!("Atlas page must be a PNG file: {page_path}"));
    }
    let (width, height) = fs::image_dimensions(page_path)
        .map_err(|error| anyhow!("Cannot load atlas PNG {page_path}: {error}"))?;
    let width =
        i32::try_from(width).map_err(|_| anyhow!("Atlas PNG width is too large: {page_path}"))?;
    let height =
        i32::try_from(height).map_err(|_| anyhow!("Atlas PNG height is too large: {page_path}"))?;
    if width <= 0 || height <= 0 {
        return Err(anyhow!("Invalid atlas PNG dimensions: {page_path}"));
    }
    Ok((width, height))
}
