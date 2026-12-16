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

/// Convert a Spine `4.3.x` JSON document into Spine `4.1.x` JSON.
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
                    let mix_y = obj
                        .get("mixY")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[2] {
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
                    let mix_sy =
                        obj.get("mixScaleY")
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

// ── Pure-Rust Spine 4.1.x binary (.skel) reader & writer ──────────────────────

const V41_BONE_ROTATE: u8 = 0;
const V41_BONE_TRANSLATE: u8 = 1;
const V41_BONE_TRANSLATEX: u8 = 2;
const V41_BONE_TRANSLATEY: u8 = 3;
const V41_BONE_SCALE: u8 = 4;
const V41_BONE_SCALEX: u8 = 5;
const V41_BONE_SCALEY: u8 = 6;
const V41_BONE_SHEAR: u8 = 7;
const V41_BONE_SHEARX: u8 = 8;
const V41_BONE_SHEARY: u8 = 9;

const V41_SLOT_ATTACHMENT: u8 = 0;
const V41_SLOT_RGBA: u8 = 1;
const V41_SLOT_RGB: u8 = 2;
const V41_SLOT_RGBA2: u8 = 3;
const V41_SLOT_RGB2: u8 = 4;
const V41_SLOT_ALPHA: u8 = 5;

const V41_ATTACHMENT_DEFORM: u8 = 0;
const V41_ATTACHMENT_SEQUENCE: u8 = 1;

const V41_PATH_POSITION: i8 = 0;
const V41_PATH_SPACING: i8 = 1;
const V41_PATH_MIX: i8 = 2;

const V41_CURVE_LINEAR: i8 = 0;
const V41_CURVE_STEPPED: i8 = 1;
const V41_CURVE_BEZIER: i8 = 2;

const V41_ATT_REGION: u8 = 0;
const V41_ATT_BOUNDINGBOX: u8 = 1;
const V41_ATT_MESH: u8 = 2;
const V41_ATT_LINKEDMESH: u8 = 3;
const V41_ATT_PATH: u8 = 4;
const V41_ATT_POINT: u8 = 5;
const V41_ATT_CLIPPING: u8 = 6;

fn v41_transform_to_str(v: i32) -> &'static str {
    match v {
        1 => "onlyTranslation",
        2 => "noRotationOrReflection",
        3 => "noScale",
        4 => "noScaleOrReflection",
        _ => "normal",
    }
}

fn v41_transform_from_str(s: &str) -> i32 {
    match s {
        "onlyTranslation" => 1,
        "noRotationOrReflection" => 2,
        "noScale" => 3,
        "noScaleOrReflection" => 4,
        _ => 0,
    }
}

fn v41_blend_to_str(v: i32) -> &'static str {
    match v {
        1 => "additive",
        2 => "multiply",
        3 => "screen",
        _ => "normal",
    }
}

fn v41_blend_from_str(s: &str) -> i32 {
    match s {
        "additive" => 1,
        "multiply" => 2,
        "screen" => 3,
        _ => 0,
    }
}

fn v41_pos_mode_to_str(v: i32) -> &'static str {
    match v {
        0 => "fixed",
        _ => "percent",
    }
}

fn v41_pos_mode_from_str(s: &str) -> i32 {
    match s {
        "fixed" => 0,
        _ => 1,
    }
}

fn v41_spacing_mode_to_str(v: i32) -> &'static str {
    match v {
        1 => "fixed",
        2 => "percent",
        3 => "proportional",
        _ => "length",
    }
}

fn v41_spacing_mode_from_str(s: &str) -> i32 {
    match s {
        "fixed" => 1,
        "percent" => 2,
        "proportional" => 3,
        _ => 0,
    }
}

fn v41_rotate_mode_to_str(v: i32) -> &'static str {
    match v {
        1 => "chain",
        2 => "chainScale",
        _ => "tangent",
    }
}

fn v41_rotate_mode_from_str(s: &str) -> i32 {
    match s {
        "chain" => 1,
        "chainScale" => 2,
        _ => 0,
    }
}

fn v41_seq_mode_to_str(v: u32) -> &'static str {
    match v {
        1 => "once",
        2 => "loop",
        3 => "pingpong",
        4 => "onceReverse",
        5 => "loopReverse",
        6 => "pingpongReverse",
        _ => "hold",
    }
}

fn v41_seq_mode_from_str(s: &str) -> u32 {
    match s {
        "once" => 1,
        "loop" => 2,
        "pingpong" => 3,
        "onceReverse" => 4,
        "loopReverse" => 5,
        "pingpongReverse" => 6,
        _ => 0,
    }
}

fn v41_f32_json(v: f32) -> Value {
    if !v.is_finite() || v == 0.0 {
        json!(0.0)
    } else {
        json!(v)
    }
}

fn v41_rgba_hex(c: [u8; 4]) -> String {
    format!("{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])
}

fn v41_rgb_hex(r: u8, g: u8, b: u8) -> String {
    format!("{r:02x}{g:02x}{b:02x}")
}

fn v41_parse_rgba(s: &str, default: [u8; 4]) -> [u8; 4] {
    let t = s.trim().trim_start_matches('#');
    if t.len() == 8 {
        if let (Ok(r), Ok(g), Ok(b), Ok(a)) = (
            u8::from_str_radix(&t[0..2], 16),
            u8::from_str_radix(&t[2..4], 16),
            u8::from_str_radix(&t[4..6], 16),
            u8::from_str_radix(&t[6..8], 16),
        ) {
            return [r, g, b, a];
        }
    } else if t.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&t[0..2], 16),
            u8::from_str_radix(&t[2..4], 16),
            u8::from_str_radix(&t[4..6], 16),
        ) {
            return [r, g, b, 255];
        }
    }
    default
}

fn v41_parse_rgb(s: &str) -> Option<[u8; 3]> {
    let t = s.trim().trim_start_matches('#');
    if t.len() >= 6 {
        let r = u8::from_str_radix(&t[0..2], 16).ok()?;
        let g = u8::from_str_radix(&t[2..4], 16).ok()?;
        let b = u8::from_str_radix(&t[4..6], 16).ok()?;
        return Some([r, g, b]);
    }
    None
}

fn v41_clamp_byte(v: f32) -> u8 {
    if !v.is_finite() || v <= 0.0 {
        0
    } else if v >= 1.0 {
        255
    } else {
        (v * 255.0 + 0.5) as u8
    }
}

struct Reader41<'a> {
    data: &'a [u8],
    pos: usize,
    strings: Vec<String>,
}

impl<'a> Reader41<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            strings: Vec::new(),
        }
    }

    fn read_u8(&mut self) -> Result<u8> {
        let b = *self
            .data
            .get(self.pos)
            .ok_or_else(|| anyhow!("Unexpected EOF in Spine 4.1 binary at offset {}", self.pos))?;
        self.pos += 1;
        Ok(b)
    }

    fn read_i8(&mut self) -> Result<i8> {
        Ok(self.read_u8()? as i8)
    }

    fn read_bool(&mut self) -> Result<bool> {
        Ok(self.read_u8()? != 0)
    }

    fn read_u16_be(&mut self) -> Result<u16> {
        let hi = self.read_u8()?;
        let lo = self.read_u8()?;
        Ok(u16::from_be_bytes([hi, lo]))
    }

    fn read_u32_be(&mut self) -> Result<u32> {
        let slice = self
            .data
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| anyhow!("Unexpected EOF reading u32 at offset {}", self.pos))?;
        self.pos += 4;
        Ok(u32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn read_f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.read_u32_be()?))
    }

    fn read_varint(&mut self, optimize_positive: bool) -> Result<i32> {
        let mut r = 0u32;
        let mut shift = 0u32;
        for _ in 0..5 {
            let b = self.read_u8()?;
            r |= u32::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(if optimize_positive {
                    r as i32
                } else {
                    ((r >> 1) ^ (-(r as i32 & 1)) as u32) as i32
                });
            }
            shift += 7;
        }
        bail!("Malformed Spine 4.1 varint at offset {}", self.pos)
    }

    fn read_string(&mut self) -> Result<Option<String>> {
        let len = self.read_varint(true)? as usize;
        if len == 0 {
            return Ok(None);
        }
        if len == 1 {
            return Ok(Some(String::new()));
        }
        let byte_len = len - 1;
        let slice = self
            .data
            .get(self.pos..self.pos + byte_len)
            .ok_or_else(|| anyhow!("Unexpected EOF reading string at offset {}", self.pos))?;
        self.pos += byte_len;
        let s = std::str::from_utf8(slice)?;
        Ok(Some(s.to_owned()))
    }

    fn read_string_ref(&mut self) -> Result<Option<String>> {
        let idx = self.read_varint(true)? as usize;
        if idx == 0 {
            return Ok(None);
        }
        self.strings
            .get(idx - 1)
            .cloned()
            .map(Some)
            .ok_or_else(|| anyhow!("Spine 4.1 string ref {idx} out of bounds"))
    }

    fn read_rgba(&mut self) -> Result<[u8; 4]> {
        Ok([
            self.read_u8()?,
            self.read_u8()?,
            self.read_u8()?,
            self.read_u8()?,
        ])
    }

    fn read_float_array(&mut self, count: usize) -> Result<Vec<f32>> {
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.read_f32()?);
        }
        Ok(out)
    }

    fn read_short_array(&mut self) -> Result<Vec<u16>> {
        let n = self.read_varint(true)? as usize;
        let mut out = Vec::with_capacity(n);
        for _ in 0..n {
            out.push(self.read_u16_be()?);
        }
        Ok(out)
    }

    fn read_sequence(&mut self) -> Result<Option<Value>> {
        if !self.read_bool()? {
            return Ok(None);
        }
        let count = self.read_varint(true)?;
        let start = self.read_varint(true)?;
        let digits = self.read_varint(true)?;
        let setup_index = self.read_varint(true)?;
        Ok(Some(json!({
            "count": count,
            "start": start,
            "digits": digits,
            "setupIndex": setup_index
        })))
    }

    fn read_vertices_json(&mut self, vertex_count: usize) -> Result<Vec<Value>> {
        if !self.read_bool()? {
            let floats = self.read_float_array(vertex_count * 2)?;
            return Ok(floats.into_iter().map(v41_f32_json).collect());
        }
        let mut out = Vec::with_capacity(vertex_count * 9);
        for _ in 0..vertex_count {
            let bc = self.read_varint(true)? as usize;
            out.push(json!(bc));
            for _ in 0..bc {
                let bi = self.read_varint(true)?;
                let x = self.read_f32()?;
                let y = self.read_f32()?;
                let w = self.read_f32()?;
                out.push(json!(bi));
                out.push(v41_f32_json(x));
                out.push(v41_f32_json(y));
                out.push(v41_f32_json(w));
            }
        }
        Ok(out)
    }

    fn read_curve_into(&mut self, frame: &mut Map<String, Value>, dims: usize) -> Result<()> {
        match self.read_i8()? {
            V41_CURVE_LINEAR => {}
            V41_CURVE_STEPPED => {
                frame.insert("curve".to_owned(), json!("stepped"));
            }
            V41_CURVE_BEZIER => {
                let mut handles = Vec::with_capacity(dims * 4);
                for _ in 0..(dims * 4) {
                    handles.push(v41_f32_json(self.read_f32()?));
                }
                frame.insert("curve".to_owned(), Value::Array(handles));
            }
            other => bail!("Invalid Spine 4.1 curve tag {other} at offset {}", self.pos),
        }
        Ok(())
    }

    fn read_timeline1_json(&mut self, frame_count: usize) -> Result<Vec<Value>> {
        let _bezier_count = self.read_varint(true)?;
        if frame_count == 0 {
            return Ok(Vec::new());
        }
        let mut frames = Vec::with_capacity(frame_count);
        let mut time = self.read_f32()?;
        let mut value = self.read_f32()?;
        for fi in 0..frame_count {
            let mut f = Map::new();
            f.insert("time".to_owned(), v41_f32_json(time));
            f.insert("value".to_owned(), v41_f32_json(value));
            if fi + 1 < frame_count {
                let time2 = self.read_f32()?;
                let value2 = self.read_f32()?;
                self.read_curve_into(&mut f, 1)?;
                time = time2;
                value = value2;
            }
            frames.push(Value::Object(f));
        }
        Ok(frames)
    }

    fn read_timeline2_json(&mut self, frame_count: usize) -> Result<Vec<Value>> {
        let _bezier_count = self.read_varint(true)?;
        if frame_count == 0 {
            return Ok(Vec::new());
        }
        let mut frames = Vec::with_capacity(frame_count);
        let mut time = self.read_f32()?;
        let mut x = self.read_f32()?;
        let mut y = self.read_f32()?;
        for fi in 0..frame_count {
            let mut f = Map::new();
            f.insert("time".to_owned(), v41_f32_json(time));
            f.insert("x".to_owned(), v41_f32_json(x));
            f.insert("y".to_owned(), v41_f32_json(y));
            if fi + 1 < frame_count {
                let time2 = self.read_f32()?;
                let x2 = self.read_f32()?;
                let y2 = self.read_f32()?;
                self.read_curve_into(&mut f, 2)?;
                time = time2;
                x = x2;
                y = y2;
            }
            frames.push(Value::Object(f));
        }
        Ok(frames)
    }
}

