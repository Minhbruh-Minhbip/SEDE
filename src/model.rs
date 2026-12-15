//! Safe, pure-Rust Spine model types backed by [`crate::runtime`] (MIT-licensed).
//!
//! All objects are 100% safe Rust (`Send + Sync`, zero `unsafe` blocks) using
//! `Arc<SkeletonDataOwner>` to guarantee deterministic shared lifetimes between
//! `Atlas`, `SkeletonData`, `Skeleton`, and `AnimationState`.

use crate::codec_v38::{read_skel_38_to_json, write_json_to_skel_38_with_atlas_sizes};
use crate::codec_v41::{read_skel_41_to_json, write_json_to_skel_41, SPINE_41_LATEST_VERSION};
use crate::runtime::{
    build_render_batches, AnimStateInner, Rgba, RuntimeAtlas, SkeletonDataInner, SkeletonPose,
    SpineRuntimeVersion,
};
use crate::vfs as fs;
use anyhow::{anyhow, Context, Result};
use std::sync::{Arc, Mutex, RwLock};

// ── Atlas ─────────────────────────────────────────────────────────────────────

/// Owns a parsed Spine atlas (texture pages + regions).
pub struct Atlas {
    pub(crate) inner: Arc<RuntimeAtlas>,
    pub(crate) version: SpineRuntimeVersion,
}

impl Atlas {
    /// Load a Spine 3.8 (or 4.x) `.atlas` file from disk.
    pub fn load(path: &str) -> Result<Self> {
        let inner = Arc::new(RuntimeAtlas::load(path)?);
        Ok(Self {
            inner,
            version: SpineRuntimeVersion::V38,
        })
    }

    /// Load a Spine 4.1 `.atlas` file from disk.
    pub fn load_v41(path: &str) -> Result<Self> {
        let inner = Arc::new(RuntimeAtlas::load(path)?);
        Ok(Self {
            inner,
            version: SpineRuntimeVersion::V41,
        })
    }

    pub fn page_paths(&self) -> Vec<String> {
        self.inner.page_paths()
    }
}

// ── SkeletonData ──────────────────────────────────────────────────────────────

struct SkeletonDataOwner {
    data: RwLock<SkeletonDataInner>,
}

/// Owns the parsed skeleton definition (bones, slots, skins, animations).
pub struct SkeletonData {
    inner: Arc<SkeletonDataOwner>,
}

impl SkeletonData {
    fn from_inner(inner: SkeletonDataInner) -> Self {
        Self {
            inner: Arc::new(SkeletonDataOwner {
                data: RwLock::new(inner),
            }),
        }
    }

    /// Load Spine 3.8 or 4.1 skeleton from a JSON file, combined with a matching atlas.
    pub fn load_json(atlas: Atlas, json_path: &str) -> Result<Self> {
        match atlas.version {
            SpineRuntimeVersion::V38 => {
                let raw_text = fs::read_to_string(json_path)
                    .with_context(|| format!("Failed to load skeleton JSON: {json_path}"))?;
                Self::load_json_str(atlas, &raw_text)
            }
            SpineRuntimeVersion::V41 => Self::load_json_v41(atlas, json_path),
        }
    }

    /// Load Spine 3.8 or 4.1 skeleton directly from an in-memory JSON string (zero temp files).
    pub fn load_json_str(atlas: Atlas, json_text: &str) -> Result<Self> {
        let trimmed = json_text.strip_prefix('\u{feff}').unwrap_or(json_text);
        match atlas.version {
            SpineRuntimeVersion::V38 => {
                let doc: serde_json::Value = serde_json::from_str(trimmed)
                    .context("Failed to load in-memory Spine 3.8 skeleton JSON")?;
                let inner =
                    SkeletonDataInner::from_json_value(atlas.inner, doc, SpineRuntimeVersion::V38)?;
                Ok(Self::from_inner(inner))
            }
            SpineRuntimeVersion::V41 => Self::load_internal_json_v41(atlas, trimmed),
        }
    }

