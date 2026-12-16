//! Version-isolated Spine processing pipelines (`3.8.75`, `4.3.26`, and future versions).
//!
//! Each supported Spine version keeps its own native JSON document representation and
//! schema-specific mutation/inspection logic while sharing safe structural helpers
//! (topological bone sorting, weighted vertex bone remapping, attachment lookup).

pub mod v38;
pub mod v41;
pub mod v43;

use crate::auto_mesh;
use crate::codec_v43::SpineVersion;
use serde_json::{Map, Value};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

/// Effective attachment display/runtime name (`obj["name"] ?? placeholder_key`).
pub fn effective_attachment_name(placeholder_key: &str, obj: &Map<String, Value>) -> String {
    obj.get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(placeholder_key)
        .to_owned()
}

/// Effective atlas region name (`obj["path"] ?? obj["name"] ?? placeholder_key`).
pub fn effective_region_name(placeholder_key: &str, obj: &Map<String, Value>) -> String {
    obj.get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| effective_attachment_name(placeholder_key, obj))
}

/// True if an attachment JSON object is a `linkedmesh`.
pub fn is_linked_mesh_obj(obj: &Map<String, Value>) -> bool {
    obj.get("type").and_then(Value::as_str) == Some("linkedmesh")
}

/// True if an attachment's `vertices` array uses Spine's weighted encoding
/// `[boneCount, boneIdx, x, y, weight, ...]`.
pub fn is_weighted_vertices_for_obj(obj: &Map<String, Value>) -> bool {
    let kind =
        obj.get("type")
            .and_then(Value::as_str)
            .unwrap_or(if obj.get("triangles").is_some() {
                "mesh"
            } else {
                "region"
            });
    match kind {
        "mesh" => auto_mesh::is_weighted_mesh_obj(obj),
        "boundingbox" | "path" | "clipping" => {
            if obj
                .get("bones")
                .and_then(Value::as_array)
                .is_some_and(|b| !b.is_empty())
            {
                return true;
            }
            let vert_len = obj
                .get("vertices")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            let vc = obj
                .get("vertexCount")
                .and_then(Value::as_u64)
                .unwrap_or((vert_len / 2) as u64) as usize;
            vert_len > vc * 2
        }
        _ => false,
    }
}

/// Iterate every `(skin_name, slot_name, att_key, att_obj)` in `doc["skins"]` (supports both 3.8 map and 4.x array skins).
pub fn visit_all_attachments<F>(doc: &Value, mut f: F)
where
    F: FnMut(&str, &str, &str, &Map<String, Value>),
{
    let Some(skins) = doc.get("skins") else {
        return;
    };
    if let Some(arr) = skins.as_array() {
        for skin in arr {
            let skin_name = skin
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("default");
            let Some(atts) = skin.get("attachments").and_then(Value::as_object) else {
                continue;
            };
            visit_skin_map(skin_name, atts, &mut f);
        }
    } else if let Some(obj) = skins.as_object() {
        for (skin_name, atts_val) in obj {
            if let Some(atts) = atts_val.as_object() {
                visit_skin_map(skin_name, atts, &mut f);
            }
        }
    }
}

fn visit_skin_map<F>(skin_name: &str, atts: &Map<String, Value>, f: &mut F)
where
    F: FnMut(&str, &str, &str, &Map<String, Value>),
{
    for (slot_name, slot_val) in atts {
        let Some(slot_map) = slot_val.as_object() else {
            continue;
        };
        for (att_key, att_val) in slot_map {
            if let Some(att_obj) = att_val.as_object() {
                f(skin_name, slot_name, att_key, att_obj);
            }
        }
    }
}

/// Mutably visit every `(skin_name, slot_name, att_key, att_obj)` in `doc["skins"]`.
pub fn visit_all_attachments_mut<F>(doc: &mut Value, mut f: F)
where
    F: FnMut(&str, &str, &str, &mut Map<String, Value>),
{
    let Some(skins) = doc.get_mut("skins") else {
        return;
    };
    if let Some(arr) = skins.as_array_mut() {
        for skin in arr {
            let skin_name = skin
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("default")
                .to_owned();
            if let Some(atts) = skin.get_mut("attachments").and_then(Value::as_object_mut) {
                visit_skin_map_mut(&skin_name, atts, &mut f);
            }
        }
    } else if let Some(obj) = skins.as_object_mut() {
        for (skin_name, atts_val) in obj.iter_mut() {
            let sname = skin_name.clone();
            if let Some(atts) = atts_val.as_object_mut() {
                visit_skin_map_mut(&sname, atts, &mut f);
            }
        }
    }
}

