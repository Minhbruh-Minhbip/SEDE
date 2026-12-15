//! Spine `4.3.26` native pipeline operations (bones, unified constraints,
//! attachments, keyframes, world-bezier curves, and lossless 4.3 document mutations).

use super::{
    cleanup_empty_timeline_containers, delete_bone_shared, find_skin_attachments,
    rename_bone_array, rename_bone_shared, rename_string_field_if_eq, set_bone_properties_shared,
};
use crate::codec_v43;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};

fn round_time(time: f32) -> f64 {
    ((time as f64) * 10000.0).round() / 10000.0
}

fn round_val(value: f32) -> f64 {
    ((value as f64) * 10000.0).round() / 10000.0
}

fn round_curve_coord(value: f64) -> f64 {
    (value * 10000.0).round() / 10000.0
}

fn frame_time_of(frame: &Value) -> f64 {
    frame.get("time").and_then(Value::as_f64).unwrap_or(0.0)
}

/// Read `"inherit"` mode (with fallback to `"transform"`) for every bone in a 4.3 document.
pub fn read_bone_transforms(json: &Value) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(bones) = json.get("bones").and_then(Value::as_array) else {
        return map;
    };
    for bone in bones {
        let Some(name) = bone.get("name").and_then(Value::as_str) else {
            continue;
        };
        let mode = bone
            .get("inherit")
            .or_else(|| bone.get("transform"))
            .and_then(Value::as_str)
            .unwrap_or("normal")
            .to_owned();
        map.insert(name.to_owned(), mode);
    }
    map
}

pub fn rename_bone_in_constraints(json: &mut Value, old_name: &str, new_name: &str) {
    if let Some(cons) = json.get_mut("constraints").and_then(Value::as_array_mut) {
        for c in cons {
            let Some(obj) = c.as_object_mut() else {
                continue;
            };
            rename_string_field_if_eq(obj, "bone", old_name, new_name);
            rename_string_field_if_eq(obj, "target", old_name, new_name);
            rename_string_field_if_eq(obj, "source", old_name, new_name);
            rename_bone_array(obj, old_name, new_name);
        }
    }
    super::v38::rename_bone_in_constraints(json, old_name, new_name);
}

pub fn remove_bone_from_constraints(json: &mut Value, name: &str) {
    if let Some(cons) = json.get_mut("constraints").and_then(Value::as_array_mut) {
        cons.retain_mut(|c| {
            let Some(obj) = c.as_object_mut() else {
                return true;
            };
            if obj.get("target").and_then(Value::as_str) == Some(name)
                || obj.get("source").and_then(Value::as_str) == Some(name)
                || obj.get("bone").and_then(Value::as_str) == Some(name)
            {
                return false;
            }
            if let Some(bones) = obj.get_mut("bones").and_then(Value::as_array_mut) {
                bones.retain(|b| b.as_str() != Some(name));
                if bones.is_empty() {
                    return false;
                }
            }
            true
        });
    }
    super::v38::remove_bone_from_constraints(json, name);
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
        "inherit",
        color,
        clear_color,
        parent,
        clear_parent,
        new_name,
        rename_bone_in_constraints,
    )
}

/// Rename deform timelines across BOTH 4.3 `animations.*.attachments[skin][slot]` and legacy `deform`.
pub fn rename_deform_timelines(
    animation: &mut Value,
    skin_name: &str,
    slot_name: &str,
    old_name: &str,
    new_name: &str,
) {
    super::v38::rename_deform_timelines(animation, skin_name, slot_name, old_name, new_name);
    let Some(slot_atts) = animation
        .get_mut("attachments")
        .and_then(|a| a.get_mut(skin_name))
        .and_then(|s| s.get_mut(slot_name))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    if let Some(entry) = slot_atts.remove(old_name) {
        slot_atts.insert(new_name.to_owned(), entry);
    }
}