    /// Load Spine 4.1 skeleton from a `.json` file.
    pub fn load_json_v41(atlas: Atlas, json_path: &str) -> Result<Self> {
        if atlas.version != SpineRuntimeVersion::V41 {
            return Err(anyhow!("Spine 4.1 JSON loading requires a Spine 4.1 atlas"));
        }
        let raw_text = fs::read_to_string(json_path)
            .map_err(|e| anyhow!("Failed to read Spine 4.1 JSON skeleton ({json_path}): {e}"))?;
        let trimmed = raw_text.strip_prefix('\u{feff}').unwrap_or(&raw_text);
        let doc: serde_json::Value = serde_json::from_str(trimmed)
            .map_err(|e| anyhow!("Failed to load Spine 4.1 JSON skeleton ({json_path}): {e}"))?;
        let inner = SkeletonDataInner::from_json_value(atlas.inner, doc, SpineRuntimeVersion::V41)?;
        Ok(Self::from_inner(inner))
    }

    /// Load Spine 3.8 or 4.1 skeleton from a binary `.skel` file, combined with a matching atlas.
    pub fn load_binary(atlas: Atlas, skel_path: &str) -> Result<Self> {
        match atlas.version {
            SpineRuntimeVersion::V38 => {
                let bytes = fs::read(skel_path)
                    .with_context(|| format!("Failed to load binary skeleton: {skel_path}"))?;
                let doc = read_skel_38_to_json(&bytes)
                    .with_context(|| format!("Failed to load binary skeleton: {skel_path}"))?;
                let inner =
                    SkeletonDataInner::from_json_value(atlas.inner, doc, SpineRuntimeVersion::V38)?;
                Ok(Self::from_inner(inner))
            }
            SpineRuntimeVersion::V41 => Self::load_binary_v41(atlas, skel_path),
        }
    }

    /// Load Spine 4.1 skeleton from a binary `.skel` file.
    pub fn load_binary_v41(atlas: Atlas, skel_path: &str) -> Result<Self> {
        if atlas.version != SpineRuntimeVersion::V41 {
            return Err(anyhow!(
                "Spine 4.1 binary loading requires a Spine 4.1 atlas"
            ));
        }
        let bytes = fs::read(skel_path)
            .with_context(|| format!("Failed to load Spine 4.1 binary skeleton: {skel_path}"))?;
        let doc = read_skel_41_to_json(&bytes)
            .with_context(|| format!("Failed to load Spine 4.1 binary skeleton: {skel_path}"))?;
        let inner = SkeletonDataInner::from_json_value(atlas.inner, doc, SpineRuntimeVersion::V41)?;
        Ok(Self::from_inner(inner))
    }

    /// Load Spine 4.1 skeleton from in-memory `.skel` binary bytes.
    pub fn load_binary_bytes_v41(atlas: Atlas, bytes: &[u8]) -> Result<Self> {
        if atlas.version != SpineRuntimeVersion::V41 {
            return Err(anyhow!(
                "Spine 4.1 binary loading requires a Spine 4.1 atlas"
            ));
        }
        let doc = read_skel_41_to_json(bytes)
            .context("Failed to parse Spine 4.1 binary skeleton bytes")?;
        let inner = SkeletonDataInner::from_json_value(atlas.inner, doc, SpineRuntimeVersion::V41)?;
        Ok(Self::from_inner(inner))
    }

    /// Internal-only: rebuild a Spine 4.1 `SkeletonData` from in-memory reconstructed JSON.
    pub(crate) fn load_internal_json_v41(atlas: Atlas, json_text: &str) -> Result<Self> {
        if atlas.version != SpineRuntimeVersion::V41 {
            return Err(anyhow!(
                "Spine 4.1 internal state reload requires a Spine 4.1 atlas"
            ));
        }
        let trimmed = json_text.strip_prefix('\u{feff}').unwrap_or(json_text);
        let doc: serde_json::Value =
            serde_json::from_str(trimmed).context("Failed to rebuild Spine 4.1 skeleton state")?;
        let inner = SkeletonDataInner::from_json_value(atlas.inner, doc, SpineRuntimeVersion::V41)?;
        Ok(Self::from_inner(inner))
    }

    pub fn is_v41(&self) -> bool {
        let d = self.inner.data.read().unwrap();
        d.version == SpineRuntimeVersion::V41
    }

