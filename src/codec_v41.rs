//! Spine 4.1.x version utilities, binary `.skel` header parser, and version-tag helpers.

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

/// Latest official Spine 4.1.x release used as the default Format Version on export.
pub const SPINE_41_LATEST_VERSION: &str = "4.1.24";

/// Returns `true` for any Spine 4.1.x version string (`"4.1"` or `"4.1.*"`).
pub fn is_spine_41_version(version: &str) -> bool {
    let trimmed = version.trim();
    trimmed == "4.1" || trimmed.starts_with("4.1.")
}

/// Parsed Spine 4.1 `.skel` header metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct Spine41HeaderInfo {
    pub hash: [u8; 8],
    pub version: String,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub nonessential: bool,
    pub fps: Option<f32>,
    pub images_path: Option<String>,
    pub audio_path: Option<String>,
}

fn read_varint(bytes: &[u8], position: &mut usize) -> Result<usize> {
    let mut value = 0usize;
    let mut shift = 0usize;
    for _ in 0..5 {
        let byte = *bytes
            .get(*position)
            .ok_or_else(|| anyhow!("Unexpected end of Spine .skel header"))?;
        *position += 1;
        value |= usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
        shift += 7;
    }
    bail!("Malformed Spine .skel varint length")
}

fn read_opt_string(bytes: &[u8], position: &mut usize) -> Result<Option<String>> {
    let length = read_varint(bytes, position)?;
    if length == 0 {
        return Ok(None);
    }
    if length == 1 {
        return Ok(Some(String::new()));
    }
    let byte_length = length - 1;
    let end = position
        .checked_add(byte_length)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| anyhow!("Spine .skel header string extends past end of file"))?;
    let s = std::str::from_utf8(&bytes[*position..end])?.to_owned();
    *position = end;
    Ok(Some(s))
}

fn read_f32_be(bytes: &[u8], position: &mut usize) -> Result<f32> {
    let end = position
        .checked_add(4)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| anyhow!("Unexpected end of Spine .skel header reading f32"))?;
    let arr: [u8; 4] = bytes[*position..end].try_into().unwrap();
    *position = end;
    Ok(f32::from_be_bytes(arr))
}

fn write_varint(mut value: usize, output: &mut Vec<u8>) {
    loop {
        if value & !0x7f == 0 {
            output.push(value as u8);
            return;
        }
        output.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
}

fn version_string_range(bytes: &[u8]) -> Result<(usize, usize)> {
    if bytes.len() < 8 {
        bail!("Spine .skel is too short to contain the 4.1 header");
    }
    let mut position = 8;
    let length = read_varint(bytes, &mut position)?;
    if length == 0 {
        bail!("Spine .skel header does not contain a version string");
    }
    let byte_length = length - 1;
    let end = position
        .checked_add(byte_length)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| anyhow!("Spine .skel version string extends past end of file"))?;
    let version = std::str::from_utf8(&bytes[position..end])?;
    if !is_spine_41_version(version) {
        bail!("Expected Spine 4.1 .skel data, found version tag `{version}`");
    }
    Ok((position, end))
}

