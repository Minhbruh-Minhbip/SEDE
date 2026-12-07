//! Safe Rust model types that wrap the raw C++ pointers from spine-cpp (3.8)
//! and spine-4.1-godot (4.1).
//!
//! All heap-allocated C++ objects are freed via `Drop`. Shared references
//! between `SkeletonData` and `Skeleton` are expressed via raw pointers
//! kept *inside* each wrapper – callers must not outlive the data.

use crate::codec_v41::SPINE_41_LATEST_VERSION;
use crate::ffi;
use crate::spine41;
use anyhow::{anyhow, Result};
use std::ffi::{CStr, CString};

// ── Atlas ─────────────────────────────────────────────────────────────────────

pub(crate) enum AtlasHandle {
    V38(*mut ffi::SpineAtlas),
    V41(*mut spine41::ffi::Spine41Atlas),
}

/// Owns a parsed Spine atlas (texture pages + regions).
pub struct Atlas {
    pub(crate) handle: AtlasHandle,
}

unsafe impl Send for Atlas {}

impl Atlas {
    /// Load a Spine 3.8 `.atlas` file from disk using the 3.8 C++ runtime.
    pub fn load(path: &str) -> Result<Self> {
        let c = CString::new(path)?;
        let ptr = unsafe { ffi::spine_atlas_load(c.as_ptr()) };
        if ptr.is_null() {
            return Err(anyhow!("Failed to load atlas: {path}"));
        }
        let atlas = Atlas {
            handle: AtlasHandle::V38(ptr),
        };
        let page_count = unsafe { ffi::spine_atlas_get_page_count(ptr) }.max(0) as usize;
        if page_count == 0 {
            return Err(anyhow!("Atlas contains no texture pages: {path}"));
        }
        for index in 0..page_count {
            let page_path =
                unsafe { cstr_to_string(ffi::spine_atlas_get_page_path(ptr, index as i32)) };
            validate_and_measure_png(&page_path, |width, height| {
                let result =
                    unsafe { ffi::spine_atlas_set_page_size(ptr, index as i32, width, height) };
                if result != 0 {
                    Err(anyhow!("Cannot set atlas PNG dimensions: {page_path}"))
                } else {
                    Ok(())
                }
            })?;
        }
        Ok(atlas)
    }

    /// Load a Spine 4.1 `.atlas` file from disk natively using `spine-4.1-godot`.
    pub fn load_v41(path: &str) -> Result<Self> {
        let c = CString::new(path)?;
        let ptr = unsafe { spine41::ffi::spine41_atlas_load(c.as_ptr()) };
        if ptr.is_null() {
            let detail = spine41::last_error();
            return Err(if detail.is_empty() {
                anyhow!("Failed to load Spine 4.1 atlas: {path}")
            } else {
                anyhow!("Failed to load Spine 4.1 atlas ({path}): {detail}")
            });
        }
        let atlas = Atlas {
            handle: AtlasHandle::V41(ptr),
        };
        let page_count =
            unsafe { spine41::ffi::spine41_atlas_get_page_count(ptr) }.max(0) as usize;
        if page_count == 0 {
            return Err(anyhow!("Spine 4.1 atlas contains no texture pages: {path}"));
        }
        for index in 0..page_count {
            let page_path = unsafe {
                cstr_to_string(spine41::ffi::spine41_atlas_get_page_path(ptr, index as i32))
            };
            validate_and_measure_png(&page_path, |width, height| {
                let result = unsafe {
                    spine41::ffi::spine41_atlas_set_page_size(ptr, index as i32, width, height)
                };
                if result != 0 {
                    Err(anyhow!(
                        "Cannot set Spine 4.1 atlas PNG dimensions: {page_path}"
                    ))
                } else {
                    Ok(())
                }
            })?;
        }
        Ok(atlas)
    }

    pub fn page_paths(&self) -> Vec<String> {
        match self.handle {
            AtlasHandle::V38(ptr) => {
                let count = unsafe { ffi::spine_atlas_get_page_count(ptr) }.max(0) as usize;
                (0..count)
                    .map(|index| unsafe {
                        cstr_to_string(ffi::spine_atlas_get_page_path(ptr, index as i32))
                    })
                    .collect()
            }
            AtlasHandle::V41(ptr) => {
                let count =
                    unsafe { spine41::ffi::spine41_atlas_get_page_count(ptr) }.max(0) as usize;
                (0..count)
                    .map(|index| unsafe {
                        cstr_to_string(spine41::ffi::spine41_atlas_get_page_path(ptr, index as i32))
                    })
                    .collect()
            }
        }
    }
}

impl Drop for Atlas {
    fn drop(&mut self) {
        match self.handle {
            AtlasHandle::V38(ptr) => unsafe { ffi::spine_atlas_free(ptr) },
            AtlasHandle::V41(ptr) => unsafe { spine41::ffi::spine41_atlas_free(ptr) },
        }
    }
}

fn validate_and_measure_png<F>(page_path: &str, apply_size: F) -> Result<()>
where
    F: FnOnce(i32, i32) -> Result<()>,
{
    if !std::path::Path::new(page_path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("png"))
    {
        return Err(anyhow!("Atlas page must be a PNG file: {page_path}"));
    }
    let (width, height) = image::image_dimensions(page_path)
        .map_err(|error| anyhow!("Cannot load atlas PNG {page_path}: {error}"))?;
    let width =
        i32::try_from(width).map_err(|_| anyhow!("Atlas PNG width is too large: {page_path}"))?;
    let height =
        i32::try_from(height).map_err(|_| anyhow!("Atlas PNG height is too large: {page_path}"))?;
    apply_size(width, height)
}

// ── SkeletonData ──────────────────────────────────────────────────────────────

