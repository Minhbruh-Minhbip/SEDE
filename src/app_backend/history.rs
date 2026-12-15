//! history backend responsibilities (O(1) cached-asset Undo/Redo & single-IPC fast path).
use super::*;

#[derive(Serialize)]
pub struct UndoRedoResult {
    pub summary: SpineSummary,
    pub batches: Vec<RenderBatch>,
    pub bones: Vec<BoneInfo>,
}

fn max_live_history_assets_for_limit(limit_mb: Option<u32>) -> usize {
    match limit_mb {
        None => 12,
        Some(mb) if mb <= 512 => 4,
        Some(mb) if mb <= 1024 => 8,
        Some(_) => 10,
    }
}

pub(crate) fn trim_live_history_assets(session: &mut GuiSession) {
    let cap = max_live_history_assets_for_limit(active_memory_limit_mb());
    let mut kept = 0usize;
    // Keep the most recent cached live SpineAssets across undo_stack & redo_stack.
    let undo_len = session.undo_stack.len();
    let redo_len = session.redo_stack.len();
    let max_depth = undo_len.max(redo_len);
    for depth in 0..max_depth {
        if depth < undo_len {
            let idx = undo_len - 1 - depth;
            if session.undo_stack[idx].asset.is_some() {
                if kept < cap {
                    kept += 1;
                } else {
                    session.undo_stack[idx].asset = None;
                }
            }
        }
        if depth < redo_len {
            let idx = redo_len - 1 - depth;
            if session.redo_stack[idx].asset.is_some() {
                if kept < cap {
                    kept += 1;
                } else {
                    session.redo_stack[idx].asset = None;
                }
            }
        }
    }
}

fn capture_current_live_entry(session: &mut GuiSession) -> Option<HistoryEntry> {
    let doc = match session.source_version {
        SpineVersion::V43 => session.source_v43_json.take(),
        SpineVersion::V41 => session.source_v41_json.take(),
        SpineVersion::V38 => session.source_json.take(),
    }?;
    let preview_38 = if session.source_version == SpineVersion::V43 {
        session.source_json.take()
    } else {
        None
    };
    let bone_colors = std::mem::take(&mut session.bone_colors);
    let asset = session.asset.take();
    let applied_skins = session.applied_skins.take();
    Some(HistoryEntry {
        doc,
        preview_38,
        bone_colors,
        asset,
        applied_skins,
    })
}

/// Fast path for slot-only Undo/Redo (e.g. after `toggle_slot_attachment_fast` / setup slot color edits):
/// if ONLY top-level `"slots"` changed between `cur_doc` and `target_doc`, mutate the existing live
/// C++ `Skeleton` in place instead of rebuilding `SkeletonData` / `Atlas`.
fn try_fast_patch_slot_only_restore(
    session: &mut GuiSession,
    cur_doc: &serde_json::Value,
    target_doc: &serde_json::Value,
) -> bool {
    let (Some(cur_obj), Some(tgt_obj)) = (cur_doc.as_object(), target_doc.as_object()) else {
        return false;
    };
    if cur_obj.len() != tgt_obj.len() {
        return false;
    }
    for (k, v) in cur_obj {
        if k == "slots" {
            continue;
        }
        if tgt_obj.get(k) != Some(v) {
            return false;
        }
    }
    let (Some(cur_slots), Some(tgt_slots)) = (
        cur_obj.get("slots").and_then(serde_json::Value::as_array),
        tgt_obj.get("slots").and_then(serde_json::Value::as_array),
    ) else {
        return false;
    };
    if cur_slots.len() != tgt_slots.len() {
        return false;
    }
    // Ensure slot names, order, parent bones, blend modes, and dark colors are identical;
    // only setup attachment or color changed.
    let mut diffs: Vec<(&str, [f32; 4], Option<&str>)> = Vec::new();
    for (cs, ts) in cur_slots.iter().zip(tgt_slots.iter()) {
        if cs == ts {
            continue;
        }
        let (Some(co), Some(to)) = (cs.as_object(), ts.as_object()) else {
            return false;
        };
        let Some(name) = to.get("name").and_then(serde_json::Value::as_str) else {
            return false;
        };
        if co.get("name").and_then(serde_json::Value::as_str) != Some(name)
            || co.get("bone") != to.get("bone")
            || co.get("blend") != to.get("blend")
            || co.get("dark") != to.get("dark")
        {
            return false;
        }
        let color = parse_setup_slot_color(to.get("color").and_then(serde_json::Value::as_str));
        let att = to
            .get("attachment")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty());
        diffs.push((name, [color.r, color.g, color.b, color.a], att));
    }
    if diffs.is_empty() {
        return true;
    }
    let Some(asset) = session.asset.as_ref() else {
        return false;
    };
    for (slot_name, rgba, att) in diffs {
        if editor::set_slot_color(asset, slot_name, rgba[0], rgba[1], rgba[2], rgba[3]).is_err() {
            return false;
        }
        if editor::set_slot_attachment(asset, slot_name, att).is_err() {
            return false;
        }
    }
    asset.skel.update_world_transform();
    true
}