fn visit_skin_map_mut<F>(skin_name: &str, atts: &mut Map<String, Value>, f: &mut F)
where
    F: FnMut(&str, &str, &str, &mut Map<String, Value>),
{
    for (slot_name, slot_val) in atts.iter_mut() {
        let sl = slot_name.clone();
        let Some(slot_map) = slot_val.as_object_mut() else {
            continue;
        };
        for (att_key, att_val) in slot_map.iter_mut() {
            let ak = att_key.clone();
            if let Some(att_obj) = att_val.as_object_mut() {
                f(skin_name, &sl, &ak, att_obj);
            }
        }
    }
}

/// Find all weighted attachments that directly reference `bone_idx`.
pub fn find_weighted_mesh_usages_of_bone(doc: &Value, bone_idx: usize) -> Vec<String> {
    let mut hits = Vec::new();
    visit_all_attachments(doc, |skin_name, slot_name, att_key, obj| {
        if !is_weighted_vertices_for_obj(obj) {
            return;
        }
        let mut uses_bone = false;
        if let Some(bones_arr) = obj.get("bones").and_then(Value::as_array) {
            if bones_arr
                .iter()
                .any(|v| v.as_i64().is_some_and(|bi| bi == bone_idx as i64))
            {
                uses_bone = true;
            }
        }
        if !uses_bone {
            if let Some(verts) = obj.get("vertices").and_then(Value::as_array) {
                let mut cursor = 0usize;
                while cursor < verts.len() {
                    let bc = verts[cursor].as_f64().unwrap_or(0.0).round() as usize;
                    cursor += 1;
                    if bc == 0 || cursor + bc * 4 > verts.len() {
                        break;
                    }
                    for _ in 0..bc {
                        let bi = verts[cursor].as_f64().unwrap_or(-1.0).round() as isize;
                        if bi == bone_idx as isize {
                            uses_bone = true;
                            break;
                        }
                        cursor += 4;
                    }
                    if uses_bone {
                        break;
                    }
                }
            }
        }
        if uses_bone {
            hits.push(format!("{skin_name}/{slot_name}/{att_key}"));
        }
    });
    hits
}

/// Remap weighted vertex bone indices (and optional `"bones"` array) according to `old_to_new`.
pub fn remap_weighted_vertex_bones(
    doc: &mut Value,
    old_to_new: &[Option<usize>],
) -> Result<(), String> {
    let mut err: Option<String> = None;
    visit_all_attachments_mut(doc, |skin_name, slot_name, att_key, obj| {
        if err.is_some() || !is_weighted_vertices_for_obj(obj) {
            return;
        }
        if let Some(bones_arr) = obj.get_mut("bones").and_then(Value::as_array_mut) {
            let mut remapped = Vec::with_capacity(bones_arr.len());
            for v in bones_arr.iter() {
                if let Some(old_bi) = v.as_u64().map(|n| n as usize) {
                    match old_to_new.get(old_bi).and_then(|o| *o) {
                        Some(new_bi) => remapped.push(Value::from(new_bi)),
                        None => {
                            err = Some(format!(
                                "Bone index {old_bi} in weighted mesh `{skin_name}/{slot_name}/{att_key}` cannot be remapped."
                            ));
                            return;
                        }
                    }
                }
            }
            *bones_arr = remapped;
        }
        if let Some(verts) = obj.get_mut("vertices").and_then(Value::as_array_mut) {
            let mut cursor = 0usize;
            while cursor < verts.len() {
                let bc = verts[cursor].as_f64().unwrap_or(0.0).round() as usize;
                cursor += 1;
                if bc == 0 || cursor + bc * 4 > verts.len() {
                    break;
                }
                for _ in 0..bc {
                    let old_bi = verts[cursor].as_f64().unwrap_or(-1.0).round();
                    if old_bi >= 0.0 && (old_bi as usize) < old_to_new.len() {
                        match old_to_new[old_bi as usize] {
                            Some(new_bi) => verts[cursor] = Value::from(new_bi),
                            None => {
                                err = Some(format!(
                                    "Weighted mesh `{skin_name}/{slot_name}/{att_key}` references deleted bone index {old_bi}."
                                ));
                                return;
                            }
                        }
                    }
                    cursor += 4;
                }
            }
        }
    });
    if let Some(e) = err {
        return Err(e);
    }
    Ok(())
}

