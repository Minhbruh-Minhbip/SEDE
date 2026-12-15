//! editing backend responsibilities.
use super::*;

pub fn apply_bone_edit(
    input: String,
    atlas: Option<String>,
    bone: String,
    property: String,
    value: f32,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !value.is_finite() {
        return Err("Giá trị bone phải là số hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    if !matches!(
        property.as_str(),
        "length" | "x" | "y" | "rotation" | "scale_x" | "scale_y" | "shear_x" | "shear_y"
    ) {
        return Err(format!("Thuộc tính bone không được hỗ trợ: {property}"));
    }
    update_source_json(&mut session, &input, |json| {
        set_json_number(json, "bones", &bone, &property, value)
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn apply_bone_transform(
    input: String,
    atlas: Option<String>,
    bone: String,
    x: f32,
    y: f32,
    rotation: f32,
    scale_x: f32,
    scale_y: f32,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if ![x, y, rotation, scale_x, scale_y]
        .into_iter()
        .all(f32::is_finite)
    {
        return Err("Bone transform phải chứa các giá trị hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        set_json_number(json, "bones", &bone, "x", x)?;
        set_json_number(json, "bones", &bone, "y", y)?;
        set_json_number(json, "bones", &bone, "rotation", rotation)?;
        set_json_number(json, "bones", &bone, "scale_x", scale_x)?;
        set_json_number(json, "bones", &bone, "scale_y", scale_y)
    })?;
    Ok(session_summary(&session, input))
}

pub fn apply_bone_transforms(
    input: String,
    atlas: Option<String>,
    transforms: Vec<BonePoseTransformSpec>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if transforms.is_empty() {
        return Err("Chưa có bone nào để cập nhật Transform.".to_owned());
    }
    for t in &transforms {
        if ![t.x, t.y, t.rotation, t.scale_x, t.scale_y]
            .into_iter()
            .all(f32::is_finite)
        {
            return Err("Bone transform phải chứa các giá trị hữu hạn.".to_owned());
        }
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        for t in &transforms {
            set_json_number(json, "bones", &t.bone, "x", t.x)?;
            set_json_number(json, "bones", &t.bone, "y", t.y)?;
            set_json_number(json, "bones", &t.bone, "rotation", t.rotation)?;
            set_json_number(json, "bones", &t.bone, "scale_x", t.scale_x)?;
            set_json_number(json, "bones", &t.bone, "scale_y", t.scale_y)?;
        }
        Ok(())
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn apply_bone_properties(
    input: String,
    atlas: Option<String>,
    bone: String,
    transform_mode: Option<String>,
    color: Option<String>,
    clear_color: Option<bool>,
    parent: Option<String>,
    clear_parent: Option<bool>,
    new_name: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => crate::pipeline::v38::set_bone_properties(
            doc,
            &bone,
            transform_mode.as_deref(),
            color.as_deref(),
            clear_color.unwrap_or(false),
            parent.as_deref(),
            clear_parent.unwrap_or(false),
            new_name.as_deref(),
        ),
        SpineVersion::V41 => crate::pipeline::v41::set_bone_properties(
            doc,
            &bone,
            transform_mode.as_deref(),
            color.as_deref(),
            clear_color.unwrap_or(false),
            parent.as_deref(),
            clear_parent.unwrap_or(false),
            new_name.as_deref(),
        ),
        SpineVersion::V43 => crate::pipeline::v43::set_bone_properties(
            doc,
            &bone,
            transform_mode.as_deref(),
            color.as_deref(),
            clear_color.unwrap_or(false),
            parent.as_deref(),
            clear_parent.unwrap_or(false),
            new_name.as_deref(),
        ),
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn update_attachment_properties(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    path: Option<String>,
    clear_path: Option<bool>,
    color: Option<String>,
    clear_color: Option<bool>,
    export: Option<bool>,
    new_name: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    if !clear_path.unwrap_or(false) {
        if let Some(p) = path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(doc) = session.active_native_doc() {
                let att_val = get_json_attachment(doc, &skin, &slot, &attachment)?;
                if let Some(obj) = att_val.as_object() {
                    let kind = obj
                        .get("type")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("region");
                    if matches!(kind, "region" | "mesh") {
                        if let Some(asset) = session.asset.as_ref() {
                            if asset.data.find_region(p).is_none() {
                                return Err(format!(
                                    "Không tìm thấy region `{p}` trong atlas cho attachment `{attachment}`."
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    update_versioned_json(&mut session, &input, |ver, doc| {
        crate::pipeline::set_attachment_properties_shared(
            doc,
            &skin,
            &slot,
            &attachment,
            path.as_deref(),
            clear_path.unwrap_or(false),
            color.as_deref(),
            clear_color.unwrap_or(false),
            export,
            new_name.as_deref(),
            |anim, sk, sl, old_n, new_n| match ver {
                SpineVersion::V38 => {
                    crate::pipeline::v38::rename_deform_timelines(anim, sk, sl, old_n, new_n)
                }
                SpineVersion::V43 => {
                    crate::pipeline::v43::rename_deform_timelines(anim, sk, sl, old_n, new_n)
                }
                SpineVersion::V41 => {
                    crate::pipeline::v41::rename_deform_timelines(anim, sk, sl, old_n, new_n)
                }
            },
        )
    })?;
    Ok(session_summary(&session, input))
}

pub fn reset_attachment_mesh(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let (img_w, img_h) = {
        let json = session.active_native_doc().ok_or_else(|| {
            "File .skel đang ở chế độ chỉ xem; chỉnh sửa cần file .json.".to_owned()
        })?;
        let att_val = get_json_attachment(json, &skin, &slot, &attachment)?;
        let att_obj = att_val
            .as_object()
            .ok_or_else(|| "Attachment không phải object hợp lệ.".to_owned())?;
        if crate::pipeline::is_linked_mesh_obj(att_obj) {
            return Err(format!(
                "Không thể Reset linkedmesh `{attachment}`; hãy chỉnh sửa mesh gốc."
            ));
        }
        if att_obj.get("type").and_then(serde_json::Value::as_str) == Some("mesh")
            && crate::auto_mesh::is_weighted_mesh_obj(att_obj)
        {
            return Err(format!(
                "Không thể Reset weighted mesh `{attachment}` vì mesh đang gắn trọng số bone."
            ));
        }
        let region_key = crate::pipeline::effective_region_name(&attachment, att_obj);
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "No Spine data loaded.".to_owned())?;
        asset
            .data
            .find_region(&region_key)
            .map(|r| {
                (
                    r.original_width.max(r.width).max(1) as u32,
                    r.original_height.max(r.height).max(1) as u32,
                )
            })
            .unwrap_or((100, 100))
    };
    update_versioned_json(&mut session, &input, |ver, doc| {
        reset_json_attachment_for_version(ver, doc, &skin, &slot, &attachment, img_w, img_h)
    })?;
    Ok(session_summary(&session, input))
}

pub fn delete_attachment(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| {
        crate::pipeline::delete_attachment_shared(
            doc,
            &skin,
            &slot,
            &attachment,
            |d, sk, sl, ak| match ver {
                SpineVersion::V38 => {
                    crate::pipeline::v38::prune_deform_timelines_for_attachment(d, sk, sl, ak)
                }
                SpineVersion::V43 => {
                    crate::pipeline::v43::prune_deform_timelines_for_attachment(d, sk, sl, ak)
                }
                SpineVersion::V41 => {
                    crate::pipeline::v41::prune_deform_timelines_for_attachment(d, sk, sl, ak)
                }
            },
        )
    })?;
    Ok(session_summary(&session, input))
}

pub fn duplicate_attachment(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |_ver, doc| {
        crate::pipeline::duplicate_attachment_shared(doc, &skin, &slot, &attachment).map(|_| ())
    })?;
    Ok(session_summary(&session, input))
}

pub fn set_slot_bone(
    input: String,
    atlas: Option<String>,
    slot: String,
    bone: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        set_json_slot_bone(json, &slot, &bone)
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn preview_bone_transform(
    input: String,
    atlas: Option<String>,
    bone: String,
    x: f32,
    y: f32,
    rotation: f32,
    scale_x: f32,
    scale_y: f32,
    state: &Mutex<GuiSession>,
) -> Result<ScrubFrame, String> {
    if ![x, y, rotation, scale_x, scale_y]
        .into_iter()
        .all(f32::is_finite)
    {
        return Err("Bone transform phải chứa các giá trị hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data loaded.".to_owned())?;
    asset.skel.set_to_setup_pose();
    asset
        .skel
        .set_bone_pose_transform(&bone, x, y, rotation, scale_x, scale_y)
        .map_err(|error| error.to_string())?;
    asset.skel.update_world_transform();
    let batches = crate::preview::sample_frame(asset);
    let bones = collect_bones(asset, &session.bone_colors);
    session.last_batches = batches.clone();
    Ok(ScrubFrame { batches, bones })
}

#[allow(clippy::too_many_arguments)]
pub fn preview_pose_bone_transform(
    input: String,
    atlas: Option<String>,
    animation: Option<String>,
    time: Option<f32>,
    bone: String,
    x: f32,
    y: f32,
    rotation: f32,
    scale_x: f32,
    scale_y: f32,
    state: &Mutex<GuiSession>,
) -> Result<ScrubFrame, String> {
    if ![x, y, rotation, scale_x, scale_y]
        .into_iter()
        .all(f32::is_finite)
    {
        return Err("Bone transform phải chứa các giá trị hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data loaded.".to_owned())?;
    asset.skel.set_to_setup_pose();
    if !session.active_skins.is_empty() {
        let skin_refs: Vec<&str> = session.active_skins.iter().map(|s| s.as_str()).collect();
        let _ = asset.skel.set_skins(&skin_refs);
    }
    if let (Some(anim_name), Some(t)) = (animation.as_deref(), time) {
        if !anim_name.is_empty() && t.is_finite() {
            asset
                .anim
                .set_time(&asset.skel, anim_name, t.max(0.0))
                .map_err(|e| e.to_string())?;
        }
    }
    asset
        .skel
        .set_bone_pose_transform(&bone, x, y, rotation, scale_x, scale_y)
        .map_err(|error| error.to_string())?;
    asset.skel.update_world_transform();
    let batches = crate::preview::sample_frame(asset);
    let bones = collect_bones(asset, &session.bone_colors);
    session.last_batches = batches.clone();
    Ok(ScrubFrame { batches, bones })
}

pub fn preview_pose_bone_transforms(
    input: String,
    atlas: Option<String>,
    animation: Option<String>,
    time: Option<f32>,
    transforms: Vec<BonePoseTransformSpec>,
    state: &Mutex<GuiSession>,
) -> Result<ScrubFrame, String> {
    if transforms.is_empty() {
        return Err("Chưa có bone nào để preview Transform.".to_owned());
    }
    for t in &transforms {
        if ![t.x, t.y, t.rotation, t.scale_x, t.scale_y]
            .into_iter()
            .all(f32::is_finite)
        {
            return Err("Bone transform phải chứa các giá trị hữu hạn.".to_owned());
        }
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data loaded.".to_owned())?;
    asset.skel.set_to_setup_pose();
    if !session.active_skins.is_empty() {
        let skin_refs: Vec<&str> = session.active_skins.iter().map(|s| s.as_str()).collect();
        let _ = asset.skel.set_skins(&skin_refs);
    }
    if let (Some(anim_name), Some(t)) = (animation.as_deref(), time) {
        if !anim_name.is_empty() && t.is_finite() {
            asset
                .anim
                .set_time(&asset.skel, anim_name, t.max(0.0))
                .map_err(|e| e.to_string())?;
        }
    }
    for item in &transforms {
        asset
            .skel
            .set_bone_pose_transform(
                &item.bone,
                item.x,
                item.y,
                item.rotation,
                item.scale_x,
                item.scale_y,
            )
            .map_err(|error| error.to_string())?;
    }
    asset.skel.update_world_transform();
    let batches = crate::preview::sample_frame(asset);
    let bones = collect_bones(asset, &session.bone_colors);
    session.last_batches = batches.clone();
    Ok(ScrubFrame { batches, bones })
}

#[allow(clippy::too_many_arguments)]
pub fn edit_bone_structure(
    input: String,
    atlas: Option<String>,
    operation: String,
    name: String,
    parent: Option<String>,
    x: f32,
    y: f32,
    rotation: f32,
    length: f32,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if ![x, y, rotation, length].into_iter().all(f32::is_finite) {
        return Err("Giá trị bone phải là số hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match operation.as_str() {
        "create" => create_json_bone(doc, &name, parent.as_deref(), x, y, rotation, length),
        "delete" => match ver {
            SpineVersion::V38 => crate::pipeline::v38::delete_bone(doc, &name),
            SpineVersion::V41 => crate::pipeline::v41::delete_bone(doc, &name),
            SpineVersion::V43 => crate::pipeline::v43::delete_bone(doc, &name),
        },
        _ => Err(format!("Thao tác bone không hỗ trợ: {operation}")),
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn edit_constraint_structure(
    input: String,
    atlas: Option<String>,
    operation: String,
    kind: String,
    name: String,
    bone: String,
    target: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match operation.as_str() {
        "create" => match ver {
            SpineVersion::V38 => create_json_constraint(doc, &kind, &name, &bone, &target),
            SpineVersion::V41 => {
                crate::pipeline::v41::create_constraint(doc, &kind, &name, &bone, &target)
            }
            SpineVersion::V43 => {
                crate::pipeline::v43::create_constraint(doc, &kind, &name, &bone, &target)
            }
        },
        "delete" => match ver {
            SpineVersion::V38 => delete_json_constraint(doc, &kind, &name),
            SpineVersion::V41 => crate::pipeline::v41::delete_constraint(doc, &kind, &name),
            SpineVersion::V43 => crate::pipeline::v43::delete_constraint(doc, &kind, &name),
        },
        _ => Err(format!("Thao tác constraint không hỗ trợ: {operation}")),
    })?;
    Ok(session_summary(&session, input))
}

pub fn apply_slot_edit(
    input: String,
    atlas: Option<String>,
    slot: String,
    color: [f32; 4],
    attachment: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let skin_names = session.active_skins.clone();
    apply_slot_edit_in_session(
        &mut session,
        &slot,
        color,
        attachment.as_deref(),
        &skin_names,
    )?;
    Ok(session_summary(&session, input))
}

#[derive(Serialize)]
pub struct AttachmentEditPreview {
    pub summary: SpineSummary,
    pub batches: Vec<RenderBatch>,
    pub bones: Vec<BoneInfo>,
}

/// Compact delta returned by `toggle_slot_attachment_fast`, avoiding full
/// `SpineSummary` reconstruction, `Skeleton::create`, and timeline/mesh reparsing.
#[derive(Serialize)]
pub struct SlotAttachmentDelta {
    pub slot: String,
    pub color: [f32; 4],
    pub attachment: Option<String>,
    pub active_skins: Vec<String>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub timeline: Option<TimelineInfo>,
    pub batches: Vec<RenderBatch>,
    pub bones: Vec<BoneInfo>,
}

fn apply_slot_edit_in_session(
    session: &mut GuiSession,
    slot: &str,
    color: [f32; 4],
    attachment: Option<&str>,
    skin_names: &[String],
) -> Result<bool, String> {
    require_json_source(session)?;
    if session.active_skins.as_slice() != skin_names {
        session.active_skins = skin_names.to_vec();
    }
    let skins_changed = sync_asset_skins_if_needed(session)?;
    let asset = session.asset.as_ref().expect("session was loaded");
    editor::set_slot_color(asset, slot, color[0], color[1], color[2], color[3])
        .map_err(|error| error.to_string())?;
    editor::set_slot_attachment(asset, slot, attachment).map_err(|error| error.to_string())?;

    push_undo(session);
    match session.source_version {
        SpineVersion::V41 => {
            if let Some(v41_doc) = session.source_v41_json.as_mut() {
                set_json_slot(v41_doc, slot, color, attachment)?;
                session.source_edited = true;
            }
        }
        SpineVersion::V43 => {
            if let Some(v43_doc) = session.source_v43_json.as_mut() {
                set_json_slot(v43_doc, slot, color, attachment)?;
            }
            if let Some(source_json) = session.source_json.as_mut() {
                set_json_slot(source_json, slot, color, attachment)?;
                session.source_edited = true;
            }
        }
        SpineVersion::V38 => {
            if let Some(source_json) = session.source_json.as_mut() {
                set_json_slot(source_json, slot, color, attachment)?;
                session.source_edited = true;
            }
        }
    }
    Ok(skins_changed)
}

pub fn apply_slot_edit_preview(
    input: String,
    atlas: Option<String>,
    slot: String,
    color: [f32; 4],
    attachment: Option<String>,
    skin_names: Vec<String>,
    state: &Mutex<GuiSession>,
) -> Result<AttachmentEditPreview, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let skins_changed = apply_slot_edit_in_session(
        &mut session,
        &slot,
        color,
        attachment.as_deref(),
        &skin_names,
    )?;
    let asset = session.asset.as_ref().expect("session was loaded");
    if skins_changed {
        asset.skel.update_world_transform();
    }
    let batches = crate::preview::sample_frame(asset);
    let bones = collect_bones(asset, &session.bone_colors);
    session.last_batches = batches.clone();
    Ok(AttachmentEditPreview {
        summary: session_summary(&session, input),
        batches,
        bones,
    })
}

/// Fast delta attachment toggle for Tree visibility dots in both Setup and Animate modes.
/// Avoids rebuilding/serializing the full `SpineSummary` on every attachment toggle.
#[allow(clippy::too_many_arguments)]
pub fn toggle_slot_attachment_fast(
    input: String,
    atlas: Option<String>,
    slot: String,
    color: [f32; 4],
    attachment: Option<String>,
    skin_names: Vec<String>,
    animation: Option<String>,
    time: Option<f32>,
    state: &Mutex<GuiSession>,
) -> Result<SlotAttachmentDelta, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;

    if let Some(anim_name) = animation.filter(|a| !a.is_empty() && a != "__new__") {
        let t = time.unwrap_or(0.0);
        if !t.is_finite() || t < 0.0 {
            return Err("Keyframe time must be >= 0 and finite.".to_owned());
        }
        session.active_skins = skin_names;
        upsert_slot_attachment_keyframe_in_session(
            &mut session,
            &input,
            &anim_name,
            &slot,
            t,
            attachment.as_deref(),
        )?;
        let _ = sync_asset_skins_if_needed(&mut session)?;
        let asset = session.asset.as_ref().expect("session was loaded");
        asset
            .anim
            .set_time(&asset.skel, &anim_name, t)
            .map_err(|error| error.to_string())?;
        let batches = crate::preview::sample_frame(asset);
        let bones = collect_bones(asset, &session.bone_colors);
        session.last_batches = batches.clone();
        let timeline = session
            .active_native_doc()
            .and_then(|doc| read_slot_attachment_timeline(doc, &anim_name, &slot));
        return Ok(SlotAttachmentDelta {
            slot,
            color,
            attachment,
            active_skins: session.active_skins.clone(),
            can_undo: !session.undo_stack.is_empty(),
            can_redo: !session.redo_stack.is_empty(),
            timeline,
            batches,
            bones,
        });
    }

    let skins_changed = apply_slot_edit_in_session(
        &mut session,
        &slot,
        color,
        attachment.as_deref(),
        &skin_names,
    )?;
    let asset = session.asset.as_ref().expect("session was loaded");
    if skins_changed {
        asset.skel.update_world_transform();
    }
    let batches = crate::preview::sample_frame(asset);
    let bones = collect_bones(asset, &session.bone_colors);
    session.last_batches = batches.clone();
    Ok(SlotAttachmentDelta {
        slot,
        color,
        attachment,
        active_skins: session.active_skins.clone(),
        can_undo: !session.undo_stack.is_empty(),
        can_redo: !session.redo_stack.is_empty(),
        timeline: None,
        batches,
        bones,
    })
}

pub fn reorder_draw_order(
    input: String,
    atlas: Option<String>,
    ordered_slots: Vec<String>,
    animation: Option<String>,
    time: Option<f32>,
    keyframe_mode: Option<bool>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let is_keyframe = keyframe_mode.unwrap_or(false);
    update_versioned_json(&mut session, &input, |_ver, doc| {
        set_json_draw_order(doc, &ordered_slots, animation.as_deref(), time, is_keyframe)
    })?;
    Ok(session_summary(&session, input))
}

pub fn upsert_slot_attachment_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    slot: String,
    time: f32,
    attachment: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !time.is_finite() || time < 0.0 {
        return Err("Keyframe time must be >= 0 and finite.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    upsert_slot_attachment_keyframe_in_session(
        &mut session,
        &input,
        &animation,
        &slot,
        time,
        attachment.as_deref(),
    )?;
    Ok(session_summary(&session, input))
}

fn upsert_slot_attachment_keyframe_in_session(
    session: &mut GuiSession,
    input: &str,
    animation: &str,
    slot: &str,
    time: f32,
    attachment: Option<&str>,
) -> Result<(), String> {
    update_versioned_json(session, input, |_ver, doc| {
        set_json_slot_attachment_keyframe(doc, animation, slot, time, attachment)
    })
}

#[allow(clippy::too_many_arguments)]
pub fn upsert_slot_attachment_keyframe_preview(
    input: String,
    atlas: Option<String>,
    animation: String,
    slot: String,
    time: f32,
    attachment: Option<String>,
    skin_names: Vec<String>,
    state: &Mutex<GuiSession>,
) -> Result<AttachmentEditPreview, String> {
    if !time.is_finite() || time < 0.0 {
        return Err("Keyframe time must be >= 0 and finite.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    session.active_skins = skin_names;
    upsert_slot_attachment_keyframe_in_session(
        &mut session,
        &input,
        &animation,
        &slot,
        time,
        attachment.as_deref(),
    )?;
    let asset = session.asset.as_ref().expect("session was loaded");
    asset
        .anim
        .set_time(&asset.skel, &animation, time)
        .map_err(|error| error.to_string())?;
    let batches = crate::preview::sample_frame(asset);
    let bones = collect_bones(asset, &session.bone_colors);
    session.last_batches = batches.clone();
    Ok(AttachmentEditPreview {
        summary: session_summary(&session, input),
        batches,
        bones,
    })
}

pub fn apply_constraint_edit(
    input: String,
    atlas: Option<String>,
    kind: String,
    name: String,
    property: String,
    value: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => set_json_constraint(doc, &kind, &name, &property, &value),
        SpineVersion::V41 => {
            let parsed = parse_edit_value(&value)?;
            crate::pipeline::v41::set_constraint(doc, &kind, &name, &property, parsed)
        }
        SpineVersion::V43 => {
            let parsed = parse_edit_value(&value)?;
            crate::pipeline::v43::set_constraint(doc, &kind, &name, &property, parsed)
        }
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn apply_mesh_vertex_edit(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    component_index: usize,
    value: f64,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !value.is_finite() {
        return Err("Giá trị vertex phải là số hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        set_json_mesh_vertex(json, &skin, &slot, &attachment, component_index, value)
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn apply_mesh_vertex_transform(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    vertex_index: usize,
    x: f64,
    y: f64,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !x.is_finite() || !y.is_finite() {
        return Err("Mesh vertex phải chứa các giá trị hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        set_json_mesh_vertex_pair(json, &skin, &slot, &attachment, vertex_index, x, y)
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn apply_attachment_transform(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    dx: f64,
    dy: f64,
    d_rot: f64,
    scale_fx: f64,
    scale_fy: f64,
    pivot_x: Option<f64>,
    pivot_y: Option<f64>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if ![dx, dy, d_rot, scale_fx, scale_fy]
        .into_iter()
        .all(f64::is_finite)
        || pivot_x.is_some_and(|v| !v.is_finite())
        || pivot_y.is_some_and(|v| !v.is_finite())
    {
        return Err("Attachment transform phải chứa các giá trị hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        transform_json_attachment(
            json,
            &skin,
            &slot,
            &attachment,
            dx,
            dy,
            d_rot,
            scale_fx,
            scale_fy,
            pivot_x.zip(pivot_y),
        )
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn apply_keyframe_edit(
    input: String,
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    frame_index: usize,
    property: String,
    value: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => {
            set_json_keyframe(doc, &animation, &path, frame_index, &property, &value)
        }
        SpineVersion::V41 => {
            let parsed = parse_edit_value(&value)?;
            crate::pipeline::v41::set_keyframe(
                doc,
                &animation,
                &path,
                frame_index,
                &property,
                parsed,
            )
        }
        SpineVersion::V43 => {
            let parsed = parse_edit_value(&value)?;
            crate::pipeline::v43::set_keyframe(
                doc,
                &animation,
                &path,
                frame_index,
                &property,
                parsed,
            )
        }
    })?;
    Ok(session_summary(&session, input))
}

pub fn apply_keyframes_curve(
    input: String,
    atlas: Option<String>,
    animation: String,
    items: Vec<KeyframeCurveSpec>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if items.is_empty() {
        return Err("Chưa có keyframe nào để cập nhật curve.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => set_json_keyframes_curve(doc, &animation, &items),
        SpineVersion::V41 => crate::pipeline::v41::set_keyframes_curve(doc, &animation, &items),
        SpineVersion::V43 => crate::pipeline::v43::set_keyframes_curve(doc, &animation, &items),
    })?;
    Ok(session_summary(&session, input))
}

pub fn preview_keyframes_curve(
    input: String,
    atlas: Option<String>,
    animation: String,
    time: f32,
    items: Vec<KeyframeCurveSpec>,
    state: &Mutex<GuiSession>,
) -> Result<ScrubFrame, String> {
    if !time.is_finite() {
        return Err("Thời gian frame phải là số hữu hạn.".to_owned());
    }
    if items.is_empty() {
        return Err("Chưa có keyframe nào để preview curve.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let atlas_path = session
        .atlas
        .as_deref()
        .ok_or_else(|| "Please select a .atlas file.".to_owned())?;
    let mut temp_doc = session
        .active_native_doc()
        .cloned()
        .ok_or_else(|| "File .skel đang ở chế độ chỉ xem; chỉnh sửa cần file .json.".to_owned())?;
    let asset = match session.source_version {
        SpineVersion::V38 => {
            set_json_keyframes_curve(&mut temp_doc, &animation, &items)?;
            load_asset_from_json_value(atlas_path, &temp_doc, &session.active_skins)?
        }
        SpineVersion::V41 => {
            crate::pipeline::v41::set_keyframes_curve(&mut temp_doc, &animation, &items)?;
            load_asset_v41_from_internal_json(
                atlas_path,
                &temp_doc,
                &session.active_skins,
                session.source_version_label.clone(),
            )?
        }
        SpineVersion::V43 => {
            crate::pipeline::v43::set_keyframes_curve(&mut temp_doc, &animation, &items)?;
            let preview_38 = codec_v43::convert_43_to_38(&temp_doc);
            load_asset_from_json_value(atlas_path, &preview_38, &session.active_skins)?
        }
    };
    asset
        .anim
        .set_time(&asset.skel, &animation, time.max(0.0))
        .map_err(|e| e.to_string())?;
    let batches = crate::preview::sample_frame(&asset);
    let bones = collect_bones(&asset, &session.bone_colors);
    session.last_batches = batches.clone();
    Ok(ScrubFrame { batches, bones })
}

#[allow(clippy::too_many_arguments)]
pub fn upsert_bone_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    bone: String,
    property: String,
    time: f32,
    angle: Option<f32>,
    x: Option<f32>,
    y: Option<f32>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !time.is_finite() || time < 0.0 {
        return Err("Keyframe time must be >= 0 and finite.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => {
            upsert_json_bone_keyframe(doc, &animation, &bone, &property, time, angle, x, y)
        }
        SpineVersion::V41 => crate::pipeline::v41::upsert_bone_keyframe_with_curve(
            doc, &animation, &bone, &property, time, angle, x, y, None,
        ),
        SpineVersion::V43 => crate::pipeline::v43::upsert_bone_keyframe_with_curve(
            doc, &animation, &bone, &property, time, angle, x, y, None,
        ),
    })?;
    Ok(session_summary(&session, input))
}

pub fn upsert_bone_keyframes(
    input: String,
    atlas: Option<String>,
    animation: String,
    items: Vec<BoneKeyframeUpsertSpec>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if items.is_empty() {
        return Err("Chưa có keyframe nào để lưu.".to_owned());
    }
    for item in &items {
        if !item.time.is_finite() || item.time < 0.0 {
            return Err("Keyframe time must be >= 0 and finite.".to_owned());
        }
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| {
        for item in &items {
            match ver {
                SpineVersion::V38 => upsert_json_bone_keyframe_with_curve(
                    doc,
                    &animation,
                    &item.bone,
                    &item.property,
                    item.time,
                    item.angle,
                    item.x,
                    item.y,
                    item.default_curve.as_ref(),
                )?,
                SpineVersion::V41 => crate::pipeline::v41::upsert_bone_keyframe_with_curve(
                    doc,
                    &animation,
                    &item.bone,
                    &item.property,
                    item.time,
                    item.angle,
                    item.x,
                    item.y,
                    item.default_curve.as_ref(),
                )?,
                SpineVersion::V43 => crate::pipeline::v43::upsert_bone_keyframe_with_curve(
                    doc,
                    &animation,
                    &item.bone,
                    &item.property,
                    item.time,
                    item.angle,
                    item.x,
                    item.y,
                    item.default_curve.as_ref(),
                )?,
            }
        }
        Ok(())
    })?;
    Ok(session_summary(&session, input))
}

pub fn delete_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    frame_index: usize,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => delete_json_keyframe(doc, &animation, &path, frame_index),
        SpineVersion::V41 => crate::pipeline::v41::delete_keyframes(
            doc,
            &animation,
            &[KeyframeDeleteSpec { path, frame_index }],
        ),
        SpineVersion::V43 => crate::pipeline::v43::delete_keyframes(
            doc,
            &animation,
            &[KeyframeDeleteSpec { path, frame_index }],
        ),
    })?;
    Ok(session_summary(&session, input))
}

pub fn move_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    frame_index: usize,
    new_time: f32,
    state: &Mutex<GuiSession>,
) -> Result<MoveKeyframeResponse, String> {
    if !new_time.is_finite() || new_time < 0.0 {
        return Err("Keyframe time must be >= 0 and finite.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let mut new_index = frame_index;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => {
            new_index = move_json_keyframe(doc, &animation, &path, frame_index, new_time)?;
            Ok(())
        }
        SpineVersion::V41 => {
            let moved = crate::pipeline::v41::move_keyframes(
                doc,
                &animation,
                &[KeyframeMoveSpec {
                    path,
                    frame_index,
                    new_time,
                }],
            )?;
            if let Some(m) = moved.first() {
                new_index = m.frame_index;
            }
            Ok(())
        }
        SpineVersion::V43 => {
            let moved = crate::pipeline::v43::move_keyframes(
                doc,
                &animation,
                &[KeyframeMoveSpec {
                    path,
                    frame_index,
                    new_time,
                }],
            )?;
            if let Some(m) = moved.first() {
                new_index = m.frame_index;
            }
            Ok(())
        }
    })?;
    Ok(MoveKeyframeResponse {
        summary: session_summary(&session, input),
        frame_index: new_index,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn auto_mesh_attachment(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    detail: Option<i32>,
    concavity: Option<i32>,
    refinement: Option<i32>,
    alpha_thresh: Option<i32>,
    padding: Option<i32>,
    include_optional_fields: Option<bool>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let params = crate::auto_mesh::AutoMeshParams {
        detail: detail.unwrap_or(100),
        concavity: concavity.unwrap_or(20),
        refinement: refinement.unwrap_or(50),
        alpha_thresh: alpha_thresh.unwrap_or(8),
        padding: padding.unwrap_or(1),
        include_optional_fields: include_optional_fields.unwrap_or(false),
    };
    let (region, page_path, old_att) = {
        let json = session.active_native_doc().ok_or_else(|| {
            "File .skel đang ở chế độ chỉ xem; chỉnh sửa cần file .json.".to_owned()
        })?;
        let att_val = get_json_attachment(json, &skin, &slot, &attachment)?;
        let att_obj = att_val
            .as_object()
            .ok_or_else(|| "Attachment không hợp lệ.".to_owned())?;
        let region_key = crate::pipeline::validate_auto_mesh_target(att_obj, &attachment)?;
        let asset = session.asset.as_ref().expect("session was loaded");
        let region = asset.data.find_region(&region_key).ok_or_else(|| {
            format!(
                "Không tìm thấy region `{region_key}` trong atlas cho attachment `{attachment}`."
            )
        })?;
        let page_paths = asset.data.atlas_page_paths();
        let page_path = page_paths
            .get(region.page_index)
            .cloned()
            .ok_or_else(|| format!("Không tìm thấy trang PNG atlas #{}.", region.page_index))?;
        (region, page_path, att_val.clone())
    };

    let (w, h, alpha) = crate::auto_mesh::extract_region_alpha_from_page(&page_path, &region)?;
    let mesh_val = crate::auto_mesh::generate_mesh_from_alpha(w, h, &alpha, Some(&old_att), params);
    update_versioned_json(&mut session, &input, |ver, doc| {
        set_json_attachment_auto_mesh_for_version(
            ver,
            doc,
            &skin,
            &slot,
            &attachment,
            mesh_val,
            &old_att,
        )
    })?;
    Ok(session_summary(&session, input))
}

pub fn remove_attachment_mesh(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let (img_w, img_h) = {
        let json = session.active_native_doc().ok_or_else(|| {
            "File .skel đang ở chế độ chỉ xem; chỉnh sửa cần file .json.".to_owned()
        })?;
        let att_val = get_json_attachment(json, &skin, &slot, &attachment)?;
        let att_obj = att_val
            .as_object()
            .ok_or_else(|| "Attachment không phải object hợp lệ.".to_owned())?;
        let dependents =
            crate::pipeline::find_dependent_linked_meshes(json, &skin, &slot, &attachment);
        if !dependents.is_empty() {
            let names: Vec<String> = dependents
                .into_iter()
                .map(|(sk, sl, ak)| format!("{sk}/{sl}/{ak}"))
                .collect();
            return Err(format!(
                "Không thể Xóa Mesh `{attachment}` vì đang được linkedmesh tham chiếu: {}.",
                names.join(", ")
            ));
        }
        let region_key = crate::pipeline::effective_region_name(&attachment, att_obj);
        let asset = session.asset.as_ref().expect("session was loaded");
        asset
            .data
            .find_region(&region_key)
            .map(|r| {
                (
                    r.original_width.max(r.width).max(1) as u32,
                    r.original_height.max(r.height).max(1) as u32,
                )
            })
            .unwrap_or((100, 100))
    };
    update_versioned_json(&mut session, &input, |ver, doc| {
        remove_json_attachment_mesh_for_version(ver, doc, &skin, &slot, &attachment, img_w, img_h)
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn edit_mesh_topology(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    operation: String,
    params: MeshTopologyParams,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let op = operation.trim().to_ascii_lowercase();
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;

    let (img_w, img_h) = {
        let json = session.active_native_doc().ok_or_else(|| {
            "This file is read-only; editing mesh topology requires editable JSON data.".to_owned()
        })?;
        let att_val = get_json_attachment(json, &skin, &slot, &attachment)?;
        let att_obj = att_val
            .as_object()
            .ok_or_else(|| "Attachment is not a valid JSON object.".to_owned())?;
        let region_key = crate::pipeline::effective_region_name(&attachment, att_obj);
        let asset = session.asset.as_ref().expect("session was loaded");
        asset
            .data
            .find_region(&region_key)
            .map(|r| {
                (
                    r.original_width.max(r.width).max(1) as u32,
                    r.original_height.max(r.height).max(1) as u32,
                )
            })
            .unwrap_or((100, 100))
    };

    update_versioned_json(&mut session, &input, |ver, doc| match op.as_str() {
        "create_vertex" => {
            let x = params
                .x
                .ok_or_else(|| "Missing vertex x coordinate.".to_owned())?;
            let y = params
                .y
                .ok_or_else(|| "Missing vertex y coordinate.".to_owned())?;
            if !x.is_finite() || !y.is_finite() {
                return Err("Vertex coordinates must be finite.".to_owned());
            }
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_create_vertex(
                att,
                x,
                y,
                params.hull_edge_index,
                params.connect_from,
            )?;
            prune_deform_timelines_for_version(ver, doc, &skin, &slot, &attachment);
            Ok(())
        }
        "create_edge" => {
            let v0 = params
                .v0
                .ok_or_else(|| "Missing edge start vertex v0.".to_owned())?;
            let v1 = params
                .v1
                .ok_or_else(|| "Missing edge end vertex v1.".to_owned())?;
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_create_edge(att, v0, v1)
        }
        "delete_edge" => {
            let v0 = params
                .v0
                .ok_or_else(|| "Missing edge start vertex v0.".to_owned())?;
            let v1 = params
                .v1
                .ok_or_else(|| "Missing edge end vertex v1.".to_owned())?;
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_delete_edge(att, v0, v1)
        }
        "delete_vertices" => {
            if params.indices.is_empty() {
                return Err("No vertex indices provided for deletion.".to_owned());
            }
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_delete_vertices(att, &params.indices)?;
            prune_deform_timelines_for_version(ver, doc, &skin, &slot, &attachment);
            Ok(())
        }
        "modify_vertices" => {
            if params.moves.is_empty() {
                return Err("No vertex moves provided.".to_owned());
            }
            let mut moves = Vec::with_capacity(params.moves.len());
            for m in &params.moves {
                if !m.x.is_finite() || !m.y.is_finite() {
                    return Err("Vertex coordinates must be finite.".to_owned());
                }
                moves.push((m.index, m.x, m.y));
            }
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_modify_vertices(att, &moves, params.deformed)
        }
        "generate_grid" => {
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_generate_grid(att, params.density.unwrap_or(50))?;
            prune_deform_timelines_for_version(ver, doc, &skin, &slot, &attachment);
            Ok(())
        }
        "reset_quad" => {
            let old_att = get_json_attachment(doc, &skin, &slot, &attachment)?.clone();
            let quad = crate::auto_mesh::reset_mesh_to_quad(&old_att, img_w, img_h);
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            *att = quad;
            prune_deform_timelines_for_version(ver, doc, &skin, &slot, &attachment);
            Ok(())
        }
        "create_linked_mesh" => {
            let new_name = params
                .new_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Please enter a name for the new Linked Mesh.".to_owned())?
                .to_owned();
            let target_skin = params
                .target_skin
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&skin)
                .to_owned();
            let inherit_deform = params.inherit_deform.unwrap_or(true);
            // Validate parent is a mesh (or resolve its parent if it is already linked)
            let parent_att = get_json_attachment(doc, &skin, &slot, &attachment)?;
            let parent_obj = parent_att
                .as_object()
                .ok_or_else(|| "Parent attachment is not a valid object.".to_owned())?;
            let parent_type = parent_obj.get("type").and_then(serde_json::Value::as_str);
            let (root_parent_name, root_parent_skin) = if parent_type == Some("linkedmesh") {
                let p_name = parent_obj
                    .get("parent")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(&attachment)
                    .to_owned();
                let p_skin = parent_obj
                    .get("skin")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(&skin)
                    .to_owned();
                (p_name, p_skin)
            } else if parent_type == Some("mesh")
                || (parent_obj.contains_key("vertices") && parent_obj.contains_key("triangles"))
            {
                (attachment.clone(), skin.clone())
            } else {
                return Err("Linked meshes can only be created from a mesh attachment.".to_owned());
            };
            let effective_path = params
                .path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    let parent_region =
                        crate::pipeline::effective_region_name(&attachment, parent_obj);
                    if parent_region != new_name {
                        Some(parent_region)
                    } else {
                        None
                    }
                });
            let linked_val = crate::auto_mesh::build_linked_mesh_json(
                &root_parent_name,
                &root_parent_skin,
                &target_skin,
                inherit_deform,
                effective_path.as_deref(),
            );
            let target_att_map = find_skin_attachments_mut(doc, &target_skin)?
                .as_object_mut()
                .ok_or_else(|| format!("Skin `{target_skin}` attachment map is invalid."))?;
            let slot_entry = target_att_map
                .entry(slot.clone())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
            let slot_obj = slot_entry
                .as_object_mut()
                .ok_or_else(|| format!("Slot `{slot}` in skin `{target_skin}` is invalid."))?;
            if slot_obj.contains_key(&new_name) {
                return Err(format!(
                    "Attachment `{new_name}` already exists in slot `{slot}` (skin `{target_skin}`)."
                ));
            }
            slot_obj.insert(new_name, linked_val);
            Ok(())
        }
        other => Err(format!("Unknown mesh topology operation `{other}`.")),
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn upsert_deform_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    skin: String,
    slot: String,
    attachment: String,
    time: f32,
    vertices: Vec<[f64; 2]>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !time.is_finite() || time < 0.0 {
        return Err("Deform keyframe time must be >= 0 and finite.".to_owned());
    }
    if vertices.is_empty() {
        return Err("Deform vertices cannot be empty.".to_owned());
    }
    for v in &vertices {
        if !v[0].is_finite() || !v[1].is_finite() {
            return Err("Deform vertex coordinates must be finite.".to_owned());
        }
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| {
        upsert_json_deform_keyframe(
            ver,
            doc,
            &animation,
            &skin,
            &slot,
            &attachment,
            time,
            &vertices,
        )
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
fn upsert_json_deform_keyframe(
    ver: SpineVersion,
    json: &mut serde_json::Value,
    animation: &str,
    skin: &str,
    slot: &str,
    attachment: &str,
    time: f32,
    deformed_verts: &[[f64; 2]],
) -> Result<(), String> {
    // Resolve setup vertices (follow parent if linkedmesh)
    let setup_verts: Vec<f64> = {
        let att = get_json_attachment(json, skin, slot, attachment)?;
        let obj = att
            .as_object()
            .ok_or_else(|| "Attachment is not a valid object.".to_owned())?;
        let target_att =
            if obj.get("type").and_then(serde_json::Value::as_str) == Some("linkedmesh") {
                let p_name = obj
                    .get("parent")
                    .and_then(serde_json::Value::as_str)
                    .ok_or_else(|| "Linked mesh missing parent.".to_owned())?;
                let p_skin = obj
                    .get("skin")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(skin);
                get_json_attachment(json, p_skin, slot, p_name)?
            } else {
                att
            };
        let t_obj = target_att
            .as_object()
            .ok_or_else(|| "Target mesh is not a valid object.".to_owned())?;
        if crate::auto_mesh::is_weighted_mesh_obj(t_obj) {
            return Err("Deform keyframing on weighted meshes is not yet supported.".to_owned());
        }
        t_obj
            .get("vertices")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "Mesh has no vertices.".to_owned())?
            .iter()
            .map(|v| v.as_f64().unwrap_or(0.0))
            .collect()
    };

    if setup_verts.len() != deformed_verts.len() * 2 {
        return Err(format!(
            "Deform vertex count mismatch: expected {} vertices, got {}.",
            setup_verts.len() / 2,
            deformed_verts.len()
        ));
    }

    let mut deltas = Vec::with_capacity(setup_verts.len());
    for (i, v) in deformed_verts.iter().enumerate() {
        let dx = ((v[0] - setup_verts[i * 2]) * 100.0).round() / 100.0;
        let dy = ((v[1] - setup_verts[i * 2 + 1]) * 100.0).round() / 100.0;
        deltas.push(if dx.abs() < 1e-4 { 0.0 } else { dx });
        deltas.push(if dy.abs() < 1e-4 { 0.0 } else { dy });
    }

    let first_nz = deltas.iter().position(|d| d.abs() >= 1e-4);
    let last_nz = deltas.iter().rposition(|d| d.abs() >= 1e-4);

    let target_time = round_key_time(time);
    let mut kf = serde_json::Map::new();
    kf.insert("time".to_owned(), serde_json::Value::from(target_time));
    if let (Some(start), Some(end)) = (first_nz, last_nz) {
        if start > 0 {
            kf.insert("offset".to_owned(), serde_json::Value::from(start));
        }
        kf.insert(
            "vertices".to_owned(),
            serde_json::Value::Array(
                deltas[start..=end]
                    .iter()
                    .map(|&d| serde_json::Value::from(d))
                    .collect(),
            ),
        );
    }

    let anims = json
        .as_object_mut()
        .ok_or_else(|| "Skeleton JSON root is not an object.".to_owned())?
        .entry("animations".to_owned())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
        .as_object_mut()
        .ok_or_else(|| "`animations` is not an object.".to_owned())?;
    let anim = anims
        .entry(animation.to_owned())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
        .as_object_mut()
        .ok_or_else(|| format!("Animation `{animation}` is not an object."))?;

    let frames = match ver {
        SpineVersion::V38 => {
            let deform_root = anim
                .entry("deform".to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "`deform` is not an object.".to_owned())?;
            let skin_map = deform_root
                .entry(skin.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "Deform skin map is not an object.".to_owned())?;
            let slot_map = skin_map
                .entry(slot.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "Deform slot map is not an object.".to_owned())?;
            slot_map
                .entry(attachment.to_owned())
                .or_insert_with(|| serde_json::Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or_else(|| "Deform timeline is not an array.".to_owned())?
        }
        SpineVersion::V41 | SpineVersion::V43 => {
            let att_root = anim
                .entry("attachments".to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "`attachments` is not an object.".to_owned())?;
            let skin_map = att_root
                .entry(skin.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "Attachments skin map is not an object.".to_owned())?;
            let slot_map = skin_map
                .entry(slot.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "Attachments slot map is not an object.".to_owned())?;
            let att_map = slot_map
                .entry(attachment.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "Attachment deform map is not an object.".to_owned())?;
            att_map
                .entry("deform".to_owned())
                .or_insert_with(|| serde_json::Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or_else(|| "Deform timeline is not an array.".to_owned())?
        }
    };

    // Preserve existing curve if replacing a keyframe at the same time
    if let Some(existing) = frames
        .iter()
        .find(|f| (frame_time_of(f) - target_time).abs() <= 0.0005)
    {
        for key in ["curve", "c2", "c3", "c4"] {
            if let Some(v) = existing.get(key) {
                kf.insert(key.to_owned(), v.clone());
            }
        }
    }
    frames.retain(|f| (frame_time_of(f) - target_time).abs() > 0.0005);
    let pos = frames
        .iter()
        .position(|f| frame_time_of(f) > target_time)
        .unwrap_or(frames.len());
    frames.insert(pos, serde_json::Value::Object(kf));
    Ok(())
}