fn restore_history_entry(
    session: &mut GuiSession,
    input: &str,
    entry: HistoryEntry,
    push_opposite: impl FnOnce(&mut GuiSession, HistoryEntry),
) -> Result<(), String> {
    // Case 1: O(1) instant restore using the cached compiled C++ `SpineAsset`!
    if let Some(cached_asset) = entry.asset {
        if let Some(cur_entry) = capture_current_live_entry(session) {
            push_opposite(session, cur_entry);
        }
        let ver = session.source_version;
        session.asset = Some(cached_asset);
        session.bone_colors = entry.bone_colors;
        session.applied_skins = entry.applied_skins;
        match ver {
            SpineVersion::V43 => {
                session.source_json = entry.preview_38;
                session.source_v43_json = Some(entry.doc);
                session.source_v41_json = None;
            }
            SpineVersion::V41 => {
                session.source_json = None;
                session.source_v41_json = Some(entry.doc);
                session.source_v43_json = None;
            }
            SpineVersion::V38 => {
                session.source_json = Some(entry.doc);
                session.source_v41_json = None;
                session.source_v43_json = None;
            }
        }
        session.input = Some(PathBuf::from(input));
        session.source_edited = true;
        session.in_setup_pose = false;
        let _ = sync_asset_skins_if_needed(session)?;
        trim_live_history_assets(session);
        return Ok(());
    }

    // Case 2: Entry has no cached `SpineAsset` (e.g. pushed by in-place slot edit).
    // Try instant in-place slot patch first (~0.05 ms, zero C++ skeleton rebuild!).
    let cur_doc_opt = session.active_native_doc().cloned();
    if let Some(cur_doc) = cur_doc_opt.as_ref() {
        if try_fast_patch_slot_only_restore(session, cur_doc, &entry.doc) {
            let cur_preview_38 = if session.source_version == SpineVersion::V43 {
                session.source_json.clone()
            } else {
                None
            };
            push_opposite(
                session,
                HistoryEntry {
                    doc: cur_doc.clone(),
                    preview_38: cur_preview_38,
                    bone_colors: session.bone_colors.clone(),
                    asset: None,
                    applied_skins: None,
                },
            );
            match session.source_version {
                SpineVersion::V43 => {
                    session.source_v43_json = Some(entry.doc);
                    if let Some(p38) = entry.preview_38 {
                        session.source_json = Some(p38);
                    } else if let Some(v43) = session.source_v43_json.as_ref() {
                        session.source_json = Some(codec_v43::convert_43_to_38(v43));
                    }
                }
                SpineVersion::V41 => {
                    session.source_v41_json = Some(entry.doc);
                }
                SpineVersion::V38 => {
                    session.source_json = Some(entry.doc);
                }
            }
            session.bone_colors = entry.bone_colors;
            session.source_edited = true;
            session.in_setup_pose = true;
            let _ = sync_asset_skins_if_needed(session)?;
            trim_live_history_assets(session);
            return Ok(());
        }
    }

    // Case 3: Full rebuild fallback (deep history entries whose cached asset was evicted by memory cap).
    if let Some(cur_entry) = capture_current_live_entry(session) {
        push_opposite(session, cur_entry);
    }
    apply_raw_json(session, input, entry.doc)?;
    trim_live_history_assets(session);
    Ok(())
}