/// Parse the header of a Spine 4.1.x `.skel` binary file.
pub fn parse_skel_41_header(bytes: &[u8]) -> Result<Spine41HeaderInfo> {
    if bytes.len() < 8 {
        bail!("Spine .skel is too short to contain the 4.1 header");
    }
    let mut hash = [0u8; 8];
    hash.copy_from_slice(&bytes[..8]);
    let mut pos = 8usize;
    let version = read_opt_string(bytes, &mut pos)?
        .ok_or_else(|| anyhow!("Spine .skel header does not contain a version string"))?;
    if !is_spine_41_version(&version) {
        bail!("Expected Spine 4.1 .skel data, found version tag `{version}`");
    }
    let x = read_f32_be(bytes, &mut pos)?;
    let y = read_f32_be(bytes, &mut pos)?;
    let width = read_f32_be(bytes, &mut pos)?;
    let height = read_f32_be(bytes, &mut pos)?;
    let nonessential = *bytes
        .get(pos)
        .ok_or_else(|| anyhow!("Unexpected EOF reading nonessential flag"))?
        != 0;
    pos += 1;

    let (fps, images_path, audio_path) = if nonessential {
        let fps = read_f32_be(bytes, &mut pos)?;
        let images = read_opt_string(bytes, &mut pos)?;
        let audio = read_opt_string(bytes, &mut pos)?;
        (Some(fps), images, audio)
    } else {
        (None, None, None)
    };

    Ok(Spine41HeaderInfo {
        hash,
        version,
        x,
        y,
        width,
        height,
        nonessential,
        fps,
        images_path,
        audio_path,
    })
}

/// Update only the embedded Spine version string, preserving every other byte.
pub fn retag_skel(bytes: &[u8], target_version: &str) -> Result<Vec<u8>> {
    if !is_spine_41_version(target_version) {
        bail!("Spine 4.1 binary output requires a 4.1.x version tag");
    }
    let (_, version_end) = version_string_range(bytes)?;
    let mut result = Vec::with_capacity(bytes.len() + target_version.len());
    result.extend_from_slice(&bytes[..8]);
    write_varint(target_version.len() + 1, &mut result);
    result.extend_from_slice(target_version.as_bytes());
    result.extend_from_slice(&bytes[version_end..]);
    Ok(result)
}

// ── Cross-version Spine JSON converters (4.1 <-> 4.3 <-> 3.8) ─────────────────

const TR_PROP_NAMES_41: [&str; 6] = ["rotate", "x", "y", "scaleX", "scaleY", "shearY"];

fn default_v43_transform_properties() -> Value {
    json!({
        "rotate": { "to": { "rotate": { "max": 100 } } },
        "x": { "to": { "x": { "max": 100 } } },
        "y": { "to": { "y": { "max": 100 } } },
        "scaleX": { "to": { "scaleX": {} } },
        "scaleY": { "to": { "scaleY": {} } },
        "shearY": { "to": { "shearY": { "max": 100 } } }
    })
}

fn transform_active_mask_43(c: &Value) -> [bool; 6] {
    let Some(pm) = c.get("properties").and_then(Value::as_object) else {
        return [true; 6];
    };
    let mut mask = [false; 6];
    for (i, k) in TR_PROP_NAMES_41.iter().enumerate() {
        if pm.contains_key(*k) {
            mask[i] = true;
        }
    }
    mask
}