/// Topologically sort `doc["bones"]` so every parent precedes all of its children, and
/// remap any weighted mesh vertex bone indices if bone order changed.
pub fn reorder_bones_topologically(doc: &mut Value) -> Result<(), String> {
    let bones = doc
        .get("bones")
        .and_then(Value::as_array)
        .ok_or_else(|| "JSON không có danh sách bones.".to_owned())?
        .clone();
    let n = bones.len();
    if n <= 1 {
        return Ok(());
    }

    let mut name_to_old: HashMap<String, usize> = HashMap::with_capacity(n);
    for (idx, b) in bones.iter().enumerate() {
        let Some(name) = b.get("name").and_then(Value::as_str) else {
            return Err(format!("Bone at index {idx} has no valid name."));
        };
        name_to_old.insert(name.to_owned(), idx);
    }

    let mut indegree = vec![0usize; n];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (idx, b) in bones.iter().enumerate() {
        if let Some(parent_name) = b.get("parent").and_then(Value::as_str) {
            if !parent_name.is_empty() {
                let Some(&pidx) = name_to_old.get(parent_name) else {
                    return Err(format!("Parent bone `{parent_name}` not found."));
                };
                if pidx == idx {
                    return Err("A bone cannot be its own parent.".to_owned());
                }
                children[pidx].push(idx);
                indegree[idx] += 1;
            }
        }
    }

    // Preserve original order when valid by always picking lowest original index ready.
    let mut ready: BinaryHeap<Reverse<usize>> = BinaryHeap::new();
    for (idx, &deg) in indegree.iter().enumerate() {
        if deg == 0 {
            ready.push(Reverse(idx));
        }
    }

    let mut order = Vec::with_capacity(n);
    while let Some(Reverse(idx)) = ready.pop() {
        order.push(idx);
        for &child in &children[idx] {
            indegree[child] -= 1;
            if indegree[child] == 0 {
                ready.push(Reverse(child));
            }
        }
    }

    if order.len() != n {
        return Err("Cannot sort bone hierarchy due to a parent cycle.".to_owned());
    }

    if order
        .iter()
        .enumerate()
        .all(|(new_idx, &old_idx)| new_idx == old_idx)
    {
        return Ok(());
    }

    let mut old_to_new: Vec<Option<usize>> = vec![None; n];
    let mut sorted_bones = Vec::with_capacity(n);
    for (new_idx, &old_idx) in order.iter().enumerate() {
        old_to_new[old_idx] = Some(new_idx);
        sorted_bones.push(bones[old_idx].clone());
    }
    doc["bones"] = Value::Array(sorted_bones);
    remap_weighted_vertex_bones(doc, &old_to_new)
}

/// Find any `linkedmesh` attachment pointing to `(skin_name, slot_name, target_key)`.
pub fn find_dependent_linked_meshes(
    doc: &Value,
    skin_name: &str,
    slot_name: &str,
    target_key: &str,
) -> Vec<(String, String, String)> {
    let mut deps = Vec::new();
    visit_all_attachments(doc, |cur_skin, cur_slot, cur_key, obj| {
        if !is_linked_mesh_obj(obj) || cur_slot != slot_name {
            return;
        }
        let target_ref = obj
            .get("source")
            .or_else(|| obj.get("parent"))
            .and_then(Value::as_str);
        if target_ref != Some(target_key) {
            return;
        }
        let ref_skin = obj
            .get("skin")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("default");
        if ref_skin == skin_name && !(cur_skin == skin_name && cur_key == target_key) {
            deps.push((cur_skin.to_owned(), cur_slot.to_owned(), cur_key.to_owned()));
        }
    });
    deps
}

/// Update `linkedmesh` parent/source references inside `slot_name` when `old_key` is renamed to `new_key`.
pub fn update_linked_meshes_on_rename(
    doc: &mut Value,
    skin_name: &str,
    slot_name: &str,
    old_key: &str,
    new_key: &str,
) {
    visit_all_attachments_mut(doc, |_cur_skin, cur_slot, _cur_key, obj| {
        if !is_linked_mesh_obj(obj) || cur_slot != slot_name {
            return;
        }
        let ref_skin = obj
            .get("skin")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("default")
            .to_owned();
        if ref_skin != skin_name {
            return;
        }
        if obj.get("source").and_then(Value::as_str) == Some(old_key) {
            obj.insert("source".to_owned(), Value::String(new_key.to_owned()));
        }
        if obj.get("parent").and_then(Value::as_str) == Some(old_key) {
            obj.insert("parent".to_owned(), Value::String(new_key.to_owned()));
        }
    });
}

