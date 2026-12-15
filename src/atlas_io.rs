//! Spine `.atlas` reader, writer, version detector (`3.8.75` vs `4.3.26`),
//! and runtime 3.8 temporary atlas provisioning for 4.3 assets.

use crate::vfs;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static RUNTIME_ATLAS_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Supported `.atlas` text format versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AtlasVersion {
    V38,
    V43,
}

impl AtlasVersion {
    pub fn label(self) -> &'static str {
        match self {
            Self::V38 => "3.8",
            Self::V43 => "4.3",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AtlasRegion {
    pub name: String,
    /// Rotation in degrees: `0`, `90`, `180`, `270`.
    pub rotate: i32,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub orig_width: i32,
    pub orig_height: i32,
    pub offset_x: i32,
    pub offset_y: i32,
    pub index: i32,
    pub split: Option<[i32; 4]>,
    pub pad: Option<[i32; 4]>,
}

#[derive(Debug, Clone)]
pub struct AtlasPage {
    pub image: String,
    pub width: u32,
    pub height: u32,
    pub format: Option<String>,
    pub filter_min: String,
    pub filter_mag: String,
    pub repeat: Option<String>,
    pub pma: bool,
    pub scale: Option<f32>,
    pub regions: Vec<AtlasRegion>,
}

#[derive(Debug, Clone)]
pub struct AtlasDoc {
    pub version: AtlasVersion,
    pub pages: Vec<AtlasPage>,
}

/// Detect whether an `.atlas` file uses Spine 4.x (`V43`) or Spine 3.8 (`V38`).
pub fn detect_atlas_version(text: &str) -> AtlasVersion {
    for raw in text.lines() {
        let trimmed = raw.trim();
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim();
            let val = v.trim();
            if matches!(key, "bounds" | "offsets" | "pma" | "scale") {
                return AtlasVersion::V43;
            }
            if matches!(key, "xy" | "orig" | "offset") {
                return AtlasVersion::V38;
            }
            if key == "rotate" {
                if matches!(val, "90" | "180" | "270") {
                    return AtlasVersion::V43;
                }
                if val.eq_ignore_ascii_case("true") || val.eq_ignore_ascii_case("false") {
                    return AtlasVersion::V38;
                }
            }
        }
    }
    AtlasVersion::V38
}

fn parse_csv_ints(val: &str) -> Result<Vec<i32>> {
    val.split(',')
        .map(|part| {
            part.trim()
                .parse::<i32>()
                .with_context(|| format!("Invalid integer list in atlas: `{val}`"))
        })
        .collect()
}

fn parse_rotate_value(val: &str) -> Result<i32> {
    let t = val.trim();
    if t.eq_ignore_ascii_case("true") {
        Ok(90)
    } else if t.eq_ignore_ascii_case("false") {
        Ok(0)
    } else {
        t.parse::<i32>()
            .with_context(|| format!("Invalid atlas rotate value: `{t}`"))
    }
}

impl AtlasDoc {
    /// Parse a Spine 3.8 or Spine 4.3 `.atlas` document.
    pub fn parse(text: &str) -> Result<Self> {
        let version = detect_atlas_version(text);
        let mut pages: Vec<AtlasPage> = Vec::new();
        let mut cur_page: Option<AtlasPage> = None;
        let mut cur_region: Option<AtlasRegion> = None;

        let flush_region = |page: &mut Option<AtlasPage>, region: &mut Option<AtlasRegion>| {
            if let (Some(p), Some(r)) = (page.as_mut(), region.take()) {
                p.regions.push(r);
            }
        };
        let flush_page = |pages: &mut Vec<AtlasPage>,
                          page: &mut Option<AtlasPage>,
                          region: &mut Option<AtlasRegion>| {
            flush_region(page, region);
            if let Some(p) = page.take() {
                pages.push(p);
            }
        };

        for raw in text.lines() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                flush_page(&mut pages, &mut cur_page, &mut cur_region);
                continue;
            }