/// Convert a Spine `4.1.x` JSON document into Spine `4.3.x` JSON.
pub fn convert_41_to_43(v41: &Value, target_spine_version: &str) -> Value {
    let mut out = Map::new();

    // skeleton
    let mut skel = v41
        .get("skeleton")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    skel.insert("spine".to_owned(), json!(target_spine_version));
    if !skel.contains_key("audio") {
        skel.insert("audio".to_owned(), Value::Null);
    }
    out.insert("skeleton".to_owned(), Value::Object(skel));

    // bones (transform -> inherit)
    if let Some(bones) = v41.get("bones").and_then(Value::as_array) {
        let mapped: Vec<Value> = bones
            .iter()
            .filter_map(|b| {
                let mut obj = b.as_object()?.clone();
                if let Some(tr) = obj.remove("transform") {
                    obj.insert("inherit".to_owned(), tr);
                }
                Some(Value::Object(obj))
            })
            .collect();
        out.insert("bones".to_owned(), Value::Array(mapped));
    }

    // slots
    if let Some(slots) = v41.get("slots").and_then(Value::as_array) {
        let mapped: Vec<Value> = slots
            .iter()
            .filter_map(|s| {
                let mut obj = s.as_object()?.clone();
                if let Some(d) = obj.get("dark").and_then(Value::as_str) {
                    if d.len() > 6 {
                        obj.insert("dark".to_owned(), json!(&d[..6]));
                    }
                }
                Some(Value::Object(obj))
            })
            .collect();
        out.insert("slots".to_owned(), Value::Array(mapped));
    }

    // constraints: merge ik, transform, path into unified ordered `constraints` array
    let mut cons_ordered: Vec<(usize, usize, Value)> = Vec::new();
    let mut seq_idx = 0usize;

    if let Some(iks) = v41.get("ik").and_then(Value::as_array) {
        for item in iks {
            if let Some(mut obj) = item.as_object().cloned() {
                let ord = obj
                    .remove("order")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(seq_idx as u64) as usize;
                obj.insert("type".to_owned(), json!("ik"));
                cons_ordered.push((ord, seq_idx, Value::Object(obj)));
                seq_idx += 1;
            }
        }
    }

    if let Some(trs) = v41.get("transform").and_then(Value::as_array) {
        for item in trs {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let ord = obj
                .get("order")
                .and_then(Value::as_u64)
                .unwrap_or(seq_idx as u64) as usize;
            let mut m = Map::new();
            m.insert("type".to_owned(), json!("transform"));
            if let Some(n) = obj.get("name") {
                m.insert("name".to_owned(), n.clone());
            }
            if let Some(src) = obj.get("target").or_else(|| obj.get("source")) {
                m.insert("source".to_owned(), src.clone());
            }
            if let Some(b) = obj.get("bones") {
                m.insert("bones".to_owned(), b.clone());
            }
            if let Some(sk) = obj.get("skin") {
                m.insert("skin".to_owned(), sk.clone());
            }
            for k in [
                "rotation",
                "x",
                "y",
                "scaleX",
                "scaleY",
                "shearY",
                "mixRotate",
                "mixX",
                "mixY",
                "mixScaleX",
                "mixScaleY",
                "mixShearY",
            ] {
                if let Some(v) = obj.get(k) {
                    m.insert(k.to_owned(), v.clone());
                }
            }
            if obj.get("relative").and_then(Value::as_bool) == Some(true) {
                m.insert("additive".to_owned(), json!(true));
            }
            if obj.get("local").and_then(Value::as_bool) == Some(true) {
                m.insert("localSource".to_owned(), json!(true));
                m.insert("localTarget".to_owned(), json!(true));
            }
            m.insert("properties".to_owned(), default_v43_transform_properties());
            cons_ordered.push((ord, seq_idx, Value::Object(m)));
            seq_idx += 1;
        }
    }

    if let Some(paths) = v41.get("path").and_then(Value::as_array) {
        for item in paths {
            if let Some(mut obj) = item.as_object().cloned() {
                let ord = obj
                    .remove("order")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(seq_idx as u64) as usize;
                obj.insert("type".to_owned(), json!("path"));
                if let Some(tg) = obj.remove("target") {
                    obj.insert("slot".to_owned(), tg);
                }
                cons_ordered.push((ord, seq_idx, Value::Object(obj)));
                seq_idx += 1;
            }
        }
    }

    if !cons_ordered.is_empty() {
        cons_ordered.sort_by_key(|(ord, seq, _)| (*ord, *seq));
        out.insert(
            "constraints".to_owned(),
            Value::Array(cons_ordered.into_iter().map(|(_, _, v)| v).collect()),
        );
    }

    // skins (merge ik/transform/path -> constraints)
    if let Some(skins) = v41.get("skins").and_then(Value::as_array) {
        let mapped: Vec<Value> = skins
            .iter()
            .filter_map(|sk| {
                let obj = sk.as_object()?;
                let mut m = Map::new();
                if let Some(n) = obj.get("name") {
                    m.insert("name".to_owned(), n.clone());
                }
                if let Some(b) = obj.get("bones") {
                    m.insert("bones".to_owned(), b.clone());
                }
                let mut cons = Vec::new();
                for key in ["ik", "transform", "path"] {
                    if let Some(arr) = obj.get(key).and_then(Value::as_array) {
                        cons.extend(arr.iter().cloned());
                    }
                }
                if !cons.is_empty() {
                    m.insert("constraints".to_owned(), Value::Array(cons));
                }
                if let Some(atts) = obj.get("attachments") {
                    m.insert("attachments".to_owned(), atts.clone());
                }
                Some(Value::Object(m))
            })
            .collect();
        out.insert("skins".to_owned(), Value::Array(mapped));
    }

    // events
    if let Some(events) = v41.get("events") {
        out.insert("events".to_owned(), events.clone());
    }

    // animations (4.1 animation schema matches 4.3 directly)
    if let Some(anims) = v41.get("animations") {
        out.insert("animations".to_owned(), anims.clone());
    }

    Value::Object(out)
}