pub(crate) enum SkeletonDataHandle {
    V38(*mut ffi::SpineSkeletonData),
    V41(*mut spine41::ffi::Spine41SkeletonData),
}

/// Owns the parsed skeleton definition (bones, slots, skins, animations).
pub struct SkeletonData {
    pub(crate) handle: SkeletonDataHandle,
    pub(crate) _atlas: Atlas, // keep atlas alive as long as data lives
}

unsafe impl Send for SkeletonData {}

impl SkeletonData {
    /// Load Spine 3.8 or 4.1 skeleton from a JSON file, combined with a matching atlas.
    pub fn load_json(atlas: Atlas, json_path: &str) -> Result<Self> {
        match atlas.handle {
            AtlasHandle::V38(atlas_ptr) => {
                let c = CString::new(json_path)?;
                let ptr = unsafe { ffi::spine_skeleton_data_load_json(atlas_ptr, c.as_ptr()) };
                if ptr.is_null() {
                    Err(anyhow!("Failed to load skeleton JSON: {json_path}"))
                } else {
                    Ok(SkeletonData {
                        handle: SkeletonDataHandle::V38(ptr),
                        _atlas: atlas,
                    })
                }
            }
            AtlasHandle::V41(_) => Self::load_json_v41(atlas, json_path),
        }
    }

    /// Load Spine 4.1 skeleton from a `.json` file natively via `spine-4.1-godot`.
    pub fn load_json_v41(atlas: Atlas, json_path: &str) -> Result<Self> {
        let atlas_ptr = match atlas.handle {
            AtlasHandle::V41(p) => p,
            AtlasHandle::V38(_) => {
                return Err(anyhow!("Spine 4.1 JSON loading requires a Spine 4.1 atlas"))
            }
        };
        let raw_text = std::fs::read_to_string(json_path)
            .map_err(|e| anyhow!("Failed to read Spine 4.1 JSON skeleton ({json_path}): {e}"))?;
        let trimmed = raw_text.strip_prefix('\u{feff}').unwrap_or(&raw_text);
        let c = CString::new(trimmed)
            .map_err(|e| anyhow!("Spine 4.1 JSON skeleton contains NUL byte ({json_path}): {e}"))?;
        let ptr = unsafe {
            spine41::ffi::spine41_skeleton_data_load_internal_json(atlas_ptr, c.as_ptr())
        };
        if ptr.is_null() {
            let detail = spine41::last_error();
            Err(if detail.is_empty() {
                anyhow!("Failed to load Spine 4.1 JSON skeleton: {json_path}")
            } else {
                anyhow!("Failed to load Spine 4.1 JSON skeleton ({json_path}): {detail}")
            })
        } else {
            Ok(SkeletonData {
                handle: SkeletonDataHandle::V41(ptr),
                _atlas: atlas,
            })
        }
    }

    /// Load Spine 3.8 skeleton from a binary `.skel` file, combined with a 3.8 atlas.
    pub fn load_binary(atlas: Atlas, skel_path: &str) -> Result<Self> {
        match atlas.handle {
            AtlasHandle::V38(atlas_ptr) => {
                let c = CString::new(skel_path)?;
                let ptr = unsafe { ffi::spine_skeleton_data_load_binary(atlas_ptr, c.as_ptr()) };
                if ptr.is_null() {
                    Err(anyhow!("Failed to load binary skeleton: {skel_path}"))
                } else {
                    Ok(SkeletonData {
                        handle: SkeletonDataHandle::V38(ptr),
                        _atlas: atlas,
                    })
                }
            }
            AtlasHandle::V41(_) => Self::load_binary_v41(atlas, skel_path),
        }
    }

    /// Load Spine 4.1 skeleton from a binary `.skel` file natively via `spine-4.1-godot`.
    pub fn load_binary_v41(atlas: Atlas, skel_path: &str) -> Result<Self> {
        let atlas_ptr = match atlas.handle {
            AtlasHandle::V41(p) => p,
            AtlasHandle::V38(_) => {
                return Err(anyhow!("Spine 4.1 binary loading requires a Spine 4.1 atlas"))
            }
        };
        let c = CString::new(skel_path)?;
        let ptr = unsafe { spine41::ffi::spine41_skeleton_data_load_binary(atlas_ptr, c.as_ptr()) };
        if ptr.is_null() {
            let detail = spine41::last_error();
            Err(if detail.is_empty() {
                anyhow!("Failed to load Spine 4.1 binary skeleton: {skel_path}")
            } else {
                anyhow!("Failed to load Spine 4.1 binary skeleton ({skel_path}): {detail}")
            })
        } else {
            Ok(SkeletonData {
                handle: SkeletonDataHandle::V41(ptr),
                _atlas: atlas,
            })
        }
    }

    /// Load Spine 4.1 skeleton from in-memory `.skel` binary bytes natively via `spine-4.1-godot`.
    pub fn load_binary_bytes_v41(atlas: Atlas, bytes: &[u8]) -> Result<Self> {
        let atlas_ptr = match atlas.handle {
            AtlasHandle::V41(p) => p,
            AtlasHandle::V38(_) => {
                return Err(anyhow!("Spine 4.1 binary loading requires a Spine 4.1 atlas"))
            }
        };
        let len = i32::try_from(bytes.len())
            .map_err(|_| anyhow!("Spine 4.1 binary payload exceeds maximum size"))?;
        let ptr = unsafe {
            spine41::ffi::spine41_skeleton_data_load_binary_bytes(atlas_ptr, bytes.as_ptr(), len)
        };
        if ptr.is_null() {
            let detail = spine41::last_error();
            Err(if detail.is_empty() {
                anyhow!("Failed to parse Spine 4.1 binary skeleton bytes")
            } else {
                anyhow!("Failed to parse Spine 4.1 binary skeleton bytes: {detail}")
            })
        } else {
            Ok(SkeletonData {
                handle: SkeletonDataHandle::V41(ptr),
                _atlas: atlas,
            })
        }
    }

