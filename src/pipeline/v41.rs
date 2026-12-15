//! Spine `4.1.x` native pipeline operations (bones, 4.1 constraints, skin bone/constraint refs,
//! attachments, keyframes, and world-bezier curves).

use super::{
    delete_bone_shared, rename_bone_shared, set_bone_properties_shared, visit_all_attachments,
};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Read `"transform"` inherit mode for every bone in a Spine 4.1 document.
pub fn read_bone_transforms(json: &Value) -> HashMap<String, String> {
    super::v38::read_bone_transforms(json)
}

pub fn rename_bone_in_constraints(json: &mut Value, old_name: &str, new_name: &str) {
    super::v38::rename_bone_in_constraints(json, old_name, new_name);
    if let Some(skins) = json.get_mut("skins").and_then(Value::as_array_mut) {
        for skin in skins {
            if let Some(bones) = skin.get_mut("bones").and_then(Value::as_array_mut) {
                for entry in bones {
                    if entry.as_str() == Some(old_name) {
                        *entry = Value::String(new_name.to_owned());
                    }
                }
            }
        }
    }
}

fn prune_constraint_refs(json: &mut Value, kind: &str, removed_names: &[String]) {
    if removed_names.is_empty() {
        return;
    }
    if let Some(skins) = json.get_mut("skins").and_then(Value::as_array_mut) {
        for skin in skins {
            if let Some(arr) = skin.get_mut(kind).and_then(Value::as_array_mut) {
                arr.retain(|v| {
                    !v.as_str()
                        .is_some_and(|s| removed_names.iter().any(|r| r == s))
                });
            }
        }
    }
    if let Some(animations) = json.get_mut("animations").and_then(Value::as_object_mut) {
        for anim in animations.values_mut() {
            if let Some(map) = anim.get_mut(kind).and_then(Value::as_object_mut) {
                for name in removed_names {
                    map.remove(name);
                }
            }
        }
    }
}