/// Convert a Spine `4.3.x` JSON document into Spine `4.1.x` JSON compatible with `spine-4.1-godot`.
pub fn convert_43_to_41(v43: &Value, target_spine_version: &str) -> Value {
    let mut out = Map::new();

    // skeleton
    let mut s = Map::new();
    if let Some(skel) = v43.get("skeleton").and_then(Value::as_object) {
        if let Some(h) = skel.get("hash").filter(|v| !v.is_null()) {
            s.insert("hash".to_owned(), h.clone());
        }
        s.insert("spine".to_owned(), json!(target_spine_version));
        for k in ["x", "y", "width", "height", "fps", "images", "audio"] {
            if let Some(v) = skel.get(k) {
                if !v.is_null() {
                    s.insert(k.to_owned(), v.clone());
                }
            }
        }
    } else {
        s.insert("spine".to_owned(), json!(target_spine_version));
    }
    out.insert("skeleton".to_owned(), Value::Object(s));

    // bones (inherit -> transform, strip 4.3-only icon/visible)
    if let Some(bones) = v43.get("bones").and_then(Value::as_array) {
        let mapped: Vec<Value> = bones
            .iter()
            .filter_map(|b| {
                let mut obj = b.as_object()?.clone();
                if let Some(inh) = obj.remove("inherit") {
                    obj.insert("transform".to_owned(), inh);
                }
                obj.remove("icon");
                obj.remove("visible");
                Some(Value::Object(obj))
            })
            .collect();
        out.insert("bones".to_owned(), Value::Array(mapped));
    }

    // slots (strip 4.3-only visible)
    if let Some(slots) = v43.get("slots").and_then(Value::as_array) {
        let mapped: Vec<Value> = slots
            .iter()
            .filter_map(|sl| {
                let mut obj = sl.as_object()?.clone();
                obj.remove("visible");
                if let Some(d) = obj.get("dark").and_then(Value::as_str) {
                    if d.len() > 6 {
                        obj.insert("dark".to_owned(), json!(&d[..6]));
                    }
                }
                Some(Value::Object(obj))
            })
            .collect();
        out.insert("slots".to_owned(), Value::Array(mapped));
    }

    // constraints -> split ik, transform, path (skip 4.3-only physics/slider)
    let mut con_kind_map: HashMap<String, &'static str> = HashMap::new();
    let mut ik_out = Vec::new();
    let mut tr_out = Vec::new();
    let mut path_out = Vec::new();
    let mut next_order = 0usize;

    if let Some(cons) = v43.get("constraints").and_then(Value::as_array) {
        for c in cons {
            let Some(obj) = c.as_object() else {
                continue;
            };
            let cname = obj.get("name").and_then(Value::as_str).unwrap_or("");
            match obj.get("type").and_then(Value::as_str) {
                Some("ik") => {
                    con_kind_map.insert(cname.to_owned(), "ik");
                    let mut m = obj.clone();
                    m.remove("type");
                    m.remove("scaleY");
                    m.insert("order".to_owned(), json!(next_order));
                    next_order += 1;
                    ik_out.push(Value::Object(m));
                }
                Some("transform") => {
                    con_kind_map.insert(cname.to_owned(), "transform");
                    let active = transform_active_mask_43(c);
                    let mut m = Map::new();
                    m.insert("name".to_owned(), json!(cname));
                    m.insert("order".to_owned(), json!(next_order));
                    next_order += 1;
                    if let Some(b) = obj.get("bones") {
                        m.insert("bones".to_owned(), b.clone());
                    }
                    if let Some(src) = obj.get("source").or_else(|| obj.get("target")) {
                        m.insert("target".to_owned(), src.clone());
                    }
                    if let Some(sk) = obj.get("skin") {
                        m.insert("skin".to_owned(), sk.clone());
                    }
                    for k in ["rotation", "x", "y", "scaleX", "scaleY", "shearY"] {
                        if let Some(v) = obj.get(k) {
                            m.insert(k.to_owned(), v.clone());
                        }
                    }
                    let mix_rot = obj
                        .get("mixRotate")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[0] { 1.0 } else { 0.0 });
                    let mix_x = obj
                        .get("mixX")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[1] { 1.0 } else { 0.0 });
                    let mix_y = obj.get("mixY").and_then(Value::as_f64).unwrap_or(if active[2] {
                        if active[1] {
                            mix_x
                        } else {
                            1.0
                        }
                    } else {
                        0.0
                    });
                    let mix_sx = obj
                        .get("mixScaleX")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[3] { 1.0 } else { 0.0 });
                    let mix_sy = obj
                        .get("mixScaleY")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[4] {
                            if active[3] {
                                mix_sx
                            } else {
                                1.0
                            }
                        } else {
                            0.0
                        });
                    let mix_sh = obj
                        .get("mixShearY")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[5] { 1.0 } else { 0.0 });
                    m.insert("mixRotate".to_owned(), json!(mix_rot));
                    m.insert("mixX".to_owned(), json!(mix_x));
                    m.insert("mixY".to_owned(), json!(mix_y));
                    m.insert("mixScaleX".to_owned(), json!(mix_sx));
                    m.insert("mixScaleY".to_owned(), json!(mix_sy));
                    m.insert("mixShearY".to_owned(), json!(mix_sh));
                    if obj.get("additive").and_then(Value::as_bool) == Some(true)
                        || obj.get("relative").and_then(Value::as_bool) == Some(true)
                    {
                        m.insert("relative".to_owned(), json!(true));
                    }
                    if obj.get("localSource").and_then(Value::as_bool) == Some(true)
                        || obj.get("localTarget").and_then(Value::as_bool) == Some(true)
                        || obj.get("local").and_then(Value::as_bool) == Some(true)
                    {
                        m.insert("local".to_owned(), json!(true));
                    }
                    tr_out.push(Value::Object(m));
                }
                Some("path") => {
                    con_kind_map.insert(cname.to_owned(), "path");
                    let mut m = obj.clone();
                    m.remove("type");
                    if let Some(sl) = m.remove("slot") {
                        m.insert("target".to_owned(), sl);
                    }
                    m.insert("order".to_owned(), json!(next_order));
                    next_order += 1;
                    path_out.push(Value::Object(m));
                }
                _ => {}
            }
        }
    }
    if !ik_out.is_empty() {
        out.insert("ik".to_owned(), Value::Array(ik_out));
    }
    if !tr_out.is_empty() {
        out.insert("transform".to_owned(), Value::Array(tr_out));
    }
    if !path_out.is_empty() {
        out.insert("path".to_owned(), Value::Array(path_out));
    }

    // skins (split constraints -> ik/transform/path)
    if let Some(skins) = v43.get("skins").and_then(Value::as_array) {
        let mapped: Vec<Value> = skins
            .iter()
            .filter_map(|sk| {
                let obj = sk.as_object()?;
                let mut m = Map::new();
                if let Some(n) = obj.get("name") {
                    m.insert("name".to_owned(), n.clone());
                }
                if let Some(b) = obj.get("bones") {
                    m.insert("bones".to_owned(), b.clone());
                }
                if let Some(cons) = obj.get("constraints").and_then(Value::as_array) {
                    let mut sik = Vec::new();
                    let mut str_c = Vec::new();
                    let mut spath = Vec::new();
                    for c in cons {
                        if let Some(name) = c.as_str() {
                            match con_kind_map.get(name).copied() {
                                Some("ik") => sik.push(Value::String(name.to_owned())),
                                Some("transform") => str_c.push(Value::String(name.to_owned())),
                                Some("path") => spath.push(Value::String(name.to_owned())),
                                _ => {}
                            }
                        }
                    }
                    if !sik.is_empty() {
                        m.insert("ik".to_owned(), Value::Array(sik));
                    }
                    if !str_c.is_empty() {
                        m.insert("transform".to_owned(), Value::Array(str_c));
                    }
                    if !spath.is_empty() {
                        m.insert("path".to_owned(), Value::Array(spath));
                    }
                }
                if let Some(atts) = obj.get("attachments").and_then(Value::as_object) {
                    let mut clean_slots = Map::new();
                    for (slot_name, slot_val) in atts {
                        let Some(slot_obj) = slot_val.as_object() else {
                            continue;
                        };
                        let mut clean_atts = Map::new();
                        for (att_name, att_val) in slot_obj {
                            if let Some(mut aobj) = att_val.as_object().cloned() {
                                aobj.remove("visible");
                                clean_atts.insert(att_name.clone(), Value::Object(aobj));
                            } else {
                                clean_atts.insert(att_name.clone(), att_val.clone());
                            }
                        }
                        clean_slots.insert(slot_name.clone(), Value::Object(clean_atts));
                    }
                    m.insert("attachments".to_owned(), Value::Object(clean_slots));
                }
                Some(Value::Object(m))
            })
            .collect();
        out.insert("skins".to_owned(), Value::Array(mapped));
    }

    // events
    if let Some(events) = v43.get("events") {
        out.insert("events".to_owned(), events.clone());
    }

    // animations (strip 4.3-only physics, sliders, and bone inherit timelines)
    if let Some(anims) = v43.get("animations").and_then(Value::as_object) {
        let mut clean_anims = Map::new();
        for (aname, aval) in anims {
            let Some(aobj) = aval.as_object() else {
                continue;
            };
            let mut out_a = Map::new();
            if let Some(slots) = aobj.get("slots").and_then(Value::as_object) {
                let mut clean_slots = Map::new();
                for (sn, sv) in slots {
                    if let Some(so) = sv.as_object() {
                        let mut m = Map::new();
                        for (tk, tv) in so {
                            if matches!(
                                tk.as_str(),
                                "attachment" | "rgba" | "rgb" | "rgba2" | "rgb2" | "alpha"
                            ) {
                                m.insert(tk.clone(), tv.clone());
                            }
                        }
                        if !m.is_empty() {
                            clean_slots.insert(sn.clone(), Value::Object(m));
                        }
                    }
                }
                if !clean_slots.is_empty() {
                    out_a.insert("slots".to_owned(), Value::Object(clean_slots));
                }
            }
            if let Some(bones) = aobj.get("bones").and_then(Value::as_object) {
                let mut clean_bones = Map::new();
                for (bn, bv) in bones {
                    if let Some(bo) = bv.as_object() {
                        let mut m = Map::new();
                        for (tk, tv) in bo {
                            if matches!(
                                tk.as_str(),
                                "rotate"
                                    | "translate"
                                    | "translatex"
                                    | "translatey"
                                    | "scale"
                                    | "scalex"
                                    | "scaley"
                                    | "shear"
                                    | "shearx"
                                    | "sheary"
                            ) {
                                m.insert(tk.clone(), tv.clone());
                            }
                        }
                        if !m.is_empty() {
                            clean_bones.insert(bn.clone(), Value::Object(m));
                        }
                    }
                }
                if !clean_bones.is_empty() {
                    out_a.insert("bones".to_owned(), Value::Object(clean_bones));
                }
            }
            if let Some(ik) = aobj.get("ik").and_then(Value::as_object) {
                let m: Map<String, Value> = ik
                    .iter()
                    .filter(|(k, _)| con_kind_map.get(k.as_str()) == Some(&"ik"))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if !m.is_empty() {
                    out_a.insert("ik".to_owned(), Value::Object(m));
                }
            }
            if let Some(tr) = aobj.get("transform").and_then(Value::as_object) {
                let m: Map<String, Value> = tr
                    .iter()
                    .filter(|(k, _)| con_kind_map.get(k.as_str()) == Some(&"transform"))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if !m.is_empty() {
                    out_a.insert("transform".to_owned(), Value::Object(m));
                }
            }
            if let Some(pa) = aobj.get("path").and_then(Value::as_object) {
                let m: Map<String, Value> = pa
                    .iter()
                    .filter(|(k, _)| con_kind_map.get(k.as_str()) == Some(&"path"))
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if !m.is_empty() {
                    out_a.insert("path".to_owned(), Value::Object(m));
                }
            }
            if let Some(att) = aobj.get("attachments") {
                out_a.insert("attachments".to_owned(), att.clone());
            }
            if let Some(d_ord) = aobj.get("drawOrder") {
                out_a.insert("drawOrder".to_owned(), d_ord.clone());
            }
            if let Some(ev) = aobj.get("events") {
                out_a.insert("events".to_owned(), ev.clone());
            }
            clean_anims.insert(aname.clone(), Value::Object(out_a));
        }
        out.insert("animations".to_owned(), Value::Object(clean_anims));
    }

    Value::Object(out)
}