/// Read direct bone colors from `doc["bones"]`.
pub fn extract_json_bone_colors(doc: &Value) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(bones) = doc.get("bones").and_then(Value::as_array) else {
        return map;
    };
    for bone in bones {
        let Some(name) = bone.get("name").and_then(Value::as_str) else {
            continue;
        };
        if let Some(color) = bone.get("color").and_then(Value::as_str) {
            if !color.is_empty() {
                map.insert(name.to_owned(), color.to_owned());
            }
        }
    }
    map
}

/// Parse and validate RGBA hex string into lowercase 8-char `rrggbbaa`.
pub fn normalize_rgba_hex(raw: &str) -> Result<String, String> {
    let hex = raw.trim().trim_start_matches('#').to_ascii_lowercase();
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("Color code `{raw}` is not valid hex."));
    }
    match hex.len() {
        6 => Ok(format!("{hex}ff")),
        8 => Ok(hex),
        _ => Err(format!("Color code `{raw}` must be 6 or 8 hex characters.")),
    }
}

pub fn find_skin_attachments<'a>(
    json: &'a Value,
    skin_name: &str,
) -> Result<&'a Map<String, Value>, String> {
    let skins = json
        .get("skins")
        .ok_or_else(|| "JSON không có danh sách skins.".to_owned())?;
    if let Some(arr) = skins.as_array() {
        let skin = arr
            .iter()
            .find(|item| item.get("name").and_then(Value::as_str) == Some(skin_name))
            .ok_or_else(|| format!("Skin `{skin_name}` not found."))?;
        return skin
            .get("attachments")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("Skin `{skin_name}` has no attachments map."));
    }
    if let Some(obj) = skins.as_object() {
        return obj
            .get(skin_name)
            .and_then(Value::as_object)
            .ok_or_else(|| format!("Skin `{skin_name}` not found."));
    }
    Err("Invalid `skins` structure.".to_owned())
}

pub fn find_skin_attachments_mut<'a>(
    json: &'a mut Value,
    skin_name: &str,
) -> Result<&'a mut Map<String, Value>, String> {
    let skins = json
        .get_mut("skins")
        .ok_or_else(|| "JSON không có danh sách skins.".to_owned())?;
    match skins {
        Value::Array(arr) => {
            let skin = arr
                .iter_mut()
                .find(|item| item.get("name").and_then(Value::as_str) == Some(skin_name))
                .ok_or_else(|| format!("Skin `{skin_name}` not found."))?;
            skin.get_mut("attachments")
                .and_then(Value::as_object_mut)
                .ok_or_else(|| format!("Skin `{skin_name}` has no attachments map."))
        }
        Value::Object(obj) => obj
            .get_mut(skin_name)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| format!("Skin `{skin_name}` not found.")),
        _ => Err("Invalid `skins` structure.".to_owned()),
    }
}

pub fn get_json_attachment<'a>(
    json: &'a Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
) -> Result<&'a Value, String> {
    let attachments = find_skin_attachments(json, skin_name)?;
    let slot_attachments = attachments
        .get(slot_name)
        .and_then(Value::as_object)
        .ok_or_else(|| format!("Slot `{slot_name}` not found in skin `{skin_name}`."))?;
    slot_attachments
        .get(attachment_name)
        .ok_or_else(|| format!("Attachment `{attachment_name}` not found in slot `{slot_name}`."))
}

pub fn get_json_attachment_mut<'a>(
    json: &'a mut Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
) -> Result<&'a mut Value, String> {
    let attachments = find_skin_attachments_mut(json, skin_name)?;
    let slot_attachments = attachments
        .get_mut(slot_name)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| format!("Slot `{slot_name}` not found in skin `{skin_name}`."))?;
    slot_attachments
        .get_mut(attachment_name)
        .ok_or_else(|| format!("Attachment `{attachment_name}` not found in slot `{slot_name}`."))
}

/// Dispatch attachment auto-mesh validation & replacement cleanly for either 3.8 or 4.3.
pub fn validate_auto_mesh_target(
    obj: &Map<String, Value>,
    attachment_key: &str,
) -> Result<String, String> {
    let att_type = obj.get("type").and_then(Value::as_str).unwrap_or("region");
    if matches!(
        att_type,
        "boundingbox" | "path" | "point" | "clipping" | "linkedmesh"
    ) {
        return Err(format!(
            "Auto Mesh only applies to Region or Mesh (current attachment is `{att_type}`)."
        ));
    }
    if att_type == "mesh" && auto_mesh::is_weighted_mesh_obj(obj) {
        return Err(format!(
            "Attachment `{attachment_key}` is a weighted mesh with bone weights; cannot overwrite automatically with Auto Mesh."
        ));
    }
    Ok(effective_region_name(attachment_key, obj))
}