            if cur_page.is_none() {
                cur_page = Some(AtlasPage {
                    image: trimmed.to_owned(),
                    width: 0,
                    height: 0,
                    format: None,
                    filter_min: "Linear".to_owned(),
                    filter_mag: "Linear".to_owned(),
                    repeat: None,
                    pma: false,
                    scale: None,
                    regions: Vec::new(),
                });
                continue;
            }

            // Key: value line or new region header / page header
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim();
                let val = v.trim();
                if let Some(ref mut region) = cur_region {
                    match key {
                        "rotate" => region.rotate = parse_rotate_value(val)?,
                        "xy" => {
                            let nums = parse_csv_ints(val)?;
                            if nums.len() >= 2 {
                                region.x = nums[0];
                                region.y = nums[1];
                            }
                        }
                        "size" => {
                            let nums = parse_csv_ints(val)?;
                            if nums.len() >= 2 {
                                region.width = nums[0];
                                region.height = nums[1];
                                if region.orig_width == 0 && region.orig_height == 0 {
                                    region.orig_width = nums[0];
                                    region.orig_height = nums[1];
                                }
                            }
                        }
                        "bounds" => {
                            let nums = parse_csv_ints(val)?;
                            if nums.len() >= 4 {
                                region.x = nums[0];
                                region.y = nums[1];
                                region.width = nums[2];
                                region.height = nums[3];
                                if region.orig_width == 0 && region.orig_height == 0 {
                                    region.orig_width = nums[2];
                                    region.orig_height = nums[3];
                                }
                            }
                        }
                        "orig" => {
                            let nums = parse_csv_ints(val)?;
                            if nums.len() >= 2 {
                                region.orig_width = nums[0];
                                region.orig_height = nums[1];
                            }
                        }
                        "offset" => {
                            let nums = parse_csv_ints(val)?;
                            if nums.len() >= 2 {
                                region.offset_x = nums[0];
                                region.offset_y = nums[1];
                            }
                        }
                        "offsets" => {
                            let nums = parse_csv_ints(val)?;
                            if nums.len() >= 4 {
                                region.offset_x = nums[0];
                                region.offset_y = nums[1];
                                region.orig_width = nums[2];
                                region.orig_height = nums[3];
                            }
                        }
                        "index" => {
                            region.index = val
                                .parse::<i32>()
                                .with_context(|| format!("Invalid atlas index: `{val}`"))?;
                        }
                        "split" => {
                            let nums = parse_csv_ints(val)?;
                            if nums.len() >= 4 {
                                region.split = Some([nums[0], nums[1], nums[2], nums[3]]);
                            }
                        }
                        "pad" => {
                            let nums = parse_csv_ints(val)?;
                            if nums.len() >= 4 {
                                region.pad = Some([nums[0], nums[1], nums[2], nums[3]]);
                            }
                        }
                        _ => {}
                    }
                } else if let Some(ref mut page) = cur_page {
                    match key {
                        "size" => {
                            let nums = parse_csv_ints(val)?;
                            if nums.len() >= 2 {
                                page.width = nums[0].max(0) as u32;
                                page.height = nums[1].max(0) as u32;
                            }
                        }
                        "format" => page.format = Some(val.to_owned()),
                        "filter" => {
                            let parts: Vec<&str> = val.split(',').map(str::trim).collect();
                            if parts.len() >= 2 {
                                page.filter_min = parts[0].to_owned();
                                page.filter_mag = parts[1].to_owned();
                            }
                        }
                        "repeat" => page.repeat = Some(val.to_owned()),
                        "pma" => page.pma = val.eq_ignore_ascii_case("true"),
                        "scale" => {
                            if let Ok(s) = val.parse::<f32>() {
                                page.scale = Some(s);
                            }
                        }
                        _ => {}
                    }
                }
            } else {
                // Non-key line inside a page: either a new region header or (rarely) another page without blank line
                flush_region(&mut cur_page, &mut cur_region);
                cur_region = Some(AtlasRegion {
                    name: trimmed.to_owned(),
                    rotate: 0,
                    x: 0,
                    y: 0,
                    width: 0,
                    height: 0,
                    orig_width: 0,
                    orig_height: 0,
                    offset_x: 0,
                    offset_y: 0,
                    index: -1,
                    split: None,
                    pad: None,
                });
            }
        }

        flush_page(&mut pages, &mut cur_page, &mut cur_region);
        Ok(Self { version, pages })
    }

    /// Serialize this atlas in either Spine `3.8.75` or Spine `4.3.26` format.
    pub fn render(&self, target: AtlasVersion) -> String {
        let mut out = String::new();
        for (page_idx, page) in self.pages.iter().enumerate() {
            if page_idx > 0 {
                out.push('\n');
            }
            out.push_str(&page.image);
            out.push('\n');
            match target {
                AtlasVersion::V38 => {
                    out.push_str(&format!("size: {},{}\n", page.width, page.height));
                    out.push_str(&format!(
                        "format: {}\n",
                        page.format.as_deref().unwrap_or("RGBA8888")
                    ));
                    out.push_str(&format!(
                        "filter: {},{}\n",
                        page.filter_min, page.filter_mag
                    ));
                    out.push_str(&format!(
                        "repeat: {}\n",
                        page.repeat.as_deref().unwrap_or("none")
                    ));
                    for region in &page.regions {
                        out.push_str(&region.name);
                        out.push('\n');
                        let rot_str = match ((region.rotate % 360) + 360) % 360 {
                            0 => "false".to_owned(),
                            90 => "true".to_owned(),
                            other => other.to_string(),
                        };
                        out.push_str(&format!("  rotate: {rot_str}\n"));
                        out.push_str(&format!("  xy: {}, {}\n", region.x, region.y));
                        out.push_str(&format!("  size: {}, {}\n", region.width, region.height));
                        if let Some([a, b, c, d]) = region.split {
                            out.push_str(&format!("  split: {a}, {b}, {c}, {d}\n"));
                        }
                        if let Some([a, b, c, d]) = region.pad {
                            out.push_str(&format!("  pad: {a}, {b}, {c}, {d}\n"));
                        }
                        let (ow, oh) = if region.orig_width > 0 || region.orig_height > 0 {
                            (region.orig_width, region.orig_height)
                        } else {
                            (region.width, region.height)
                        };
                        out.push_str(&format!("  orig: {ow}, {oh}\n"));
                        out.push_str(&format!(
                            "  offset: {}, {}\n",
                            region.offset_x, region.offset_y
                        ));
                        out.push_str(&format!("  index: {}\n", region.index));
                    }
                }
                AtlasVersion::V43 => {
                    out.push_str(&format!("size:{},{}\n", page.width, page.height));
                    if let Some(ref fmt) = page.format {
                        if fmt != "RGBA8888" {
                            out.push_str(&format!("format:{fmt}\n"));
                        }
                    }
                    out.push_str(&format!("filter:{},{}\n", page.filter_min, page.filter_mag));
                    if let Some(ref rep) = page.repeat {
                        if rep != "none" {
                            out.push_str(&format!("repeat:{rep}\n"));
                        }
                    }
                    if page.pma {
                        out.push_str("pma:true\n");
                    }
                    if let Some(scale) = page.scale {
                        if (scale - 1.0).abs() > 1e-6 {
                            out.push_str(&format!("scale:{scale}\n"));
                        }
                    }
                    for region in &page.regions {
                        out.push_str(&region.name);
                        out.push('\n');
                        out.push_str(&format!(
                            "bounds:{},{},{},{}\n",
                            region.x, region.y, region.width, region.height
                        ));
                        let (ow, oh) = if region.orig_width > 0 || region.orig_height > 0 {
                            (region.orig_width, region.orig_height)
                        } else {
                            (region.width, region.height)
                        };
                        if region.offset_x != 0
                            || region.offset_y != 0
                            || ow != region.width
                            || oh != region.height
                        {
                            out.push_str(&format!(
                                "offsets:{},{},{ow},{oh}\n",
                                region.offset_x, region.offset_y
                            ));
                        }
                        if let Some([a, b, c, d]) = region.split {
                            out.push_str(&format!("split:{a},{b},{c},{d}\n"));
                        }
                        if let Some([a, b, c, d]) = region.pad {
                            out.push_str(&format!("pad:{a},{b},{c},{d}\n"));
                        }
                        let norm_rot = ((region.rotate % 360) + 360) % 360;
                        if norm_rot != 0 {
                            out.push_str(&format!("rotate:{norm_rot}\n"));
                        }
                        if region.index != -1 {
                            out.push_str(&format!("index:{}\n", region.index));
                        }
                    }
                }
            }
        }
        out
    }
}