/// Decode a Spine `4.1.x` binary `.skel` payload directly into Spine 4.1 JSON.
///
/// Preserves the exact 8-byte raw header hash in `skeleton._rawHashHex` and the
/// `nonessential` flag in `skeleton._nonessential` for lossless binary round-tripping.
pub fn read_skel_41_to_json(bytes: &[u8]) -> Result<Value> {
    if bytes.len() < 8 {
        bail!("Spine 4.1 .skel is too short to contain header");
    }
    let mut r = Reader41::new(bytes);

    let mut raw_hash = [0u8; 8];
    raw_hash.copy_from_slice(&bytes[0..8]);
    let low_hash = r.read_u32_be()?;
    let high_hash = r.read_u32_be()?;
    let hash_str = format!("{high_hash:x}{low_hash:x}");
    let raw_hash_hex: String = raw_hash.iter().map(|b| format!("{b:02x}")).collect();

    let version = r
        .read_string()?
        .ok_or_else(|| anyhow!("Spine 4.1 .skel missing version string"))?;
    if !is_spine_41_version(&version) {
        bail!("Expected Spine 4.1 .skel data, found version `{version}`");
    }

    let x = r.read_f32()?;
    let y = r.read_f32()?;
    let width = r.read_f32()?;
    let height = r.read_f32()?;
    let nonessential = r.read_bool()?;

    let mut skel_obj = Map::new();
    skel_obj.insert("hash".to_owned(), json!(hash_str));
    skel_obj.insert("_rawHashHex".to_owned(), json!(raw_hash_hex));
    skel_obj.insert("_nonessential".to_owned(), json!(nonessential));
    skel_obj.insert("spine".to_owned(), json!(version));
    skel_obj.insert("x".to_owned(), v41_f32_json(x));
    skel_obj.insert("y".to_owned(), v41_f32_json(y));
    skel_obj.insert("width".to_owned(), v41_f32_json(width));
    skel_obj.insert("height".to_owned(), v41_f32_json(height));
    if nonessential {
        let fps = r.read_f32()?;
        let images = r.read_string()?.unwrap_or_default();
        let audio = r.read_string()?.unwrap_or_default();
        if fps > 0.0 {
            skel_obj.insert("fps".to_owned(), v41_f32_json(fps));
        }
        if !images.is_empty() {
            skel_obj.insert("images".to_owned(), json!(images));
        }
        if !audio.is_empty() {
            skel_obj.insert("audio".to_owned(), json!(audio));
        }
    }

    // String table
    let num_strings = r.read_varint(true)? as usize;
    r.strings.reserve(num_strings);
    for _ in 0..num_strings {
        let s = r.read_string()?.unwrap_or_default();
        r.strings.push(s);
    }

    // Bones
    let num_bones = r.read_varint(true)? as usize;
    let mut bone_names = Vec::with_capacity(num_bones);
    let mut bones_json = Vec::with_capacity(num_bones);
    for i in 0..num_bones {
        let name = r.read_string()?.unwrap_or_default();
        let parent_name = if i == 0 {
            None
        } else {
            let pi = r.read_varint(true)? as usize;
            Some(
                bone_names
                    .get(pi)
                    .cloned()
                    .ok_or_else(|| anyhow!("Bone parent index {pi} out of bounds"))?,
            )
        };
        let rotation = r.read_f32()?;
        let bx = r.read_f32()?;
        let by = r.read_f32()?;
        let scale_x = r.read_f32()?;
        let scale_y = r.read_f32()?;
        let shear_x = r.read_f32()?;
        let shear_y = r.read_f32()?;
        let length = r.read_f32()?;
        let tm = r.read_varint(true)?;
        let skin_req = r.read_bool()?;
        let color = if nonessential {
            Some(r.read_rgba()?)
        } else {
            None
        };

        let mut bobj = Map::new();
        bobj.insert("name".to_owned(), json!(name));
        if let Some(p) = parent_name {
            bobj.insert("parent".to_owned(), json!(p));
        }
        if length != 0.0 {
            bobj.insert("length".to_owned(), v41_f32_json(length));
        }
        if tm != 0 {
            bobj.insert("transform".to_owned(), json!(v41_transform_to_str(tm)));
        }
        if skin_req {
            bobj.insert("skin".to_owned(), json!(true));
        }
        if bx != 0.0 {
            bobj.insert("x".to_owned(), v41_f32_json(bx));
        }
        if by != 0.0 {
            bobj.insert("y".to_owned(), v41_f32_json(by));
        }
        if rotation != 0.0 {
            bobj.insert("rotation".to_owned(), v41_f32_json(rotation));
        }
        if scale_x != 1.0 {
            bobj.insert("scaleX".to_owned(), v41_f32_json(scale_x));
        }
        if scale_y != 1.0 {
            bobj.insert("scaleY".to_owned(), v41_f32_json(scale_y));
        }
        if shear_x != 0.0 {
            bobj.insert("shearX".to_owned(), v41_f32_json(shear_x));
        }
        if shear_y != 0.0 {
            bobj.insert("shearY".to_owned(), v41_f32_json(shear_y));
        }
        if let Some(c) = color {
            if c != [0, 0, 0, 0] {
                bobj.insert("color".to_owned(), json!(v41_rgba_hex(c)));
            }
        }
        bone_names.push(name);
        bones_json.push(Value::Object(bobj));
    }

    // Slots
    let num_slots = r.read_varint(true)? as usize;
    let mut slot_names = Vec::with_capacity(num_slots);
    let mut slots_json = Vec::with_capacity(num_slots);
    for _ in 0..num_slots {
        let name = r.read_string()?.unwrap_or_default();
        let bi = r.read_varint(true)? as usize;
        let bname = bone_names
            .get(bi)
            .cloned()
            .ok_or_else(|| anyhow!("Slot `{name}` bone index {bi} out of bounds"))?;
        let color = r.read_rgba()?;
        let dark = r.read_rgba()?;
        let attachment = r.read_string_ref()?;
        let blend = r.read_varint(true)?;

        let mut sobj = Map::new();
        sobj.insert("name".to_owned(), json!(name));
        sobj.insert("bone".to_owned(), json!(bname));
        if color != [255, 255, 255, 255] {
            sobj.insert("color".to_owned(), json!(v41_rgba_hex(color)));
        }
        if dark != [255, 255, 255, 255] {
            sobj.insert(
                "dark".to_owned(),
                json!(v41_rgb_hex(dark[0], dark[1], dark[2])),
            );
        }
        if let Some(att) = attachment.filter(|s| !s.is_empty()) {
            sobj.insert("attachment".to_owned(), json!(att));
        }
        if blend != 0 {
            sobj.insert("blend".to_owned(), json!(v41_blend_to_str(blend)));
        }
        slot_names.push(name);
        slots_json.push(Value::Object(sobj));
    }

    // IK constraints
    let num_ik = r.read_varint(true)? as usize;
    let mut ik_names = Vec::with_capacity(num_ik);
    let mut ik_json = Vec::with_capacity(num_ik);
    for _ in 0..num_ik {
        let name = r.read_string()?.unwrap_or_default();
        let order = r.read_varint(true)?;
        let skin_req = r.read_bool()?;
        let bcount = r.read_varint(true)? as usize;
        let mut cbones = Vec::with_capacity(bcount);
        for _ in 0..bcount {
            let bi = r.read_varint(true)? as usize;
            cbones.push(json!(bone_names
                .get(bi)
                .cloned()
                .ok_or_else(|| anyhow!("IK bone index {bi} out of bounds"))?));
        }
        let target_bi = r.read_varint(true)? as usize;
        let target = bone_names
            .get(target_bi)
            .cloned()
            .ok_or_else(|| anyhow!("IK target index {target_bi} out of bounds"))?;
        let mix = r.read_f32()?;
        let softness = r.read_f32()?;
        let bend = r.read_i8()?;
        let compress = r.read_bool()?;
        let stretch = r.read_bool()?;
        let uniform = r.read_bool()?;

        let mut obj = Map::new();
        obj.insert("name".to_owned(), json!(name));
        if order != 0 {
            obj.insert("order".to_owned(), json!(order));
        }
        if skin_req {
            obj.insert("skin".to_owned(), json!(true));
        }
        obj.insert("bones".to_owned(), Value::Array(cbones));
        obj.insert("target".to_owned(), json!(target));
        if mix != 1.0 {
            obj.insert("mix".to_owned(), v41_f32_json(mix));
        }
        if softness != 0.0 {
            obj.insert("softness".to_owned(), v41_f32_json(softness));
        }
        if bend < 0 {
            obj.insert("bendPositive".to_owned(), json!(false));
        }
        if compress {
            obj.insert("compress".to_owned(), json!(true));
        }
        if stretch {
            obj.insert("stretch".to_owned(), json!(true));
        }
        if uniform {
            obj.insert("uniform".to_owned(), json!(true));
        }
        ik_names.push(name);
        ik_json.push(Value::Object(obj));
    }

    // Transform constraints
    let num_tc = r.read_varint(true)? as usize;
    let mut tc_names = Vec::with_capacity(num_tc);
    let mut tc_json = Vec::with_capacity(num_tc);
    for _ in 0..num_tc {
        let name = r.read_string()?.unwrap_or_default();
        let order = r.read_varint(true)?;
        let skin_req = r.read_bool()?;
        let bcount = r.read_varint(true)? as usize;
        let mut cbones = Vec::with_capacity(bcount);
        for _ in 0..bcount {
            let bi = r.read_varint(true)? as usize;
            cbones.push(json!(bone_names.get(bi).cloned().ok_or_else(
                || anyhow!("Transform bone index {bi} out of bounds")
            )?));
        }
        let target_bi = r.read_varint(true)? as usize;
        let target = bone_names
            .get(target_bi)
            .cloned()
            .ok_or_else(|| anyhow!("Transform target index {target_bi} out of bounds"))?;
        let local = r.read_bool()?;
        let relative = r.read_bool()?;
        let off_rot = r.read_f32()?;
        let off_x = r.read_f32()?;
        let off_y = r.read_f32()?;
        let off_sx = r.read_f32()?;
        let off_sy = r.read_f32()?;
        let off_shy = r.read_f32()?;
        let mix_rot = r.read_f32()?;
        let mix_x = r.read_f32()?;
        let mix_y = r.read_f32()?;
        let mix_sx = r.read_f32()?;
        let mix_sy = r.read_f32()?;
        let mix_shy = r.read_f32()?;

        let mut obj = Map::new();
        obj.insert("name".to_owned(), json!(name));
        if order != 0 {
            obj.insert("order".to_owned(), json!(order));
        }
        if skin_req {
            obj.insert("skin".to_owned(), json!(true));
        }
        obj.insert("bones".to_owned(), Value::Array(cbones));
        obj.insert("target".to_owned(), json!(target));
        if local {
            obj.insert("local".to_owned(), json!(true));
        }
        if relative {
            obj.insert("relative".to_owned(), json!(true));
        }
        if off_rot != 0.0 {
            obj.insert("rotation".to_owned(), v41_f32_json(off_rot));
        }
        if off_x != 0.0 {
            obj.insert("x".to_owned(), v41_f32_json(off_x));
        }
        if off_y != 0.0 {
            obj.insert("y".to_owned(), v41_f32_json(off_y));
        }
        if off_sx != 0.0 {
            obj.insert("scaleX".to_owned(), v41_f32_json(off_sx));
        }
        if off_sy != 0.0 {
            obj.insert("scaleY".to_owned(), v41_f32_json(off_sy));
        }
        if off_shy != 0.0 {
            obj.insert("shearY".to_owned(), v41_f32_json(off_shy));
        }
        obj.insert("mixRotate".to_owned(), v41_f32_json(mix_rot));
        obj.insert("mixX".to_owned(), v41_f32_json(mix_x));
        obj.insert("mixY".to_owned(), v41_f32_json(mix_y));
        obj.insert("mixScaleX".to_owned(), v41_f32_json(mix_sx));
        obj.insert("mixScaleY".to_owned(), v41_f32_json(mix_sy));
        obj.insert("mixShearY".to_owned(), v41_f32_json(mix_shy));
        tc_names.push(name);
        tc_json.push(Value::Object(obj));
    }

    // Path constraints
    let num_pc = r.read_varint(true)? as usize;
    let mut pc_names = Vec::with_capacity(num_pc);
    let mut pc_json = Vec::with_capacity(num_pc);
    for _ in 0..num_pc {
        let name = r.read_string()?.unwrap_or_default();
        let order = r.read_varint(true)?;
        let skin_req = r.read_bool()?;
        let bcount = r.read_varint(true)? as usize;
        let mut cbones = Vec::with_capacity(bcount);
        for _ in 0..bcount {
            let bi = r.read_varint(true)? as usize;
            cbones
                .push(json!(bone_names.get(bi).cloned().ok_or_else(
                    || anyhow!("Path bone index {bi} out of bounds")
                )?));
        }
        let target_si = r.read_varint(true)? as usize;
        let target = slot_names
            .get(target_si)
            .cloned()
            .ok_or_else(|| anyhow!("Path target slot index {target_si} out of bounds"))?;
        let pos_mode = r.read_varint(true)?;
        let sp_mode = r.read_varint(true)?;
        let rot_mode = r.read_varint(true)?;
        let off_rot = r.read_f32()?;
        let position = r.read_f32()?;
        let spacing = r.read_f32()?;
        let mix_rot = r.read_f32()?;
        let mix_x = r.read_f32()?;
        let mix_y = r.read_f32()?;

        let mut obj = Map::new();
        obj.insert("name".to_owned(), json!(name));
        if order != 0 {
            obj.insert("order".to_owned(), json!(order));
        }
        if skin_req {
            obj.insert("skin".to_owned(), json!(true));
        }
        obj.insert("bones".to_owned(), Value::Array(cbones));
        obj.insert("target".to_owned(), json!(target));
        obj.insert(
            "positionMode".to_owned(),
            json!(v41_pos_mode_to_str(pos_mode)),
        );
        obj.insert(
            "spacingMode".to_owned(),
            json!(v41_spacing_mode_to_str(sp_mode)),
        );
        obj.insert(
            "rotateMode".to_owned(),
            json!(v41_rotate_mode_to_str(rot_mode)),
        );
        if off_rot != 0.0 {
            obj.insert("rotation".to_owned(), v41_f32_json(off_rot));
        }
        if position != 0.0 {
            obj.insert("position".to_owned(), v41_f32_json(position));
        }
        if spacing != 0.0 {
            obj.insert("spacing".to_owned(), v41_f32_json(spacing));
        }
        obj.insert("mixRotate".to_owned(), v41_f32_json(mix_rot));
        obj.insert("mixX".to_owned(), v41_f32_json(mix_x));
        obj.insert("mixY".to_owned(), v41_f32_json(mix_y));
        pc_names.push(name);
        pc_json.push(Value::Object(obj));
    }

    // Skins
    let mut skin_names = Vec::new();
    let mut skins_json = Vec::new();
    if let Some(def_skin) = read_skin_41(
        &mut r,
        true,
        nonessential,
        &bone_names,
        &slot_names,
        &ik_names,
        &tc_names,
        &pc_names,
    )? {
        skin_names.push("default".to_owned());
        skins_json.push(def_skin);
    }
    let num_skins = r.read_varint(true)? as usize;
    for _ in 0..num_skins {
        let skin = read_skin_41(
            &mut r,
            false,
            nonessential,
            &bone_names,
            &slot_names,
            &ik_names,
            &tc_names,
            &pc_names,
        )?
        .ok_or_else(|| anyhow!("Unexpected empty named skin in Spine 4.1 binary"))?;
        let sname = skin
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        skin_names.push(sname);
        skins_json.push(skin);
    }

    // Events
    let num_events = r.read_varint(true)? as usize;
    let mut event_defs: Vec<(String, String, bool)> = Vec::with_capacity(num_events);
    let mut events_map = Map::new();
    for _ in 0..num_events {
        let name = r.read_string_ref()?.unwrap_or_default();
        let iv = r.read_varint(false)?;
        let fv = r.read_f32()?;
        let sv = r.read_string()?.unwrap_or_default();
        let audio = r.read_string()?.unwrap_or_default();
        let has_audio = !audio.is_empty();
        let (vol, bal) = if has_audio {
            (r.read_f32()?, r.read_f32()?)
        } else {
            (1.0, 0.0)
        };
        let mut eobj = Map::new();
        if iv != 0 {
            eobj.insert("int".to_owned(), json!(iv));
        }
        if fv != 0.0 {
            eobj.insert("float".to_owned(), v41_f32_json(fv));
        }
        if !sv.is_empty() {
            eobj.insert("string".to_owned(), json!(sv));
        }
        if has_audio {
            eobj.insert("audio".to_owned(), json!(audio));
            if vol != 1.0 {
                eobj.insert("volume".to_owned(), v41_f32_json(vol));
            }
            if bal != 0.0 {
                eobj.insert("balance".to_owned(), v41_f32_json(bal));
            }
        }
        event_defs.push((name.clone(), sv, has_audio));
        events_map.insert(name, Value::Object(eobj));
    }

    // Animations
    let num_anims = r.read_varint(true)? as usize;
    let mut anims_map = Map::new();
    for _ in 0..num_anims {
        let aname = r.read_string()?.unwrap_or_default();
        let aval = read_animation_41(
            &mut r,
            &bone_names,
            &slot_names,
            &ik_names,
            &tc_names,
            &pc_names,
            &skin_names,
            &event_defs,
        )?;
        anims_map.insert(aname, aval);
    }

    let mut root = Map::new();
    root.insert("skeleton".to_owned(), Value::Object(skel_obj));
    root.insert("bones".to_owned(), Value::Array(bones_json));
    if !slots_json.is_empty() {
        root.insert("slots".to_owned(), Value::Array(slots_json));
    }
    if !ik_json.is_empty() {
        root.insert("ik".to_owned(), Value::Array(ik_json));
    }
    if !tc_json.is_empty() {
        root.insert("transform".to_owned(), Value::Array(tc_json));
    }
    if !pc_json.is_empty() {
        root.insert("path".to_owned(), Value::Array(pc_json));
    }
    if !skins_json.is_empty() {
        root.insert("skins".to_owned(), Value::Array(skins_json));
    }
    if !events_map.is_empty() {
        root.insert("events".to_owned(), Value::Object(events_map));
    }
    root.insert("animations".to_owned(), Value::Object(anims_map));

    Ok(Value::Object(root))
}