/// Convert a Spine `4.1.x` JSON document into Spine `3.8.75` JSON.
pub fn convert_41_to_38(v41: &Value) -> Value {
    let as_43 = convert_41_to_43(v41, "4.3.26");
    crate::codec_v43::convert_43_to_38(&as_43)
}

/// Convert a Spine `3.8.75` JSON document into Spine `4.1.x` JSON.
pub fn convert_38_to_41(v38: &Value, target_spine_version: &str) -> Value {
    let as_43 = crate::codec_v43::convert_38_to_43(v38, None, "4.3.26");
    convert_43_to_41(&as_43, target_spine_version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_all_41_version_tags() {
        for tag in ["4.1", "4.1.00", "4.1.01", "4.1.14", "4.1.17", "4.1.19", "4.1.21", "4.1.23", "4.1.24"] {
            assert!(is_spine_41_version(tag), "should recognize {tag}");
        }
        for bad in ["3.8.75", "4.0.64", "4.2.00", "4.3.26", "4.10.0"] {
            assert!(!is_spine_41_version(bad), "should reject {bad}");
        }
    }

    #[test]
    fn retagging_preserves_everything_beyond_the_header() {
        let mut bytes = vec![0; 8];
        bytes.push(7);
        bytes.extend_from_slice(b"4.1.19");
        bytes.extend_from_slice(&[0x01, 0x02, 0x03, 0xff]);

        let retagged = retag_skel(&bytes, "4.1.24").unwrap();

        assert_eq!(&retagged[9..15], b"4.1.24");
        assert_eq!(&retagged[15..], &bytes[15..]);
    }

    #[test]
    fn retagging_rejects_non_41_input_and_target() {
        let mut bytes = vec![0; 8];
        bytes.push(7);
        bytes.extend_from_slice(b"4.3.26");
        assert!(retag_skel(&bytes, "4.1.24").is_err());
        assert!(retag_skel(&bytes, "4.3.26").is_err());
    }
}