/// Remove empty ancestor maps inside an animation entry along `prefix_path`.
pub fn cleanup_empty_timeline_containers(anim_node: &mut Value, prefix_path: &[String]) {
    if prefix_path.is_empty() {
        return;
    }
    let key = &prefix_path[0];
    let should_remove = if let Some(child) = anim_node.get_mut(key) {
        if prefix_path.len() > 1 {
            cleanup_empty_timeline_containers(child, &prefix_path[1..]);
        }
        child.as_object().is_some_and(Map::is_empty)
    } else {
        false
    };
    if should_remove {
        if let Some(obj) = anim_node.as_object_mut() {
            obj.remove(key);
        }
    }
}

/// Dispatch reading bone transform inherit mode labels per pipeline version.
pub fn read_bone_transforms_for_version(
    version: SpineVersion,
    doc: &Value,
) -> HashMap<String, String> {
    match version {
        SpineVersion::V38 => v38::read_bone_transforms(doc),
        SpineVersion::V41 => v41::read_bone_transforms(doc),
        SpineVersion::V43 => v43::read_bone_transforms(doc),
    }
}

/// Verify childless + unreferenced by weighted meshes (or return clear error naming offending items),
/// reassign slots cleanly, remove constraints/animations, remove bone, and remap weighted vertex bone indices.
pub fn delete_bone_shared<F>(
    doc: &mut Value,
    name: &str,
    mut update_version_constraints: F,
) -> Result<(), String>
where
    F: FnMut(&mut Value, &str),
{
    let (bone_idx, parent, has_children) = {
        let bones = doc
            .get("bones")
            .and_then(Value::as_array)
            .ok_or_else(|| "JSON không có danh sách bones.".to_owned())?;
        let Some((idx, bone_obj)) = bones
            .iter()
            .enumerate()
            .find(|(_, b)| b.get("name").and_then(Value::as_str) == Some(name))
        else {
            return Err(format!("Bone `{name}` not found."));
        };
        let parent = bone_obj
            .get("parent")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let has_children = bones
            .iter()
            .any(|b| b.get("parent").and_then(Value::as_str) == Some(name));
        (idx, parent, has_children)
    };
    if has_children {
        return Err(format!(
            "Cannot delete `{name}` while it still has child bones; delete or reparent child bones first."
        ));
    }

    let weighted_usages = find_weighted_mesh_usages_of_bone(doc, bone_idx);
    if !weighted_usages.is_empty() {
        return Err(format!(
            "Cannot delete bone `{name}` because it is used by weighted mesh: {}.",
            weighted_usages.join(", ")
        ));
    }

    if let Some(slots) = doc.get_mut("slots").and_then(Value::as_array_mut) {
        for slot in slots {
            if slot.get("bone").and_then(Value::as_str) == Some(name) {
                let Some(parent_name) = parent.as_ref() else {
                    return Err(format!(
                        "Cannot delete root bone `{name}` while it is used by slot `{}`.",
                        slot.get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("unknown")
                    ));
                };
                slot.as_object_mut()
                    .ok_or_else(|| "Invalid slot data.".to_owned())?
                    .insert("bone".to_owned(), Value::String(parent_name.clone()));
            }
        }
    }

    update_version_constraints(doc, name);

    if let Some(animations) = doc.get_mut("animations").and_then(Value::as_object_mut) {
        for animation in animations.values_mut() {
            if let Some(bones) = animation.get_mut("bones").and_then(Value::as_object_mut) {
                bones.remove(name);
            }
        }
    }

    let bone_count = {
        let bones = doc
            .get_mut("bones")
            .and_then(Value::as_array_mut)
            .expect("validated bones array");
        let len_before = bones.len();
        bones.remove(bone_idx);
        len_before
    };

    let remap: Vec<Option<usize>> = (0..bone_count)
        .map(|i| {
            if i < bone_idx {
                Some(i)
            } else if i == bone_idx {
                None
            } else {
                Some(i - 1)
            }
        })
        .collect();
    remap_weighted_vertex_bones(doc, &remap)?;
    Ok(())
}