    /// Internal-only: rebuild a native Spine 4.1 `SkeletonData` from in-memory reconstructed JSON.
    /// NOT used for public `.json` file import.
    pub(crate) fn load_internal_json_v41(atlas: Atlas, json_text: &str) -> Result<Self> {
        let atlas_ptr = match atlas.handle {
            AtlasHandle::V41(p) => p,
            AtlasHandle::V38(_) => {
                return Err(anyhow!(
                    "Spine 4.1 internal state reload requires a Spine 4.1 atlas"
                ))
            }
        };
        let c = CString::new(json_text)?;
        let ptr = unsafe {
            spine41::ffi::spine41_skeleton_data_load_internal_json(atlas_ptr, c.as_ptr())
        };
        if ptr.is_null() {
            let detail = spine41::last_error();
            Err(if detail.is_empty() {
                anyhow!("Failed to rebuild Spine 4.1 skeleton state")
            } else {
                anyhow!("Failed to rebuild Spine 4.1 skeleton state: {detail}")
            })
        } else {
            Ok(SkeletonData {
                handle: SkeletonDataHandle::V41(ptr),
                _atlas: atlas,
            })
        }
    }

    pub fn is_v41(&self) -> bool {
        matches!(self.handle, SkeletonDataHandle::V41(_))
    }

    pub fn version_v41(&self) -> Option<String> {
        match self.handle {
            SkeletonDataHandle::V41(ptr) => {
                let raw = unsafe { spine41::ffi::spine41_skeleton_data_version(ptr) };
                if raw.is_null() {
                    None
                } else {
                    Some(unsafe { cstr_to_string(raw) })
                }
            }
            SkeletonDataHandle::V38(_) => None,
        }
    }

    pub fn is_nonessential_v41(&self) -> bool {
        match self.handle {
            SkeletonDataHandle::V41(ptr) => {
                unsafe { spine41::ffi::spine41_skeleton_data_is_nonessential(ptr) != 0 }
            }
            SkeletonDataHandle::V38(_) => true,
        }
    }

    /// Internal-only: serialize a native Spine 4.1 `SkeletonData` into an in-memory JSON document
    /// for editor inspection, undo/redo, and lossless re-serialization to `.skel`.
    pub(crate) fn to_internal_json_v41(&self) -> Result<serde_json::Value> {
        let ptr = match self.handle {
            SkeletonDataHandle::V41(p) => p,
            SkeletonDataHandle::V38(_) => {
                return Err(anyhow!(
                    "to_internal_json_v41 called on a non-4.1 SkeletonData"
                ))
            }
        };
        let mut len: usize = 0;
        let raw = unsafe { spine41::ffi::spine41_export_internal_json(ptr, &mut len) };
        if raw.is_null() {
            let detail = spine41::last_error();
            return Err(if detail.is_empty() {
                anyhow!("Failed to reconstruct internal Spine 4.1 skeleton document")
            } else {
                anyhow!("Failed to reconstruct internal Spine 4.1 skeleton document: {detail}")
            });
        }
        let parse_res = unsafe {
            let slice = std::slice::from_raw_parts(raw as *const u8, len);
            serde_json::from_slice::<serde_json::Value>(slice)
        };
        unsafe { spine41::ffi::spine41_free_string(raw) };
        parse_res.map_err(|e| anyhow!("Invalid internal Spine 4.1 JSON payload: {e}"))
    }

    // ── Counts ────────────────────────────────────────────────────────────────
    pub fn bone_count(&self) -> usize {
        match self.handle {
            SkeletonDataHandle::V38(_) => {
                unsafe { ffi::spine_skeleton_get_bone_count(std::ptr::null_mut()) as usize }
            }
            SkeletonDataHandle::V41(_) => 0,
        }
    }