/// Extract image page filenames from either 3.8 or 4.3 `.atlas` text.
pub fn parse_atlas_pages(atlas_text: &str) -> Vec<String> {
    if let Ok(doc) = AtlasDoc::parse(atlas_text) {
        if !doc.pages.is_empty() {
            return doc.pages.into_iter().map(|p| p.image).collect();
        }
    }
    let mut pages = Vec::new();
    let mut after_blank = true;
    for line in atlas_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            after_blank = true;
            continue;
        }
        if after_blank {
            pages.push(trimmed.to_owned());
            after_blank = false;
        }
    }
    pages
}

/// Keeps a temporary converted 3.8 atlas directory alive when loading a 4.3 atlas in our 3.8 runtime.
pub struct RuntimeAtlasHandle {
    pub atlas_path: PathBuf,
    temp_dir: Option<PathBuf>,
}

impl Drop for RuntimeAtlasHandle {
    fn drop(&mut self) {
        if let Some(ref dir) = self.temp_dir {
            let _ = vfs::remove_dir_all(dir);
        }
    }
}

/// Prepare a Spine 3.8 `.atlas` path on disk when a caller explicitly needs Spine 3.8 atlas text.
/// If `atlas_src` is already Spine 3.8, returns it directly without creating temporary files.
/// If `atlas_src` is Spine 4.x (`bounds:`, etc.), writes a temporary 3.8 `.atlas` and links/copies
/// the referenced page PNGs into a temp directory cleaned up on drop.
pub fn prepare_runtime_v38_atlas(atlas_src: &Path) -> Result<RuntimeAtlasHandle> {
    let raw = vfs::read_to_string(atlas_src)
        .with_context(|| format!("Failed to read atlas {}", atlas_src.display()))?;
    if detect_atlas_version(&raw) == AtlasVersion::V38 {
        return Ok(RuntimeAtlasHandle {
            atlas_path: atlas_src.to_path_buf(),
            temp_dir: None,
        });
    }

    let doc = AtlasDoc::parse(&raw)?;
    let rendered = doc.render(AtlasVersion::V38);
    let id = RUNTIME_ATLAS_COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp_dir =
        vfs::temp_dir().join(format!("spine-toolkit-atlas38-{}-{id}", vfs::process_id()));
    vfs::create_dir_all(&temp_dir)?;

    let file_name = atlas_src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("atlas.atlas");
    let temp_atlas = temp_dir.join(file_name);
    vfs::write(&temp_atlas, rendered.as_bytes())?;

    if let Some(src_dir) = atlas_src.parent() {
        for page in &doc.pages {
            let src_img = src_dir.join(&page.image);
            if vfs::exists(&src_img) {
                let dst_img = temp_dir.join(&page.image);
                if let Some(parent) = dst_img.parent() {
                    vfs::create_dir_all(parent)?;
                }
                #[cfg(not(target_arch = "wasm32"))]
                let linked = std::fs::hard_link(&src_img, &dst_img).is_ok();
                #[cfg(target_arch = "wasm32")]
                let linked = false;
                if !linked {
                    vfs::copy(&src_img, &dst_img).with_context(|| {
                        format!(
                            "Failed to copy texture {} to temp runtime dir",
                            src_img.display()
                        )
                    })?;
                }
            }
        }
    }

    Ok(RuntimeAtlasHandle {
        atlas_path: temp_atlas,
        temp_dir: Some(temp_dir),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn roundtrip_43_and_38_atlas() {
        let sample43 = "\
spearton.png
size:1203,144
filter:Linear,Linear
pma:true
head/Gold Helmet
bounds:1143,84,41,43
offsets:8,6,61,65
rotate:90
weapon/Spear
bounds:168,94,35,282
offsets:12,152,500,500
rotate:90
";
        assert_eq!(detect_atlas_version(sample43), AtlasVersion::V43);
        let doc = AtlasDoc::parse(sample43).unwrap();
        assert_eq!(doc.pages.len(), 1);
        assert!(doc.pages[0].pma);
        assert_eq!(doc.pages[0].regions.len(), 2);
        assert_eq!(doc.pages[0].regions[0].rotate, 90);
        assert_eq!(doc.pages[0].regions[0].orig_width, 61);
        assert_eq!(doc.pages[0].regions[0].orig_height, 65);

        let v38 = doc.render(AtlasVersion::V38);
        assert_eq!(detect_atlas_version(&v38), AtlasVersion::V38);
        assert!(v38.contains("  rotate: true\n"));
        assert!(v38.contains("  xy: 1143, 84\n"));
        assert!(v38.contains("  orig: 61, 65\n"));
        assert!(v38.contains("  offset: 8, 6\n"));

        let parsed38 = AtlasDoc::parse(&v38).unwrap();
        let back43 = parsed38.render(AtlasVersion::V43);
        assert_eq!(detect_atlas_version(&back43), AtlasVersion::V43);
        assert!(back43.contains("bounds:1143,84,41,43\n"));
        assert!(back43.contains("offsets:8,6,61,65\n"));
        assert!(back43.contains("rotate:90\n"));
    }

    #[test]
    fn parse_real_spearton_and_raptor_43_atlases() {
        let spearton_43 = Path::new(r"c:\Users\Minhbip\Downloads\Spearton\SkelTest\spearton.atlas");
        if spearton_43.exists() {
            let txt = fs::read_to_string(spearton_43).unwrap();
            assert_eq!(detect_atlas_version(&txt), AtlasVersion::V43);
            let doc = AtlasDoc::parse(&txt).unwrap();
            assert_eq!(doc.pages[0].image, "spearton.png");
            assert!(doc.pages[0].regions.len() > 20);
        }
        let raptor_43 =
            Path::new(r"d:\SpineProject\spine-4.3-godot\example-v4\assets\raptor\raptor.atlas");
        if raptor_43.exists() {
            let txt = fs::read_to_string(raptor_43).unwrap();
            let doc = AtlasDoc::parse(&txt).unwrap();
            assert_eq!(doc.pages[0].scale, Some(0.5));
            let hind = doc.pages[0]
                .regions
                .iter()
                .find(|r| r.name == "raptor-hindleg-back")
                .unwrap();
            assert_eq!(hind.rotate, 180);
            let jaw = doc.pages[0]
                .regions
                .iter()
                .find(|r| r.name == "raptor-jaw")
                .unwrap();
            assert_eq!(jaw.rotate, 270);
            let v38 = doc.render(AtlasVersion::V38);
            assert!(v38.contains("  rotate: 180\n"));
            assert!(v38.contains("  rotate: 270\n"));
        }
    }
}