#[allow(clippy::too_many_arguments)]
fn read_skin_41(
    r: &mut Reader41<'_>,
    default_skin: bool,
    nonessential: bool,
    bone_names: &[String],
    slot_names: &[String],
    ik_names: &[String],
    tc_names: &[String],
    pc_names: &[String],
) -> Result<Option<Value>> {
    let mut sobj = Map::new();
    let slot_count = if default_skin {
        let sc = r.read_varint(true)? as usize;
        if sc == 0 {
            return Ok(None);
        }
        sobj.insert("name".to_owned(), json!("default"));
        sc
    } else {
        let name = r.read_string_ref()?.unwrap_or_default();
        sobj.insert("name".to_owned(), json!(name));

        let nb = r.read_varint(true)? as usize;
        if nb > 0 {
            let mut arr = Vec::with_capacity(nb);
            for _ in 0..nb {
                let bi = r.read_varint(true)? as usize;
                arr.push(json!(bone_names
                    .get(bi)
                    .cloned()
                    .ok_or_else(|| anyhow!("Skin bone index {bi} out of bounds"))?));
            }
            sobj.insert("bones".to_owned(), Value::Array(arr));
        }

        let nik = r.read_varint(true)? as usize;
        if nik > 0 {
            let mut arr = Vec::with_capacity(nik);
            for _ in 0..nik {
                let ci = r.read_varint(true)? as usize;
                arr.push(json!(ik_names
                    .get(ci)
                    .cloned()
                    .ok_or_else(|| anyhow!("Skin IK index {ci} out of bounds"))?));
            }
            sobj.insert("ik".to_owned(), Value::Array(arr));
        }

        let ntc = r.read_varint(true)? as usize;
        if ntc > 0 {
            let mut arr = Vec::with_capacity(ntc);
            for _ in 0..ntc {
                let ci = r.read_varint(true)? as usize;
                arr.push(json!(tc_names.get(ci).cloned().ok_or_else(|| anyhow!(
                    "Skin transform index {ci} out of bounds"
                ))?));
            }
            sobj.insert("transform".to_owned(), Value::Array(arr));
        }

        let npc = r.read_varint(true)? as usize;
        if npc > 0 {
            let mut arr = Vec::with_capacity(npc);
            for _ in 0..npc {
                let ci = r.read_varint(true)? as usize;
                arr.push(json!(pc_names
                    .get(ci)
                    .cloned()
                    .ok_or_else(|| anyhow!("Skin path index {ci} out of bounds"))?));
            }
            sobj.insert("path".to_owned(), Value::Array(arr));
        }

        r.read_varint(true)? as usize
    };

    if slot_count > 0 {
        let mut atts_by_slot = Map::new();
        for _ in 0..slot_count {
            let si = r.read_varint(true)? as usize;
            let sname = slot_names
                .get(si)
                .cloned()
                .ok_or_else(|| anyhow!("Skin slot index {si} out of bounds"))?;
            let att_count = r.read_varint(true)? as usize;
            let mut smap = Map::new();
            for _ in 0..att_count {
                let key_name = r.read_string_ref()?.unwrap_or_default();
                let att = read_attachment_41(r, &key_name, nonessential, slot_names)?;
                smap.insert(key_name, att);
            }
            atts_by_slot.insert(sname, Value::Object(smap));
        }
        sobj.insert("attachments".to_owned(), Value::Object(atts_by_slot));
    } else {
        sobj.insert("attachments".to_owned(), Value::Object(Map::new()));
    }
    Ok(Some(Value::Object(sobj)))
}

fn read_attachment_41(
    r: &mut Reader41<'_>,
    key_name: &str,
    nonessential: bool,
    slot_names: &[String],
) -> Result<Value> {
    let actual_name = r
        .read_string_ref()?
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| key_name.to_owned());
    let att_type = r.read_u8()?;
    let mut obj = Map::new();
    if actual_name != key_name {
        obj.insert("name".to_owned(), json!(actual_name));
    }

    match att_type {
        V41_ATT_REGION => {
            let path = r
                .read_string_ref()?
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| actual_name.clone());
            let rotation = r.read_f32()?;
            let x = r.read_f32()?;
            let y = r.read_f32()?;
            let scale_x = r.read_f32()?;
            let scale_y = r.read_f32()?;
            let width = r.read_f32()?;
            let height = r.read_f32()?;
            let color = r.read_rgba()?;
            let sequence = r.read_sequence()?;
            if path != actual_name {
                obj.insert("path".to_owned(), json!(path));
            }
            if x != 0.0 {
                obj.insert("x".to_owned(), v41_f32_json(x));
            }
            if y != 0.0 {
                obj.insert("y".to_owned(), v41_f32_json(y));
            }
            if scale_x != 1.0 {
                obj.insert("scaleX".to_owned(), v41_f32_json(scale_x));
            }
            if scale_y != 1.0 {
                obj.insert("scaleY".to_owned(), v41_f32_json(scale_y));
            }
            if rotation != 0.0 {
                obj.insert("rotation".to_owned(), v41_f32_json(rotation));
            }
            obj.insert("width".to_owned(), v41_f32_json(width));
            obj.insert("height".to_owned(), v41_f32_json(height));
            if color != [255, 255, 255, 255] {
                obj.insert("color".to_owned(), json!(v41_rgba_hex(color)));
            }
            if let Some(seq) = sequence {
                obj.insert("sequence".to_owned(), seq);
            }
        }
        V41_ATT_BOUNDINGBOX => {
            obj.insert("type".to_owned(), json!("boundingbox"));
            let vc = r.read_varint(true)? as usize;
            let verts = r.read_vertices_json(vc)?;
            obj.insert("vertexCount".to_owned(), json!(vc));
            obj.insert("vertices".to_owned(), Value::Array(verts));
            if nonessential {
                let c = r.read_rgba()?;
                if c != [0, 0, 0, 0] {
                    obj.insert("color".to_owned(), json!(v41_rgba_hex(c)));
                }
            }
        }
        V41_ATT_MESH => {
            obj.insert("type".to_owned(), json!("mesh"));
            let path = r
                .read_string_ref()?
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| actual_name.clone());
            let color = r.read_rgba()?;
            let vc = r.read_varint(true)? as usize;
            let uvs = r.read_float_array(vc * 2)?;
            let tris = r.read_short_array()?;
            let verts = r.read_vertices_json(vc)?;
            let hull = r.read_varint(true)? as usize;
            let sequence = r.read_sequence()?;
            let (edges, width, height) = if nonessential {
                (r.read_short_array()?, r.read_f32()?, r.read_f32()?)
            } else {
                (Vec::new(), 0.0, 0.0)
            };
            if path != actual_name {
                obj.insert("path".to_owned(), json!(path));
            }
            if color != [255, 255, 255, 255] {
                obj.insert("color".to_owned(), json!(v41_rgba_hex(color)));
            }
            obj.insert(
                "uvs".to_owned(),
                Value::Array(uvs.into_iter().map(v41_f32_json).collect()),
            );
            obj.insert(
                "triangles".to_owned(),
                Value::Array(tris.into_iter().map(|v| json!(v)).collect()),
            );
            obj.insert("vertices".to_owned(), Value::Array(verts));
            obj.insert("hull".to_owned(), json!(hull));
            if !edges.is_empty() {
                obj.insert(
                    "edges".to_owned(),
                    Value::Array(edges.into_iter().map(|v| json!(v)).collect()),
                );
            }
            if width > 0.0 {
                obj.insert("width".to_owned(), v41_f32_json(width));
            }
            if height > 0.0 {
                obj.insert("height".to_owned(), v41_f32_json(height));
            }
            if let Some(seq) = sequence {
                obj.insert("sequence".to_owned(), seq);
            }
        }
        V41_ATT_LINKEDMESH => {
            obj.insert("type".to_owned(), json!("linkedmesh"));
            let path = r
                .read_string_ref()?
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| actual_name.clone());
            let color = r.read_rgba()?;
            let skin_name = r.read_string_ref()?.unwrap_or_default();
            let parent = r.read_string_ref()?.unwrap_or_default();
            let inherit_tl = r.read_bool()?;
            let sequence = r.read_sequence()?;
            let (width, height) = if nonessential {
                (r.read_f32()?, r.read_f32()?)
            } else {
                (0.0, 0.0)
            };
            if path != actual_name {
                obj.insert("path".to_owned(), json!(path));
            }
            if !skin_name.is_empty() {
                obj.insert("skin".to_owned(), json!(skin_name));
            }
            obj.insert("parent".to_owned(), json!(parent));
            if !inherit_tl {
                obj.insert("timelines".to_owned(), json!(false));
            }
            if color != [255, 255, 255, 255] {
                obj.insert("color".to_owned(), json!(v41_rgba_hex(color)));
            }
            if width > 0.0 {
                obj.insert("width".to_owned(), v41_f32_json(width));
            }
            if height > 0.0 {
                obj.insert("height".to_owned(), v41_f32_json(height));
            }
            if let Some(seq) = sequence {
                obj.insert("sequence".to_owned(), seq);
            }
        }
        V41_ATT_PATH => {
            obj.insert("type".to_owned(), json!("path"));
            let closed = r.read_bool()?;
            let constant_speed = r.read_bool()?;
            let vc = r.read_varint(true)? as usize;
            let verts = r.read_vertices_json(vc)?;
            let lengths = r.read_float_array(vc / 3)?;
            if closed {
                obj.insert("closed".to_owned(), json!(true));
            }
            if !constant_speed {
                obj.insert("constantSpeed".to_owned(), json!(false));
            }
            obj.insert("vertexCount".to_owned(), json!(vc));
            obj.insert("vertices".to_owned(), Value::Array(verts));
            obj.insert(
                "lengths".to_owned(),
                Value::Array(lengths.into_iter().map(v41_f32_json).collect()),
            );
            if nonessential {
                let c = r.read_rgba()?;
                if c != [0, 0, 0, 0] {
                    obj.insert("color".to_owned(), json!(v41_rgba_hex(c)));
                }
            }
        }
        V41_ATT_POINT => {
            obj.insert("type".to_owned(), json!("point"));
            let rotation = r.read_f32()?;
            let x = r.read_f32()?;
            let y = r.read_f32()?;
            if x != 0.0 {
                obj.insert("x".to_owned(), v41_f32_json(x));
            }
            if y != 0.0 {
                obj.insert("y".to_owned(), v41_f32_json(y));
            }
            if rotation != 0.0 {
                obj.insert("rotation".to_owned(), v41_f32_json(rotation));
            }
            if nonessential {
                let c = r.read_rgba()?;
                if c != [0, 0, 0, 0] {
                    obj.insert("color".to_owned(), json!(v41_rgba_hex(c)));
                }
            }
        }
        V41_ATT_CLIPPING => {
            obj.insert("type".to_owned(), json!("clipping"));
            let end_idx = r.read_varint(true)? as usize;
            let vc = r.read_varint(true)? as usize;
            let verts = r.read_vertices_json(vc)?;
            if let Some(end_name) = slot_names.get(end_idx) {
                obj.insert("end".to_owned(), json!(end_name));
            }
            obj.insert("vertexCount".to_owned(), json!(vc));
            obj.insert("vertices".to_owned(), Value::Array(verts));
            if nonessential {
                let c = r.read_rgba()?;
                if c != [0, 0, 0, 0] {
                    obj.insert("color".to_owned(), json!(v41_rgba_hex(c)));
                }
            }
        }
        other => bail!("Unknown Spine 4.1 attachment type {other}"),
    }

    Ok(Value::Object(obj))
}