/// Prune deform timelines across BOTH 4.3 `animations.*.attachments[skin][slot]` and legacy `deform`.
pub fn prune_deform_timelines_for_attachment(
    json: &mut Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
) {
    super::v38::prune_deform_timelines_for_attachment(json, skin_name, slot_name, attachment_name);
    let Some(animations) = json.get_mut("animations").and_then(Value::as_object_mut) else {
        return;
    };
    let path = [
        "attachments".to_owned(),
        skin_name.to_owned(),
        slot_name.to_owned(),
        attachment_name.to_owned(),
    ];
    for anim in animations.values_mut() {
        let mut removed = false;
        if let Some(att_obj) = anim
            .get_mut("attachments")
            .and_then(|a| a.get_mut(skin_name))
            .and_then(|s| s.get_mut(slot_name))
            .and_then(|sl| sl.get_mut(attachment_name))
            .and_then(Value::as_object_mut)
        {
            if att_obj.remove("deform").is_some() {
                removed = true;
            }
            if att_obj.is_empty() {
                if let Some(slot_map) = anim
                    .get_mut("attachments")
                    .and_then(|a| a.get_mut(skin_name))
                    .and_then(|s| s.get_mut(slot_name))
                    .and_then(Value::as_object_mut)
                {
                    slot_map.remove(attachment_name);
                }
            }
        }
        if removed {
            cleanup_empty_timeline_containers(anim, &path[..3]);
            if anim
                .get("attachments")
                .and_then(Value::as_object)
                .is_some_and(Map::is_empty)
            {
                if let Some(anim_obj) = anim.as_object_mut() {
                    anim_obj.remove("attachments");
                }
            }
        }
    }
}

/// Edit a constraint field in a native 4.3 `"constraints"` array (accepting both 4.3 names and 3.8 UI aliases).
pub fn set_constraint(
    json: &mut Value,
    kind: &str,
    name: &str,
    property: &str,
    parsed_value: Value,
) -> Result<(), String> {
    let cons = json
        .get_mut("constraints")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "JSON 4.3 không có danh sách `constraints`.".to_owned())?;
    let item = cons
        .iter_mut()
        .find(|c| {
            c.get("name").and_then(Value::as_str) == Some(name)
                && c.get("type").and_then(Value::as_str) == Some(kind)
        })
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
                obj.insert("source".to_owned(), parsed_value);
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
            "mixX" | "mixY" | "mixScaleX" | "mixScaleY" | "mixShearY" | "offsetRotation"
            | "offsetX" | "offsetY" | "offsetScaleX" | "offsetScaleY" | "offsetShearY"
            | "relative" | "local" => {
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
            "target" | "position" | "spacing" | "positionMode" | "spacingMode" | "rotateMode"
            | "offsetRotation" | "mixX" | "mixY" => {
                obj.insert(property.to_owned(), parsed_value);
            }
            _ => {
                return Err(format!(
                    "Thuộc tính `{property}` không hợp lệ cho constraint {kind}."
                ));
            }
        },
        _ => return Err(format!("Loại constraint không hỗ trợ: {kind}")),
    }
    Ok(())
}

fn has_path_attachment(json: &Value, slot_name: &str) -> bool {
    let mut found = false;
    super::visit_all_attachments(json, |_skin, sl, _ak, obj| {
        if sl == slot_name && obj.get("type").and_then(Value::as_str) == Some("path") {
            found = true;
        }
    });
    found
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

    if let Some(existing) = json.get("constraints").and_then(Value::as_array) {
        if existing
            .iter()
            .any(|item| item.get("name").and_then(Value::as_str) == Some(name))
        {
            return Err(format!("Constraint `{name}` đã tồn tại."));
        }
    }

    let entry = match kind {
        "ik" => json!({
            "type": "ik",
            "name": name.trim(),
            "bones": [bone],
            "target": target,
            "mix": 1.0,
            "bendPositive": true
        }),
        "transform" => json!({
            "type": "transform",
            "name": name.trim(),
            "bones": [bone],
            "source": target,
            "mixRotate": 1.0,
            "mixX": 1.0,
            "mixY": 1.0,
            "mixScaleX": 1.0,
            "mixScaleY": 1.0,
            "mixShearY": 1.0
        }),
        "path" => json!({
            "type": "path",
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
        _ => return Err(format!("Loại constraint không hỗ trợ: {kind}")),
    };

    let root = json
        .as_object_mut()
        .ok_or_else(|| "Root JSON không phải object.".to_owned())?;
    let cons = root
        .entry("constraints".to_owned())
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| "Mục `constraints` trong JSON không phải array.".to_owned())?;
    cons.push(entry);
    Ok(())
}

pub fn delete_constraint(json: &mut Value, kind: &str, name: &str) -> Result<(), String> {
    let cons = json
        .get_mut("constraints")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| format!("JSON không có danh sách constraint `{kind}`."))?;
    let len_before = cons.len();
    cons.retain(|item| {
        !(item.get("name").and_then(Value::as_str) == Some(name)
            && item.get("type").and_then(Value::as_str) == Some(kind))
    });
    if cons.len() == len_before {
        return Err(format!("Không tìm thấy constraint `{name}`."));
    }
    Ok(())
}

