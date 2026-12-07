//! Spine `3.8.75` native pipeline operations (bones, constraints, attachments, animations).

use super::{
    cleanup_empty_timeline_containers, delete_bone_shared, rename_bone_array, rename_bone_shared,
    rename_string_field_if_eq, set_bone_properties_shared,
};
use serde_json::{Map, Value};
use std::collections::HashMap;

/// Read `"transform"` inherit mode for every bone in a 3.8 document.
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
            .get("transform")
            .and_then(Value::as_str)
            .unwrap_or("normal")
            .to_owned();
        map.insert(name.to_owned(), mode);
    }
    map
}

pub fn rename_bone_in_constraints(json: &mut Value, old_name: &str, new_name: &str) {
    for kind in ["ik", "transform", "path"] {
        let Some(items) = json.get_mut(kind).and_then(Value::as_array_mut) else {
            continue;
        };
        for item in items {
            let Some(obj) = item.as_object_mut() else {
                continue;
            };
            rename_string_field_if_eq(obj, "target", old_name, new_name);
            rename_bone_array(obj, old_name, new_name);
        }
    }
}

pub fn remove_bone_from_constraints(json: &mut Value, name: &str) {
    for kind in ["ik", "transform", "path"] {
        if let Some(items) = json.get_mut(kind).and_then(Value::as_array_mut) {
            items.retain_mut(|constraint| {
                if constraint.get("target").and_then(Value::as_str) == Some(name) {
                    return false;
                }
                if let Some(bones) = constraint.get_mut("bones").and_then(Value::as_array_mut) {
                    bones.retain(|bone| bone.as_str() != Some(name));
                    if bones.is_empty() {
                        return false;
                    }
                }
                true
            });
        }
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
    let Some(slot_deform) = animation
        .get_mut("deform")
        .and_then(|d| d.get_mut(skin_name))
        .and_then(|s| s.get_mut(slot_name))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    if let Some(frames) = slot_deform.remove(old_name) {
        slot_deform.insert(new_name.to_owned(), frames);
    }
}

pub fn prune_deform_timelines_for_attachment(
    json: &mut Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
) {
    let Some(animations) = json.get_mut("animations").and_then(Value::as_object_mut) else {
        return;
    };
    let path = [
        "deform".to_owned(),
        skin_name.to_owned(),
        slot_name.to_owned(),
        attachment_name.to_owned(),
    ];
    for anim in animations.values_mut() {
        let removed = anim
            .get_mut("deform")
            .and_then(|d| d.get_mut(skin_name))
            .and_then(|s| s.get_mut(slot_name))
            .and_then(Value::as_object_mut)
            .and_then(|slots| slots.remove(attachment_name))
            .is_some();
        if removed {
            cleanup_empty_timeline_containers(anim, &path[..3]);
            if anim
                .get("deform")
                .and_then(Value::as_object)
                .is_some_and(Map::is_empty)
            {
                if let Some(anim_obj) = anim.as_object_mut() {
                    anim_obj.remove("deform");
                }
            }
        }
    }
}
