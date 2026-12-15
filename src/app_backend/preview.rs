//! preview backend responsibilities.
use super::*;

pub fn start_preview(
    input: String,
    atlas: Option<String>,
    animation: String,
    looping: bool,
    start_time: Option<f32>,
    state: &Mutex<GuiSession>,
) -> Result<PreviewFrame, String> {
    start_preview_opts(input, atlas, animation, looping, start_time, true, state)
}

pub fn start_preview_opts(
    input: String,
    atlas: Option<String>,
    animation: String,
    looping: bool,
    start_time: Option<f32>,
    include_textures: bool,
    state: &Mutex<GuiSession>,
) -> Result<PreviewFrame, String> {
    let t = start_time.unwrap_or(0.0);
    if !t.is_finite() {
        return Err("Thời gian bắt đầu phát không hợp lệ.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let _ = sync_asset_skins_if_needed(&mut session)?;
    let (batches, bones, page_paths) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "No Spine data loaded.".to_owned())?;
        asset.skel.set_to_setup_pose();
        asset
            .anim
            .set_animation_at(&asset.skel, &animation, looping, t.max(0.0))
            .map_err(|error| error.to_string())?;
        let page_paths = if include_textures {
            asset.data.atlas_page_paths()
        } else {
            Vec::new()
        };
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
            page_paths,
        )
    };
    let textures = if include_textures {
        load_preview_textures_cached(&mut session, &page_paths)?
    } else {
        Vec::new()
    };
    session.last_batches = batches.clone();
    session.in_setup_pose = false;
    Ok(PreviewFrame {
        batches,
        textures,
        bones,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn workspace_frame(
    input: String,
    atlas: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<PreviewFrame, String> {
    workspace_frame_opts(input, atlas, true, state)
}

pub fn workspace_frame_opts(
    input: String,
    atlas: Option<String>,
    include_textures: bool,
    state: &Mutex<GuiSession>,
) -> Result<PreviewFrame, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let _ = sync_asset_skins_if_needed(&mut session)?;
    let (batches, bones, page_paths) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "No Spine data loaded.".to_owned())?;
        asset.skel.set_to_setup_pose();
        asset.skel.update_world_transform();
        let page_paths = if include_textures {
            asset.data.atlas_page_paths()
        } else {
            Vec::new()
        };
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
            page_paths,
        )
    };
    let textures = if include_textures {
        load_preview_textures_cached(&mut session, &page_paths)?
    } else {
        Vec::new()
    };
    session.last_batches = batches.clone();
    session.in_setup_pose = true;
    Ok(PreviewFrame {
        batches,
        textures,
        bones,
    })
}

#[derive(Serialize)]
pub struct ScrubFrame {
    pub(super) batches: Vec<RenderBatch>,
    pub(super) bones: Vec<BoneInfo>,
}

pub fn next_preview_frame(delta: f32, state: &Mutex<GuiSession>) -> Result<ScrubFrame, String> {
    if !delta.is_finite() {
        return Err("Frame duration must be finite.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    let (batches, bones) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "Please load a skeleton and select an animation first.".to_owned())?;
        editor::step(asset, delta.clamp(0.0, 0.1));
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
        )
    };
    session.last_batches = batches.clone();
    session.in_setup_pose = false;
    Ok(ScrubFrame { batches, bones })
}

pub fn seek_animation(
    animation: String,
    time: f32,
    state: &Mutex<GuiSession>,
) -> Result<ScrubFrame, String> {
    if !time.is_finite() {
        return Err("Thời gian frame phải là số hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    // Only invoke C++ set_skins when active_skins actually changed since last sync.
    let _ = sync_asset_skins_if_needed(&mut session)?;
    let (batches, bones) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "Please load a skeleton and select an animation first.".to_owned())?;
        // Note: both spine 3.8 and 4.1 C++ `anim_state_set_time` already call
        // `setToSetupPose()`, `anim->apply(...)`, and `updateWorldTransform()`.
        asset
            .anim
            .set_time(&asset.skel, &animation, time.max(0.0))
            .map_err(|e| e.to_string())?;
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
        )
    };
    session.last_batches = batches.clone();
    session.in_setup_pose = false;
    Ok(ScrubFrame { batches, bones })
}