    pub fn skin_count(&self) -> usize {
        match self.handle {
            SkeletonDataHandle::V38(ptr) => unsafe { ffi::spine_skeleton_get_skin_count(ptr) as usize },
            SkeletonDataHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_get_skin_count(ptr) as usize
            },
        }
    }

    pub fn anim_count(&self) -> usize {
        match self.handle {
            SkeletonDataHandle::V38(ptr) => unsafe { ffi::spine_skeleton_get_anim_count(ptr) as usize },
            SkeletonDataHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_get_anim_count(ptr) as usize
            },
        }
    }

    // ── Skins ─────────────────────────────────────────────────────────────────
    pub fn skins(&self) -> Vec<SkinInfo> {
        let n = self.skin_count();
        let mut raw = vec![
            ffi::SpineSkinInfo {
                name: std::ptr::null()
            };
            n
        ];
        match self.handle {
            SkeletonDataHandle::V38(ptr) => unsafe {
                ffi::spine_skeleton_get_skins(ptr, raw.as_mut_ptr(), n as i32);
            },
            SkeletonDataHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_get_skins(ptr, raw.as_mut_ptr(), n as i32);
            },
        }
        raw.iter()
            .map(|s| SkinInfo {
                name: unsafe { cstr_to_string(s.name) },
            })
            .collect()
    }

    pub fn skin_attachments(&self) -> Vec<SkinAttachmentEntry> {
        let count = match self.handle {
            SkeletonDataHandle::V38(ptr) => unsafe {
                ffi::spine_skeleton_data_get_skin_attachment_count(ptr)
            },
            SkeletonDataHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_data_get_skin_attachment_count(ptr)
            },
        };
        if count <= 0 {
            return Vec::new();
        }
        let n = count as usize;
        let mut raw = vec![
            ffi::SpineSkinAttachmentInfo {
                skin_name: std::ptr::null(),
                slot_name: std::ptr::null(),
                attachment_name: std::ptr::null(),
                attachment_type: std::ptr::null(),
            };
            n
        ];
        let written = match self.handle {
            SkeletonDataHandle::V38(ptr) => unsafe {
                ffi::spine_skeleton_data_get_skin_attachments(ptr, raw.as_mut_ptr(), count)
            },
            SkeletonDataHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_data_get_skin_attachments(
                    ptr,
                    raw.as_mut_ptr(),
                    count,
                )
            },
        };
        if written <= 0 {
            return Vec::new();
        }
        raw[..written as usize]
            .iter()
            .map(|entry| SkinAttachmentEntry {
                skin_name: unsafe { cstr_to_string(entry.skin_name) },
                slot_name: unsafe { cstr_to_string(entry.slot_name) },
                attachment_name: unsafe { cstr_to_string(entry.attachment_name) },
                attachment_type: unsafe { cstr_to_string(entry.attachment_type) },
            })
            .collect()
    }

    // ── Animations ────────────────────────────────────────────────────────────
    pub fn animations(&self) -> Vec<AnimInfo> {
        let n = self.anim_count();
        let mut raw = vec![
            ffi::SpineAnimInfo {
                name: std::ptr::null(),
                duration: 0.0
            };
            n
        ];
        match self.handle {
            SkeletonDataHandle::V38(ptr) => unsafe {
                ffi::spine_skeleton_get_anims(ptr, raw.as_mut_ptr(), n as i32);
            },
            SkeletonDataHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_get_anims(ptr, raw.as_mut_ptr(), n as i32);
            },
        }
        raw.iter()
            .map(|a| AnimInfo {
                name: unsafe { cstr_to_string(a.name) },
                duration: a.duration,
            })
            .collect()
    }

    // ── Export ────────────────────────────────────────────────────────────────
    pub fn export_json(&self, out_path: &str) -> Result<()> {
        match self.handle {
            SkeletonDataHandle::V38(ptr) => {
                let c = CString::new(out_path)?;
                let r = unsafe { ffi::spine_export_json(ptr, c.as_ptr()) };
                match r {
                    0 => Ok(()),
                    _ => Err(anyhow!("Export JSON failed (code {r})")),
                }
            }
            SkeletonDataHandle::V41(_) => Err(anyhow!(
                "Spine 4.1 JSON export is not implemented; use binary (.skel)."
            )),
        }
    }

    pub fn export_binary(&self, out_path: &str) -> Result<()> {
        match self.handle {
            SkeletonDataHandle::V38(_) => self.export_binary_with_options(out_path, true),
            SkeletonDataHandle::V41(_) => self.export_binary_v41(
                out_path,
                self.is_nonessential_v41(),
                Some(SPINE_41_LATEST_VERSION),
            ),
        }
    }

    pub fn export_binary_with_options(&self, out_path: &str, nonessential: bool) -> Result<()> {
        match self.handle {
            SkeletonDataHandle::V38(ptr) => {
                let c = CString::new(out_path)?;
                let r = unsafe {
                    ffi::spine_export_binary_ex(ptr, c.as_ptr(), if nonessential { 1 } else { 0 })
                };
                match r {
                    0 => Ok(()),
                    -2 => Err(anyhow!("Binary export not yet implemented")),
                    _ => Err(anyhow!("Export binary failed (code {r})")),
                }
            }
            SkeletonDataHandle::V41(_) => {
                self.export_binary_v41(out_path, nonessential, Some(SPINE_41_LATEST_VERSION))
            }
        }
    }

    pub fn export_binary_v41(
        &self,
        out_path: &str,
        nonessential: bool,
        version_override: Option<&str>,
    ) -> Result<()> {
        let ptr = match self.handle {
            SkeletonDataHandle::V41(p) => p,
            SkeletonDataHandle::V38(_) => {
                return Err(anyhow!("export_binary_v41 called on non-4.1 SkeletonData"))
            }
        };
        let c_out = CString::new(out_path)?;
        let c_ver = match version_override {
            Some(v) => Some(CString::new(v)?),
            None => None,
        };
        let ver_ptr = c_ver
            .as_ref()
            .map(|c| c.as_ptr())
            .unwrap_or(std::ptr::null());
        let r = unsafe {
            spine41::ffi::spine41_export_binary_ex(
                ptr,
                c_out.as_ptr(),
                if nonessential { 1 } else { 0 },
                ver_ptr,
            )
        };
        if r == 0 {
            Ok(())
        } else {
            let detail = spine41::last_error();
            Err(if detail.is_empty() {
                anyhow!("Spine 4.1 binary export failed (code {r})")
            } else {
                anyhow!("Spine 4.1 binary export failed (code {r}): {detail}")
            })
        }
    }

    // ── Bone mutations (affect SkeletonData directly) ─────────────────────────
    pub fn set_bone_length(&self, bone: &str, length: f32) -> Result<()> {
        let c = CString::new(bone)?;
        let r = match self.handle {
            SkeletonDataHandle::V38(ptr) => unsafe {
                ffi::spine_bone_set_length(ptr, c.as_ptr(), length)
            },
            SkeletonDataHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_bone_set_length(ptr, c.as_ptr(), length)
            },
        };
        if r < 0 {
            Err(anyhow!("Bone not found: {bone}"))
        } else {
            Ok(())
        }
    }

    pub fn find_region(&self, region_name: &str) -> Option<AtlasRegionInfo> {
        let c = CString::new(region_name).ok()?;
        let mut raw = ffi::SpineAtlasRegionInfo {
            page_index: -1,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            degrees: 0,
            offset_x: 0.0,
            offset_y: 0.0,
            original_width: 0,
            original_height: 0,
            u: 0.0,
            v: 0.0,
            u2: 0.0,
            v2: 0.0,
        };
        let r = match self.handle {
            SkeletonDataHandle::V38(ptr) => unsafe {
                ffi::spine_skeleton_data_find_region(ptr, c.as_ptr(), &mut raw)
            },
            SkeletonDataHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_data_find_region(ptr, c.as_ptr(), &mut raw)
            },
        };
        if r < 0 || raw.page_index < 0 {
            return None;
        }
        Some(AtlasRegionInfo {
            page_index: raw.page_index as usize,
            x: raw.x,
            y: raw.y,
            width: raw.width,
            height: raw.height,
            degrees: raw.degrees,
            offset_x: raw.offset_x,
            offset_y: raw.offset_y,
            original_width: raw.original_width,
            original_height: raw.original_height,
            u: raw.u,
            v: raw.v,
            u2: raw.u2,
            v2: raw.v2,
        })
    }

    pub fn atlas_page_paths(&self) -> Vec<String> {
        self._atlas.page_paths()
    }

    pub fn ik_bone_flags(&self, count: usize) -> Vec<bool> {
        if count == 0 {
            return Vec::new();
        }
        let mut raw = vec![0i32; count];
        match self.handle {
            SkeletonDataHandle::V38(ptr) => unsafe {
                ffi::spine_skeleton_data_get_ik_bone_flags(ptr, raw.as_mut_ptr(), count as i32);
            },
            SkeletonDataHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_data_get_ik_bone_flags(
                    ptr,
                    raw.as_mut_ptr(),
                    count as i32,
                );
            },
        }
        raw.into_iter().map(|flag| flag != 0).collect()
    }
}

