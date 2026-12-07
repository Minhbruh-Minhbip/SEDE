//! Editor module – safe mutating API for bones, slots, and animation state.
//!
//! All functions return `Result<()>` with descriptive errors.

use crate::loader::SpineAsset;
use anyhow::{bail, Result};

// ══════════════════════════════════════════════════════════════════════════════
// Bone editing
// ══════════════════════════════════════════════════════════════════════════════

/// Set the **rest-pose length** of a bone (affects SkeletonData, persists to export).
pub fn set_bone_length(asset: &SpineAsset, bone: &str, length: f32) -> Result<()> {
    if length < 0.0 {
        bail!("Bone length must be ≥ 0, got {length}");
    }
    asset.data.set_bone_length(bone, length)
}

/// Set the **instance pose X offset** of a bone.
pub fn set_bone_x(asset: &SpineAsset, bone: &str, x: f32) -> Result<()> {
    asset.skel.set_bone_x(bone, x)
}

/// Set the **instance pose Y offset** of a bone.
pub fn set_bone_y(asset: &SpineAsset, bone: &str, y: f32) -> Result<()> {
    asset.skel.set_bone_y(bone, y)
}

/// Set the **instance pose rotation** of a bone (degrees).
pub fn set_bone_rotation(asset: &SpineAsset, bone: &str, degrees: f32) -> Result<()> {
    asset.skel.set_bone_rotation(bone, degrees)
}

/// Set the **instance pose X scale** of a bone.
pub fn set_bone_scale_x(asset: &SpineAsset, bone: &str, v: f32) -> Result<()> {
    asset.skel.set_bone_scale_x(bone, v)
}

/// Set the **instance pose Y scale** of a bone.
pub fn set_bone_scale_y(asset: &SpineAsset, bone: &str, v: f32) -> Result<()> {
    asset.skel.set_bone_scale_y(bone, v)
}

/// Scale both axes of a bone uniformly.
pub fn set_bone_scale(asset: &SpineAsset, bone: &str, scale: f32) -> Result<()> {
    asset.skel.set_bone_scale_x(bone, scale)?;
    asset.skel.set_bone_scale_y(bone, scale)
}

/// Set the **instance pose X shear** of a bone (degrees).
pub fn set_bone_shear_x(asset: &SpineAsset, bone: &str, v: f32) -> Result<()> {
    asset.skel.set_bone_shear_x(bone, v)
}

/// Set the **instance pose Y shear** of a bone (degrees).
pub fn set_bone_shear_y(asset: &SpineAsset, bone: &str, v: f32) -> Result<()> {
    asset.skel.set_bone_shear_y(bone, v)
}

// ══════════════════════════════════════════════════════════════════════════════
// Slot editing
// ══════════════════════════════════════════════════════════════════════════════

/// Set the RGBA color of a slot (each component 0.0–1.0).
pub fn set_slot_color(
    asset: &SpineAsset,
    slot: &str,
    r: f32,
    g: f32,
    b: f32,
    a: f32,
) -> Result<()> {
    for &v in &[r, g, b, a] {
        if !(0.0..=1.0).contains(&v) {
            bail!("Color component out of range 0–1: {v}");
        }
    }
    asset.skel.set_slot_color(slot, r, g, b, a)
}

/// Set the active attachment of a slot.  Pass `None` to clear.
pub fn set_slot_attachment(asset: &SpineAsset, slot: &str, attachment: Option<&str>) -> Result<()> {
    asset.skel.set_slot_attachment(slot, attachment)
}

// ══════════════════════════════════════════════════════════════════════════════
// Animation control
// ══════════════════════════════════════════════════════════════════════════════

/// Start playing an animation.  `looping = true` for continuous playback.
pub fn play_animation(asset: &SpineAsset, name: &str, looping: bool) -> Result<()> {
    asset.anim.set_animation(name, looping)
}

/// Step the animation by `delta` seconds and apply it to the skeleton.
pub fn step(asset: &SpineAsset, delta: f32) {
    asset.anim.update(delta);
    asset.anim.apply(&asset.skel);
    asset.skel.update_world_transform();
}

// ══════════════════════════════════════════════════════════════════════════════
// Batch helpers
// ══════════════════════════════════════════════════════════════════════════════

/// Scale every bone's **rest length** by a factor.
pub fn scale_all_bone_lengths(asset: &SpineAsset, factor: f32) -> Result<()> {
    if factor <= 0.0 {
        bail!("Scale factor must be > 0, got {factor}");
    }
    let bones = asset.skel.bones();
    for bone in &bones {
        asset
            .data
            .set_bone_length(&bone.name, bone.length * factor)?;
    }
    Ok(())
}

/// Scale every bone's pose transform by a factor.
pub fn scale_all_bones(asset: &SpineAsset, factor: f32) -> Result<()> {
    if factor <= 0.0 {
        bail!("Scale factor must be > 0, got {factor}");
    }
    let bones = asset.skel.bones();
    for bone in &bones {
        asset.skel.set_bone_x(&bone.name, bone.x * factor)?;
        asset.skel.set_bone_y(&bone.name, bone.y * factor)?;
    }
    Ok(())
}