/// Shared parent validation + rename propagation helper parameterized by version-specific
/// constraint rename & inherit field key (`"transform"` in 3.8 vs `"inherit"` in 4.3).
#[allow(clippy::too_many_arguments)]
pub fn set_bone_properties_shared<F>(
    doc: &mut Value,
    bone_name: &str,
    transform_mode: Option<&str>,
    inherit_key: &str,
    color: Option<&str>,
    clear_color: bool,
    parent: Option<&str>,
    clear_parent: bool,
    new_name: Option<&str>,
    rename_in_version_constraints: F,
) -> Result<(), String>
where
    F: FnOnce(&mut Value, &str, &str),
{
    if let Some(mode) = transform_mode {
        if !matches!(
            mode,
            "normal"
                | "onlyTranslation"
                | "noRotationOrReflection"
                | "noScale"
                | "noScaleOrReflection"
        ) {
            return Err(format!("Invalid Inherit/transform mode: {mode}"));
        }
    }
    let normalized_color = if !clear_color {
        match color {
            Some(raw) => Some(normalize_rgba_hex(raw)?),
            None => None,
        }
    } else {
        None
    };

    let parent_changed = clear_parent || parent.is_some();
    if parent_changed {
        let bones = doc
            .get("bones")
            .and_then(Value::as_array)
            .ok_or_else(|| "JSON không có danh sách bones.".to_owned())?;
        if let Some(p) = parent.filter(|s| !s.is_empty()) {
            if p == bone_name {
                return Err("A bone cannot be its own parent.".to_owned());
            }
            if !bones
                .iter()
                .any(|b| b.get("name").and_then(Value::as_str) == Some(p))
            {
                return Err(format!("Parent bone `{p}` not found."));
            }
            let mut cur = Some(p.to_owned());
            let mut hops = 0usize;
            while let Some(name) = cur {
                if name == bone_name {
                    return Err("Cannot assign parent that creates a hierarchy cycle.".to_owned());
                }
                hops += 1;
                if hops > bones.len() + 1 {
                    return Err("Existing bone hierarchy cycle detected.".to_owned());
                }
                cur = bones
                    .iter()
                    .find(|b| b.get("name").and_then(Value::as_str) == Some(name.as_str()))
                    .and_then(|b| b.get("parent"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
            }
        }
    }

    {
        let bones = doc
            .get_mut("bones")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| "JSON không có danh sách bones.".to_owned())?;
        let target = bones
            .iter_mut()
            .find(|b| b.get("name").and_then(Value::as_str) == Some(bone_name))
            .ok_or_else(|| format!("Bone `{bone_name}` not found."))?;
        let obj = target
            .as_object_mut()
            .ok_or_else(|| format!("Invalid data for bone `{bone_name}`."))?;
        if let Some(mode) = transform_mode {
            // Remove opposite version's legacy key so bone objects never carry conflicting keys.
            if inherit_key == "inherit" {
                obj.remove("transform");
            } else {
                obj.remove("inherit");
            }
            if mode == "normal" {
                obj.remove(inherit_key);
            } else {
                obj.insert(inherit_key.to_owned(), Value::String(mode.to_owned()));
            }
        }
        if clear_color {
            obj.remove("color");
        } else if let Some(rgba) = normalized_color {
            if rgba == "ffffffff" {
                obj.remove("color");
            } else {
                obj.insert("color".to_owned(), Value::String(rgba));
            }
        }
        if clear_parent {
            obj.remove("parent");
        } else if let Some(p) = parent {
            if p.is_empty() {
                obj.remove("parent");
            } else {
                obj.insert("parent".to_owned(), Value::String(p.to_owned()));
            }
        }
    }

    if parent_changed {
        reorder_bones_topologically(doc)?;
    }

    if let Some(nn) = new_name {
        rename_bone_shared(doc, bone_name, nn, rename_in_version_constraints)?;
    }
    Ok(())
}

pub fn rename_bone_shared<F>(
    doc: &mut Value,
    old_name: &str,
    new_name: &str,
    rename_in_version_constraints: F,
) -> Result<(), String>
where
    F: FnOnce(&mut Value, &str, &str),
{
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err("Bone name cannot be empty.".to_owned());
    }
    if trimmed == old_name {
        return Ok(());
    }
    {
        let bones = doc
            .get_mut("bones")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| "JSON không có danh sách bones.".to_owned())?;
        if bones
            .iter()
            .any(|b| b.get("name").and_then(Value::as_str) == Some(trimmed))
        {
            return Err(format!("Bone `{trimmed}` already exists."));
        }
        let mut found = false;
        for bone in bones.iter_mut() {
            let Some(obj) = bone.as_object_mut() else {
                continue;
            };
            if obj.get("name").and_then(Value::as_str) == Some(old_name) {
                obj.insert("name".to_owned(), Value::String(trimmed.to_owned()));
                found = true;
            }
            if obj.get("parent").and_then(Value::as_str) == Some(old_name) {
                obj.insert("parent".to_owned(), Value::String(trimmed.to_owned()));
            }
        }
        if !found {
            return Err(format!("Bone `{old_name}` not found."));
        }
    }
    if let Some(slots) = doc.get_mut("slots").and_then(Value::as_array_mut) {
        for slot in slots {
            if let Some(obj) = slot.as_object_mut() {
                if obj.get("bone").and_then(Value::as_str) == Some(old_name) {
                    obj.insert("bone".to_owned(), Value::String(trimmed.to_owned()));
                }
            }
        }
    }
    rename_in_version_constraints(doc, old_name, trimmed);
    if let Some(animations) = doc.get_mut("animations").and_then(Value::as_object_mut) {
        for animation in animations.values_mut() {
            if let Some(bones) = animation.get_mut("bones").and_then(Value::as_object_mut) {
                if let Some(track) = bones.remove(old_name) {
                    bones.insert(trimmed.to_owned(), track);
                }
            }
        }
    }
    Ok(())
}