impl Drop for SkeletonData {
    fn drop(&mut self) {
        match self.handle {
            SkeletonDataHandle::V38(ptr) => unsafe { ffi::spine_skeleton_data_free(ptr) },
            SkeletonDataHandle::V41(ptr) => unsafe { spine41::ffi::spine41_skeleton_data_free(ptr) },
        }
    }
}

// ── Skeleton instance ─────────────────────────────────────────────────────────

pub(crate) enum SkeletonHandle {
    V38(*mut ffi::SpineSkeleton),
    V41(*mut spine41::ffi::Spine41Skeleton),
}

/// A posed skeleton instance (runtime pose, can be animated and queried).
pub struct Skeleton {
    pub(crate) handle: SkeletonHandle,
}

unsafe impl Send for Skeleton {}

impl Skeleton {
    /// Create a new Skeleton instance from SkeletonData.
    /// The returned Skeleton does *not* own `data`; keep `data` alive.
    pub fn create(data: &SkeletonData) -> Result<Self> {
        match data.handle {
            SkeletonDataHandle::V38(dptr) => {
                let ptr = unsafe { ffi::spine_skeleton_create(dptr) };
                if ptr.is_null() {
                    Err(anyhow!("Failed to create skeleton instance"))
                } else {
                    Ok(Skeleton {
                        handle: SkeletonHandle::V38(ptr),
                    })
                }
            }
            SkeletonDataHandle::V41(dptr) => {
                let ptr = unsafe { spine41::ffi::spine41_skeleton_create(dptr) };
                if ptr.is_null() {
                    Err(anyhow!("Failed to create Spine 4.1 skeleton instance"))
                } else {
                    Ok(Skeleton {
                        handle: SkeletonHandle::V41(ptr),
                    })
                }
            }
        }
    }