#[allow(clippy::too_many_arguments)]
fn read_animation_41(
    r: &mut Reader41<'_>,
    bone_names: &[String],
    slot_names: &[String],
    ik_names: &[String],
    tc_names: &[String],
    pc_names: &[String],
    skin_names: &[String],
    event_defs: &[(String, String, bool)],
) -> Result<Value> {
    let mut anim = Map::new();
    let _total_timelines = r.read_varint(true)?;

    // 1. Slot timelines
    let n_slots = r.read_varint(true)? as usize;
    if n_slots > 0 {
        let mut slots_tl = Map::new();
        for _ in 0..n_slots {
            let si = r.read_varint(true)? as usize;
            let sname = slot_names
                .get(si)
                .cloned()
                .ok_or_else(|| anyhow!("Anim slot index {si} out of bounds"))?;
            let n_tls = r.read_varint(true)? as usize;
            let mut smap = Map::new();
            for _ in 0..n_tls {
                let tl_type = r.read_u8()?;
                let fc = r.read_varint(true)? as usize;
                match tl_type {
                    V41_SLOT_ATTACHMENT => {
                        let mut frames = Vec::with_capacity(fc);
                        for _ in 0..fc {
                            let time = r.read_f32()?;
                            let name = r.read_string_ref()?;
                            let mut f = Map::new();
                            f.insert("time".to_owned(), v41_f32_json(time));
                            if let Some(n) = name.filter(|s| !s.is_empty()) {
                                f.insert("name".to_owned(), json!(n));
                            }
                            frames.push(Value::Object(f));
                        }
                        smap.insert("attachment".to_owned(), Value::Array(frames));
                    }
                    V41_SLOT_RGBA => {
                        let _bc = r.read_varint(true)?;
                        let mut frames = Vec::with_capacity(fc);
                        if fc > 0 {
                            let mut time = r.read_f32()?;
                            let mut rgba = r.read_rgba()?;
                            for fi in 0..fc {
                                let mut f = Map::new();
                                f.insert("time".to_owned(), v41_f32_json(time));
                                f.insert("color".to_owned(), json!(v41_rgba_hex(rgba)));
                                if fi + 1 < fc {
                                    let t2 = r.read_f32()?;
                                    let c2 = r.read_rgba()?;
                                    r.read_curve_into(&mut f, 4)?;
                                    time = t2;
                                    rgba = c2;
                                }
                                frames.push(Value::Object(f));
                            }
                        }
                        smap.insert("rgba".to_owned(), Value::Array(frames));
                    }
                    V41_SLOT_RGB => {
                        let _bc = r.read_varint(true)?;
                        let mut frames = Vec::with_capacity(fc);
                        if fc > 0 {
                            let mut time = r.read_f32()?;
                            let mut rgb = [r.read_u8()?, r.read_u8()?, r.read_u8()?];
                            for fi in 0..fc {
                                let mut f = Map::new();
                                f.insert("time".to_owned(), v41_f32_json(time));
                                f.insert(
                                    "color".to_owned(),
                                    json!(v41_rgb_hex(rgb[0], rgb[1], rgb[2])),
                                );
                                if fi + 1 < fc {
                                    let t2 = r.read_f32()?;
                                    let c2 = [r.read_u8()?, r.read_u8()?, r.read_u8()?];
                                    r.read_curve_into(&mut f, 3)?;
                                    time = t2;
                                    rgb = c2;
                                }
                                frames.push(Value::Object(f));
                            }
                        }
                        smap.insert("rgb".to_owned(), Value::Array(frames));
                    }
                    V41_SLOT_RGBA2 => {
                        let _bc = r.read_varint(true)?;
                        let mut frames = Vec::with_capacity(fc);
                        if fc > 0 {
                            let mut time = r.read_f32()?;
                            let mut light = r.read_rgba()?;
                            let mut dark = [r.read_u8()?, r.read_u8()?, r.read_u8()?];
                            for fi in 0..fc {
                                let mut f = Map::new();
                                f.insert("time".to_owned(), v41_f32_json(time));
                                f.insert("light".to_owned(), json!(v41_rgba_hex(light)));
                                f.insert(
                                    "dark".to_owned(),
                                    json!(v41_rgb_hex(dark[0], dark[1], dark[2])),
                                );
                                if fi + 1 < fc {
                                    let t2 = r.read_f32()?;
                                    let l2 = r.read_rgba()?;
                                    let d2 = [r.read_u8()?, r.read_u8()?, r.read_u8()?];
                                    r.read_curve_into(&mut f, 7)?;
                                    time = t2;
                                    light = l2;
                                    dark = d2;
                                }
                                frames.push(Value::Object(f));
                            }
                        }
                        smap.insert("rgba2".to_owned(), Value::Array(frames));
                    }
                    V41_SLOT_RGB2 => {
                        let _bc = r.read_varint(true)?;
                        let mut frames = Vec::with_capacity(fc);
                        if fc > 0 {
                            let mut time = r.read_f32()?;
                            let mut light = [r.read_u8()?, r.read_u8()?, r.read_u8()?];
                            let mut dark = [r.read_u8()?, r.read_u8()?, r.read_u8()?];
                            for fi in 0..fc {
                                let mut f = Map::new();
                                f.insert("time".to_owned(), v41_f32_json(time));
                                f.insert(
                                    "light".to_owned(),
                                    json!(v41_rgb_hex(light[0], light[1], light[2])),
                                );
                                f.insert(
                                    "dark".to_owned(),
                                    json!(v41_rgb_hex(dark[0], dark[1], dark[2])),
                                );
                                if fi + 1 < fc {
                                    let t2 = r.read_f32()?;
                                    let l2 = [r.read_u8()?, r.read_u8()?, r.read_u8()?];
                                    let d2 = [r.read_u8()?, r.read_u8()?, r.read_u8()?];
                                    r.read_curve_into(&mut f, 6)?;
                                    time = t2;
                                    light = l2;
                                    dark = d2;
                                }
                                frames.push(Value::Object(f));
                            }
                        }
                        smap.insert("rgb2".to_owned(), Value::Array(frames));
                    }
                    V41_SLOT_ALPHA => {
                        let _bc = r.read_varint(true)?;
                        let mut frames = Vec::with_capacity(fc);
                        if fc > 0 {
                            let mut time = r.read_f32()?;
                            let mut a = r.read_u8()? as f32 / 255.0;
                            for fi in 0..fc {
                                let mut f = Map::new();
                                f.insert("time".to_owned(), v41_f32_json(time));
                                f.insert("value".to_owned(), v41_f32_json(a));
                                if fi + 1 < fc {
                                    let t2 = r.read_f32()?;
                                    let a2 = r.read_u8()? as f32 / 255.0;
                                    r.read_curve_into(&mut f, 1)?;
                                    time = t2;
                                    a = a2;
                                }
                                frames.push(Value::Object(f));
                            }
                        }
                        smap.insert("alpha".to_owned(), Value::Array(frames));
                    }
                    other => bail!("Invalid Spine 4.1 slot timeline type {other}"),
                }
            }
            slots_tl.insert(sname, Value::Object(smap));
        }
        anim.insert("slots".to_owned(), Value::Object(slots_tl));
    }

    // 2. Bone timelines
    let n_bones = r.read_varint(true)? as usize;
    if n_bones > 0 {
        let mut bones_tl = Map::new();
        for _ in 0..n_bones {
            let bi = r.read_varint(true)? as usize;
            let bname = bone_names
                .get(bi)
                .cloned()
                .ok_or_else(|| anyhow!("Anim bone index {bi} out of bounds"))?;
            let n_tls = r.read_varint(true)? as usize;
            let mut bmap = Map::new();
            for _ in 0..n_tls {
                let tl_type = r.read_u8()?;
                let fc = r.read_varint(true)? as usize;
                let (key, frames) = match tl_type {
                    V41_BONE_ROTATE => ("rotate", r.read_timeline1_json(fc)?),
                    V41_BONE_TRANSLATE => ("translate", r.read_timeline2_json(fc)?),
                    V41_BONE_TRANSLATEX => ("translatex", r.read_timeline1_json(fc)?),
                    V41_BONE_TRANSLATEY => ("translatey", r.read_timeline1_json(fc)?),
                    V41_BONE_SCALE => ("scale", r.read_timeline2_json(fc)?),
                    V41_BONE_SCALEX => ("scalex", r.read_timeline1_json(fc)?),
                    V41_BONE_SCALEY => ("scaley", r.read_timeline1_json(fc)?),
                    V41_BONE_SHEAR => ("shear", r.read_timeline2_json(fc)?),
                    V41_BONE_SHEARX => ("shearx", r.read_timeline1_json(fc)?),
                    V41_BONE_SHEARY => ("sheary", r.read_timeline1_json(fc)?),
                    other => bail!("Invalid Spine 4.1 bone timeline type {other}"),
                };
                bmap.insert(key.to_owned(), Value::Array(frames));
            }
            bones_tl.insert(bname, Value::Object(bmap));
        }
        anim.insert("bones".to_owned(), Value::Object(bones_tl));
    }

    // 3. IK timelines
    let n_ik = r.read_varint(true)? as usize;
    if n_ik > 0 {
        let mut ik_tl = Map::new();
        for _ in 0..n_ik {
            let idx = r.read_varint(true)? as usize;
            let name = ik_names
                .get(idx)
                .cloned()
                .ok_or_else(|| anyhow!("Anim IK index {idx} out of bounds"))?;
            let fc = r.read_varint(true)? as usize;
            let _bc = r.read_varint(true)?;
            let mut frames = Vec::with_capacity(fc);
            if fc > 0 {
                let mut time = r.read_f32()?;
                let mut mix = r.read_f32()?;
                let mut softness = r.read_f32()?;
                for fi in 0..fc {
                    let bend = r.read_i8()?;
                    let compress = r.read_bool()?;
                    let stretch = r.read_bool()?;
                    let mut f = Map::new();
                    f.insert("time".to_owned(), v41_f32_json(time));
                    f.insert("mix".to_owned(), v41_f32_json(mix));
                    f.insert("softness".to_owned(), v41_f32_json(softness));
                    f.insert("bendPositive".to_owned(), json!(bend >= 0));
                    f.insert("compress".to_owned(), json!(compress));
                    f.insert("stretch".to_owned(), json!(stretch));
                    if fi + 1 < fc {
                        let t2 = r.read_f32()?;
                        let m2 = r.read_f32()?;
                        let s2 = r.read_f32()?;
                        r.read_curve_into(&mut f, 2)?;
                        time = t2;
                        mix = m2;
                        softness = s2;
                    }
                    frames.push(Value::Object(f));
                }
            }
            ik_tl.insert(name, Value::Array(frames));
        }
        anim.insert("ik".to_owned(), Value::Object(ik_tl));
    }

    // 4. Transform timelines
    let n_tc = r.read_varint(true)? as usize;
    if n_tc > 0 {
        let mut tc_tl = Map::new();
        for _ in 0..n_tc {
            let idx = r.read_varint(true)? as usize;
            let name = tc_names
                .get(idx)
                .cloned()
                .ok_or_else(|| anyhow!("Anim transform index {idx} out of bounds"))?;
            let fc = r.read_varint(true)? as usize;
            let _bc = r.read_varint(true)?;
            let mut frames = Vec::with_capacity(fc);
            if fc > 0 {
                let mut time = r.read_f32()?;
                let mut m = [
                    r.read_f32()?,
                    r.read_f32()?,
                    r.read_f32()?,
                    r.read_f32()?,
                    r.read_f32()?,
                    r.read_f32()?,
                ];
                for fi in 0..fc {
                    let mut f = Map::new();
                    f.insert("time".to_owned(), v41_f32_json(time));
                    f.insert("mixRotate".to_owned(), v41_f32_json(m[0]));
                    f.insert("mixX".to_owned(), v41_f32_json(m[1]));
                    f.insert("mixY".to_owned(), v41_f32_json(m[2]));
                    f.insert("mixScaleX".to_owned(), v41_f32_json(m[3]));
                    f.insert("mixScaleY".to_owned(), v41_f32_json(m[4]));
                    f.insert("mixShearY".to_owned(), v41_f32_json(m[5]));
                    if fi + 1 < fc {
                        let t2 = r.read_f32()?;
                        let m2 = [
                            r.read_f32()?,
                            r.read_f32()?,
                            r.read_f32()?,
                            r.read_f32()?,
                            r.read_f32()?,
                            r.read_f32()?,
                        ];
                        r.read_curve_into(&mut f, 6)?;
                        time = t2;
                        m = m2;
                    }
                    frames.push(Value::Object(f));
                }
            }
            tc_tl.insert(name, Value::Array(frames));
        }
        anim.insert("transform".to_owned(), Value::Object(tc_tl));
    }

    // 5. Path timelines
    let n_pc = r.read_varint(true)? as usize;
    if n_pc > 0 {
        let mut pc_tl = Map::new();
        for _ in 0..n_pc {
            let idx = r.read_varint(true)? as usize;
            let name = pc_names
                .get(idx)
                .cloned()
                .ok_or_else(|| anyhow!("Anim path index {idx} out of bounds"))?;
            let n_tls = r.read_varint(true)? as usize;
            let mut pm = Map::new();
            for _ in 0..n_tls {
                let tl_type = r.read_i8()?;
                let fc = r.read_varint(true)? as usize;
                match tl_type {
                    V41_PATH_POSITION => {
                        let frames = r.read_timeline1_json(fc)?;
                        pm.insert("position".to_owned(), Value::Array(frames));
                    }
                    V41_PATH_SPACING => {
                        let frames = r.read_timeline1_json(fc)?;
                        pm.insert("spacing".to_owned(), Value::Array(frames));
                    }
                    V41_PATH_MIX => {
                        let _bc = r.read_varint(true)?;
                        let mut frames = Vec::with_capacity(fc);
                        if fc > 0 {
                            let mut time = r.read_f32()?;
                            let mut mr = r.read_f32()?;
                            let mut mx = r.read_f32()?;
                            let mut my = r.read_f32()?;
                            for fi in 0..fc {
                                let mut f = Map::new();
                                f.insert("time".to_owned(), v41_f32_json(time));
                                f.insert("mixRotate".to_owned(), v41_f32_json(mr));
                                f.insert("mixX".to_owned(), v41_f32_json(mx));
                                f.insert("mixY".to_owned(), v41_f32_json(my));
                                if fi + 1 < fc {
                                    let t2 = r.read_f32()?;
                                    let mr2 = r.read_f32()?;
                                    let mx2 = r.read_f32()?;
                                    let my2 = r.read_f32()?;
                                    r.read_curve_into(&mut f, 3)?;
                                    time = t2;
                                    mr = mr2;
                                    mx = mx2;
                                    my = my2;
                                }
                                frames.push(Value::Object(f));
                            }
                        }
                        pm.insert("mix".to_owned(), Value::Array(frames));
                    }
                    other => bail!("Invalid Spine 4.1 path timeline type {other}"),
                }
            }
            pc_tl.insert(name, Value::Object(pm));
        }
        anim.insert("path".to_owned(), Value::Object(pc_tl));
    }

    // 6. Attachment timelines (deform & sequence)
    let n_att_skins = r.read_varint(true)? as usize;
    if n_att_skins > 0 {
        let mut att_skins = Map::new();
        for _ in 0..n_att_skins {
            let ski = r.read_varint(true)? as usize;
            let sname = skin_names
                .get(ski)
                .cloned()
                .ok_or_else(|| anyhow!("Attachment timeline skin index {ski} out of bounds"))?;
            let n_sl = r.read_varint(true)? as usize;
            let mut slot_map = Map::new();
            for _ in 0..n_sl {
                let sli = r.read_varint(true)? as usize;
                let slname = slot_names
                    .get(sli)
                    .cloned()
                    .ok_or_else(|| anyhow!("Attachment timeline slot index {sli} out of bounds"))?;
                let n_att = r.read_varint(true)? as usize;
                let mut att_map: Map<String, Value> = Map::new();
                for _ in 0..n_att {
                    let aname = r.read_string_ref()?.unwrap_or_default();
                    let tl_type = r.read_u8()?;
                    let fc = r.read_varint(true)? as usize;
                    let entry = att_map
                        .entry(aname)
                        .or_insert_with(|| Value::Object(Map::new()));
                    let entry_obj = entry.as_object_mut().unwrap();
                    match tl_type {
                        V41_ATTACHMENT_DEFORM => {
                            let _bc = r.read_varint(true)?;
                            let mut frames = Vec::with_capacity(fc);
                            if fc > 0 {
                                let mut time = r.read_f32()?;
                                for fi in 0..fc {
                                    let count = r.read_varint(true)? as usize;
                                    let mut f = Map::new();
                                    f.insert("time".to_owned(), v41_f32_json(time));
                                    if count > 0 {
                                        let start = r.read_varint(true)? as usize;
                                        let verts = r.read_float_array(count)?;
                                        if start > 0 {
                                            f.insert("offset".to_owned(), json!(start));
                                        }
                                        f.insert(
                                            "vertices".to_owned(),
                                            Value::Array(
                                                verts.into_iter().map(v41_f32_json).collect(),
                                            ),
                                        );
                                    }
                                    if fi + 1 < fc {
                                        let t2 = r.read_f32()?;
                                        r.read_curve_into(&mut f, 1)?;
                                        time = t2;
                                    }
                                    frames.push(Value::Object(f));
                                }
                            }
                            entry_obj.insert("deform".to_owned(), Value::Array(frames));
                        }
                        V41_ATTACHMENT_SEQUENCE => {
                            let mut frames = Vec::with_capacity(fc);
                            for _ in 0..fc {
                                let time = r.read_f32()?;
                                let mode_and_idx = r.read_u32_be()?;
                                let delay = r.read_f32()?;
                                let mode = mode_and_idx & 0xf;
                                let index = (mode_and_idx as i32) >> 4;
                                frames.push(json!({
                                    "time": v41_f32_json(time),
                                    "mode": v41_seq_mode_to_str(mode),
                                    "index": index,
                                    "delay": v41_f32_json(delay)
                                }));
                            }
                            entry_obj.insert("sequence".to_owned(), Value::Array(frames));
                        }
                        other => bail!("Invalid Spine 4.1 attachment timeline type {other}"),
                    }
                }
                slot_map.insert(slname, Value::Object(att_map));
            }
            att_skins.insert(sname, Value::Object(slot_map));
        }
        anim.insert("attachments".to_owned(), Value::Object(att_skins));
    }

    // 7. Draw order timeline
    let n_do = r.read_varint(true)? as usize;
    if n_do > 0 {
        let mut frames = Vec::with_capacity(n_do);
        for _ in 0..n_do {
            let time = r.read_f32()?;
            let off_count = r.read_varint(true)? as usize;
            let mut f = Map::new();
            f.insert("time".to_owned(), v41_f32_json(time));
            if off_count > 0 {
                let mut offsets = Vec::with_capacity(off_count);
                for _ in 0..off_count {
                    let si = r.read_varint(true)? as usize;
                    let off = r.read_varint(true)?;
                    let sname = slot_names
                        .get(si)
                        .cloned()
                        .ok_or_else(|| anyhow!("DrawOrder slot index {si} out of bounds"))?;
                    offsets.push(json!({ "slot": sname, "offset": off }));
                }
                f.insert("offsets".to_owned(), Value::Array(offsets));
            }
            frames.push(Value::Object(f));
        }
        anim.insert("drawOrder".to_owned(), Value::Array(frames));
    }

    // 8. Event timeline
    let n_ev = r.read_varint(true)? as usize;
    if n_ev > 0 {
        let mut frames = Vec::with_capacity(n_ev);
        for _ in 0..n_ev {
            let time = r.read_f32()?;
            let ev_idx = r.read_varint(true)? as usize;
            let (ev_name, def_str, has_audio) = event_defs
                .get(ev_idx)
                .ok_or_else(|| anyhow!("Event index {ev_idx} out of bounds"))?;
            let iv = r.read_varint(false)?;
            let fv = r.read_f32()?;
            let custom_str = r.read_bool()?;
            let sv = if custom_str {
                r.read_string()?.unwrap_or_default()
            } else {
                def_str.clone()
            };
            let mut f = Map::new();
            f.insert("time".to_owned(), v41_f32_json(time));
            f.insert("name".to_owned(), json!(ev_name));
            if iv != 0 {
                f.insert("int".to_owned(), json!(iv));
            }
            if fv != 0.0 {
                f.insert("float".to_owned(), v41_f32_json(fv));
            }
            if !sv.is_empty() {
                f.insert("string".to_owned(), json!(sv));
            }
            if *has_audio {
                let vol = r.read_f32()?;
                let bal = r.read_f32()?;
                f.insert("volume".to_owned(), v41_f32_json(vol));
                f.insert("balance".to_owned(), v41_f32_json(bal));
            }
            frames.push(Value::Object(f));
        }
        anim.insert("events".to_owned(), Value::Array(frames));
    }

    Ok(Value::Object(anim))
}

// ── Spine 4.1 JSON -> Binary Writer ───────────────────────────────────────────

struct Writer41 {
    body: Vec<u8>,
    strings: Vec<String>,
    string_map: HashMap<String, i32>,
}

impl Writer41 {
    fn new() -> Self {
        Self {
            body: Vec::with_capacity(16384),
            strings: Vec::new(),
            string_map: HashMap::new(),
        }
    }

    fn write_u8(buf: &mut Vec<u8>, v: u8) {
        buf.push(v);
    }

    fn write_i8(buf: &mut Vec<u8>, v: i8) {
        buf.push(v as u8);
    }

    fn write_bool(buf: &mut Vec<u8>, v: bool) {
        buf.push(u8::from(v));
    }

    fn write_u16(buf: &mut Vec<u8>, v: u16) {
        buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_u32(buf: &mut Vec<u8>, v: u32) {
        buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_f32(buf: &mut Vec<u8>, v: f32) {
        buf.extend_from_slice(&v.to_be_bytes());
    }

    fn write_varint(buf: &mut Vec<u8>, value: i32, optimize_positive: bool) {
        let mut v = if optimize_positive {
            value as u32
        } else {
            ((value << 1) ^ (value >> 31)) as u32
        };
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                buf.push(b);
                break;
            }
            buf.push(b | 0x80);
        }
    }

    fn write_string(buf: &mut Vec<u8>, s: &str, null_if_empty: bool) {
        if null_if_empty && s.is_empty() {
            Self::write_varint(buf, 0, true);
            return;
        }
        Self::write_varint(buf, (s.len() + 1) as i32, true);
        buf.extend_from_slice(s.as_bytes());
    }

    fn intern(&mut self, s: &str) -> i32 {
        if s.is_empty() {
            return 0;
        }
        if let Some(&idx) = self.string_map.get(s) {
            return idx;
        }
        let idx = (self.strings.len() + 1) as i32;
        self.strings.push(s.to_owned());
        self.string_map.insert(s.to_owned(), idx);
        idx
    }

    fn write_string_ref(&mut self, s: &str) {
        let idx = self.intern(s);
        Self::write_varint(&mut self.body, idx, true);
    }