pub fn remove_bone_from_constraints(json: &mut Value, name: &str) {
    let mut removed: Vec<(&'static str, Vec<String>)> = Vec::new();
    for kind in ["ik", "transform", "path"] {
        let mut kind_removed = Vec::new();
        if let Some(items) = json.get_mut(kind).and_then(Value::as_array_mut) {
            items.retain_mut(|constraint| {
                let cname = constraint
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if constraint.get("target").and_then(Value::as_str) == Some(name) {
                    if let Some(n) = cname {
                        kind_removed.push(n);
                    }
                    return false;
                }
                if let Some(bones) = constraint.get_mut("bones").and_then(Value::as_array_mut) {
                    bones.retain(|bone| bone.as_str() != Some(name));
                    if bones.is_empty() {
                        if let Some(n) = cname {
                            kind_removed.push(n);
                        }
                        return false;
                    }
                }
                true
            });
        }
        if !kind_removed.is_empty() {
            removed.push((kind, kind_removed));
        }
    }
    if let Some(skins) = json.get_mut("skins").and_then(Value::as_array_mut) {
        for skin in skins {
            if let Some(bones) = skin.get_mut("bones").and_then(Value::as_array_mut) {
                bones.retain(|b| b.as_str() != Some(name));
            }
        }
    }
    for (kind, names) in removed {
        prune_constraint_refs(json, kind, &names);
    }
}

pub fn delete_bone(json: &mut Value, name: &str) -> Result<(), String> {
    delete_bone_shared(json, name, remove_bone_from_constraints)
}

pub fn rename_bone(json: &mut Value, old_name: &str, new_name: &str) -> Result<(), String> {
    rename_bone_shared(json, old_name, new_name, rename_bone_in_constraints)
}

#[allow(clippy::too_many_arguments)]
pub fn set_bone_properties(
    json: &mut Value,
    bone_name: &str,
    transform_mode: Option<&str>,
    color: Option<&str>,
    clear_color: bool,
    parent: Option<&str>,
    clear_parent: bool,
    new_name: Option<&str>,
) -> Result<(), String> {
    set_bone_properties_shared(
        json,
        bone_name,
        transform_mode,
        "transform",
        color,
        clear_color,
        parent,
        clear_parent,
        new_name,
        rename_bone_in_constraints,
    )
}

pub fn rename_deform_timelines(
    animation: &mut Value,
    skin_name: &str,
    slot_name: &str,
    old_name: &str,
    new_name: &str,
) {
    super::v43::rename_deform_timelines(animation, skin_name, slot_name, old_name, new_name);
}

pub fn prune_deform_timelines_for_attachment(
    json: &mut Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
) {
    super::v43::prune_deform_timelines_for_attachment(json, skin_name, slot_name, attachment_name);
}

fn has_path_attachment(json: &Value, slot_name: &str) -> bool {
    let mut found = false;
    visit_all_attachments(json, |_skin, sl, _ak, obj| {
        if sl == slot_name && obj.get("type").and_then(Value::as_str) == Some("path") {
            found = true;
        }
    });
    found
}

/// Edit a constraint field in Spine 4.1 top-level `ik` / `transform` / `path` arrays
/// (accepting both native 4.1 names and 3.8 UI aliases).
pub fn set_constraint(
    json: &mut Value,
    kind: &str,
    name: &str,
    property: &str,
    parsed_value: Value,
) -> Result<(), String> {
    if !matches!(kind, "ik" | "transform" | "path") {
        return Err(format!("Loại constraint không hỗ trợ: {kind}"));
    }
    let items = json
        .get_mut(kind)
        .and_then(Value::as_array_mut)
        .ok_or_else(|| format!("JSON 4.1 không có danh sách constraint `{kind}`."))?;
    let item = items
        .iter_mut()
        .find(|c| c.get("name").and_then(Value::as_str) == Some(name))
        .ok_or_else(|| format!("Không tìm thấy constraint `{name}` ({kind})."))?;
    let obj = item
        .as_object_mut()
        .ok_or_else(|| format!("Constraint `{name}` không hợp lệ."))?;

    match kind {
        "ik" => {
            if !matches!(
                property,
                "target" | "mix" | "softness" | "bendPositive" | "compress" | "stretch" | "uniform"
            ) {
                return Err(format!(
                    "Thuộc tính `{property}` không hợp lệ cho constraint {kind}."
                ));
            }
            obj.insert(property.to_owned(), parsed_value);
        }
        "transform" => match property {
            "target" | "source" => {
                obj.insert("target".to_owned(), parsed_value);
            }
            "rotateMix" | "mixRotate" => {
                obj.insert("mixRotate".to_owned(), parsed_value);
            }
            "translateMix" => {
                obj.insert("mixX".to_owned(), parsed_value.clone());
                obj.insert("mixY".to_owned(), parsed_value);
            }
            "scaleMix" => {
                obj.insert("mixScaleX".to_owned(), parsed_value.clone());
                obj.insert("mixScaleY".to_owned(), parsed_value);
            }
            "shearMix" => {
                obj.insert("mixShearY".to_owned(), parsed_value);
            }
            "offsetRotation" | "rotation" => {
                obj.insert("rotation".to_owned(), parsed_value);
            }
            "offsetX" | "x" => {
                obj.insert("x".to_owned(), parsed_value);
            }
            "offsetY" | "y" => {
                obj.insert("y".to_owned(), parsed_value);
            }
            "offsetScaleX" | "scaleX" => {
                obj.insert("scaleX".to_owned(), parsed_value);
            }
            "offsetScaleY" | "scaleY" => {
                obj.insert("scaleY".to_owned(), parsed_value);
            }
            "offsetShearY" | "shearY" => {
                obj.insert("shearY".to_owned(), parsed_value);
            }
            "mixX" | "mixY" | "mixScaleX" | "mixScaleY" | "mixShearY" | "relative" | "local" => {
                obj.insert(property.to_owned(), parsed_value);
            }
            _ => {
                return Err(format!(
                    "Thuộc tính `{property}` không hợp lệ cho constraint {kind}."
                ));
            }
        },
        "path" => match property {
            "rotateMix" | "mixRotate" => {
                obj.insert("mixRotate".to_owned(), parsed_value);
            }
            "translateMix" => {
                obj.insert("mixX".to_owned(), parsed_value.clone());
                obj.insert("mixY".to_owned(), parsed_value);
            }
            "offsetRotation" | "rotation" => {
                obj.insert("rotation".to_owned(), parsed_value);
            }
            "target" | "position" | "spacing" | "positionMode" | "spacingMode" | "rotateMode"
            | "mixX" | "mixY" => {
                obj.insert(property.to_owned(), parsed_value);
            }
            _ => {
                return Err(format!(
                    "Thuộc tính `{property}` không hợp lệ cho constraint {kind}."
                ));
            }
        },
        _ => unreachable!(),
    }
    Ok(())
}

pub fn create_constraint(
    json: &mut Value,
    kind: &str,
    name: &str,
    bone: &str,
    target: &str,
) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Tên constraint không được để trống.".to_owned());
    }
    if !matches!(kind, "ik" | "transform" | "path") {
        return Err(format!("Loại constraint không hỗ trợ: {kind}"));
    }
    let bones = json
        .get("bones")
        .and_then(Value::as_array)
        .ok_or_else(|| "JSON không có danh sách bones.".to_owned())?;
    if !bones
        .iter()
        .any(|item| item.get("name").and_then(Value::as_str) == Some(bone))
    {
        return Err(format!("Không tìm thấy bone `{bone}`."));
    }
    if kind == "path" {
        let slot_exists = json
            .get("slots")
            .and_then(Value::as_array)
            .is_some_and(|slots| {
                slots
                    .iter()
                    .any(|slot| slot.get("name").and_then(Value::as_str) == Some(target))
            });
        if !slot_exists || !has_path_attachment(json, target) {
            return Err(format!(
                "Path constraint cần target là slot có path attachment: `{target}`."
            ));
        }
    } else if !bones
        .iter()
        .any(|item| item.get("name").and_then(Value::as_str) == Some(target))
    {
        return Err(format!("Không tìm thấy target bone `{target}`."));
    }

    if let Some(existing) = json.get(kind).and_then(Value::as_array) {
        if existing
            .iter()
            .any(|item| item.get("name").and_then(Value::as_str) == Some(name.trim()))
        {
            return Err(format!("Constraint `{}` đã tồn tại.", name.trim()));
        }
    }

    let entry = match kind {
        "ik" => json!({
            "name": name.trim(),
            "bones": [bone],
            "target": target,
            "mix": 1.0,
            "bendPositive": true
        }),
        "transform" => json!({
            "name": name.trim(),
            "bones": [bone],
            "target": target,
            "mixRotate": 1.0,
            "mixX": 1.0,
            "mixY": 1.0,
            "mixScaleX": 1.0,
            "mixScaleY": 1.0,
            "mixShearY": 1.0
        }),
        "path" => json!({
            "name": name.trim(),
            "bones": [bone],
            "target": target,
            "positionMode": "percent",
            "spacingMode": "length",
            "rotateMode": "tangent",
            "mixRotate": 1.0,
            "mixX": 1.0,
            "mixY": 1.0
        }),
        _ => unreachable!(),
    };

    let root = json
        .as_object_mut()
        .ok_or_else(|| "Root JSON không phải object.".to_owned())?;
    let arr = root
        .entry(kind.to_owned())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| format!("Mục `{kind}` trong JSON không phải array."))?;
    arr.push(entry);
    Ok(())
}