    pub fn update_world_transform(&self) {
        match self.handle {
            SkeletonHandle::V38(ptr) => unsafe { ffi::spine_skeleton_update_world_transform(ptr) },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_update_world_transform(ptr)
            },
        }
    }

    pub fn set_to_setup_pose(&self) {
        match self.handle {
            SkeletonHandle::V38(ptr) => unsafe { ffi::spine_skeleton_set_to_setup_pose(ptr) },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_set_to_setup_pose(ptr)
            },
        }
    }

    pub fn set_skins(&self, skin_names: &[&str]) -> Result<()> {
        let c_strings: Vec<CString> = skin_names
            .iter()
            .map(|&s| CString::new(s).map_err(|e| anyhow!("{e}")))
            .collect::<Result<Vec<_>>>()?;
        let ptrs: Vec<*const std::os::raw::c_char> =
            c_strings.iter().map(|cs| cs.as_ptr()).collect();
        let res = match self.handle {
            SkeletonHandle::V38(ptr) => unsafe {
                ffi::spine_skeleton_set_skins(
                    ptr,
                    ptrs.as_ptr(),
                    ptrs.len() as std::os::raw::c_int,
                )
            },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_set_skins(
                    ptr,
                    ptrs.as_ptr(),
                    ptrs.len() as std::os::raw::c_int,
                )
            },
        };
        if res != 0 {
            Err(anyhow!("Failed to set skins"))
        } else {
            Ok(())
        }
    }

    pub(crate) unsafe fn get_render_commands_raw(
        &self,
        vbuf: *mut ffi::SpineVertex,
        vcap: i32,
        ibuf: *mut u16,
        icap: i32,
        cbuf: *mut ffi::SpineRenderCmd,
        ccap: i32,
    ) -> i32 {
        match self.handle {
            SkeletonHandle::V38(ptr) => {
                ffi::spine_skeleton_get_render_commands(ptr, vbuf, vcap, ibuf, icap, cbuf, ccap)
            }
            SkeletonHandle::V41(ptr) => spine41::ffi::spine41_skeleton_get_render_commands(
                ptr, vbuf, vcap, ibuf, icap, cbuf, ccap,
            ),
        }
    }

    // ── Counts ────────────────────────────────────────────────────────────────
    pub fn bone_count(&self) -> usize {
        match self.handle {
            SkeletonHandle::V38(ptr) => unsafe { ffi::spine_skeleton_get_bone_count(ptr) as usize },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_get_bone_count(ptr) as usize
            },
        }
    }

    pub fn slot_count(&self) -> usize {
        match self.handle {
            SkeletonHandle::V38(ptr) => unsafe { ffi::spine_skeleton_get_slot_count(ptr) as usize },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_get_slot_count(ptr) as usize
            },
        }
    }

    // ── Bone data ─────────────────────────────────────────────────────────────
    pub fn bones(&self) -> Vec<BoneInfo> {
        let n = self.bone_count();
        let mut raw: Vec<ffi::SpineBoneInfo> = (0..n)
            .map(|_| ffi::SpineBoneInfo {
                name: std::ptr::null(),
                x: 0.0,
                y: 0.0,
                rotation: 0.0,
                scale_x: 1.0,
                scale_y: 1.0,
                shear_x: 0.0,
                shear_y: 0.0,
                length: 0.0,
                parent_index: -1,
                world_x: 0.0,
                world_y: 0.0,
                a: 1.0,
                b: 0.0,
                c: 0.0,
                d: 1.0,
                color: 0,
            })
            .collect();
        match self.handle {
            SkeletonHandle::V38(ptr) => unsafe {
                ffi::spine_skeleton_get_bones(ptr, raw.as_mut_ptr(), n as i32);
            },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_get_bones(ptr, raw.as_mut_ptr(), n as i32);
            },
        }
        raw.iter()
            .map(|b| BoneInfo {
                name: unsafe { cstr_to_string(b.name) },
                x: b.x,
                y: b.y,
                rotation: b.rotation,
                scale_x: b.scale_x,
                scale_y: b.scale_y,
                shear_x: b.shear_x,
                shear_y: b.shear_y,
                length: b.length,
                parent_index: if b.parent_index < 0 {
                    None
                } else {
                    Some(b.parent_index as usize)
                },
                world_x: b.world_x,
                world_y: b.world_y,
                a: b.a,
                b: b.b,
                c: b.c,
                d: b.d,
                color: if b.color != 0 {
                    Some(format!("{:08x}", b.color))
                } else {
                    None
                },
                ik: false,
            })
            .collect()
    }

    // ── Slot data ─────────────────────────────────────────────────────────────
    pub fn slots(&self) -> Vec<SlotInfo> {
        let n = self.slot_count();
        let mut raw: Vec<ffi::SpineSlotInfo> = (0..n)
            .map(|_| ffi::SpineSlotInfo {
                name: std::ptr::null(),
                bone_name: std::ptr::null(),
                attachment_name: std::ptr::null(),
                color: ffi::SpineColor {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
            })
            .collect();
        match self.handle {
            SkeletonHandle::V38(ptr) => unsafe {
                ffi::spine_skeleton_get_slots(ptr, raw.as_mut_ptr(), n as i32);
            },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_skeleton_get_slots(ptr, raw.as_mut_ptr(), n as i32);
            },
        }
        raw.iter()
            .map(|s| SlotInfo {
                name: unsafe { cstr_to_string(s.name) },
                bone_name: unsafe { cstr_to_string(s.bone_name) },
                attachment_name: if s.attachment_name.is_null() {
                    None
                } else {
                    Some(unsafe { cstr_to_string(s.attachment_name) })
                },
                color: Color {
                    r: s.color.r,
                    g: s.color.g,
                    b: s.color.b,
                    a: s.color.a,
                },
            })
            .collect()
    }

    // ── Bone mutations ────────────────────────────────────────────────────────
    pub fn set_bone_x(&self, bone: &str, v: f32) -> Result<()> {
        let cb = cstr(bone);
        let r = match self.handle {
            SkeletonHandle::V38(ptr) => unsafe { ffi::spine_bone_set_x(ptr, cb.as_ptr(), v) },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_bone_set_x(ptr, cb.as_ptr(), v)
            },
        };
        bone_mut(r, bone)
    }

    pub fn set_bone_y(&self, bone: &str, v: f32) -> Result<()> {
        let cb = cstr(bone);
        let r = match self.handle {
            SkeletonHandle::V38(ptr) => unsafe { ffi::spine_bone_set_y(ptr, cb.as_ptr(), v) },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_bone_set_y(ptr, cb.as_ptr(), v)
            },
        };
        bone_mut(r, bone)
    }

    pub fn set_bone_rotation(&self, bone: &str, v: f32) -> Result<()> {
        let cb = cstr(bone);
        let r = match self.handle {
            SkeletonHandle::V38(ptr) => unsafe {
                ffi::spine_bone_set_rotation(ptr, cb.as_ptr(), v)
            },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_bone_set_rotation(ptr, cb.as_ptr(), v)
            },
        };
        bone_mut(r, bone)
    }

    pub fn set_bone_scale_x(&self, bone: &str, v: f32) -> Result<()> {
        let cb = cstr(bone);
        let r = match self.handle {
            SkeletonHandle::V38(ptr) => unsafe {
                ffi::spine_bone_set_scale_x(ptr, cb.as_ptr(), v)
            },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_bone_set_scale_x(ptr, cb.as_ptr(), v)
            },
        };
        bone_mut(r, bone)
    }

    pub fn set_bone_scale_y(&self, bone: &str, v: f32) -> Result<()> {
        let cb = cstr(bone);
        let r = match self.handle {
            SkeletonHandle::V38(ptr) => unsafe {
                ffi::spine_bone_set_scale_y(ptr, cb.as_ptr(), v)
            },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_bone_set_scale_y(ptr, cb.as_ptr(), v)
            },
        };
        bone_mut(r, bone)
    }

    pub fn set_bone_pose_transform(
        &self,
        bone: &str,
        x: f32,
        y: f32,
        rotation: f32,
        scale_x: f32,
        scale_y: f32,
    ) -> Result<()> {
        let cb = cstr(bone);
        let r = match self.handle {
            SkeletonHandle::V38(ptr) => unsafe {
                ffi::spine_bone_set_pose_transform(
                    ptr,
                    cb.as_ptr(),
                    x,
                    y,
                    rotation,
                    scale_x,
                    scale_y,
                )
            },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_bone_set_pose_transform(
                    ptr,
                    cb.as_ptr(),
                    x,
                    y,
                    rotation,
                    scale_x,
                    scale_y,
                )
            },
        };
        bone_mut(r, bone)
    }

    pub fn set_bone_shear_x(&self, bone: &str, v: f32) -> Result<()> {
        let cb = cstr(bone);
        let r = match self.handle {
            SkeletonHandle::V38(ptr) => unsafe {
                ffi::spine_bone_set_shear_x(ptr, cb.as_ptr(), v)
            },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_bone_set_shear_x(ptr, cb.as_ptr(), v)
            },
        };
        bone_mut(r, bone)
    }

    pub fn set_bone_shear_y(&self, bone: &str, v: f32) -> Result<()> {
        let cb = cstr(bone);
        let r = match self.handle {
            SkeletonHandle::V38(ptr) => unsafe {
                ffi::spine_bone_set_shear_y(ptr, cb.as_ptr(), v)
            },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_bone_set_shear_y(ptr, cb.as_ptr(), v)
            },
        };
        bone_mut(r, bone)
    }

    // ── Slot mutations ────────────────────────────────────────────────────────
    pub fn set_slot_color(&self, slot: &str, r: f32, g: f32, b: f32, a: f32) -> Result<()> {
        let c = CString::new(slot)?;
        let res = match self.handle {
            SkeletonHandle::V38(ptr) => unsafe {
                ffi::spine_slot_set_color(ptr, c.as_ptr(), r, g, b, a)
            },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_slot_set_color(ptr, c.as_ptr(), r, g, b, a)
            },
        };
        if res < 0 {
            Err(anyhow!("Slot not found: {slot}"))
        } else {
            Ok(())
        }
    }

    pub fn set_slot_attachment(&self, slot: &str, attachment: Option<&str>) -> Result<()> {
        let sc = CString::new(slot)?;
        let ac = attachment.map(|s| CString::new(s).unwrap());
        let ap = ac.as_ref().map(|c| c.as_ptr()).unwrap_or(std::ptr::null());
        let res = match self.handle {
            SkeletonHandle::V38(ptr) => unsafe {
                ffi::spine_slot_set_attachment(ptr, sc.as_ptr(), ap)
            },
            SkeletonHandle::V41(ptr) => unsafe {
                spine41::ffi::spine41_slot_set_attachment(ptr, sc.as_ptr(), ap)
            },
        };
        if res < 0 {
            Err(anyhow!("Slot/attachment not found: {slot}"))
        } else {
            Ok(())
        }
    }
}