    fn write_short_array(&mut self, items: &[u16]) {
        Self::write_varint(&mut self.body, items.len() as i32, true);
        for &v in items {
            Self::write_u16(&mut self.body, v);
        }
    }

    fn write_sequence(&mut self, seq: Option<&Map<String, Value>>) {
        let Some(s) = seq else {
            Self::write_bool(&mut self.body, false);
            return;
        };
        Self::write_bool(&mut self.body, true);
        Self::write_varint(
            &mut self.body,
            s.get("count").and_then(Value::as_i64).unwrap_or(0) as i32,
            true,
        );
        Self::write_varint(
            &mut self.body,
            s.get("start").and_then(Value::as_i64).unwrap_or(1) as i32,
            true,
        );
        Self::write_varint(
            &mut self.body,
            s.get("digits").and_then(Value::as_i64).unwrap_or(0) as i32,
            true,
        );
        Self::write_varint(
            &mut self.body,
            s.get("setupIndex").and_then(Value::as_i64).unwrap_or(0) as i32,
            true,
        );
    }

    fn write_vertices_from_json(&mut self, verts: &[Value], vertex_count: usize) {
        if verts.len() == vertex_count * 2 {
            Self::write_bool(&mut self.body, false);
            for v in verts {
                Self::write_f32(&mut self.body, v.as_f64().unwrap_or(0.0) as f32);
            }
            return;
        }
        Self::write_bool(&mut self.body, true);
        let mut cursor = 0usize;
        for _ in 0..vertex_count {
            let bc = verts.get(cursor).and_then(Value::as_u64).unwrap_or(0) as usize;
            cursor += 1;
            Self::write_varint(&mut self.body, bc as i32, true);
            for _ in 0..bc {
                let bi = verts.get(cursor).and_then(Value::as_i64).unwrap_or(0) as i32;
                let x = verts.get(cursor + 1).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let y = verts.get(cursor + 2).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let w = verts.get(cursor + 3).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                cursor += 4;
                Self::write_varint(&mut self.body, bi, true);
                Self::write_f32(&mut self.body, x);
                Self::write_f32(&mut self.body, y);
                Self::write_f32(&mut self.body, w);
            }
        }
    }

    fn frame_is_bezier(f: &Map<String, Value>) -> bool {
        matches!(f.get("curve"), Some(Value::Array(a)) if a.len() >= 4)
    }

    fn count_beziers(frames: &[Value], dims: usize) -> i32 {
        if frames.len() <= 1 {
            return 0;
        }
        let mut total = 0usize;
        for fval in &frames[..frames.len() - 1] {
            if fval.as_object().is_some_and(Self::frame_is_bezier) {
                total += dims;
            }
        }
        total as i32
    }

    fn write_curve_41(
        &mut self,
        f: &Map<String, Value>,
        dims: usize,
        t1: f32,
        t2: f32,
        v1: &[f32],
        v2: &[f32],
    ) {
        match f.get("curve") {
            Some(Value::String(s)) if s == "stepped" => {
                Self::write_i8(&mut self.body, V41_CURVE_STEPPED);
            }
            Some(Value::Array(arr)) if arr.len() >= 4 => {
                Self::write_i8(&mut self.body, V41_CURVE_BEZIER);
                for d in 0..dims {
                    let base = if arr.len() >= (d + 1) * 4 { d * 4 } else { 0 };
                    let cx1 = arr
                        .get(base)
                        .and_then(Value::as_f64)
                        .map(|v| v as f32)
                        .unwrap_or(t1 + (t2 - t1) / 3.0);
                    let cy1 = arr
                        .get(base + 1)
                        .and_then(Value::as_f64)
                        .map(|v| v as f32)
                        .unwrap_or(v1.get(d).copied().unwrap_or(0.0));
                    let cx2 = arr
                        .get(base + 2)
                        .and_then(Value::as_f64)
                        .map(|v| v as f32)
                        .unwrap_or(t2 - (t2 - t1) / 3.0);
                    let cy2 = arr
                        .get(base + 3)
                        .and_then(Value::as_f64)
                        .map(|v| v as f32)
                        .unwrap_or(v2.get(d).copied().unwrap_or(0.0));
                    Self::write_f32(&mut self.body, cx1);
                    Self::write_f32(&mut self.body, cy1);
                    Self::write_f32(&mut self.body, cx2);
                    Self::write_f32(&mut self.body, cy2);
                }
            }
            _ => {
                Self::write_i8(&mut self.body, V41_CURVE_LINEAR);
            }
        }
    }

    fn write_timeline1(&mut self, frames: &[Value], primary_key: &str, default_val: f32) {
        let empty = Map::new();
        let fc = frames.len();
        Self::write_varint(&mut self.body, fc as i32, true);
        Self::write_varint(&mut self.body, Self::count_beziers(frames, 1), true);
        if fc == 0 {
            return;
        }
        let read_val = |m: &Map<String, Value>| -> f32 {
            m.get(primary_key)
                .or_else(|| m.get("value"))
                .and_then(Value::as_f64)
                .map(|v| v as f32)
                .unwrap_or(default_val)
        };
        let f0 = frames[0].as_object().unwrap_or(&empty);
        let mut t1 = v41_jf(f0, "time", 0.0);
        let mut v1 = read_val(f0);
        Self::write_f32(&mut self.body, t1);
        Self::write_f32(&mut self.body, v1);
        for fi in 0..(fc - 1) {
            let cur = frames[fi].as_object().unwrap_or(&empty);
            let nxt = frames[fi + 1].as_object().unwrap_or(&empty);
            let t2 = v41_jf(nxt, "time", 0.0);
            let v2 = read_val(nxt);
            Self::write_f32(&mut self.body, t2);
            Self::write_f32(&mut self.body, v2);
            self.write_curve_41(cur, 1, t1, t2, &[v1], &[v2]);
            t1 = t2;
            v1 = v2;
        }
    }

    fn write_timeline2(&mut self, frames: &[Value], default_xy: f32) {
        let empty = Map::new();
        let fc = frames.len();
        Self::write_varint(&mut self.body, fc as i32, true);
        Self::write_varint(&mut self.body, Self::count_beziers(frames, 2), true);
        if fc == 0 {
            return;
        }
        let f0 = frames[0].as_object().unwrap_or(&empty);
        let mut t1 = v41_jf(f0, "time", 0.0);
        let mut x1 = v41_jf(f0, "x", default_xy);
        let mut y1 = v41_jf(f0, "y", default_xy);
        Self::write_f32(&mut self.body, t1);
        Self::write_f32(&mut self.body, x1);
        Self::write_f32(&mut self.body, y1);
        for fi in 0..(fc - 1) {
            let cur = frames[fi].as_object().unwrap_or(&empty);
            let nxt = frames[fi + 1].as_object().unwrap_or(&empty);
            let t2 = v41_jf(nxt, "time", 0.0);
            let x2 = v41_jf(nxt, "x", default_xy);
            let y2 = v41_jf(nxt, "y", default_xy);
            Self::write_f32(&mut self.body, t2);
            Self::write_f32(&mut self.body, x2);
            Self::write_f32(&mut self.body, y2);
            self.write_curve_41(cur, 2, t1, t2, &[x1, y1], &[x2, y2]);
            t1 = t2;
            x1 = x2;
            y1 = y2;
        }
    }
}

fn v41_jf(obj: &Map<String, Value>, key: &str, default: f32) -> f32 {
    obj.get(key)
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or(default)
}

fn v41_jb(obj: &Map<String, Value>, key: &str, default: bool) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn v41_js<'a>(obj: &'a Map<String, Value>, key: &str) -> &'a str {
    obj.get(key).and_then(Value::as_str).unwrap_or("")
}

fn v41_parse_raw_hash_hex(hex: &str) -> Option<[u8; 8]> {
    let t = hex.trim();
    if t.len() != 16 {
        return None;
    }
    let mut out = [0u8; 8];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = u8::from_str_radix(&t[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn v41_fallback_hash8(body: &[u8]) -> [u8; 8] {
    let mut h: u64 = 14695981039346656037;
    for &b in body {
        h ^= u64::from(b);
        h = h.wrapping_mul(1099511628211);
    }
    h.to_be_bytes()
}

fn collect_skins_41(doc: &Value) -> Vec<(String, Map<String, Value>)> {
    let mut out = Vec::new();
    match doc.get("skins") {
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(obj) = item.as_object() {
                    out.push((v41_js(obj, "name").to_owned(), obj.clone()));
                }
            }
        }
        Some(Value::Object(map)) => {
            for (name, val) in map {
                let mut sobj = Map::new();
                sobj.insert("name".to_owned(), json!(name));
                sobj.insert("attachments".to_owned(), val.clone());
                out.push((name.clone(), sobj));
            }
        }
        _ => {}
    }
    out
}

/// Encode a Spine `4.1.x` JSON document into Spine 4.1 binary `.skel` bytes.
pub fn write_json_to_skel_41(
    doc: &Value,
    nonessential: bool,
    version_override: Option<&str>,
) -> Result<Vec<u8>> {
    let mut w = Writer41::new();

    let bones = doc
        .get("bones")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut bone_idx_map: HashMap<String, i32> = HashMap::new();
    for (i, b) in bones.iter().enumerate() {
        if let Some(n) = b.get("name").and_then(Value::as_str) {
            bone_idx_map.insert(n.to_owned(), i as i32);
        }
    }

    let slots = doc
        .get("slots")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut slot_idx_map: HashMap<String, i32> = HashMap::new();
    for (i, s) in slots.iter().enumerate() {
        if let Some(n) = s.get("name").and_then(Value::as_str) {
            slot_idx_map.insert(n.to_owned(), i as i32);
        }
    }

    let iks = doc
        .get("ik")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut ik_idx_map: HashMap<String, i32> = HashMap::new();
    for (i, c) in iks.iter().enumerate() {
        if let Some(n) = c.get("name").and_then(Value::as_str) {
            ik_idx_map.insert(n.to_owned(), i as i32);
        }
    }

    let tcs = doc
        .get("transform")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut tc_idx_map: HashMap<String, i32> = HashMap::new();
    for (i, c) in tcs.iter().enumerate() {
        if let Some(n) = c.get("name").and_then(Value::as_str) {
            tc_idx_map.insert(n.to_owned(), i as i32);
        }
    }

    let pcs = doc
        .get("path")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut pc_idx_map: HashMap<String, i32> = HashMap::new();
    for (i, c) in pcs.iter().enumerate() {
        if let Some(n) = c.get("name").and_then(Value::as_str) {
            pc_idx_map.insert(n.to_owned(), i as i32);
        }
    }

    // Bones
    Writer41::write_varint(&mut w.body, bones.len() as i32, true);
    for (i, bval) in bones.iter().enumerate() {
        let b = bval.as_object().cloned().unwrap_or_default();
        Writer41::write_string(&mut w.body, v41_js(&b, "name"), false);
        if i > 0 {
            let pi = b
                .get("parent")
                .and_then(Value::as_str)
                .and_then(|p| bone_idx_map.get(p).copied())
                .unwrap_or(0);
            Writer41::write_varint(&mut w.body, pi, true);
        }
        Writer41::write_f32(&mut w.body, v41_jf(&b, "rotation", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&b, "x", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&b, "y", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&b, "scaleX", 1.0));
        Writer41::write_f32(&mut w.body, v41_jf(&b, "scaleY", 1.0));
        Writer41::write_f32(&mut w.body, v41_jf(&b, "shearX", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&b, "shearY", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&b, "length", 0.0));
        Writer41::write_varint(
            &mut w.body,
            v41_transform_from_str(v41_js(&b, "transform")),
            true,
        );
        Writer41::write_bool(&mut w.body, v41_jb(&b, "skin", false));
        if nonessential {
            let c = b
                .get("color")
                .and_then(Value::as_str)
                .map(|s| v41_parse_rgba(s, [0x9b, 0x9b, 0x9b, 0xff]))
                .unwrap_or([0x9b, 0x9b, 0x9b, 0xff]);
            w.body.extend_from_slice(&c);
        }
    }

    // Slots
    Writer41::write_varint(&mut w.body, slots.len() as i32, true);
    for sval in slots {
        let s = sval.as_object().cloned().unwrap_or_default();
        Writer41::write_string(&mut w.body, v41_js(&s, "name"), false);
        let bi = bone_idx_map.get(v41_js(&s, "bone")).copied().unwrap_or(0);
        Writer41::write_varint(&mut w.body, bi, true);
        let rgba = s
            .get("color")
            .and_then(Value::as_str)
            .map(|c| v41_parse_rgba(c, [255, 255, 255, 255]))
            .unwrap_or([255, 255, 255, 255]);
        w.body.extend_from_slice(&rgba);
        if let Some(rgb) = s
            .get("dark")
            .and_then(Value::as_str)
            .and_then(v41_parse_rgb)
        {
            w.body.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 0x00]);
        } else {
            w.body.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]);
        }
        w.write_string_ref(v41_js(&s, "attachment"));
        Writer41::write_varint(&mut w.body, v41_blend_from_str(v41_js(&s, "blend")), true);
    }

    // IK constraints
    Writer41::write_varint(&mut w.body, iks.len() as i32, true);
    for cval in iks {
        let c = cval.as_object().cloned().unwrap_or_default();
        Writer41::write_string(&mut w.body, v41_js(&c, "name"), false);
        let order = c.get("order").and_then(Value::as_i64).unwrap_or(0) as i32;
        Writer41::write_varint(&mut w.body, order, true);
        Writer41::write_bool(&mut w.body, v41_jb(&c, "skin", false));
        let cbones = c
            .get("bones")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Writer41::write_varint(&mut w.body, cbones.len() as i32, true);
        for bn in cbones {
            let bi = bn
                .as_str()
                .and_then(|s| bone_idx_map.get(s).copied())
                .unwrap_or(0);
            Writer41::write_varint(&mut w.body, bi, true);
        }
        let target_bi = bone_idx_map.get(v41_js(&c, "target")).copied().unwrap_or(0);
        Writer41::write_varint(&mut w.body, target_bi, true);
        Writer41::write_f32(&mut w.body, v41_jf(&c, "mix", 1.0));
        Writer41::write_f32(&mut w.body, v41_jf(&c, "softness", 0.0));
        Writer41::write_i8(
            &mut w.body,
            if v41_jb(&c, "bendPositive", true) {
                1
            } else {
                -1
            },
        );
        Writer41::write_bool(&mut w.body, v41_jb(&c, "compress", false));
        Writer41::write_bool(&mut w.body, v41_jb(&c, "stretch", false));
        Writer41::write_bool(&mut w.body, v41_jb(&c, "uniform", false));
    }

    // Transform constraints
    Writer41::write_varint(&mut w.body, tcs.len() as i32, true);
    for cval in tcs {
        let c = cval.as_object().cloned().unwrap_or_default();
        Writer41::write_string(&mut w.body, v41_js(&c, "name"), false);
        let order = c.get("order").and_then(Value::as_i64).unwrap_or(0) as i32;
        Writer41::write_varint(&mut w.body, order, true);
        Writer41::write_bool(&mut w.body, v41_jb(&c, "skin", false));
        let cbones = c
            .get("bones")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Writer41::write_varint(&mut w.body, cbones.len() as i32, true);
        for bn in cbones {
            let bi = bn
                .as_str()
                .and_then(|s| bone_idx_map.get(s).copied())
                .unwrap_or(0);
            Writer41::write_varint(&mut w.body, bi, true);
        }
        let target_bi = bone_idx_map.get(v41_js(&c, "target")).copied().unwrap_or(0);
        Writer41::write_varint(&mut w.body, target_bi, true);
        Writer41::write_bool(&mut w.body, v41_jb(&c, "local", false));
        Writer41::write_bool(&mut w.body, v41_jb(&c, "relative", false));
        Writer41::write_f32(&mut w.body, v41_jf(&c, "rotation", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&c, "x", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&c, "y", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&c, "scaleX", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&c, "scaleY", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&c, "shearY", 0.0));
        let mix_rot = v41_jf(&c, "mixRotate", 1.0);
        let mix_x = v41_jf(&c, "mixX", 1.0);
        let mix_y = v41_jf(&c, "mixY", mix_x);
        let mix_sx = v41_jf(&c, "mixScaleX", 1.0);
        let mix_sy = v41_jf(&c, "mixScaleY", mix_sx);
        let mix_shy = v41_jf(&c, "mixShearY", 1.0);
        Writer41::write_f32(&mut w.body, mix_rot);
        Writer41::write_f32(&mut w.body, mix_x);
        Writer41::write_f32(&mut w.body, mix_y);
        Writer41::write_f32(&mut w.body, mix_sx);
        Writer41::write_f32(&mut w.body, mix_sy);
        Writer41::write_f32(&mut w.body, mix_shy);
    }

    // Path constraints
    Writer41::write_varint(&mut w.body, pcs.len() as i32, true);
    for cval in pcs {
        let c = cval.as_object().cloned().unwrap_or_default();
        Writer41::write_string(&mut w.body, v41_js(&c, "name"), false);
        let order = c.get("order").and_then(Value::as_i64).unwrap_or(0) as i32;
        Writer41::write_varint(&mut w.body, order, true);
        Writer41::write_bool(&mut w.body, v41_jb(&c, "skin", false));
        let cbones = c
            .get("bones")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Writer41::write_varint(&mut w.body, cbones.len() as i32, true);
        for bn in cbones {
            let bi = bn
                .as_str()
                .and_then(|s| bone_idx_map.get(s).copied())
                .unwrap_or(0);
            Writer41::write_varint(&mut w.body, bi, true);
        }
        let target_si = slot_idx_map.get(v41_js(&c, "target")).copied().unwrap_or(0);
        Writer41::write_varint(&mut w.body, target_si, true);
        Writer41::write_varint(
            &mut w.body,
            v41_pos_mode_from_str(
                c.get("positionMode")
                    .and_then(Value::as_str)
                    .unwrap_or("percent"),
            ),
            true,
        );
        Writer41::write_varint(
            &mut w.body,
            v41_spacing_mode_from_str(
                c.get("spacingMode")
                    .and_then(Value::as_str)
                    .unwrap_or("length"),
            ),
            true,
        );
        Writer41::write_varint(
            &mut w.body,
            v41_rotate_mode_from_str(
                c.get("rotateMode")
                    .and_then(Value::as_str)
                    .unwrap_or("tangent"),
            ),
            true,
        );
        Writer41::write_f32(&mut w.body, v41_jf(&c, "rotation", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&c, "position", 0.0));
        Writer41::write_f32(&mut w.body, v41_jf(&c, "spacing", 0.0));
        let mix_rot = v41_jf(&c, "mixRotate", 1.0);
        let mix_x = v41_jf(&c, "mixX", 1.0);
        let mix_y = v41_jf(&c, "mixY", mix_x);
        Writer41::write_f32(&mut w.body, mix_rot);
        Writer41::write_f32(&mut w.body, mix_x);
        Writer41::write_f32(&mut w.body, mix_y);
    }

    // Skins
    let all_skins = collect_skins_41(doc);
    let default_skin = all_skins.iter().find(|(n, _)| n == "default");
    let other_skins: Vec<&(String, Map<String, Value>)> =
        all_skins.iter().filter(|(n, _)| n != "default").collect();

    let mut skin_idx_map: HashMap<String, i32> = HashMap::new();
    let mut bin_skin_idx = 0i32;

    let def_buckets = default_skin
        .map(|(_, obj)| collect_skin_buckets_41(obj, &slot_idx_map))
        .unwrap_or_default();
    if !def_buckets.is_empty() {
        skin_idx_map.insert("default".to_owned(), bin_skin_idx);
        bin_skin_idx += 1;
        write_skin_buckets_41(&mut w, &def_buckets, nonessential, &slot_idx_map);
    } else {
        Writer41::write_varint(&mut w.body, 0, true);
    }

    Writer41::write_varint(&mut w.body, other_skins.len() as i32, true);
    for (sname, sobj) in other_skins {
        skin_idx_map.insert(sname.clone(), bin_skin_idx);
        bin_skin_idx += 1;
        w.write_string_ref(sname);

        let write_name_indices = |w: &mut Writer41, key: &str, idx_map: &HashMap<String, i32>| {
            let idxs: Vec<i32> = sobj
                .get(key)
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().and_then(|n| idx_map.get(n).copied()))
                        .collect()
                })
                .unwrap_or_default();
            Writer41::write_varint(&mut w.body, idxs.len() as i32, true);
            for i in idxs {
                Writer41::write_varint(&mut w.body, i, true);
            }
        };
        write_name_indices(&mut w, "bones", &bone_idx_map);
        write_name_indices(&mut w, "ik", &ik_idx_map);
        write_name_indices(&mut w, "transform", &tc_idx_map);
        write_name_indices(&mut w, "path", &pc_idx_map);

        let buckets = collect_skin_buckets_41(sobj, &slot_idx_map);
        write_skin_buckets_41(&mut w, &buckets, nonessential, &slot_idx_map);
    }

    // Events
    type EventDef41 = (i32, i32, f32, String, bool, f32, f32);
    let mut event_idx_map: HashMap<String, EventDef41> = HashMap::new();
    let events_obj = doc.get("events").and_then(Value::as_object);
    Writer41::write_varint(
        &mut w.body,
        events_obj.map(Map::len).unwrap_or(0) as i32,
        true,
    );
    if let Some(ev_map) = events_obj {
        for (idx, (ename, eval)) in ev_map.iter().enumerate() {
            let e = eval.as_object().cloned().unwrap_or_default();
            let iv = e.get("int").and_then(Value::as_i64).unwrap_or(0) as i32;
            let fv = v41_jf(&e, "float", 0.0);
            let sv = v41_js(&e, "string").to_owned();
            let audio = v41_js(&e, "audio").to_owned();
            let has_audio = !audio.is_empty();
            let vol = v41_jf(&e, "volume", 1.0);
            let bal = v41_jf(&e, "balance", 0.0);

            w.write_string_ref(ename);
            Writer41::write_varint(&mut w.body, iv, false);
            Writer41::write_f32(&mut w.body, fv);
            Writer41::write_string(&mut w.body, &sv, false);
            Writer41::write_string(&mut w.body, &audio, true);
            if has_audio {
                Writer41::write_f32(&mut w.body, vol);
                Writer41::write_f32(&mut w.body, bal);
            }
            event_idx_map.insert(ename.clone(), (idx as i32, iv, fv, sv, has_audio, vol, bal));
        }
    }

    // Animations
    let anims_obj = doc.get("animations").and_then(Value::as_object);
    Writer41::write_varint(
        &mut w.body,
        anims_obj.map(Map::len).unwrap_or(0) as i32,
        true,
    );
    if let Some(anims) = anims_obj {
        for (aname, aval) in anims {
            write_animation_41(
                &mut w,
                aname,
                aval,
                &bone_idx_map,
                &slot_idx_map,
                &ik_idx_map,
                &tc_idx_map,
                &pc_idx_map,
                &skin_idx_map,
                &event_idx_map,
            );
        }
    }

    // Header (8-byte raw hash + version + bounds + nonessential) + string table + body
    let skel = doc.get("skeleton").and_then(Value::as_object);
    let raw_hash = skel
        .and_then(|s| s.get("_rawHashHex"))
        .and_then(Value::as_str)
        .and_then(v41_parse_raw_hash_hex)
        .unwrap_or_else(|| v41_fallback_hash8(&w.body));

    let ver_str = version_override
        .filter(|s| !s.is_empty())
        .or_else(|| {
            skel.and_then(|s| s.get("spine"))
                .and_then(Value::as_str)
                .filter(|s| is_spine_41_version(s))
        })
        .unwrap_or(SPINE_41_LATEST_VERSION);
    if !is_spine_41_version(ver_str) {
        bail!("Spine 4.1 binary export requires a 4.1.x version tag, got `{ver_str}`");
    }

    let mut out = Vec::with_capacity(w.body.len() + 2048);
    out.extend_from_slice(&raw_hash);
    Writer41::write_string(&mut out, ver_str, false);
    Writer41::write_f32(&mut out, skel.map(|s| v41_jf(s, "x", 0.0)).unwrap_or(0.0));
    Writer41::write_f32(&mut out, skel.map(|s| v41_jf(s, "y", 0.0)).unwrap_or(0.0));
    Writer41::write_f32(
        &mut out,
        skel.map(|s| v41_jf(s, "width", 0.0)).unwrap_or(0.0),
    );
    Writer41::write_f32(
        &mut out,
        skel.map(|s| v41_jf(s, "height", 0.0)).unwrap_or(0.0),
    );
    Writer41::write_bool(&mut out, nonessential);
    if nonessential {
        let fps = skel
            .map(|s| v41_jf(s, "fps", 30.0))
            .filter(|&v| v > 0.0)
            .unwrap_or(30.0);
        let images = skel.map(|s| v41_js(s, "images")).unwrap_or("");
        let audio = skel.map(|s| v41_js(s, "audio")).unwrap_or("");
        Writer41::write_f32(&mut out, fps);
        Writer41::write_string(&mut out, images, true);
        Writer41::write_string(&mut out, audio, true);
    }

    Writer41::write_varint(&mut out, w.strings.len() as i32, true);
    for s in &w.strings {
        Writer41::write_string(&mut out, s, false);
    }
    out.extend_from_slice(&w.body);
    Ok(out)
}