    pub fn version_v41(&self) -> Option<String> {
        let d = self.inner.data.read().unwrap();
        if d.version == SpineRuntimeVersion::V41 {
            d.raw_version.clone()
        } else {
            None
        }
    }

    pub fn is_nonessential_v41(&self) -> bool {
        let d = self.inner.data.read().unwrap();
        if d.version == SpineRuntimeVersion::V41 {
            d.nonessential
        } else {
            true
        }
    }

    /// Internal-only: return a cloned in-memory Spine 4.1 JSON document for editor inspection,
    /// undo/redo, and lossless re-serialization to `.skel`.
    pub(crate) fn to_internal_json_v41(&self) -> Result<serde_json::Value> {
        let d = self.inner.data.read().unwrap();
        if d.version != SpineRuntimeVersion::V41 {
            return Err(anyhow!(
                "to_internal_json_v41 called on a non-4.1 SkeletonData"
            ));
        }
        Ok(d.source_doc.clone())
    }

    // ── Counts ────────────────────────────────────────────────────────────────
    pub fn bone_count(&self) -> usize {
        self.inner.data.read().unwrap().bones.len()
    }

    pub fn skin_count(&self) -> usize {
        self.inner.data.read().unwrap().skins.len()
    }

    pub fn anim_count(&self) -> usize {
        self.inner.data.read().unwrap().animations.len()
    }

    // ── Skins ─────────────────────────────────────────────────────────────────
    pub fn skins(&self) -> Vec<SkinInfo> {
        let d = self.inner.data.read().unwrap();
        d.skins
            .iter()
            .map(|s| SkinInfo {
                name: s.name.clone(),
            })
            .collect()
    }

    pub fn skin_attachments(&self) -> Vec<SkinAttachmentEntry> {
        let d = self.inner.data.read().unwrap();
        let mut out = Vec::new();
        for skin in &d.skins {
            for entry in &skin.attachments {
                let Some(slot) = d.slots.get(entry.slot_index) else {
                    continue;
                };
                out.push(SkinAttachmentEntry {
                    skin_name: skin.name.clone(),
                    slot_name: slot.name.clone(),
                    attachment_name: entry.key.clone(),
                    attachment_type: entry.attachment.type_name().to_owned(),
                });
            }
        }
        out
    }

    // ── Animations ────────────────────────────────────────────────────────────
    pub fn animations(&self) -> Vec<AnimInfo> {
        let d = self.inner.data.read().unwrap();
        d.animations
            .iter()
            .map(|a| AnimInfo {
                name: a.name.clone(),
                duration: a.duration,
            })
            .collect()
    }

    // ── Export ────────────────────────────────────────────────────────────────
    pub fn export_json(&self, out_path: &str) -> Result<()> {
        let d = self.inner.data.read().unwrap();
        match d.version {
            SpineRuntimeVersion::V38 => {
                let text = serde_json::to_string(&d.source_doc)
                    .context("Serialize Spine 3.8 JSON document")?;
                fs::write(out_path, text.as_bytes())
                    .with_context(|| format!("Export JSON failed: {out_path}"))
            }
            SpineRuntimeVersion::V41 => Err(anyhow!(
                "Spine 4.1 JSON export is not implemented; use binary (.skel)."
            )),
        }
    }

    /// Serialize skeleton data to a JSON string directly in memory (zero temp files).
    pub fn export_json_string(&self) -> Result<String> {
        let d = self.inner.data.read().unwrap();
        serde_json::to_string(&d.source_doc).context("In-memory skeleton JSON export failed")
    }

    pub fn export_binary(&self, out_path: &str) -> Result<()> {
        let (is_v41, nonessential) = {
            let d = self.inner.data.read().unwrap();
            (d.version == SpineRuntimeVersion::V41, d.nonessential)
        };
        if is_v41 {
            self.export_binary_v41(out_path, nonessential, Some(SPINE_41_LATEST_VERSION))
        } else {
            self.export_binary_with_options(out_path, true)
        }
    }