fn evaluate_and_build_undo_redo_result(
    session: &mut GuiSession,
    input: String,
    animation: Option<String>,
    time: Option<f32>,
) -> Result<UndoRedoResult, String> {
    let _ = sync_asset_skins_if_needed(session)?;
    let (batches, bones, in_setup) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "No Spine data loaded.".to_owned())?;
        let mut applied_anim = false;
        if let Some(anim_name) = animation
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let has_anim = asset.data.animations().iter().any(|a| a.name == anim_name);
            if has_anim {
                let t = time.filter(|v| v.is_finite()).unwrap_or(0.0).max(0.0);
                if asset.anim.set_time(&asset.skel, anim_name, t).is_ok() {
                    applied_anim = true;
                }
            }
        }
        if !applied_anim {
            asset.skel.set_to_setup_pose();
            asset.skel.update_world_transform();
        }
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
            !applied_anim,
        )
    };
    session.last_batches = batches.clone();
    session.in_setup_pose = in_setup;
    let summary = session_summary(session, input);
    Ok(UndoRedoResult {
        summary,
        batches,
        bones,
    })
}

pub fn undo_spine(
    input: String,
    atlas: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let prev_entry = session
        .undo_stack
        .pop()
        .ok_or_else(|| "Nothing to undo.".to_owned())?;
    restore_history_entry(&mut session, &input, prev_entry, |s, cur| {
        s.redo_stack.push(cur);
    })?;
    if let Some(asset) = session.asset.as_ref() {
        asset.skel.set_to_setup_pose();
        asset.skel.update_world_transform();
        session.in_setup_pose = true;
    }
    Ok(session_summary(&session, input))
}

pub fn redo_spine(
    input: String,
    atlas: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let next_entry = session
        .redo_stack
        .pop()
        .ok_or_else(|| "Nothing to redo.".to_owned())?;
    restore_history_entry(&mut session, &input, next_entry, |s, cur| {
        s.undo_stack.push(cur);
    })?;
    if let Some(asset) = session.asset.as_ref() {
        asset.skel.set_to_setup_pose();
        asset.skel.update_world_transform();
        session.in_setup_pose = true;
    }
    Ok(session_summary(&session, input))
}

/// Single-IPC fast Undo returning the restored summary AND evaluated pose batches/bones
/// (eliminating follow-up `workspace_frame` + `seek_animation` round-trips).
pub fn undo_spine_fast(
    input: String,
    atlas: Option<String>,
    animation: Option<String>,
    time: Option<f32>,
    state: &Mutex<GuiSession>,
) -> Result<UndoRedoResult, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let prev_entry = session
        .undo_stack
        .pop()
        .ok_or_else(|| "Nothing to undo.".to_owned())?;
    restore_history_entry(&mut session, &input, prev_entry, |s, cur| {
        s.redo_stack.push(cur);
    })?;
    evaluate_and_build_undo_redo_result(&mut session, input, animation, time)
}

/// Single-IPC fast Redo returning the restored summary AND evaluated pose batches/bones.
pub fn redo_spine_fast(
    input: String,
    atlas: Option<String>,
    animation: Option<String>,
    time: Option<f32>,
    state: &Mutex<GuiSession>,
) -> Result<UndoRedoResult, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let next_entry = session
        .redo_stack
        .pop()
        .ok_or_else(|| "Nothing to redo.".to_owned())?;
    restore_history_entry(&mut session, &input, next_entry, |s, cur| {
        s.undo_stack.push(cur);
    })?;
    evaluate_and_build_undo_redo_result(&mut session, input, animation, time)
}

/// Push a cloned JSON snapshot onto `undo_stack` (used by in-place edits that keep the live `SpineAsset`).
pub(crate) fn push_undo(session: &mut GuiSession) {
    if let Some(current) = session.active_native_doc().cloned() {
        let preview_38 = if session.source_version == SpineVersion::V43 {
            session.source_json.clone()
        } else {
            None
        };
        session.undo_stack.push(HistoryEntry {
            doc: current,
            preview_38,
            bone_colors: session.bone_colors.clone(),
            asset: None,
            applied_skins: None,
        });
        let limit = max_undo_entries_for_limit(active_memory_limit_mb());
        while session.undo_stack.len() > limit {
            session.undo_stack.remove(0);
        }
        session.redo_stack.clear();
        trim_live_history_assets(session);
    }
}

/// Move the current live `SpineAsset`, native doc, 4.3->3.8 preview doc, and bone colors
/// onto `undo_stack` right before replacing them with a newly compiled state (zero-clone O(1) Undo!).
pub(crate) fn push_undo_live(session: &mut GuiSession) {
    if let Some(entry) = capture_current_live_entry(session) {
        session.undo_stack.push(entry);
        let limit = max_undo_entries_for_limit(active_memory_limit_mb());
        while session.undo_stack.len() > limit {
            session.undo_stack.remove(0);
        }
        session.redo_stack.clear();
        trim_live_history_assets(session);
    }
}