type SlotBucket41<'a> = (i32, Vec<(&'a str, &'a Map<String, Value>)>);

fn collect_skin_buckets_41<'a>(
    skin_obj: &'a Map<String, Value>,
    slot_idx_map: &HashMap<String, i32>,
) -> Vec<SlotBucket41<'a>> {
    let mut out = Vec::new();
    let Some(atts) = skin_obj.get("attachments").and_then(Value::as_object) else {
        return out;
    };
    for (sname, sval) in atts {
        let Some(&si) = slot_idx_map.get(sname) else {
            continue;
        };
        let Some(smap) = sval.as_object() else {
            continue;
        };
        let mut items = Vec::new();
        for (akey, aval) in smap {
            if let Some(aobj) = aval.as_object() {
                items.push((akey.as_str(), aobj));
            }
        }
        if !items.is_empty() {
            out.push((si, items));
        }
    }
    out
}

fn write_skin_buckets_41(
    w: &mut Writer41,
    buckets: &[SlotBucket41<'_>],
    nonessential: bool,
    slot_idx_map: &HashMap<String, i32>,
) {
    Writer41::write_varint(&mut w.body, buckets.len() as i32, true);
    for (si, items) in buckets {
        Writer41::write_varint(&mut w.body, *si, true);
        Writer41::write_varint(&mut w.body, items.len() as i32, true);
        for &(key_name, att) in items {
            w.write_string_ref(key_name);
            let actual_name = att
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(key_name);
            w.write_string_ref(if actual_name == key_name {
                ""
            } else {
                actual_name
            });
            let kind = att.get("type").and_then(Value::as_str).unwrap_or("region");
            match kind {
                "boundingbox" => {
                    Writer41::write_u8(&mut w.body, V41_ATT_BOUNDINGBOX);
                    let verts = att
                        .get("vertices")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let vc = att
                        .get("vertexCount")
                        .and_then(Value::as_u64)
                        .map(|v| v as usize)
                        .unwrap_or(verts.len() / 2);
                    Writer41::write_varint(&mut w.body, vc as i32, true);
                    w.write_vertices_from_json(verts, vc);
                    if nonessential {
                        let c = att
                            .get("color")
                            .and_then(Value::as_str)
                            .map(|s| v41_parse_rgba(s, [0x60, 0xf0, 0x00, 0xff]))
                            .unwrap_or([0x60, 0xf0, 0x00, 0xff]);
                        w.body.extend_from_slice(&c);
                    }
                }
                "mesh" => {
                    Writer41::write_u8(&mut w.body, V41_ATT_MESH);
                    let path = att
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(actual_name);
                    w.write_string_ref(if path == actual_name { "" } else { path });
                    let rgba = att
                        .get("color")
                        .and_then(Value::as_str)
                        .map(|s| v41_parse_rgba(s, [255, 255, 255, 255]))
                        .unwrap_or([255, 255, 255, 255]);
                    w.body.extend_from_slice(&rgba);
                    let uvs = att
                        .get("uvs")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let vc = uvs.len() / 2;
                    Writer41::write_varint(&mut w.body, vc as i32, true);
                    for u in uvs.iter().take(vc * 2) {
                        Writer41::write_f32(&mut w.body, u.as_f64().unwrap_or(0.0) as f32);
                    }
                    let tris: Vec<u16> = att
                        .get("triangles")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().map(|v| v.as_u64().unwrap_or(0) as u16).collect())
                        .unwrap_or_default();
                    w.write_short_array(&tris);
                    let verts = att
                        .get("vertices")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    w.write_vertices_from_json(verts, vc);
                    let hull = att.get("hull").and_then(Value::as_u64).unwrap_or(0) as i32;
                    Writer41::write_varint(&mut w.body, hull, true);
                    w.write_sequence(att.get("sequence").and_then(Value::as_object));
                    if nonessential {
                        let edges: Vec<u16> = att
                            .get("edges")
                            .and_then(Value::as_array)
                            .map(|a| a.iter().map(|v| v.as_u64().unwrap_or(0) as u16).collect())
                            .unwrap_or_default();
                        w.write_short_array(&edges);
                        Writer41::write_f32(&mut w.body, v41_jf(att, "width", 0.0));
                        Writer41::write_f32(&mut w.body, v41_jf(att, "height", 0.0));
                    }
                }
                "linkedmesh" => {
                    Writer41::write_u8(&mut w.body, V41_ATT_LINKEDMESH);
                    let path = att
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(actual_name);
                    w.write_string_ref(if path == actual_name { "" } else { path });
                    let rgba = att
                        .get("color")
                        .and_then(Value::as_str)
                        .map(|s| v41_parse_rgba(s, [255, 255, 255, 255]))
                        .unwrap_or([255, 255, 255, 255]);
                    w.body.extend_from_slice(&rgba);
                    let skin_name = v41_js(att, "skin");
                    w.write_string_ref(if skin_name == "default" {
                        ""
                    } else {
                        skin_name
                    });
                    w.write_string_ref(v41_js(att, "parent"));
                    let inherit = att
                        .get("timelines")
                        .or_else(|| att.get("deform"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    Writer41::write_bool(&mut w.body, inherit);
                    w.write_sequence(att.get("sequence").and_then(Value::as_object));
                    if nonessential {
                        Writer41::write_f32(&mut w.body, v41_jf(att, "width", 0.0));
                        Writer41::write_f32(&mut w.body, v41_jf(att, "height", 0.0));
                    }
                }
                "path" => {
                    Writer41::write_u8(&mut w.body, V41_ATT_PATH);
                    Writer41::write_bool(&mut w.body, v41_jb(att, "closed", false));
                    Writer41::write_bool(&mut w.body, v41_jb(att, "constantSpeed", true));
                    let verts = att
                        .get("vertices")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let vc = att
                        .get("vertexCount")
                        .and_then(Value::as_u64)
                        .map(|v| v as usize)
                        .unwrap_or(verts.len() / 2);
                    Writer41::write_varint(&mut w.body, vc as i32, true);
                    w.write_vertices_from_json(verts, vc);
                    let lengths = att
                        .get("lengths")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    for i in 0..(vc / 3) {
                        let lv = lengths.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                        Writer41::write_f32(&mut w.body, lv);
                    }
                    if nonessential {
                        let c = att
                            .get("color")
                            .and_then(Value::as_str)
                            .map(|s| v41_parse_rgba(s, [0xff, 0x7f, 0x00, 0xff]))
                            .unwrap_or([0xff, 0x7f, 0x00, 0xff]);
                        w.body.extend_from_slice(&c);
                    }
                }
                "point" => {
                    Writer41::write_u8(&mut w.body, V41_ATT_POINT);
                    Writer41::write_f32(&mut w.body, v41_jf(att, "rotation", 0.0));
                    Writer41::write_f32(&mut w.body, v41_jf(att, "x", 0.0));
                    Writer41::write_f32(&mut w.body, v41_jf(att, "y", 0.0));
                    if nonessential {
                        let c = att
                            .get("color")
                            .and_then(Value::as_str)
                            .map(|s| v41_parse_rgba(s, [0xf1, 0xf1, 0x00, 0xff]))
                            .unwrap_or([0xf1, 0xf1, 0x00, 0xff]);
                        w.body.extend_from_slice(&c);
                    }
                }
                "clipping" => {
                    Writer41::write_u8(&mut w.body, V41_ATT_CLIPPING);
                    let end_idx = slot_idx_map.get(v41_js(att, "end")).copied().unwrap_or(0);
                    Writer41::write_varint(&mut w.body, end_idx, true);
                    let verts = att
                        .get("vertices")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let vc = att
                        .get("vertexCount")
                        .and_then(Value::as_u64)
                        .map(|v| v as usize)
                        .unwrap_or(verts.len() / 2);
                    Writer41::write_varint(&mut w.body, vc as i32, true);
                    w.write_vertices_from_json(verts, vc);
                    if nonessential {
                        let c = att
                            .get("color")
                            .and_then(Value::as_str)
                            .map(|s| v41_parse_rgba(s, [0xce, 0x3a, 0x3a, 0xff]))
                            .unwrap_or([0xce, 0x3a, 0x3a, 0xff]);
                        w.body.extend_from_slice(&c);
                    }
                }
                _ => {
                    Writer41::write_u8(&mut w.body, V41_ATT_REGION);
                    let path = att
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(actual_name);
                    w.write_string_ref(if path == actual_name { "" } else { path });
                    Writer41::write_f32(&mut w.body, v41_jf(att, "rotation", 0.0));
                    Writer41::write_f32(&mut w.body, v41_jf(att, "x", 0.0));
                    Writer41::write_f32(&mut w.body, v41_jf(att, "y", 0.0));
                    Writer41::write_f32(&mut w.body, v41_jf(att, "scaleX", 1.0));
                    Writer41::write_f32(&mut w.body, v41_jf(att, "scaleY", 1.0));
                    Writer41::write_f32(&mut w.body, v41_jf(att, "width", 0.0));
                    Writer41::write_f32(&mut w.body, v41_jf(att, "height", 0.0));
                    let rgba = att
                        .get("color")
                        .and_then(Value::as_str)
                        .map(|s| v41_parse_rgba(s, [255, 255, 255, 255]))
                        .unwrap_or([255, 255, 255, 255]);
                    w.body.extend_from_slice(&rgba);
                    w.write_sequence(att.get("sequence").and_then(Value::as_object));
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn write_animation_41(
    w: &mut Writer41,
    anim_name: &str,
    anim_val: &Value,
    bone_idx_map: &HashMap<String, i32>,
    slot_idx_map: &HashMap<String, i32>,
    ik_idx_map: &HashMap<String, i32>,
    tc_idx_map: &HashMap<String, i32>,
    pc_idx_map: &HashMap<String, i32>,
    skin_idx_map: &HashMap<String, i32>,
    event_idx_map: &HashMap<String, (i32, i32, f32, String, bool, f32, f32)>,
) {
    Writer41::write_string(&mut w.body, anim_name, false);
    let empty_map = Map::new();
    let anim = anim_val.as_object().unwrap_or(&empty_map);

    // Pre-collect all timelines so we can write the exact total timeline count first.
    let mut slot_entries: Vec<(i32, Vec<(u8, &[Value])>)> = Vec::new();
    if let Some(slots) = anim.get("slots").and_then(Value::as_object) {
        for (sname, stval) in slots {
            let Some(&si) = slot_idx_map.get(sname) else {
                continue;
            };
            let Some(stmap) = stval.as_object() else {
                continue;
            };
            let mut tls = Vec::new();
            for (k, fv) in stmap {
                let Some(arr) = fv.as_array() else { continue };
                if arr.is_empty() {
                    continue;
                }
                let tag = match k.as_str() {
                    "attachment" => V41_SLOT_ATTACHMENT,
                    "rgba" => V41_SLOT_RGBA,
                    "rgb" => V41_SLOT_RGB,
                    "rgba2" => V41_SLOT_RGBA2,
                    "rgb2" => V41_SLOT_RGB2,
                    "alpha" => V41_SLOT_ALPHA,
                    _ => continue,
                };
                tls.push((tag, arr.as_slice()));
            }
            if !tls.is_empty() {
                slot_entries.push((si, tls));
            }
        }
    }

    let mut bone_entries: Vec<(i32, Vec<(u8, &[Value])>)> = Vec::new();
    if let Some(bones) = anim.get("bones").and_then(Value::as_object) {
        for (bname, btval) in bones {
            let Some(&bi) = bone_idx_map.get(bname) else {
                continue;
            };
            let Some(btmap) = btval.as_object() else {
                continue;
            };
            let mut tls = Vec::new();
            for (k, fv) in btmap {
                let Some(arr) = fv.as_array() else { continue };
                if arr.is_empty() {
                    continue;
                }
                let tag = match k.as_str() {
                    "rotate" => V41_BONE_ROTATE,
                    "translate" => V41_BONE_TRANSLATE,
                    "translatex" => V41_BONE_TRANSLATEX,
                    "translatey" => V41_BONE_TRANSLATEY,
                    "scale" => V41_BONE_SCALE,
                    "scalex" => V41_BONE_SCALEX,
                    "scaley" => V41_BONE_SCALEY,
                    "shear" => V41_BONE_SHEAR,
                    "shearx" => V41_BONE_SHEARX,
                    "sheary" => V41_BONE_SHEARY,
                    _ => continue,
                };
                tls.push((tag, arr.as_slice()));
            }
            if !tls.is_empty() {
                bone_entries.push((bi, tls));
            }
        }
    }

    let mut ik_entries: Vec<(i32, &[Value])> = Vec::new();
    if let Some(iks) = anim.get("ik").and_then(Value::as_object) {
        for (cname, fv) in iks {
            if let (Some(&ci), Some(arr)) = (ik_idx_map.get(cname), fv.as_array()) {
                if !arr.is_empty() {
                    ik_entries.push((ci, arr.as_slice()));
                }
            }
        }
    }

    let mut tc_entries: Vec<(i32, &[Value])> = Vec::new();
    if let Some(tcs) = anim.get("transform").and_then(Value::as_object) {
        for (cname, fv) in tcs {
            if let (Some(&ci), Some(arr)) = (tc_idx_map.get(cname), fv.as_array()) {
                if !arr.is_empty() {
                    tc_entries.push((ci, arr.as_slice()));
                }
            }
        }
    }

    let mut pc_entries: Vec<(i32, Vec<(i8, &[Value])>)> = Vec::new();
    if let Some(pcs) = anim.get("path").and_then(Value::as_object) {
        for (cname, pval) in pcs {
            let Some(&ci) = pc_idx_map.get(cname) else {
                continue;
            };
            let Some(pmap) = pval.as_object() else {
                continue;
            };
            let mut tls = Vec::new();
            for (k, fv) in pmap {
                let Some(arr) = fv.as_array() else { continue };
                if arr.is_empty() {
                    continue;
                }
                let tag = match k.as_str() {
                    "position" => V41_PATH_POSITION,
                    "spacing" => V41_PATH_SPACING,
                    "mix" => V41_PATH_MIX,
                    _ => continue,
                };
                tls.push((tag, arr.as_slice()));
            }
            if !tls.is_empty() {
                pc_entries.push((ci, tls));
            }
        }
    }

    let mut att_entries: Vec<(i32, Vec<(i32, Vec<(&str, u8, &[Value])>)>)> = Vec::new();
    if let Some(atts) = anim.get("attachments").and_then(Value::as_object) {
        for (skin_name, sl_val) in atts {
            let Some(&ski) = skin_idx_map.get(skin_name) else {
                continue;
            };
            let Some(sl_map) = sl_val.as_object() else {
                continue;
            };
            let mut sl_vec = Vec::new();
            for (slot_name, at_val) in sl_map {
                let Some(&sli) = slot_idx_map.get(slot_name) else {
                    continue;
                };
                let Some(at_map) = at_val.as_object() else {
                    continue;
                };
                let mut at_vec = Vec::new();
                for (att_name, props_val) in at_map {
                    let Some(props) = props_val.as_object() else {
                        continue;
                    };
                    if let Some(arr) = props.get("deform").and_then(Value::as_array) {
                        if !arr.is_empty() {
                            at_vec.push((att_name.as_str(), V41_ATTACHMENT_DEFORM, arr.as_slice()));
                        }
                    }
                    if let Some(arr) = props.get("sequence").and_then(Value::as_array) {
                        if !arr.is_empty() {
                            at_vec.push((
                                att_name.as_str(),
                                V41_ATTACHMENT_SEQUENCE,
                                arr.as_slice(),
                            ));
                        }
                    }
                }
                if !at_vec.is_empty() {
                    sl_vec.push((sli, at_vec));
                }
            }
            if !sl_vec.is_empty() {
                att_entries.push((ski, sl_vec));
            }
        }
    }

    let draw_order = anim
        .get("drawOrder")
        .or_else(|| anim.get("draworder"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);

    let events: Vec<&Map<String, Value>> = anim
        .get("events")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_object)
                .filter(|m| event_idx_map.contains_key(v41_js(m, "name")))
                .collect()
        })
        .unwrap_or_default();

    let total_timelines: usize = slot_entries.iter().map(|(_, v)| v.len()).sum::<usize>()
        + bone_entries.iter().map(|(_, v)| v.len()).sum::<usize>()
        + ik_entries.len()
        + tc_entries.len()
        + pc_entries.iter().map(|(_, v)| v.len()).sum::<usize>()
        + att_entries
            .iter()
            .flat_map(|(_, sl)| sl.iter())
            .map(|(_, at)| at.len())
            .sum::<usize>()
        + usize::from(!draw_order.is_empty())
        + usize::from(!events.is_empty());
    Writer41::write_varint(&mut w.body, total_timelines as i32, true);

    // 1. Slot timelines
    Writer41::write_varint(&mut w.body, slot_entries.len() as i32, true);
    for (si, tls) in slot_entries {
        Writer41::write_varint(&mut w.body, si, true);
        Writer41::write_varint(&mut w.body, tls.len() as i32, true);
        for (tag, frames) in tls {
            Writer41::write_u8(&mut w.body, tag);
            let fc = frames.len();
            match tag {
                V41_SLOT_ATTACHMENT => {
                    Writer41::write_varint(&mut w.body, fc as i32, true);
                    for fval in frames {
                        let f = fval.as_object().unwrap_or(&empty_map);
                        Writer41::write_f32(&mut w.body, v41_jf(f, "time", 0.0));
                        w.write_string_ref(f.get("name").and_then(Value::as_str).unwrap_or(""));
                    }
                }
                V41_SLOT_RGBA => {
                    Writer41::write_varint(&mut w.body, fc as i32, true);
                    Writer41::write_varint(&mut w.body, Writer41::count_beziers(frames, 4), true);
                    let f0 = frames[0].as_object().unwrap_or(&empty_map);
                    let mut t1 = v41_jf(f0, "time", 0.0);
                    let mut c1 = v41_parse_rgba(v41_js(f0, "color"), [255, 255, 255, 255]);
                    Writer41::write_f32(&mut w.body, t1);
                    w.body.extend_from_slice(&c1);
                    for fi in 0..(fc - 1) {
                        let cur = frames[fi].as_object().unwrap_or(&empty_map);
                        let nxt = frames[fi + 1].as_object().unwrap_or(&empty_map);
                        let t2 = v41_jf(nxt, "time", 0.0);
                        let c2 = v41_parse_rgba(v41_js(nxt, "color"), [255, 255, 255, 255]);
                        Writer41::write_f32(&mut w.body, t2);
                        w.body.extend_from_slice(&c2);
                        let v1 = [
                            c1[0] as f32 / 255.0,
                            c1[1] as f32 / 255.0,
                            c1[2] as f32 / 255.0,
                            c1[3] as f32 / 255.0,
                        ];
                        let v2 = [
                            c2[0] as f32 / 255.0,
                            c2[1] as f32 / 255.0,
                            c2[2] as f32 / 255.0,
                            c2[3] as f32 / 255.0,
                        ];
                        w.write_curve_41(cur, 4, t1, t2, &v1, &v2);
                        t1 = t2;
                        c1 = c2;
                    }
                }
                V41_SLOT_RGB => {
                    Writer41::write_varint(&mut w.body, fc as i32, true);
                    Writer41::write_varint(&mut w.body, Writer41::count_beziers(frames, 3), true);
                    let f0 = frames[0].as_object().unwrap_or(&empty_map);
                    let mut t1 = v41_jf(f0, "time", 0.0);
                    let mut c1 = v41_parse_rgb(v41_js(f0, "color")).unwrap_or([255, 255, 255]);
                    Writer41::write_f32(&mut w.body, t1);
                    w.body.extend_from_slice(&c1);
                    for fi in 0..(fc - 1) {
                        let cur = frames[fi].as_object().unwrap_or(&empty_map);
                        let nxt = frames[fi + 1].as_object().unwrap_or(&empty_map);
                        let t2 = v41_jf(nxt, "time", 0.0);
                        let c2 = v41_parse_rgb(v41_js(nxt, "color")).unwrap_or([255, 255, 255]);
                        Writer41::write_f32(&mut w.body, t2);
                        w.body.extend_from_slice(&c2);
                        let v1 = [
                            c1[0] as f32 / 255.0,
                            c1[1] as f32 / 255.0,
                            c1[2] as f32 / 255.0,
                        ];
                        let v2 = [
                            c2[0] as f32 / 255.0,
                            c2[1] as f32 / 255.0,
                            c2[2] as f32 / 255.0,
                        ];
                        w.write_curve_41(cur, 3, t1, t2, &v1, &v2);
                        t1 = t2;
                        c1 = c2;
                    }
                }
                V41_SLOT_RGBA2 => {
                    Writer41::write_varint(&mut w.body, fc as i32, true);
                    Writer41::write_varint(&mut w.body, Writer41::count_beziers(frames, 7), true);
                    let f0 = frames[0].as_object().unwrap_or(&empty_map);
                    let mut t1 = v41_jf(f0, "time", 0.0);
                    let mut l1 = v41_parse_rgba(v41_js(f0, "light"), [255, 255, 255, 255]);
                    let mut d1 = v41_parse_rgb(v41_js(f0, "dark")).unwrap_or([0, 0, 0]);
                    Writer41::write_f32(&mut w.body, t1);
                    w.body.extend_from_slice(&l1);
                    w.body.extend_from_slice(&d1);
                    for fi in 0..(fc - 1) {
                        let cur = frames[fi].as_object().unwrap_or(&empty_map);
                        let nxt = frames[fi + 1].as_object().unwrap_or(&empty_map);
                        let t2 = v41_jf(nxt, "time", 0.0);
                        let l2 = v41_parse_rgba(v41_js(nxt, "light"), [255, 255, 255, 255]);
                        let d2 = v41_parse_rgb(v41_js(nxt, "dark")).unwrap_or([0, 0, 0]);
                        Writer41::write_f32(&mut w.body, t2);
                        w.body.extend_from_slice(&l2);
                        w.body.extend_from_slice(&d2);
                        let v1 = [
                            l1[0] as f32 / 255.0,
                            l1[1] as f32 / 255.0,
                            l1[2] as f32 / 255.0,
                            l1[3] as f32 / 255.0,
                            d1[0] as f32 / 255.0,
                            d1[1] as f32 / 255.0,
                            d1[2] as f32 / 255.0,
                        ];
                        let v2 = [
                            l2[0] as f32 / 255.0,
                            l2[1] as f32 / 255.0,
                            l2[2] as f32 / 255.0,
                            l2[3] as f32 / 255.0,
                            d2[0] as f32 / 255.0,
                            d2[1] as f32 / 255.0,
                            d2[2] as f32 / 255.0,
                        ];
                        w.write_curve_41(cur, 7, t1, t2, &v1, &v2);
                        t1 = t2;
                        l1 = l2;
                        d1 = d2;
                    }
                }
                V41_SLOT_RGB2 => {
                    Writer41::write_varint(&mut w.body, fc as i32, true);
                    Writer41::write_varint(&mut w.body, Writer41::count_beziers(frames, 6), true);
                    let f0 = frames[0].as_object().unwrap_or(&empty_map);
                    let mut t1 = v41_jf(f0, "time", 0.0);
                    let mut l1 = v41_parse_rgb(v41_js(f0, "light")).unwrap_or([255, 255, 255]);
                    let mut d1 = v41_parse_rgb(v41_js(f0, "dark")).unwrap_or([0, 0, 0]);
                    Writer41::write_f32(&mut w.body, t1);
                    w.body.extend_from_slice(&l1);
                    w.body.extend_from_slice(&d1);
                    for fi in 0..(fc - 1) {
                        let cur = frames[fi].as_object().unwrap_or(&empty_map);
                        let nxt = frames[fi + 1].as_object().unwrap_or(&empty_map);
                        let t2 = v41_jf(nxt, "time", 0.0);
                        let l2 = v41_parse_rgb(v41_js(nxt, "light")).unwrap_or([255, 255, 255]);
                        let d2 = v41_parse_rgb(v41_js(nxt, "dark")).unwrap_or([0, 0, 0]);
                        Writer41::write_f32(&mut w.body, t2);
                        w.body.extend_from_slice(&l2);
                        w.body.extend_from_slice(&d2);
                        let v1 = [
                            l1[0] as f32 / 255.0,
                            l1[1] as f32 / 255.0,
                            l1[2] as f32 / 255.0,
                            d1[0] as f32 / 255.0,
                            d1[1] as f32 / 255.0,
                            d1[2] as f32 / 255.0,
                        ];
                        let v2 = [
                            l2[0] as f32 / 255.0,
                            l2[1] as f32 / 255.0,
                            l2[2] as f32 / 255.0,
                            d2[0] as f32 / 255.0,
                            d2[1] as f32 / 255.0,
                            d2[2] as f32 / 255.0,
                        ];
                        w.write_curve_41(cur, 6, t1, t2, &v1, &v2);
                        t1 = t2;
                        l1 = l2;
                        d1 = d2;
                    }
                }
                V41_SLOT_ALPHA => {
                    Writer41::write_varint(&mut w.body, fc as i32, true);
                    Writer41::write_varint(&mut w.body, Writer41::count_beziers(frames, 1), true);
                    let f0 = frames[0].as_object().unwrap_or(&empty_map);
                    let mut t1 = v41_jf(f0, "time", 0.0);
                    let mut a1 = v41_jf(f0, "value", 1.0);
                    Writer41::write_f32(&mut w.body, t1);
                    Writer41::write_u8(&mut w.body, v41_clamp_byte(a1));
                    for fi in 0..(fc - 1) {
                        let cur = frames[fi].as_object().unwrap_or(&empty_map);
                        let nxt = frames[fi + 1].as_object().unwrap_or(&empty_map);
                        let t2 = v41_jf(nxt, "time", 0.0);
                        let a2 = v41_jf(nxt, "value", 1.0);
                        Writer41::write_f32(&mut w.body, t2);
                        Writer41::write_u8(&mut w.body, v41_clamp_byte(a2));
                        w.write_curve_41(cur, 1, t1, t2, &[a1], &[a2]);
                        t1 = t2;
                        a1 = a2;
                    }
                }
                _ => {}
            }
        }
    }

    // 2. Bone timelines
    Writer41::write_varint(&mut w.body, bone_entries.len() as i32, true);
    for (bi, tls) in bone_entries {
        Writer41::write_varint(&mut w.body, bi, true);
        Writer41::write_varint(&mut w.body, tls.len() as i32, true);
        for (tag, frames) in tls {
            Writer41::write_u8(&mut w.body, tag);
            match tag {
                V41_BONE_ROTATE => w.write_timeline1(frames, "value", 0.0),
                V41_BONE_TRANSLATE => w.write_timeline2(frames, 0.0),
                V41_BONE_TRANSLATEX | V41_BONE_TRANSLATEY => {
                    w.write_timeline1(frames, "value", 0.0);
                }
                V41_BONE_SCALE => w.write_timeline2(frames, 1.0),
                V41_BONE_SCALEX | V41_BONE_SCALEY => w.write_timeline1(frames, "value", 1.0),
                V41_BONE_SHEAR => w.write_timeline2(frames, 0.0),
                V41_BONE_SHEARX | V41_BONE_SHEARY => w.write_timeline1(frames, "value", 0.0),
                _ => {}
            }
        }
    }

    // 3. IK timelines
    Writer41::write_varint(&mut w.body, ik_entries.len() as i32, true);
    for (ci, frames) in ik_entries {
        let fc = frames.len();
        Writer41::write_varint(&mut w.body, ci, true);
        Writer41::write_varint(&mut w.body, fc as i32, true);
        Writer41::write_varint(&mut w.body, Writer41::count_beziers(frames, 2), true);
        let f0 = frames[0].as_object().unwrap_or(&empty_map);
        let mut t1 = v41_jf(f0, "time", 0.0);
        let mut mix1 = v41_jf(f0, "mix", 1.0);
        let mut soft1 = v41_jf(f0, "softness", 0.0);
        Writer41::write_f32(&mut w.body, t1);
        Writer41::write_f32(&mut w.body, mix1);
        Writer41::write_f32(&mut w.body, soft1);
        for fi in 0..fc {
            let cur = frames[fi].as_object().unwrap_or(&empty_map);
            Writer41::write_i8(
                &mut w.body,
                if v41_jb(cur, "bendPositive", true) {
                    1
                } else {
                    -1
                },
            );
            Writer41::write_bool(&mut w.body, v41_jb(cur, "compress", false));
            Writer41::write_bool(&mut w.body, v41_jb(cur, "stretch", false));
            if fi + 1 < fc {
                let nxt = frames[fi + 1].as_object().unwrap_or(&empty_map);
                let t2 = v41_jf(nxt, "time", 0.0);
                let mix2 = v41_jf(nxt, "mix", 1.0);
                let soft2 = v41_jf(nxt, "softness", 0.0);
                Writer41::write_f32(&mut w.body, t2);
                Writer41::write_f32(&mut w.body, mix2);
                Writer41::write_f32(&mut w.body, soft2);
                w.write_curve_41(cur, 2, t1, t2, &[mix1, soft1], &[mix2, soft2]);
                t1 = t2;
                mix1 = mix2;
                soft1 = soft2;
            }
        }
    }

    // 4. Transform timelines
    Writer41::write_varint(&mut w.body, tc_entries.len() as i32, true);
    for (ci, frames) in tc_entries {
        let fc = frames.len();
        Writer41::write_varint(&mut w.body, ci, true);
        Writer41::write_varint(&mut w.body, fc as i32, true);
        Writer41::write_varint(&mut w.body, Writer41::count_beziers(frames, 6), true);
        let read_mixes = |m: &Map<String, Value>| -> [f32; 6] {
            let mr = v41_jf(m, "mixRotate", 1.0);
            let mx = v41_jf(m, "mixX", 1.0);
            let my = v41_jf(m, "mixY", mx);
            let msx = v41_jf(m, "mixScaleX", 1.0);
            let msy = v41_jf(m, "mixScaleY", msx);
            let msh = v41_jf(m, "mixShearY", 1.0);
            [mr, mx, my, msx, msy, msh]
        };
        let f0 = frames[0].as_object().unwrap_or(&empty_map);
        let mut t1 = v41_jf(f0, "time", 0.0);
        let mut m1 = read_mixes(f0);
        Writer41::write_f32(&mut w.body, t1);
        for v in m1 {
            Writer41::write_f32(&mut w.body, v);
        }
        for fi in 0..(fc - 1) {
            let cur = frames[fi].as_object().unwrap_or(&empty_map);
            let nxt = frames[fi + 1].as_object().unwrap_or(&empty_map);
            let t2 = v41_jf(nxt, "time", 0.0);
            let m2 = read_mixes(nxt);
            Writer41::write_f32(&mut w.body, t2);
            for v in m2 {
                Writer41::write_f32(&mut w.body, v);
            }
            w.write_curve_41(cur, 6, t1, t2, &m1, &m2);
            t1 = t2;
            m1 = m2;
        }
    }

    // 5. Path timelines
    Writer41::write_varint(&mut w.body, pc_entries.len() as i32, true);
    for (ci, tls) in pc_entries {
        Writer41::write_varint(&mut w.body, ci, true);
        Writer41::write_varint(&mut w.body, tls.len() as i32, true);
        for (tag, frames) in tls {
            Writer41::write_i8(&mut w.body, tag);
            match tag {
                V41_PATH_POSITION => w.write_timeline1(frames, "position", 0.0),
                V41_PATH_SPACING => w.write_timeline1(frames, "spacing", 0.0),
                V41_PATH_MIX => {
                    let fc = frames.len();
                    Writer41::write_varint(&mut w.body, fc as i32, true);
                    Writer41::write_varint(&mut w.body, Writer41::count_beziers(frames, 3), true);
                    let read_pm = |m: &Map<String, Value>| -> [f32; 3] {
                        let mr = v41_jf(m, "mixRotate", 1.0);
                        let mx = v41_jf(m, "mixX", 1.0);
                        let my = v41_jf(m, "mixY", mx);
                        [mr, mx, my]
                    };
                    let f0 = frames[0].as_object().unwrap_or(&empty_map);
                    let mut t1 = v41_jf(f0, "time", 0.0);
                    let mut m1 = read_pm(f0);
                    Writer41::write_f32(&mut w.body, t1);
                    for v in m1 {
                        Writer41::write_f32(&mut w.body, v);
                    }
                    for fi in 0..(fc - 1) {
                        let cur = frames[fi].as_object().unwrap_or(&empty_map);
                        let nxt = frames[fi + 1].as_object().unwrap_or(&empty_map);
                        let t2 = v41_jf(nxt, "time", 0.0);
                        let m2 = read_pm(nxt);
                        Writer41::write_f32(&mut w.body, t2);
                        for v in m2 {
                            Writer41::write_f32(&mut w.body, v);
                        }
                        w.write_curve_41(cur, 3, t1, t2, &m1, &m2);
                        t1 = t2;
                        m1 = m2;
                    }
                }
                _ => {}
            }
        }
    }

    // 6. Attachment timelines (deform & sequence)
    Writer41::write_varint(&mut w.body, att_entries.len() as i32, true);
    for (ski, sl_vec) in att_entries {
        Writer41::write_varint(&mut w.body, ski, true);
        Writer41::write_varint(&mut w.body, sl_vec.len() as i32, true);
        for (sli, at_vec) in sl_vec {
            Writer41::write_varint(&mut w.body, sli, true);
            Writer41::write_varint(&mut w.body, at_vec.len() as i32, true);
            for (att_name, tag, frames) in at_vec {
                w.write_string_ref(att_name);
                Writer41::write_u8(&mut w.body, tag);
                let fc = frames.len();
                Writer41::write_varint(&mut w.body, fc as i32, true);
                if tag == V41_ATTACHMENT_DEFORM {
                    Writer41::write_varint(&mut w.body, Writer41::count_beziers(frames, 1), true);
                    let f0 = frames[0].as_object().unwrap_or(&empty_map);
                    let mut t1 = v41_jf(f0, "time", 0.0);
                    Writer41::write_f32(&mut w.body, t1);
                    for fi in 0..fc {
                        let cur = frames[fi].as_object().unwrap_or(&empty_map);
                        let verts = cur
                            .get("vertices")
                            .and_then(Value::as_array)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]);
                        if verts.is_empty() {
                            Writer41::write_varint(&mut w.body, 0, true);
                        } else {
                            let start =
                                cur.get("offset").and_then(Value::as_u64).unwrap_or(0) as i32;
                            Writer41::write_varint(&mut w.body, verts.len() as i32, true);
                            Writer41::write_varint(&mut w.body, start, true);
                            for v in verts {
                                Writer41::write_f32(&mut w.body, v.as_f64().unwrap_or(0.0) as f32);
                            }
                        }
                        if fi + 1 < fc {
                            let nxt = frames[fi + 1].as_object().unwrap_or(&empty_map);
                            let t2 = v41_jf(nxt, "time", 0.0);
                            Writer41::write_f32(&mut w.body, t2);
                            w.write_curve_41(cur, 1, t1, t2, &[0.0], &[1.0]);
                            t1 = t2;
                        }
                    }
                } else {
                    for fval in frames {
                        let f = fval.as_object().unwrap_or(&empty_map);
                        Writer41::write_f32(&mut w.body, v41_jf(f, "time", 0.0));
                        let mode = v41_seq_mode_from_str(v41_js(f, "mode"));
                        let idx = f.get("index").and_then(Value::as_i64).unwrap_or(0) as i32;
                        let packed = ((idx << 4) as u32) | (mode & 0xf);
                        Writer41::write_u32(&mut w.body, packed);
                        Writer41::write_f32(&mut w.body, v41_jf(f, "delay", 0.0));
                    }
                }
            }
        }
    }

    // 7. Draw order timeline
    Writer41::write_varint(&mut w.body, draw_order.len() as i32, true);
    for fval in draw_order {
        let f = fval.as_object().unwrap_or(&empty_map);
        Writer41::write_f32(&mut w.body, v41_jf(f, "time", 0.0));
        let offsets: Vec<(i32, i32)> = f
            .get("offsets")
            .and_then(Value::as_array)
            .map(|arr| {
                let mut v: Vec<(i32, i32)> = arr
                    .iter()
                    .filter_map(|item| {
                        let m = item.as_object()?;
                        let si = slot_idx_map.get(v41_js(m, "slot")).copied()?;
                        let off = m.get("offset").and_then(Value::as_i64).unwrap_or(0) as i32;
                        Some((si, off))
                    })
                    .collect();
                v.sort_by_key(|&(si, _)| si);
                v
            })
            .unwrap_or_default();
        Writer41::write_varint(&mut w.body, offsets.len() as i32, true);
        for (si, off) in offsets {
            Writer41::write_varint(&mut w.body, si, true);
            Writer41::write_varint(&mut w.body, off, true);
        }
    }

    // 8. Event timeline
    Writer41::write_varint(&mut w.body, events.len() as i32, true);
    for f in events {
        let ename = v41_js(f, "name");
        let (ev_idx, def_i, def_f, def_s, has_audio, def_vol, def_bal) = &event_idx_map[ename];
        Writer41::write_f32(&mut w.body, v41_jf(f, "time", 0.0));
        Writer41::write_varint(&mut w.body, *ev_idx, true);
        let iv = f
            .get("int")
            .and_then(Value::as_i64)
            .map(|v| v as i32)
            .unwrap_or(*def_i);
        let fv = v41_jf(f, "float", *def_f);
        Writer41::write_varint(&mut w.body, iv, false);
        Writer41::write_f32(&mut w.body, fv);
        let sv = f.get("string").and_then(Value::as_str);
        let has_custom = sv.is_some_and(|s| s != def_s.as_str());
        Writer41::write_bool(&mut w.body, has_custom);
        if has_custom {
            Writer41::write_string(&mut w.body, sv.unwrap_or(""), false);
        }
        if *has_audio {
            Writer41::write_f32(&mut w.body, v41_jf(f, "volume", *def_vol));
            Writer41::write_f32(&mut w.body, v41_jf(f, "balance", *def_bal));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn collect_skel_files(dir: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    collect_skel_files(&p, out);
                } else if p
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("skel"))
                {
                    out.push(p);
                }
            }
        }
        out.sort();
    }

    #[test]
    fn pure_rust_41_roundtrips_all_27_repository_41_binaries() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("4.1.x export data test");
        if !root.is_dir() {
            eprintln!(
                "Skipping private Spine 4.1 corpus check: fixture directory is absent ({})",
                root.display()
            );
            return;
        }
        let mut files = Vec::new();
        collect_skel_files(&root, &mut files);
        if files.is_empty() {
            eprintln!(
                "Skipping private Spine 4.1 corpus check: no .skel fixtures found under {}",
                root.display()
            );
            return;
        }
        assert_eq!(files.len(), 27);

        for skel in files {
            let raw = std::fs::read(&skel).unwrap();
            let hdr_orig = parse_skel_41_header(&raw).unwrap();
            let doc1 = read_skel_41_to_json(&raw).unwrap_or_else(|e| {
                panic!("Pure Rust 4.1 decode failed for {}: {e:#}", skel.display())
            });
            let reencoded =
                write_json_to_skel_41(&doc1, hdr_orig.nonessential, Some(SPINE_41_LATEST_VERSION))
                    .unwrap_or_else(|e| {
                        panic!("Pure Rust 4.1 encode failed for {}: {e:#}", skel.display())
                    });
            let hdr_new = parse_skel_41_header(&reencoded).unwrap();
            assert_eq!(
                hdr_new.hash,
                hdr_orig.hash,
                "hash mismatch for {}",
                skel.display()
            );
            assert_eq!(hdr_new.version, SPINE_41_LATEST_VERSION);
            assert_eq!(hdr_new.nonessential, hdr_orig.nonessential);
            let doc2 = read_skel_41_to_json(&reencoded).unwrap_or_else(|e| {
                panic!(
                    "Pure Rust 4.1 re-decode failed for {}: {e:#}",
                    skel.display()
                )
            });
            assert_eq!(
                doc1["bones"].as_array().map(Vec::len),
                doc2["bones"].as_array().map(Vec::len),
                "bone count mismatch for {}",
                skel.display()
            );
            assert_eq!(
                doc1["animations"].as_object().map(Map::len),
                doc2["animations"].as_object().map(Map::len),
                "anim count mismatch for {}",
                skel.display()
            );
        }
    }

    #[test]
    fn recognizes_all_41_version_tags() {
        for tag in [
            "4.1", "4.1.00", "4.1.01", "4.1.14", "4.1.17", "4.1.19", "4.1.21", "4.1.23", "4.1.24",
        ] {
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