    pub fn export_binary_with_options(&self, out_path: &str, nonessential: bool) -> Result<()> {
        let is_v41 = {
            let d = self.inner.data.read().unwrap();
            d.version == SpineRuntimeVersion::V41
        };
        if is_v41 {
            return self.export_binary_v41(out_path, nonessential, Some(SPINE_41_LATEST_VERSION));
        }
        let bytes = {
            let d = self.inner.data.read().unwrap();
            let sizes = d.atlas.region_sizes();
            write_json_to_skel_38_with_atlas_sizes(&d.source_doc, nonessential, Some(&sizes))?
        };
        fs::write(out_path, &bytes)
            .with_context(|| format!("Export Spine 3.8 binary failed: {out_path}"))
    }

    pub fn export_binary_v41(
        &self,
        out_path: &str,
        nonessential: bool,
        version_override: Option<&str>,
    ) -> Result<()> {
        let bytes = {
            let d = self.inner.data.read().unwrap();
            if d.version != SpineRuntimeVersion::V41 {
                return Err(anyhow!("export_binary_v41 called on non-4.1 SkeletonData"));
            }
            write_json_to_skel_41(&d.source_doc, nonessential, version_override)?
        };
        fs::write(out_path, &bytes)
            .with_context(|| format!("Spine 4.1 binary export failed: {out_path}"))
    }

    // ── Bone mutations (affect SkeletonData directly) ─────────────────────────
    pub fn set_bone_length(&self, bone: &str, length: f32) -> Result<()> {
        let mut d = self.inner.data.write().unwrap();
        let Some(&idx) = d.bone_index.get(bone) else {
            return Err(anyhow!("Bone not found: {bone}"));
        };
        d.bones[idx].length = length;
        d.sync_bone_field_in_doc(idx, "length", length);
        Ok(())
    }

    pub fn find_region(&self, region_name: &str) -> Option<AtlasRegionInfo> {
        let d = self.inner.data.read().unwrap();
        d.atlas.find_region(region_name).map(|r| r.to_info())
    }

    pub fn atlas_page_paths(&self) -> Vec<String> {
        let d = self.inner.data.read().unwrap();
        d.atlas.page_paths()
    }

    pub fn ik_bone_flags(&self, count: usize) -> Vec<bool> {
        if count == 0 {
            return Vec::new();
        }
        let d = self.inner.data.read().unwrap();
        let mut flags = vec![false; count];
        for ik in &d.ik_constraints {
            for &bi in &ik.bones {
                if bi < count {
                    flags[bi] = true;
                }
            }
        }
        flags
    }
}

// ── Skeleton instance ─────────────────────────────────────────────────────────

/// A posed skeleton instance (runtime pose, can be animated and queried).
pub struct Skeleton {
    pose: Mutex<SkeletonPose>,
    data: Arc<SkeletonDataOwner>,
}

impl Skeleton {
    /// Create a new Skeleton instance from SkeletonData.
    /// The returned Skeleton retains its data and atlas for the instance's lifetime.
    pub fn create(data: &SkeletonData) -> Result<Self> {
        let pose = {
            let d = data.inner.data.read().unwrap();
            SkeletonPose::new(&d)
        };
        Ok(Self {
            pose: Mutex::new(pose),
            data: Arc::clone(&data.inner),
        })
    }

    pub fn update_world_transform(&self) {
        let d = self.data.data.read().unwrap();
        let mut pose = self.pose.lock().unwrap();
        pose.update_world_transform(&d);
    }

    pub fn set_to_setup_pose(&self) {
        let d = self.data.data.read().unwrap();
        let mut pose = self.pose.lock().unwrap();
        pose.set_to_setup_pose(&d);
    }

    pub fn set_skins(&self, skin_names: &[&str]) -> Result<()> {
        let d = self.data.data.read().unwrap();
        let mut pose = self.pose.lock().unwrap();
        pose.set_skins(&d, skin_names);
        Ok(())
    }

    /// Generate all render batches for the current skeleton pose (regions, meshes, clipping).
    pub fn render_batches(&self) -> Vec<RenderBatch> {
        let d = self.data.data.read().unwrap();
        let pose = self.pose.lock().unwrap();
        build_render_batches(&d, &pose)
    }

    // ── Counts ────────────────────────────────────────────────────────────────
    pub fn bone_count(&self) -> usize {
        self.pose.lock().unwrap().bones.len()
    }