pub fn rename_string_field_if_eq(
    obj: &mut Map<String, Value>,
    field: &str,
    old_name: &str,
    new_name: &str,
) {
    if obj.get(field).and_then(Value::as_str) == Some(old_name) {
        obj.insert(field.to_owned(), Value::String(new_name.to_owned()));
    }
}

pub fn rename_bone_array(obj: &mut Map<String, Value>, old_name: &str, new_name: &str) {
    if let Some(bone_refs) = obj.get_mut("bones").and_then(Value::as_array_mut) {
        for entry in bone_refs {
            if entry.as_str() == Some(old_name) {
                *entry = Value::String(new_name.to_owned());
            }
        }
    }
}

/// Shared attachment rename across skins, slots, `linkedmesh` references, slot timelines,
/// and version-specific deform/attachment timelines.
pub fn rename_attachment_shared<F>(
    doc: &mut Value,
    skin_name: &str,
    slot_name: &str,
    old_name: &str,
    new_name: &str,
    mut rename_timelines: F,
) -> Result<(), String>
where
    F: FnMut(&mut Value, &str, &str, &str, &str),
{
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err("Attachment name cannot be empty.".to_owned());
    }
    if trimmed == old_name {
        return Ok(());
    }
    {
        let atts_map = find_skin_attachments_mut(doc, skin_name)?;
        let slot_map = atts_map
            .get_mut(slot_name)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| format!("Slot `{slot_name}` not found in skin `{skin_name}`."))?;
        if slot_map.contains_key(trimmed) {
            return Err(format!(
                "Attachment `{trimmed}` already exists in slot `{slot_name}`."
            ));
        }
        let mut att_val = slot_map
            .remove(old_name)
            .ok_or_else(|| format!("Attachment `{old_name}` not found."))?;
        if let Some(obj) = att_val.as_object_mut() {
            if obj.get("path").is_none() {
                let effective_path = effective_attachment_name(old_name, obj);
                obj.insert("path".to_owned(), Value::String(effective_path));
            }
            if obj.contains_key("name") {
                obj.insert("name".to_owned(), Value::String(trimmed.to_owned()));
            }
        }
        slot_map.insert(trimmed.to_owned(), att_val);
    }

    update_linked_meshes_on_rename(doc, skin_name, slot_name, old_name, trimmed);

    if let Some(slots) = doc.get_mut("slots").and_then(Value::as_array_mut) {
        for slot in slots {
            if slot.get("name").and_then(Value::as_str) == Some(slot_name)
                && slot.get("attachment").and_then(Value::as_str) == Some(old_name)
            {
                if let Some(obj) = slot.as_object_mut() {
                    obj.insert("attachment".to_owned(), Value::String(trimmed.to_owned()));
                }
            }
        }
    }
    if let Some(animations) = doc.get_mut("animations").and_then(Value::as_object_mut) {
        for animation in animations.values_mut() {
            if let Some(frames) = animation
                .get_mut("slots")
                .and_then(|s| s.get_mut(slot_name))
                .and_then(|s| s.get_mut("attachment"))
                .and_then(Value::as_array_mut)
            {
                for frame in frames {
                    if frame.get("name").and_then(Value::as_str) == Some(old_name) {
                        if let Some(obj) = frame.as_object_mut() {
                            obj.insert("name".to_owned(), Value::String(trimmed.to_owned()));
                        }
                    }
                }
            }
            rename_timelines(animation, skin_name, slot_name, old_name, trimmed);
        }
    }
    Ok(())
}