/// Compact binary wire encoder for high-frequency animation scrub / playback frames
/// over Desktop Tauri IPC (`SPF1` header, 4-byte aligned vertex & index sections).
///
/// Layout:
/// - `[0..4]`   magic `b"SPF1"`
/// - `[4..8]`   `bone_count: u32` (LE)
/// - `[8..12]`  `batch_count: u32` (LE)
/// - `[12..16]` `flags: u32` (`0`)
/// - Bones: `bone_count * 13 * f32` (52B each: x, y, rot, sx, sy, shx, shy, wx, wy, a, b, c, d)
/// - Batches (4-byte aligned each):
///   - `page_index: i32`, `blend_mode: i32`, `is_mesh: u32`, `vert_count: u32`,
///     `idx_count: u32`, `slot_len: u32`, `att_len: u32` (28B header)
///   - `vertices`: `vert_count * 20B` (`f32 x, f32 y, f32 u, f32 v, u32 color` — matches GPU VBO layout!)
///   - `indices`:  `idx_count * 2B` (`u16` LE) + 0..2B pad to 4B
///   - `slot_name` UTF-8 + `att_name` UTF-8 + 0..3B pad to 4B
pub fn encode_scrub_frame_binary(bones: &[BoneInfo], batches: &[RenderBatch]) -> Vec<u8> {
    let mut approx = 16 + bones.len() * 52;
    for b in batches {
        let ib = ((b.indices.len() * 2) + 3) & !3;
        let sb = ((b.slot_name.len() + b.attachment_name.len()) + 3) & !3;
        approx += 28 + b.vertices.len() * 20 + ib + sb;
    }
    let mut out = Vec::with_capacity(approx);
    out.extend_from_slice(b"SPF1");
    out.extend_from_slice(&(bones.len() as u32).to_le_bytes());
    out.extend_from_slice(&(batches.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    for b in bones {
        for v in [
            b.x, b.y, b.rotation, b.scale_x, b.scale_y, b.shear_x, b.shear_y, b.world_x, b.world_y,
            b.a, b.b, b.c, b.d,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }

    for batch in batches {
        let slot_bytes = batch.slot_name.as_bytes();
        let att_bytes = batch.attachment_name.as_bytes();
        out.extend_from_slice(&batch.page_index.to_le_bytes());
        out.extend_from_slice(&batch.blend_mode.to_le_bytes());
        out.extend_from_slice(&(u32::from(batch.is_mesh)).to_le_bytes());
        out.extend_from_slice(&(batch.vertices.len() as u32).to_le_bytes());
        out.extend_from_slice(&(batch.indices.len() as u32).to_le_bytes());
        out.extend_from_slice(&(slot_bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(att_bytes.len() as u32).to_le_bytes());

        for v in &batch.vertices {
            out.extend_from_slice(&v.x.to_le_bytes());
            out.extend_from_slice(&v.y.to_le_bytes());
            out.extend_from_slice(&v.u.to_le_bytes());
            out.extend_from_slice(&v.v.to_le_bytes());
            out.extend_from_slice(&v.color.to_le_bytes());
        }
        for &idx in &batch.indices {
            out.extend_from_slice(&idx.to_le_bytes());
        }
        while (out.len() & 3) != 0 {
            out.push(0);
        }
        out.extend_from_slice(slot_bytes);
        out.extend_from_slice(att_bytes);
        while (out.len() & 3) != 0 {
            out.push(0);
        }
    }
    out
}

pub fn seek_animation_binary(
    animation: String,
    time: f32,
    state: &Mutex<GuiSession>,
) -> Result<Vec<u8>, String> {
    if !time.is_finite() {
        return Err("Thời gian frame phải là số hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    let _ = sync_asset_skins_if_needed(&mut session)?;
    let (batches, bones) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "Please load a skeleton and select an animation first.".to_owned())?;
        asset
            .anim
            .set_time(&asset.skel, &animation, time.max(0.0))
            .map_err(|e| e.to_string())?;
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
        )
    };
    let encoded = encode_scrub_frame_binary(&bones, &batches);
    session.last_batches = batches;
    session.in_setup_pose = false;
    Ok(encoded)
}

pub fn next_preview_frame_binary(delta: f32, state: &Mutex<GuiSession>) -> Result<Vec<u8>, String> {
    if !delta.is_finite() {
        return Err("Frame duration must be finite.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    let (batches, bones) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "Please load a skeleton and select an animation first.".to_owned())?;
        editor::step(asset, delta.clamp(0.0, 0.1));
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
        )
    };
    let encoded = encode_scrub_frame_binary(&bones, &batches);
    session.last_batches = batches;
    session.in_setup_pose = false;
    Ok(encoded)
}

fn apply_active_skins_inner(
    session: &mut GuiSession,
    input: &str,
    atlas: Option<&str>,
    skin_names: Vec<String>,
    reapply_animation: Option<bool>,
    animation: Option<String>,
    time: Option<f32>,
) -> Result<(Vec<crate::model::RenderBatch>, Vec<crate::model::BoneInfo>), String> {
    ensure_session(session, input, atlas)?;
    session.active_skins = skin_names.clone();
    let (batches, bones) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "Please load a skeleton and select a skin first.".to_owned())?;
        let skin_refs: Vec<&str> = skin_names.iter().map(|s| s.as_str()).collect();
        asset
            .skel
            .set_skins(&skin_refs)
            .map_err(|e| e.to_string())?;
        if let Some(anim_name) = animation.as_deref().filter(|s| !s.is_empty()) {
            let t = time.unwrap_or(0.0).max(0.0);
            let _ = asset.anim.set_time(&asset.skel, anim_name, t);
            asset.skel.update_world_transform();
        } else if reapply_animation.unwrap_or(false) {
            asset.anim.apply(&asset.skel);
            asset.skel.update_world_transform();
        }
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
        )
    };
    if animation.as_deref().is_some_and(|s| !s.is_empty()) {
        session.in_setup_pose = false;
    }
    session.applied_skins = Some(skin_names);
    session.last_batches = batches.clone();
    Ok((batches, bones))
}