    pub fn slot_count(&self) -> usize {
        self.pose.lock().unwrap().slots.len()
    }

    // ── Bone data ─────────────────────────────────────────────────────────────
    pub fn bones(&self) -> Vec<BoneInfo> {
        let d = self.data.data.read().unwrap();
        let pose = self.pose.lock().unwrap();
        pose.bones
            .iter()
            .zip(&d.bones)
            .map(|(b, bd)| BoneInfo {
                name: bd.name.clone(),
                x: b.x,
                y: b.y,
                rotation: b.rotation,
                scale_x: b.scale_x,
                scale_y: b.scale_y,
                shear_x: b.shear_x,
                shear_y: b.shear_y,
                length: bd.length,
                parent_index: bd.parent,
                world_x: b.world_x,
                world_y: b.world_y,
                a: b.a,
                b: b.b,
                c: b.c,
                d: b.d,
                color: if bd.color != 0 {
                    Some(format!("{:08x}", bd.color))
                } else {
                    None
                },
                ik: false,
            })
            .collect()
    }

    // ── Slot data ─────────────────────────────────────────────────────────────
    pub fn slots(&self) -> Vec<SlotInfo> {
        let d = self.data.data.read().unwrap();
        let pose = self.pose.lock().unwrap();
        pose.slots
            .iter()
            .enumerate()
            .map(|(idx, s)| {
                let sd = &d.slots[idx];
                let bone_name = d.bones[sd.bone_index].name.clone();
                let attachment_name = s
                    .attachment
                    .map(|aref| pose.resolve_placeholder_name(&d, idx, aref).to_owned());
                SlotInfo {
                    name: sd.name.clone(),
                    bone_name,
                    attachment_name,
                    color: Color {
                        r: s.color.r,
                        g: s.color.g,
                        b: s.color.b,
                        a: s.color.a,
                    },
                }
            })
            .collect()
    }

    // ── Bone mutations ────────────────────────────────────────────────────────
    pub fn set_bone_x(&self, bone: &str, v: f32) -> Result<()> {
        let mut d = self.data.data.write().unwrap();
        let Some(&idx) = d.bone_index.get(bone) else {
            return Err(anyhow!("Bone not found: {bone}"));
        };
        d.bones[idx].x = v;
        d.sync_bone_field_in_doc(idx, "x", v);
        self.pose.lock().unwrap().bones[idx].x = v;
        Ok(())
    }

    pub fn set_bone_y(&self, bone: &str, v: f32) -> Result<()> {
        let mut d = self.data.data.write().unwrap();
        let Some(&idx) = d.bone_index.get(bone) else {
            return Err(anyhow!("Bone not found: {bone}"));
        };
        d.bones[idx].y = v;
        d.sync_bone_field_in_doc(idx, "y", v);
        self.pose.lock().unwrap().bones[idx].y = v;
        Ok(())
    }

    pub fn set_bone_rotation(&self, bone: &str, v: f32) -> Result<()> {
        let mut d = self.data.data.write().unwrap();
        let Some(&idx) = d.bone_index.get(bone) else {
            return Err(anyhow!("Bone not found: {bone}"));
        };
        d.bones[idx].rotation = v;
        d.sync_bone_field_in_doc(idx, "rotation", v);
        self.pose.lock().unwrap().bones[idx].rotation = v;
        Ok(())
    }

    pub fn set_bone_scale_x(&self, bone: &str, v: f32) -> Result<()> {
        let mut d = self.data.data.write().unwrap();
        let Some(&idx) = d.bone_index.get(bone) else {
            return Err(anyhow!("Bone not found: {bone}"));
        };
        d.bones[idx].scale_x = v;
        d.sync_bone_field_in_doc(idx, "scaleX", v);
        self.pose.lock().unwrap().bones[idx].scale_x = v;
        Ok(())
    }