/// Shared attachment property update, comparing cleared `"path"` against effective `obj["name"] ?? key`.
#[allow(clippy::too_many_arguments)]
pub fn set_attachment_properties_shared<F>(
    doc: &mut Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    path: Option<&str>,
    clear_path: bool,
    color: Option<&str>,
    clear_color: bool,
    export: Option<bool>,
    new_name: Option<&str>,
    rename_timelines: F,
) -> Result<(), String>
where
    F: FnMut(&mut Value, &str, &str, &str, &str),
{
    let normalized_color = if !clear_color {
        match color {
            Some(c) => Some(normalize_rgba_hex(c)?),
            None => None,
        }
    } else {
        None
    };

    {
        let att = get_json_attachment_mut(doc, skin_name, slot_name, attachment_name)?;
        let obj = att
            .as_object_mut()
            .ok_or_else(|| "Attachment is not a valid object.".to_owned())?;
        let default_region_name = effective_attachment_name(attachment_name, obj);
        if clear_path {
            obj.remove("path");
        } else if let Some(p) = path {
            let trimmed = p.trim();
            if trimmed.is_empty() || trimmed == default_region_name {
                obj.remove("path");
            } else {
                obj.insert("path".to_owned(), Value::String(trimmed.to_owned()));
            }
        }
        if clear_color {
            obj.remove("color");
        } else if let Some(rgba) = normalized_color {
            if rgba == "ffffffff" {
                obj.remove("color");
            } else {
                obj.insert("color".to_owned(), Value::String(rgba));
            }
        }
        if let Some(exp) = export {
            if exp {
                obj.remove("export");
            } else {
                obj.insert("export".to_owned(), Value::Bool(false));
            }
        }
    }

    if let Some(nn) = new_name {
        rename_attachment_shared(
            doc,
            skin_name,
            slot_name,
            attachment_name,
            nn,
            rename_timelines,
        )?;
    }
    Ok(())
}

/// Shared attachment delete with `linkedmesh` dependency guard and timeline pruning.
pub fn delete_attachment_shared<F>(
    doc: &mut Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    prune_timelines: F,
) -> Result<(), String>
where
    F: FnOnce(&mut Value, &str, &str, &str),
{
    let dependents = find_dependent_linked_meshes(doc, skin_name, slot_name, attachment_name);
    if !dependents.is_empty() {
        let names: Vec<String> = dependents
            .into_iter()
            .map(|(sk, sl, ak)| format!("{sk}/{sl}/{ak}"))
            .collect();
        return Err(format!(
            "Cannot delete attachment `{attachment_name}` because it is referenced by linkedmesh: {}.",
            names.join(", ")
        ));
    }

    {
        let atts_map = find_skin_attachments_mut(doc, skin_name)?;
        let slot_map = atts_map
            .get_mut(slot_name)
            .and_then(Value::as_object_mut)
            .ok_or_else(|| format!("Slot `{slot_name}` not found in skin `{skin_name}`."))?;
        if slot_map.remove(attachment_name).is_none() {
            return Err(format!(
                "Attachment `{attachment_name}` not found in slot `{slot_name}`."
            ));
        }
    }

    if let Some(slots) = doc.get_mut("slots").and_then(Value::as_array_mut) {
        for slot in slots {
            if slot.get("name").and_then(Value::as_str) == Some(slot_name)
                && slot.get("attachment").and_then(Value::as_str) == Some(attachment_name)
            {
                if let Some(obj) = slot.as_object_mut() {
                    obj.remove("attachment");
                }
            }
        }
    }
    prune_timelines(doc, skin_name, slot_name, attachment_name);
    Ok(())
}

/// Shared duplicate attachment preserving original visual region via `"path"` and metadata.
pub fn duplicate_attachment_shared(
    doc: &mut Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
) -> Result<String, String> {
    let mut cloned = get_json_attachment(doc, skin_name, slot_name, attachment_name)?.clone();
    let atts_map = find_skin_attachments_mut(doc, skin_name)?;
    let slot_map = atts_map
        .get_mut(slot_name)
        .and_then(Value::as_object_mut)
        .ok_or_else(|| format!("Slot `{slot_name}` not found in skin `{skin_name}`."))?;
    let mut copy_name = format!("{attachment_name}_copy");
    let mut idx = 2;
    while slot_map.contains_key(&copy_name) {
        copy_name = format!("{attachment_name}_copy{idx}");
        idx += 1;
    }
    if let Some(obj) = cloned.as_object_mut() {
        if obj.get("path").is_none() {
            let effective_path = effective_attachment_name(attachment_name, obj);
            obj.insert("path".to_owned(), Value::String(effective_path));
        }
        if obj.contains_key("name") {
            obj.insert("name".to_owned(), Value::String(copy_name.clone()));
        }
    }
    slot_map.insert(copy_name.clone(), cloned);
    Ok(copy_name)
}