/// Map UI timeline paths (normalized 3.8 layout) to native 4.3 timeline paths inside an animation object.
/// E.g. `["deform", skin, slot, att]` -> `["attachments", skin, slot, att, "deform"]`.
fn resolve_43_timeline_path(anim: &Value, path: &[String]) -> Option<Vec<String>> {
    if path.is_empty() {
        return None;
    }
    // Direct hit first (works for bones, slots, ik, transform, path, events, drawOrder, native attachments)
    let mut node = anim;
    let mut ok = true;
    for seg in path {
        if let Some(next) = node.get(seg) {
            node = next;
        } else {
            ok = false;
            break;
        }
    }
    if ok && node.is_array() {
        return Some(path.to_vec());
    }
    // Map `["deform", skin, slot, att]` -> `["attachments", skin, slot, att, "deform"]`
    if path.len() == 4 && path[0] == "deform" {
        let mapped = vec![
            "attachments".to_owned(),
            path[1].clone(),
            path[2].clone(),
            path[3].clone(),
            "deform".to_owned(),
        ];
        let mut cur = anim;
        for seg in &mapped {
            cur = cur.get(seg)?;
        }
        if cur.is_array() {
            return Some(mapped);
        }
    }
    None
}

fn timeline_dims_and_vals(prop: &str, kf: &Value) -> Vec<f64> {
    match prop {
        "rotate" => vec![kf
            .get("value")
            .or_else(|| kf.get("angle"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0)],
        "translate" | "shear" => vec![
            kf.get("x").and_then(Value::as_f64).unwrap_or(0.0),
            kf.get("y").and_then(Value::as_f64).unwrap_or(0.0),
        ],
        "scale" => vec![
            kf.get("x").and_then(Value::as_f64).unwrap_or(1.0),
            kf.get("y").and_then(Value::as_f64).unwrap_or(1.0),
        ],
        "translatex" | "translatey" | "shearx" | "sheary" => {
            vec![kf.get("value").and_then(Value::as_f64).unwrap_or(0.0)]
        }
        "scalex" | "scaley" => vec![kf.get("value").and_then(Value::as_f64).unwrap_or(1.0)],
        _ => vec![0.0],
    }
}

#[allow(clippy::too_many_arguments)]
pub fn write_43_curve_to_frame(
    frames: &mut [Value],
    frame_index: usize,
    prop: &str,
    curve_type: &str,
    c1: Option<f64>,
    c2: Option<f64>,
    c3: Option<f64>,
    c4: Option<f64>,
) -> Result<(), String> {
    if frame_index + 1 >= frames.len() {
        return Ok(());
    }
    let t0 = frame_time_of(&frames[frame_index]);
    let t1 = frame_time_of(&frames[frame_index + 1]);
    let v0 = timeline_dims_and_vals(prop, &frames[frame_index]);
    let v1 = timeline_dims_and_vals(prop, &frames[frame_index + 1]);
    let obj = frames[frame_index]
        .as_object_mut()
        .ok_or_else(|| "Keyframe không phải object hợp lệ.".to_owned())?;
    obj.remove("curve");
    obj.remove("c2");
    obj.remove("c3");
    obj.remove("c4");
    match curve_type.trim().to_ascii_lowercase().as_str() {
        "linear" | "" => Ok(()),
        "stepped" => {
            obj.insert("curve".to_owned(), json!("stepped"));
            Ok(())
        }
        "bezier" => {
            let x1 = c1.unwrap_or(0.25);
            let y1 = c2.unwrap_or(0.0);
            let x2 = c3.unwrap_or(0.75);
            let y2 = c4.unwrap_or(1.0);
            if ![x1, y1, x2, y2].into_iter().all(f64::is_finite) {
                return Err("Thông số Bezier phải là số hữu hạn.".to_owned());
            }
            let norm = json!([
                round_curve_coord(x1.clamp(0.0, 1.0)),
                round_curve_coord(y1.clamp(-10.0, 10.0)),
                round_curve_coord(x2.clamp(0.0, 1.0)),
                round_curve_coord(y2.clamp(-10.0, 10.0)),
            ]);
            if let Some(world_curve) = codec_v43::curve_38_to_world(Some(&norm), t0, t1, &v0, &v1) {
                obj.insert("curve".to_owned(), world_curve);
            }
            Ok(())
        }
        other => Err(format!("Loại curve không hợp lệ: `{other}`.")),
    }
}

pub fn set_keyframes_curve(
    json: &mut Value,
    animation: &str,
    items: &[crate::app_backend::KeyframeCurveSpec],
) -> Result<(), String> {
    let item_count = items.len();
    for item in items {
        if item.path.is_empty() {
            return Err("Thiếu đường dẫn timeline để cập nhật curve.".to_owned());
        }
        let anim = json
            .get_mut("animations")
            .and_then(|a| a.get_mut(animation))
            .ok_or_else(|| format!("Không tìm thấy animation `{animation}`."))?;
        let Some(real_path) = resolve_43_timeline_path(anim, &item.path) else {
            return Err(format!(
                "Không tìm thấy timeline `{}`.",
                item.path.join(" / ")
            ));
        };
        let mut node = &mut *anim;
        for segment in &real_path {
            node = node
                .get_mut(segment)
                .ok_or_else(|| format!("Không tìm thấy timeline `{}`.", item.path.join(" / ")))?;
        }
        let frames = node.as_array_mut().ok_or_else(|| {
            format!(
                "Timeline `{}` không phải mảng keyframe.",
                item.path.join(" / ")
            )
        })?;
        if item.frame_index >= frames.len() {
            return Err(format!(
                "Keyframe index {} không tồn tại.",
                item.frame_index
            ));
        }
        if item.frame_index + 1 >= frames.len() {
            if item_count == 1 {
                return Err(
                    "Keyframe cuối cùng không có đoạn chuyển tiếp phía sau để chỉnh curve."
                        .to_owned(),
                );
            }
            continue;
        }
        let prop = real_path.last().map(String::as_str).unwrap_or("");
        write_43_curve_to_frame(
            frames,
            item.frame_index,
            prop,
            &item.curve_type,
            item.c1,
            item.c2,
            item.c3,
            item.c4,
        )?;
    }
    Ok(())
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
    if !matches!(
        property,
        "rotate"
            | "translate"
            | "scale"
            | "shear"
            | "translatex"
            | "translatey"
            | "scalex"
            | "scaley"
            | "shearx"
            | "sheary"
    ) {
        return Err(format!("Thuộc tính timeline bone không hỗ trợ: {property}"));
    }
    if !time.is_finite() || time < 0.0 {
        return Err("Thời gian keyframe không hợp lệ.".to_owned());
    }
    let anim = json
        .get_mut("animations")
        .and_then(|animations| animations.get_mut(animation))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| format!("Không tìm thấy animation `{animation}`."))?;
    let bones_map = anim
        .entry("bones".to_owned())
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| "Mục `bones` trong animation không phải object.".to_owned())?;
    let bone_map = bones_map
        .entry(bone.to_owned())
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(|| format!("Timeline của bone `{bone}` không phải object."))?;
    let frames = bone_map
        .entry(property.to_owned())
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or_else(|| format!("Timeline `{property}` của bone `{bone}` không phải array."))?;

    let target_time = round_time(time);
    let mut fields: Vec<(&'static str, f64)> = Vec::new();
    match property {
        "rotate" => {
            let val = angle.ok_or_else(|| "Thiếu giá trị góc xoay.".to_owned())?;
            if !val.is_finite() {
                return Err("Góc xoay phải là số hữu hạn.".to_owned());
            }
            fields.push(("value", round_val(val)));
        }
        "translatex" | "scalex" | "shearx" => {
            let val = x
                .or(angle)
                .ok_or_else(|| "Thiếu giá trị trục X.".to_owned())?;
            if !val.is_finite() {
                return Err("Giá trị trục X phải là số hữu hạn.".to_owned());
            }
            fields.push(("value", round_val(val)));
        }
        "translatey" | "scaley" | "sheary" => {
            let val = y
                .or(angle)
                .ok_or_else(|| "Thiếu giá trị trục Y.".to_owned())?;
            if !val.is_finite() {
                return Err("Giá trị trục Y phải là số hữu hạn.".to_owned());
            }
            fields.push(("value", round_val(val)));
        }
        "translate" | "scale" | "shear" => {
            let xv = x.ok_or_else(|| "Thiếu giá trị X.".to_owned())?;
            let yv = y.ok_or_else(|| "Thiếu giá trị Y.".to_owned())?;
            if !xv.is_finite() || !yv.is_finite() {
                return Err("Giá trị X/Y phải là số hữu hạn.".to_owned());
            }
            fields.push(("x", round_val(xv)));
            fields.push(("y", round_val(yv)));
        }
        _ => {}
    }

    let inserted_idx = if let Some((idx, existing)) = frames
        .iter_mut()
        .enumerate()
        .find(|(_, frame)| (frame_time_of(frame) - target_time).abs() <= 0.0005)
    {
        let obj = existing
            .as_object_mut()
            .ok_or_else(|| "Keyframe không phải object hợp lệ.".to_owned())?;
        obj.remove("angle");
        obj.insert("time".to_owned(), Value::from(target_time));
        for (k, v) in fields {
            obj.insert(k.to_owned(), Value::from(v));
        }
        idx
    } else {
        let mut obj = Map::new();
        obj.insert("time".to_owned(), Value::from(target_time));
        for (k, v) in fields {
            obj.insert(k.to_owned(), Value::from(v));
        }
        frames.push(Value::Object(obj));
        frames.sort_by(|a, b| {
            frame_time_of(a)
                .partial_cmp(&frame_time_of(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        frames
            .iter()
            .position(|frame| (frame_time_of(frame) - target_time).abs() <= 0.0005)
            .unwrap_or(frames.len().saturating_sub(1))
    };

    if let Some(dc) = default_curve {
        if inserted_idx + 1 < frames.len() {
            write_43_curve_to_frame(
                frames,
                inserted_idx,
                property,
                &dc.curve_type,
                dc.c1,
                dc.c2,
                dc.c3,
                dc.c4,
            )?;
        }
    }
    Ok(())
}

pub fn delete_keyframes(
    json: &mut Value,
    animation: &str,
    items: &[crate::app_backend::KeyframeDeleteSpec],
) -> Result<(), String> {
    if items.is_empty() {
        return Err("Chưa chọn keyframe để xóa.".to_owned());
    }
    let anim = json
        .get_mut("animations")
        .and_then(|animations| animations.get_mut(animation))
        .ok_or_else(|| format!("Không tìm thấy animation `{animation}`."))?;

    let mut by_path: BTreeMap<Vec<String>, Vec<usize>> = BTreeMap::new();
    for item in items {
        if item.path.is_empty() {
            return Err("Đường dẫn timeline không hợp lệ.".to_owned());
        }
        let real_path = resolve_43_timeline_path(anim, &item.path)
            .ok_or_else(|| format!("Không tìm thấy timeline path `{}`.", item.path.join(" / ")))?;
        by_path.entry(real_path).or_default().push(item.frame_index);
    }

    for (path, mut indices) in by_path {
        indices.sort_unstable_by(|a, b| b.cmp(a));
        indices.dedup();
        {
            let mut node = &mut *anim;
            for segment in &path {
                node = node.get_mut(segment).ok_or_else(|| {
                    format!("Không tìm thấy timeline path `{}`.", path.join(" / "))
                })?;
            }
            let frames = node
                .as_array_mut()
                .ok_or_else(|| "Timeline không phải danh sách keyframe hợp lệ.".to_owned())?;
            for &frame_index in &indices {
                if frame_index >= frames.len() {
                    return Err(format!("Keyframe index {frame_index} không tồn tại."));
                }
            }
            for frame_index in indices {
                frames.remove(frame_index);
            }
            if !frames.is_empty() {
                continue;
            }
        }
        // If emptied, remove empty timeline key cleanly
        if let Some((last, prefix)) = path.split_last() {
            let mut parent = &mut *anim;
            for segment in prefix {
                parent = parent
                    .get_mut(segment)
                    .expect("validated timeline parent path");
            }
            if let Some(obj) = parent.as_object_mut() {
                obj.remove(last);
            }
            cleanup_empty_timeline_containers(anim, prefix);
        }
    }
    Ok(())
}

pub fn move_keyframes(
    json: &mut Value,
    animation: &str,
    moves: &[crate::app_backend::KeyframeMoveSpec],
) -> Result<Vec<crate::app_backend::MovedKeyframeRef>, String> {
    if moves.is_empty() {
        return Err("Không có keyframe nào để di chuyển.".to_owned());
    }
    let anim = json
        .get_mut("animations")
        .and_then(|animations| animations.get_mut(animation))
        .ok_or_else(|| format!("Không tìm thấy animation `{animation}`."))?;

    let mut by_path: BTreeMap<(Vec<String>, Vec<String>), BTreeMap<usize, f64>> = BTreeMap::new();
    for m in moves {
        if m.path.is_empty() {
            return Err("Đường dẫn timeline không hợp lệ.".to_owned());
        }
        if !m.new_time.is_finite() || m.new_time < 0.0 {
            return Err("Thời gian keyframe phải >= 0 và hữu hạn.".to_owned());
        }
        let real_path = resolve_43_timeline_path(anim, &m.path)
            .ok_or_else(|| format!("Không tìm thấy timeline path `{}`.", m.path.join(" / ")))?;
        by_path
            .entry((m.path.clone(), real_path))
            .or_default()
            .insert(m.frame_index, round_time(m.new_time));
    }

    let mut result = Vec::new();
    for ((ui_path, real_path), index_map) in by_path {
        let mut node = &mut *anim;
        for segment in &real_path {
            node = node.get_mut(segment).ok_or_else(|| {
                format!("Không tìm thấy timeline path `{}`.", ui_path.join(" / "))
            })?;
        }
        let frames = node
            .as_array_mut()
            .ok_or_else(|| "Timeline không phải danh sách keyframe hợp lệ.".to_owned())?;
        for &idx in index_map.keys() {
            if idx >= frames.len() {
                return Err(format!("Keyframe index {idx} không tồn tại."));
            }
        }
        let mut extracted: Vec<(usize, f64, Value)> = Vec::with_capacity(index_map.len());
        for (&idx, &target_time) in index_map.iter().rev() {
            let mut obj_val = frames.remove(idx);
            let obj = obj_val
                .as_object_mut()
                .ok_or_else(|| "Keyframe is not a valid object.".to_owned())?;
            obj.insert("time".to_owned(), Value::from(target_time));
            extracted.push((idx, target_time, obj_val));
        }
        extracted.reverse();

        let mut target_times: Vec<f64> = Vec::new();
        for (_, target_time, moved_val) in extracted {
            frames.retain(|frame| (frame_time_of(frame) - target_time).abs() > 0.0005);
            let insert_pos = frames
                .iter()
                .position(|frame| frame_time_of(frame) > target_time)
                .unwrap_or(frames.len());
            frames.insert(insert_pos, moved_val);
            if !target_times
                .iter()
                .any(|t: &f64| (*t - target_time).abs() <= 0.0005)
            {
                target_times.push(target_time);
            }
        }

        for target_time in target_times {
            if let Some(final_idx) = frames
                .iter()
                .position(|frame| (frame_time_of(frame) - target_time).abs() <= 0.0005)
            {
                result.push(crate::app_backend::MovedKeyframeRef {
                    path: ui_path.clone(),
                    time: target_time as f32,
                    frame_index: final_idx,
                });
            }
        }
    }
    Ok(result)
}

pub fn set_keyframe(
    json: &mut Value,
    animation: &str,
    path: &[String],
    frame_index: usize,
    property: &str,
    parsed_value: Value,
) -> Result<(), String> {
    if property.is_empty() || path.is_empty() {
        return Err("Hãy chọn timeline và thuộc tính keyframe.".to_owned());
    }
    let anim = json
        .get_mut("animations")
        .and_then(|a| a.get_mut(animation))
        .ok_or_else(|| format!("Không tìm thấy animation `{animation}`."))?;
    let real_path = resolve_43_timeline_path(anim, path)
        .ok_or_else(|| format!("Không tìm thấy timeline path `{}`.", path.join(" / ")))?;
    let mut node = &mut *anim;
    for segment in &real_path {
        node = node
            .get_mut(segment)
            .ok_or_else(|| format!("Không tìm thấy timeline path `{}`.", path.join(" / ")))?;
    }
    let frame = node
        .as_array_mut()
        .and_then(|frames| frames.get_mut(frame_index))
        .ok_or_else(|| format!("Keyframe index {frame_index} không tồn tại."))?;
    let obj = frame
        .as_object_mut()
        .ok_or_else(|| "Keyframe không phải object hợp lệ.".to_owned())?;
    let is_rotate = real_path.last().map(String::as_str) == Some("rotate");
    let target_key = if is_rotate && property == "angle" && !obj.contains_key("angle") {
        "value"
    } else {
        property
    };
    obj.insert(target_key.to_owned(), parsed_value);
    Ok(())
}

/// Ensure a lookup check works cleanly against 4.3 skins as well.
pub fn has_skin(json: &Value, skin_name: &str) -> bool {
    find_skin_attachments(json, skin_name).is_ok()
}