    pub fn set_bone_scale_y(&self, bone: &str, v: f32) -> Result<()> {
        let mut d = self.data.data.write().unwrap();
        let Some(&idx) = d.bone_index.get(bone) else {
            return Err(anyhow!("Bone not found: {bone}"));
        };
        d.bones[idx].scale_y = v;
        d.sync_bone_field_in_doc(idx, "scaleY", v);
        self.pose.lock().unwrap().bones[idx].scale_y = v;
        Ok(())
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
        let d = self.data.data.read().unwrap();
        let Some(&idx) = d.bone_index.get(bone) else {
            return Err(anyhow!("Bone not found: {bone}"));
        };
        let mut pose = self.pose.lock().unwrap();
        let b = &mut pose.bones[idx];
        b.x = x;
        b.y = y;
        b.rotation = rotation;
        b.scale_x = scale_x;
        b.scale_y = scale_y;
        Ok(())
    }

    pub fn set_bone_shear_x(&self, bone: &str, v: f32) -> Result<()> {
        let mut d = self.data.data.write().unwrap();
        let Some(&idx) = d.bone_index.get(bone) else {
            return Err(anyhow!("Bone not found: {bone}"));
        };
        d.bones[idx].shear_x = v;
        d.sync_bone_field_in_doc(idx, "shearX", v);
        self.pose.lock().unwrap().bones[idx].shear_x = v;
        Ok(())
    }

    pub fn set_bone_shear_y(&self, bone: &str, v: f32) -> Result<()> {
        let mut d = self.data.data.write().unwrap();
        let Some(&idx) = d.bone_index.get(bone) else {
            return Err(anyhow!("Bone not found: {bone}"));
        };
        d.bones[idx].shear_y = v;
        d.sync_bone_field_in_doc(idx, "shearY", v);
        self.pose.lock().unwrap().bones[idx].shear_y = v;
        Ok(())
    }

    // ── Slot mutations ────────────────────────────────────────────────────────
    pub fn set_slot_color(&self, slot: &str, r: f32, g: f32, b: f32, a: f32) -> Result<()> {
        let mut d = self.data.data.write().unwrap();
        let Some(&idx) = d.slot_index.get(slot) else {
            return Err(anyhow!("Slot not found: {slot}"));
        };
        let color = Rgba { r, g, b, a };
        d.slots[idx].color = color;
        d.sync_slot_color_in_doc(idx, color);
        self.pose.lock().unwrap().slots[idx].color = color;
        Ok(())
    }

    pub fn set_slot_attachment(&self, slot: &str, attachment: Option<&str>) -> Result<()> {
        let mut d = self.data.data.write().unwrap();
        let Some(&idx) = d.slot_index.get(slot) else {
            return Err(anyhow!("Slot/attachment not found: {slot}"));
        };
        let mut pose = self.pose.lock().unwrap();
        match attachment.filter(|s| !s.is_empty()) {
            None => {
                pose.slots[idx].attachment = None;
                pose.slots[idx].sequence_index = -1;
                pose.slots[idx].deform.clear();
                d.slots[idx].attachment_name = None;
                d.sync_slot_attachment_in_doc(idx, None);
                Ok(())
            }
            Some(att_name) => {
                if let Some(aref) = pose.get_attachment(&d, idx, att_name) {
                    pose.slots[idx].attachment = Some(aref);
                    pose.slots[idx].sequence_index = -1;
                    pose.slots[idx].deform.clear();
                    d.slots[idx].attachment_name = Some(att_name.to_owned());
                    d.sync_slot_attachment_in_doc(idx, Some(att_name));
                    Ok(())
                } else {
                    let exists_in_any_skin = d
                        .skins
                        .iter()
                        .any(|skin| skin.find_attachment(idx, att_name).is_some());
                    if !exists_in_any_skin {
                        return Err(anyhow!("Slot/attachment not found: {slot}"));
                    }
                    pose.slots[idx].attachment = None;
                    pose.slots[idx].sequence_index = -1;
                    pose.slots[idx].deform.clear();
                    d.slots[idx].attachment_name = Some(att_name.to_owned());
                    d.sync_slot_attachment_in_doc(idx, Some(att_name));
                    Ok(())
                }
            }
        }
    }
}

// ── AnimationState ────────────────────────────────────────────────────────────

/// Controls which animation is playing and at what time.
pub struct AnimationState {
    state: Mutex<AnimStateInner>,
    data: Arc<SkeletonDataOwner>,
}