pub fn delete_constraint(json: &mut Value, kind: &str, name: &str) -> Result<(), String> {
    if !matches!(kind, "ik" | "transform" | "path") {
        return Err(format!("Loại constraint không hỗ trợ: {kind}"));
    }
    let items = json
        .get_mut(kind)
        .and_then(Value::as_array_mut)
        .ok_or_else(|| format!("JSON không có danh sách constraint `{kind}`."))?;
    let len_before = items.len();
    items.retain(|item| item.get("name").and_then(Value::as_str) != Some(name));
    if items.len() == len_before {
        return Err(format!("Không tìm thấy constraint `{name}`."));
    }
    prune_constraint_refs(json, kind, &[name.to_owned()]);
    Ok(())
}

pub fn set_keyframes_curve(
    json: &mut Value,
    animation: &str,
    items: &[crate::app_backend::KeyframeCurveSpec],
) -> Result<(), String> {
    super::v43::set_keyframes_curve(json, animation, items)
}

#[allow(clippy::too_many_arguments)]
pub fn upsert_bone_keyframe_with_curve(
    json: &mut Value,
    animation: &str,
    bone: &str,
    property: &str,
    time: f32,
    angle: Option<f32>,
    x: Option<f32>,
    y: Option<f32>,
    default_curve: Option<&crate::app_backend::DefaultKeyframeCurveSpec>,
) -> Result<(), String> {
    super::v43::upsert_bone_keyframe_with_curve(
        json,
        animation,
        bone,
        property,
        time,
        angle,
        x,
        y,
        default_curve,
    )
}

pub fn delete_keyframes(
    json: &mut Value,
    animation: &str,
    items: &[crate::app_backend::KeyframeDeleteSpec],
) -> Result<(), String> {
    super::v43::delete_keyframes(json, animation, items)
}

pub fn move_keyframes(
    json: &mut Value,
    animation: &str,
    moves: &[crate::app_backend::KeyframeMoveSpec],
) -> Result<Vec<crate::app_backend::MovedKeyframeRef>, String> {
    super::v43::move_keyframes(json, animation, moves)
}

pub fn set_keyframe(
    json: &mut Value,
    animation: &str,
    path: &[String],
    frame_index: usize,
    property: &str,
    parsed_value: Value,
) -> Result<(), String> {
    super::v43::set_keyframe(json, animation, path, frame_index, property, parsed_value)
}