pub fn set_active_skins(
    input: String,
    atlas: Option<String>,
    skin_names: Vec<String>,
    reapply_animation: Option<bool>,
    state: &Mutex<GuiSession>,
) -> Result<PreviewFrame, String> {
    set_active_skins_with_pose(
        input,
        atlas,
        skin_names,
        reapply_animation,
        None,
        None,
        state,
    )
}

pub fn set_active_skins_with_pose(
    input: String,
    atlas: Option<String>,
    skin_names: Vec<String>,
    reapply_animation: Option<bool>,
    animation: Option<String>,
    time: Option<f32>,
    state: &Mutex<GuiSession>,
) -> Result<PreviewFrame, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    let (batches, bones) = apply_active_skins_inner(
        &mut session,
        &input,
        atlas.as_deref(),
        skin_names,
        reapply_animation,
        animation,
        time,
    )?;
    Ok(PreviewFrame {
        batches,
        textures: Vec::new(),
        bones,
    })
}

pub fn set_active_skins_binary(
    input: String,
    atlas: Option<String>,
    skin_names: Vec<String>,
    reapply_animation: Option<bool>,
    animation: Option<String>,
    time: Option<f32>,
    state: &Mutex<GuiSession>,
) -> Result<Vec<u8>, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    let (batches, bones) = apply_active_skins_inner(
        &mut session,
        &input,
        atlas.as_deref(),
        skin_names,
        reapply_animation,
        animation,
        time,
    )?;
    Ok(encode_scrub_frame_binary(&bones, &batches))
}
pub fn gif_preview_init(
    options: crate::gif_export::GifExportOptions,
    state: &Mutex<GuiSession>,
) -> Result<crate::gif_export::GifPreviewInit, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &options.input, options.atlas.as_deref())?;
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data loaded.".to_owned())?;
    crate::gif_export::prepare_gif_preview(
        asset,
        &session.bone_colors,
        &session.active_skins,
        &options,
    )
}

pub fn gif_preview_frame(frame_index: u32) -> Result<crate::gif_export::GifPreviewFrame, String> {
    crate::gif_export::get_cached_gif_preview_frame(frame_index)
}