impl Drop for Skeleton {
    fn drop(&mut self) {
        match self.handle {
            SkeletonHandle::V38(ptr) => unsafe { ffi::spine_skeleton_free(ptr) },
            SkeletonHandle::V41(ptr) => unsafe { spine41::ffi::spine41_skeleton_free(ptr) },
        }
    }
}

// ── AnimationState ────────────────────────────────────────────────────────────

pub(crate) enum AnimStateHandle {
    V38 {
        state_ptr: *mut ffi::SpineAnimState,
        data_ptr: *mut ffi::SpineAnimStateData,
    },
    V41 {
        state_ptr: *mut spine41::ffi::Spine41AnimState,
        data_ptr: *mut spine41::ffi::Spine41AnimStateData,
    },
}

/// Controls which animation is playing and at what time.
pub struct AnimationState {
    pub(crate) handle: AnimStateHandle,
}

unsafe impl Send for AnimationState {}

impl AnimationState {
    pub fn create(skel_data: &SkeletonData) -> Result<Self> {
        match skel_data.handle {
            SkeletonDataHandle::V38(dptr) => {
                let data_ptr = unsafe { ffi::spine_anim_state_data_create(dptr) };
                if data_ptr.is_null() {
                    return Err(anyhow!("Failed to create AnimStateData"));
                }
                let state_ptr = unsafe { ffi::spine_anim_state_create(data_ptr) };
                if state_ptr.is_null() {
                    unsafe { ffi::spine_anim_state_data_free(data_ptr) };
                    return Err(anyhow!("Failed to create AnimState"));
                }
                Ok(AnimationState {
                    handle: AnimStateHandle::V38 {
                        state_ptr,
                        data_ptr,
                    },
                })
            }
            SkeletonDataHandle::V41(dptr) => {
                let data_ptr = unsafe { spine41::ffi::spine41_anim_state_data_create(dptr) };
                if data_ptr.is_null() {
                    return Err(anyhow!("Failed to create Spine 4.1 AnimStateData"));
                }
                let state_ptr = unsafe { spine41::ffi::spine41_anim_state_create(data_ptr) };
                if state_ptr.is_null() {
                    unsafe { spine41::ffi::spine41_anim_state_data_free(data_ptr) };
                    return Err(anyhow!("Failed to create Spine 4.1 AnimState"));
                }
                Ok(AnimationState {
                    handle: AnimStateHandle::V41 {
                        state_ptr,
                        data_ptr,
                    },
                })
            }
        }
    }

    /// Set the current animation (track 0).
    pub fn set_animation(&self, name: &str, looping: bool) -> Result<()> {
        let c = CString::new(name)?;
        let r = match self.handle {
            AnimStateHandle::V38 { state_ptr, .. } => unsafe {
                ffi::spine_anim_state_set_animation(state_ptr, c.as_ptr(), looping as i32)
            },
            AnimStateHandle::V41 { state_ptr, .. } => unsafe {
                spine41::ffi::spine41_anim_state_set_animation(
                    state_ptr,
                    c.as_ptr(),
                    looping as i32,
                )
            },
        };
        if r < 0 {
            Err(anyhow!("Animation not found: {name}"))
        } else {
            Ok(())
        }
    }