impl AnimationState {
    pub fn create(skel_data: &SkeletonData) -> Result<Self> {
        Ok(Self {
            state: Mutex::new(AnimStateInner::new()),
            data: Arc::clone(&skel_data.inner),
        })
    }

    /// Set the current animation (track 0).
    pub fn set_animation(&self, name: &str, looping: bool) -> Result<()> {
        let d = self.data.data.read().unwrap();
        let mut st = self.state.lock().unwrap();
        st.set_animation(&d, name, looping)
    }

    /// Start an animation (track 0) immediately at `start_time` without mix latency.
    pub fn set_animation_at(
        &self,
        skeleton: &Skeleton,
        name: &str,
        looping: bool,
        start_time: f32,
    ) -> Result<()> {
        if !Arc::ptr_eq(&self.data, &skeleton.data) {
            return Err(anyhow!(
                "AnimationState and Skeleton use different SkeletonData"
            ));
        }
        let d = self.data.data.read().unwrap();
        let mut st = self.state.lock().unwrap();
        let mut pose = skeleton.pose.lock().unwrap();
        st.set_animation_at(&d, &mut pose, name, looping, start_time)
    }

    /// Set animation time directly (scrubbing).
    pub fn set_time(&self, skeleton: &Skeleton, name: &str, time: f32) -> Result<()> {
        if !Arc::ptr_eq(&self.data, &skeleton.data) {
            return Err(anyhow!(
                "AnimationState and Skeleton use different SkeletonData"
            ));
        }
        let d = self.data.data.read().unwrap();
        let mut st = self.state.lock().unwrap();
        let mut pose = skeleton.pose.lock().unwrap();
        st.set_time(&d, &mut pose, name, time)
    }

    pub fn update(&self, delta: f32) {
        self.state.lock().unwrap().update(delta);
    }

    pub fn apply(&self, skeleton: &Skeleton) {
        if !Arc::ptr_eq(&self.data, &skeleton.data) {
            return;
        }
        let d = self.data.data.read().unwrap();
        let st = self.state.lock().unwrap();
        let mut pose = skeleton.pose.lock().unwrap();
        st.apply(&d, &mut pose);
    }
}

#[cfg(test)]
mod ownership_tests {
    use super::*;
    use std::path::PathBuf;

    fn exercise_data_lifetime(data: SkeletonData) {
        let skeleton = Skeleton::create(&data).expect("create skeleton");
        let animation = AnimationState::create(&data).expect("create animation state");
        let animation_name = data
            .animations()
            .first()
            .expect("fixture has an animation")
            .name
            .clone();
        let owner = Arc::clone(&data.inner);

        assert_eq!(Arc::strong_count(&owner), 4);
        drop(data);
        assert_eq!(Arc::strong_count(&owner), 3);

        assert!(skeleton.bone_count() > 0);
        animation
            .set_animation_at(&skeleton, &animation_name, true, 0.0)
            .expect("set animation after SkeletonData handle was dropped");
        animation.update(1.0 / 60.0);
        animation.apply(&skeleton);
        assert!(!skeleton.bones().is_empty());

        drop(skeleton);
        assert_eq!(Arc::strong_count(&owner), 2);
        animation.update(1.0 / 60.0);
        drop(animation);
        assert_eq!(Arc::strong_count(&owner), 1);
    }

    #[test]
    fn native_handles_keep_skeleton_data_and_atlas_alive_for_spine_38() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("3.8.75 export data test");
        let atlas = Atlas::load(root.join("spearton.atlas").to_str().unwrap()).unwrap();
        let data =
            SkeletonData::load_binary(atlas, root.join("spearton.skel").to_str().unwrap()).unwrap();
        exercise_data_lifetime(data);
    }

    #[test]
    fn native_handles_keep_skeleton_data_and_atlas_alive_for_spine_41() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("4.1.x export data test")
            .join("Hell_Fist");
        let atlas = Atlas::load_v41(root.join("hell-fist.atlas").to_str().unwrap()).unwrap();
        let data =
            SkeletonData::load_binary_v41(atlas, root.join("hell-fist.skel").to_str().unwrap())
                .unwrap();
        exercise_data_lifetime(data);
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