    /// Start an animation (track 0) immediately at `start_time` without mix latency.
    pub fn set_animation_at(
        &self,
        skeleton: &Skeleton,
        name: &str,
        looping: bool,
        start_time: f32,
    ) -> Result<()> {
        let c = CString::new(name)?;
        let r = match (&self.handle, &skeleton.handle) {
            (AnimStateHandle::V38 { state_ptr, .. }, SkeletonHandle::V38(sk_ptr)) => unsafe {
                ffi::spine_anim_state_set_animation_at(
                    *state_ptr,
                    *sk_ptr,
                    c.as_ptr(),
                    looping as i32,
                    start_time,
                )
            },
            (AnimStateHandle::V41 { state_ptr, .. }, SkeletonHandle::V41(sk_ptr)) => unsafe {
                spine41::ffi::spine41_anim_state_set_animation_at(
                    *state_ptr,
                    *sk_ptr,
                    c.as_ptr(),
                    looping as i32,
                    start_time,
                )
            },
            _ => return Err(anyhow!("Runtime mismatch between AnimationState and Skeleton")),
        };
        if r < 0 {
            Err(anyhow!("Animation not found: {name}"))
        } else {
            Ok(())
        }
    }

    /// Set animation time directly (scrubbing).
    pub fn set_time(&self, skeleton: &Skeleton, name: &str, time: f32) -> Result<()> {
        let c = CString::new(name)?;
        let r = match (&self.handle, &skeleton.handle) {
            (AnimStateHandle::V38 { state_ptr, .. }, SkeletonHandle::V38(sk_ptr)) => unsafe {
                ffi::spine_anim_state_set_time(*state_ptr, *sk_ptr, c.as_ptr(), time)
            },
            (AnimStateHandle::V41 { state_ptr, .. }, SkeletonHandle::V41(sk_ptr)) => unsafe {
                spine41::ffi::spine41_anim_state_set_time(*state_ptr, *sk_ptr, c.as_ptr(), time)
            },
            _ => return Err(anyhow!("Runtime mismatch between AnimationState and Skeleton")),
        };
        if r < 0 {
            Err(anyhow!("Failed to set animation time for {name}"))
        } else {
            Ok(())
        }
    }

    pub fn update(&self, delta: f32) {
        match self.handle {
            AnimStateHandle::V38 { state_ptr, .. } => unsafe {
                ffi::spine_anim_state_update(state_ptr, delta)
            },
            AnimStateHandle::V41 { state_ptr, .. } => unsafe {
                spine41::ffi::spine41_anim_state_update(state_ptr, delta)
            },
        }
    }

    pub fn apply(&self, skeleton: &Skeleton) {
        match (&self.handle, &skeleton.handle) {
            (AnimStateHandle::V38 { state_ptr, .. }, SkeletonHandle::V38(sk_ptr)) => unsafe {
                ffi::spine_anim_state_apply(*state_ptr, *sk_ptr)
            },
            (AnimStateHandle::V41 { state_ptr, .. }, SkeletonHandle::V41(sk_ptr)) => unsafe {
                spine41::ffi::spine41_anim_state_apply(*state_ptr, *sk_ptr)
            },
            _ => {}
        }
    }
}

impl Drop for AnimationState {
    fn drop(&mut self) {
        match self.handle {
            AnimStateHandle::V38 {
                state_ptr,
                data_ptr,
            } => unsafe {
                ffi::spine_anim_state_free(state_ptr);
                ffi::spine_anim_state_data_free(data_ptr);
            },
            AnimStateHandle::V41 {
                state_ptr,
                data_ptr,
            } => unsafe {
                spine41::ffi::spine41_anim_state_free(state_ptr);
                spine41::ffi::spine41_anim_state_data_free(data_ptr);
            },
        }
    }
}

// ── Info structs (pure Rust, owned, safe) ─────────────────────────────────────

#[derive(Debug, Clone, serde::Serialize)]
pub struct BoneInfo {
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub shear_x: f32,
    pub shear_y: f32,
    pub length: f32,
    pub parent_index: Option<usize>,
    pub world_x: f32,
    pub world_y: f32,
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub color: Option<String>,
    pub ik: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SlotInfo {
    pub name: String,
    pub bone_name: String,
    pub attachment_name: Option<String>,
    pub color: Color,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SkinInfo {
    pub name: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct AnimInfo {
    pub name: String,
    pub duration: f32,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SkinAttachmentEntry {
    pub skin_name: String,
    pub slot_name: String,
    pub attachment_name: String,
    pub attachment_type: String,
}

// ── Render vertex (Rust copy) ─────────────────────────────────────────────────
#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    pub u: f32,
    pub v: f32,
    pub color: u32,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RenderBatch {
    pub page_index: i32,
    pub blend_mode: i32,
    #[serde(default)]
    pub slot_name: String,
    #[serde(default)]
    pub attachment_name: String,
    #[serde(default)]
    pub is_mesh: bool,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u16>,
}

#[derive(Debug, Clone, Copy)]
pub struct AtlasRegionInfo {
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
    pub u: f32,
    pub v: f32,
    pub u2: f32,
    pub v2: f32,
}

// ── Helpers ───────────────────────────────────────────────────────────────────
unsafe fn cstr_to_string(p: *const std::os::raw::c_char) -> String {
    if p.is_null() {
        return String::new();
    }
    CStr::from_ptr(p).to_string_lossy().into_owned()
}

fn cstr(s: &str) -> CString {
    CString::new(s).expect("interior NUL")
}

fn bone_mut(r: i32, bone: &str) -> Result<()> {
    if r < 0 {
        Err(anyhow!("Bone not found: {bone}"))
    } else {
        Ok(())
    }
}
