//! Self-contained Spine 4.3.26 HTML export supporting both Spine Web Player
//! (`@esotericsoftware/spine-player@4.3`) and Spine Web Components
//! (`@esotericsoftware/spine-webcomponents@4.3`).

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const HTML_EXPORT_SPINE_VERSION: &str = "4.3.26";
pub const SPINE_PLAYER_CSS_CDN: &str =
    "https://unpkg.com/@esotericsoftware/spine-player@4.3/dist/spine-player.min.css";
pub const SPINE_PLAYER_JS_CDN: &str =
    "https://unpkg.com/@esotericsoftware/spine-player@4.3/dist/iife/spine-player.min.js";
pub const SPINE_WEBCOMPONENTS_JS_CDN: &str =
    "https://unpkg.com/@esotericsoftware/spine-webcomponents@4.3/dist/iife/spine-webcomponents.min.js";

fn default_html_type() -> String {
    "player".to_owned()
}
fn default_skin_mode() -> String {
    "current".to_owned()
}
fn default_true() -> bool {
    true
}
fn default_bg_color() -> String {
    "#000000".to_owned()
}
fn default_wc_fit() -> String {
    "contain".to_owned()
}
fn default_wc_scale() -> f32 {
    1.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HtmlExportMode {
    Player,
    WebComponents,
}

impl HtmlExportMode {
    pub fn from_str_lossy(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase().replace(['-', '_', ' '], "");
        match lower.as_str() {
            "webcomponents" | "webcomponent" | "wc" => Self::WebComponents,
            _ => Self::Player,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Player => "player",
            Self::WebComponents => "webcomponents",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HtmlExportOptions {
    pub input: String,
    #[serde(default)]
    pub atlas: Option<String>,
    pub output_path: String,
    #[serde(default = "default_html_type")]
    pub html_type: String,
    #[serde(default)]
    pub animation: Option<String>,
    #[serde(default = "default_skin_mode")]
    pub skin_mode: String,
    #[serde(default)]
    pub skin_name: Option<String>,
    #[serde(default = "default_true")]
    pub show_controls: bool,
    #[serde(default)]
    pub debug: bool,
    #[serde(default = "default_bg_color")]
    pub background_color: String,
    #[serde(default)]
    pub transparent_background: bool,
    #[serde(default = "default_true")]
    pub warnings: bool,
    #[serde(default)]
    pub export_all: bool,
    #[serde(default)]
    pub open_after_export: bool,
    #[serde(default)]
    pub pack_settings: Option<crate::texture_packer::TexturePackSettings>,
    // Spine Web Components (`<spine-skeleton>`) options
    #[serde(default = "default_wc_fit")]
    pub wc_fit: String,
    #[serde(default = "default_wc_scale")]
    pub wc_scale: f32,
    #[serde(default)]
    pub wc_clip: bool,
    #[serde(default)]
    pub wc_drag: bool,
    #[serde(default)]
    pub wc_interactive: bool,
    #[serde(default)]
    pub wc_auto_calculate_bounds: bool,
}

#[derive(Debug, Clone)]
pub struct HtmlEmbeddedAssets {
    pub title: String,
    /// Filename key in `rawDataURIs` / `raw-data` (e.g. `hero.json` or `hero.skel`).
    pub skeleton_filename: String,
    /// Raw UTF-8 JSON or binary `.skel` bytes.
    pub skeleton_bytes: Vec<u8>,
    pub atlas_filename: String,
    pub atlas_text: String,
    /// `(page_filename, png_bytes)` pairs matching the page names inside `atlas_text`.
    pub texture_pages: Vec<(String, Vec<u8>)>,
    pub animation: Option<String>,
    pub skins: Vec<String>,
}

pub fn normalize_hex_color(raw: &str) -> String {
    let trimmed = raw.trim().trim_start_matches('#');
    if (trimmed.len() == 6 || trimmed.len() == 8) && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
    {
        format!("#{}", trimmed.to_ascii_lowercase())
    } else {
        "#000000".to_owned()
    }
}

pub fn normalize_wc_fit(raw: &str) -> &'static str {
    match raw.trim() {
        "fill" => "fill",
        "width" => "width",
        "height" => "height",
        "cover" => "cover",
        "none" => "none",
        "scaleDown" | "scaledown" | "scale-down" => "scaleDown",
        "origin" => "origin",
        _ => "contain",
    }
}

fn escape_html_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_inline_script_json(json: &str) -> String {
    // Prevent `</script>` or `<!--` sequences from closing the inline <script> tag.
    json.replace("</", "<\\/").replace("<!--", "<\\!--")
}

fn build_raw_data_uri_map(assets: &HtmlEmbeddedAssets) -> BTreeMap<String, String> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let mut map = BTreeMap::new();
    let skel_mime = if assets
        .skeleton_filename
        .to_ascii_lowercase()
        .ends_with(".json")
    {
        "application/json"
    } else {
        "application/octet-stream"
    };
    map.insert(
        assets.skeleton_filename.clone(),
        format!(
            "data:{skel_mime};base64,{}",
            b64.encode(&assets.skeleton_bytes)
        ),
    );
    map.insert(
        assets.atlas_filename.clone(),
        format!(
            "data:text/plain;base64,{}",
            b64.encode(assets.atlas_text.as_bytes())
        ),
    );
    for (page_name, bytes) in &assets.texture_pages {
        map.insert(
            page_name.clone(),
            format!("data:image/png;base64,{}", b64.encode(bytes)),
        );
    }
    map
}

fn sequence_frame_path(base_path: &str, start: i64, digits: usize, index: usize) -> String {
    let frame = (start + index as i64).to_string();
    let pad = digits.saturating_sub(frame.len());
    let mut out = String::with_capacity(base_path.len() + pad + frame.len());
    out.push_str(base_path);
    for _ in 0..pad {
        out.push('0');
    }
    out.push_str(&frame);
    out
}

fn attachment_regions_exist_in_atlas(
    placeholder: &str,
    obj: &Map<String, Value>,
    atlas_regions: &HashSet<String>,
) -> bool {
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("region");
    if !matches!(kind, "region" | "mesh" | "linkedmesh") {
        return true;
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(placeholder);
    let base_path = obj
        .get("path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(name);

    if let Some(seq) = obj.get("sequence").and_then(Value::as_object) {
        let count = seq.get("count").and_then(Value::as_u64).unwrap_or(0) as usize;
        if count == 0 {
            return false;
        }
        let start = seq.get("start").and_then(Value::as_i64).unwrap_or(1);
        let digits = seq.get("digits").and_then(Value::as_u64).unwrap_or(0) as usize;
        for i in 0..count {
            let frame_path = sequence_frame_path(base_path, start, digits, i);
            if !atlas_regions.contains(&frame_path) {
                return false;
            }
        }
        true
    } else {
        atlas_regions.contains(base_path)
    }
}

/// Adapt a Spine 4.3.26 JSON document to the exact schema parsed by
/// `@esotericsoftware/spine-core@4.3` (`SkeletonJson`) and prune any attachments
/// whose texture regions are absent from the embedded `.atlas` so `AtlasAttachmentLoader`
/// never aborts loading in Spine Player / Web Components.
pub fn adapt_json_for_spine_43_web_runtime(
    doc: &Value,
    atlas_regions: &HashSet<String>,
    warnings: &mut Vec<String>,
) -> Value {
    let mut root = doc.as_object().cloned().unwrap_or_default();

    // 1. Collect valid bone / slot / event names
    let valid_bones: HashSet<String> = root
        .get("bones")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|b| b.get("name").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let valid_slots: HashSet<String> = root
        .get("slots")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| s.get("name").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let valid_events: HashSet<String> = root
        .get("events")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();

    // 2. Unify constraints into `root.constraints` (`SkeletonJson@4.3` reads `root.constraints`)
    let mut raw_constraints: Vec<(i64, usize, Map<String, Value>)> = Vec::new();
    let mut seq_idx = 0usize;
    if let Some(existing) = root.remove("constraints").and_then(|v| match v {
        Value::Array(a) => Some(a),
        _ => None,
    }) {
        for item in existing {
            if let Some(obj) = item.as_object() {
                let order = obj
                    .get("order")
                    .and_then(Value::as_i64)
                    .unwrap_or(seq_idx as i64);
                raw_constraints.push((order, seq_idx, obj.clone()));
                seq_idx += 1;
            }
        }
    }
    for (legacy_key, ctype) in [
        ("ik", "ik"),
        ("transform", "transform"),
        ("path", "path"),
        ("physics", "physics"),
        ("slider", "slider"),
    ] {
        if let Some(Value::Array(arr)) = root.remove(legacy_key) {
            for item in arr {
                if let Some(mut obj) = item.as_object().cloned() {
                    obj.entry("type".to_owned())
                        .or_insert_with(|| Value::String(ctype.to_owned()));
                    let order = obj
                        .get("order")
                        .and_then(Value::as_i64)
                        .unwrap_or(seq_idx as i64);
                    raw_constraints.push((order, seq_idx, obj));
                    seq_idx += 1;
                }
            }
        }
    }
    raw_constraints.sort_by_key(|(order, idx, _)| (*order, *idx));

    let mut constraints_out: Vec<Value> = Vec::new();
    let mut constraint_types: HashMap<String, String> = HashMap::new();
    for (_, _, mut obj) in raw_constraints {
        let Some(cname) = obj.get("name").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        let ctype = obj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        obj.remove("order");

        match ctype.as_str() {
            "ik" => {
                let bones_ok = obj
                    .get("bones")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| {
                        !arr.is_empty()
                            && arr
                                .iter()
                                .all(|b| b.as_str().is_some_and(|n| valid_bones.contains(n)))
                    });
                let target_ok = obj
                    .get("target")
                    .and_then(Value::as_str)
                    .is_some_and(|n| valid_bones.contains(n));
                if !bones_ok || !target_ok {
                    continue;
                }
                if obj.remove("uniform").and_then(|v| v.as_bool()) == Some(true) {
                    obj.entry("scaleY".to_owned())
                        .or_insert_with(|| Value::String("Uniform".to_owned()));
                }
            }
            "transform" => {
                if !obj.contains_key("source") {
                    if let Some(t) = obj.remove("target") {
                        obj.insert("source".to_owned(), t);
                    }
                }
                if !obj.contains_key("additive") {
                    if let Some(r) = obj.remove("relative") {
                        obj.insert("additive".to_owned(), r);
                    }
                }
                if let Some(loc) = obj.remove("local") {
                    obj.entry("localSource".to_owned())
                        .or_insert_with(|| loc.clone());
                    obj.entry("localTarget".to_owned()).or_insert(loc);
                }
                let bones_ok = obj
                    .get("bones")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| {
                        !arr.is_empty()
                            && arr
                                .iter()
                                .all(|b| b.as_str().is_some_and(|n| valid_bones.contains(n)))
                    });
                let source_ok = obj
                    .get("source")
                    .and_then(Value::as_str)
                    .is_some_and(|n| valid_bones.contains(n));
                if !bones_ok || !source_ok {
                    continue;
                }
                if !obj.contains_key("properties") {
                    let mut props = Map::new();
                    for prop in ["rotate", "x", "y", "scaleX", "scaleY", "shearY"] {
                        let mut to_map = Map::new();
                        to_map.insert(prop.to_owned(), Value::Object(Map::new()));
                        let mut from_map = Map::new();
                        from_map.insert("to".to_owned(), Value::Object(to_map));
                        props.insert(prop.to_owned(), Value::Object(from_map));
                    }
                    obj.insert("properties".to_owned(), Value::Object(props));
                }
            }
            "path" => {
                if !obj.contains_key("slot") {
                    if let Some(t) = obj.remove("target") {
                        obj.insert("slot".to_owned(), t);
                    }
                }
                let bones_ok = obj
                    .get("bones")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| {
                        !arr.is_empty()
                            && arr
                                .iter()
                                .all(|b| b.as_str().is_some_and(|n| valid_bones.contains(n)))
                    });
                let slot_ok = obj
                    .get("slot")
                    .and_then(Value::as_str)
                    .is_some_and(|n| valid_slots.contains(n));
                if !bones_ok || !slot_ok {
                    continue;
                }
            }
            "physics" => {
                let bone_ok = obj
                    .get("bone")
                    .and_then(Value::as_str)
                    .is_some_and(|n| valid_bones.contains(n));
                if !bone_ok {
                    continue;
                }
                // `scaleY` in 4.3 physics JSON is ScaleYMode enum string, not a numeric multiplier
                if obj.get("scaleY").is_some_and(Value::is_number) {
                    obj.remove("scaleY");
                }
            }
            "slider" => {
                if let Some(bname) = obj.get("bone").and_then(Value::as_str) {
                    if !valid_bones.contains(bname) {
                        continue;
                    }
                }
            }
            _ => continue,
        }

        constraint_types.insert(cname, ctype);
        constraints_out.push(Value::Object(obj));
    }
    if !constraints_out.is_empty() {
        root.insert("constraints".to_owned(), Value::Array(constraints_out));
    }

    // 3. Normalize skins array, split `skin.constraints` into typed arrays, fix linkedmesh fields,
    //    and prune attachments missing from the embedded atlas.
    let mut skins_arr: Vec<Map<String, Value>> = match root.remove("skins") {
        Some(Value::Array(arr)) => arr
            .into_iter()
            .filter_map(|v| match v {
                Value::Object(m) => Some(m),
                _ => None,
            })
            .collect(),
        Some(Value::Object(map)) => map
            .into_iter()
            .map(|(sname, atts)| {
                let mut m = Map::new();
                m.insert("name".to_owned(), Value::String(sname));
                m.insert("attachments".to_owned(), atts);
                m
            })
            .collect(),
        _ => Vec::new(),
    };

    let mut missing_region_count = 0usize;
    for skin in &mut skins_arr {
        if let Some(Value::Array(sbones)) = skin.get_mut("bones") {
            sbones.retain(|b| b.as_str().is_some_and(|n| valid_bones.contains(n)));
        }
        // Split `skin.constraints` (produced by codec_v43) into `ik`/`transform`/`path`/`physics`/`slider`
        if let Some(Value::Array(scons)) = skin.remove("constraints") {
            for item in scons {
                if let Some(cname) = item.as_str() {
                    if let Some(ctype) = constraint_types.get(cname) {
                        let entry = skin
                            .entry(ctype.clone())
                            .or_insert_with(|| Value::Array(Vec::new()));
                        if let Some(arr) = entry.as_array_mut() {
                            if !arr.iter().any(|v| v.as_str() == Some(cname)) {
                                arr.push(Value::String(cname.to_owned()));
                            }
                        }
                    }
                }
            }
        }
        for ctype in ["ik", "transform", "path", "physics", "slider"] {
            if let Some(Value::Array(arr)) = skin.get_mut(ctype) {
                arr.retain(|v| {
                    v.as_str()
                        .is_some_and(|n| constraint_types.get(n).is_some_and(|t| t == ctype))
                });
            }
        }

        if let Some(Value::Object(atts_by_slot)) = skin.get_mut("attachments") {
            let mut empty_slots = Vec::new();
            for (slot_name, slot_val) in atts_by_slot.iter_mut() {
                if !valid_slots.contains(slot_name) {
                    empty_slots.push(slot_name.clone());
                    continue;
                }
                let Some(slot_map) = slot_val.as_object_mut() else {
                    empty_slots.push(slot_name.clone());
                    continue;
                };
                let mut to_remove = Vec::new();
                for (placeholder, att_val) in slot_map.iter_mut() {
                    let Some(obj) = att_val.as_object_mut() else {
                        to_remove.push(placeholder.clone());
                        continue;
                    };
                    if obj.get("type").and_then(Value::as_str) == Some("linkedmesh") {
                        if !obj.contains_key("source") {
                            if let Some(parent) = obj.remove("parent") {
                                obj.insert("source".to_owned(), parent);
                            }
                        }
                        if !obj.contains_key("timelines") {
                            if let Some(deform) = obj.remove("deform") {
                                obj.insert("timelines".to_owned(), deform);
                            }
                        }
                    }
                    if !attachment_regions_exist_in_atlas(placeholder, obj, atlas_regions) {
                        to_remove.push(placeholder.clone());
                        missing_region_count += 1;
                    }
                }
                for key in to_remove {
                    slot_map.remove(&key);
                }
                if slot_map.is_empty() {
                    empty_slots.push(slot_name.clone());
                }
            }
            for sname in empty_slots {
                atts_by_slot.remove(&sname);
            }
        }
    }

    // Iteratively prune any linkedmesh whose source mesh (or skin/slot) no longer exists
    loop {
        let mut present: HashSet<(String, String, String)> = HashSet::new();
        for skin in &skins_arr {
            let sname = skin
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("default")
                .to_owned();
            if let Some(atts) = skin.get("attachments").and_then(Value::as_object) {
                for (slot_name, slot_val) in atts {
                    if let Some(slot_map) = slot_val.as_object() {
                        for placeholder in slot_map.keys() {
                            present.insert((sname.clone(), slot_name.clone(), placeholder.clone()));
                        }
                    }
                }
            }
        }
        let mut removed_any = false;
        for skin in &mut skins_arr {
            if let Some(Value::Object(atts_by_slot)) = skin.get_mut("attachments") {
                let mut empty_slots = Vec::new();
                for (slot_name, slot_val) in atts_by_slot.iter_mut() {
                    let Some(slot_map) = slot_val.as_object_mut() else {
                        continue;
                    };
                    let mut bad_keys = Vec::new();
                    for (placeholder, att_val) in slot_map.iter() {
                        let Some(obj) = att_val.as_object() else {
                            continue;
                        };
                        if obj.get("type").and_then(Value::as_str) == Some("linkedmesh") {
                            let src_skin = obj
                                .get("skin")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .unwrap_or("default")
                                .to_owned();
                            let src_slot = obj
                                .get("slot")
                                .and_then(Value::as_str)
                                .filter(|s| !s.is_empty())
                                .unwrap_or(slot_name.as_str())
                                .to_owned();
                            let src_name = obj
                                .get("source")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned();
                            if src_name.is_empty()
                                || !present.contains(&(src_skin, src_slot, src_name))
                            {
                                bad_keys.push(placeholder.clone());
                            }
                        }
                    }
                    for key in bad_keys {
                        slot_map.remove(&key);
                        missing_region_count += 1;
                        removed_any = true;
                    }
                    if slot_map.is_empty() {
                        empty_slots.push(slot_name.clone());
                    }
                }
                for sname in empty_slots {
                    atts_by_slot.remove(&sname);
                }
            }
        }
        if !removed_any {
            break;
        }
    }

    if missing_region_count > 0 {
        warnings.push(format!(
            "Skipped {missing_region_count} attachment(s) whose region was not found in atlas."
        ));
    }

    // Build final lookup sets of valid skins and attachments after pruning
    let mut valid_skins: HashSet<String> = HashSet::new();
    let mut valid_attachments: HashSet<(String, String, String)> = HashSet::new();
    for skin in &skins_arr {
        let sname = skin
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("default")
            .to_owned();
        valid_skins.insert(sname.clone());
        if let Some(atts) = skin.get("attachments").and_then(Value::as_object) {
            for (slot_name, slot_val) in atts {
                if let Some(slot_map) = slot_val.as_object() {
                    for placeholder in slot_map.keys() {
                        valid_attachments.insert((
                            sname.clone(),
                            slot_name.clone(),
                            placeholder.clone(),
                        ));
                    }
                }
            }
        }
    }
    root.insert(
        "skins".to_owned(),
        Value::Array(skins_arr.into_iter().map(Value::Object).collect()),
    );

    // 4. Prune orphan / empty timelines in `animations` so `SkeletonJson@4.3` never throws
    if let Some(Value::Object(anims)) = root.get_mut("animations") {
        for anim_val in anims.values_mut() {
            let Some(anim) = anim_val.as_object_mut() else {
                continue;
            };
            if let Some(Value::Object(slots_tl)) = anim.get_mut("slots") {
                slots_tl.retain(|sname, sval| {
                    if !valid_slots.contains(sname) {
                        return false;
                    }
                    if let Some(tl_map) = sval.as_object_mut() {
                        tl_map.retain(|tname, frames| {
                            matches!(
                                tname.as_str(),
                                "attachment" | "rgba" | "rgb" | "alpha" | "rgba2" | "rgb2"
                            ) && frames.as_array().is_some_and(|a| !a.is_empty())
                        });
                        !tl_map.is_empty()
                    } else {
                        false
                    }
                });
                if slots_tl.is_empty() {
                    anim.remove("slots");
                }
            }
            if let Some(Value::Object(bones_tl)) = anim.get_mut("bones") {
                bones_tl.retain(|bname, bval| {
                    if !valid_bones.contains(bname) {
                        return false;
                    }
                    if let Some(tl_map) = bval.as_object_mut() {
                        tl_map.retain(|tname, frames| {
                            matches!(
                                tname.as_str(),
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
                                    | "inherit"
                            ) && frames.as_array().is_some_and(|a| !a.is_empty())
                        });
                        !tl_map.is_empty()
                    } else {
                        false
                    }
                });
                if bones_tl.is_empty() {
                    anim.remove("bones");
                }
            }
            for ctype in ["ik", "transform"] {
                if let Some(Value::Object(ctl)) = anim.get_mut(ctype) {
                    ctl.retain(|cname, frames| {
                        constraint_types.get(cname).is_some_and(|t| t == ctype)
                            && frames.as_array().is_some_and(|a| !a.is_empty())
                    });
                    if ctl.is_empty() {
                        anim.remove(ctype);
                    }
                }
            }
            for ctype in ["path", "physics", "slider"] {
                if let Some(Value::Object(ctl)) = anim.get_mut(ctype) {
                    ctl.retain(|cname, cval| {
                        let ok_name = (ctype == "physics" && cname.is_empty())
                            || constraint_types.get(cname).is_some_and(|t| t == ctype);
                        if !ok_name {
                            return false;
                        }
                        if let Some(tl_map) = cval.as_object_mut() {
                            tl_map.retain(|_, frames| {
                                frames.as_array().is_some_and(|a| !a.is_empty())
                            });
                            !tl_map.is_empty()
                        } else {
                            false
                        }
                    });
                    if ctl.is_empty() {
                        anim.remove(ctype);
                    }
                }
            }
            if let Some(Value::Object(att_tl)) = anim.get_mut("attachments") {
                att_tl.retain(|skin_name, slots_val| {
                    if !valid_skins.contains(skin_name) {
                        return false;
                    }
                    let Some(slots_map) = slots_val.as_object_mut() else {
                        return false;
                    };
                    slots_map.retain(|slot_name, atts_val| {
                        if !valid_slots.contains(slot_name) {
                            return false;
                        }
                        let Some(atts_map) = atts_val.as_object_mut() else {
                            return false;
                        };
                        atts_map.retain(|att_name, tl_val| {
                            if !valid_attachments.contains(&(
                                skin_name.clone(),
                                slot_name.clone(),
                                att_name.clone(),
                            )) {
                                return false;
                            }
                            if let Some(tl_map) = tl_val.as_object_mut() {
                                tl_map.retain(|tname, frames| {
                                    matches!(tname.as_str(), "deform" | "sequence")
                                        && frames.as_array().is_some_and(|a| !a.is_empty())
                                });
                                !tl_map.is_empty()
                            } else {
                                false
                            }
                        });
                        !atts_map.is_empty()
                    });
                    !slots_map.is_empty()
                });
                if att_tl.is_empty() {
                    anim.remove("attachments");
                }
            }
            if let Some(Value::Array(draw_arr)) = anim.get_mut("drawOrder") {
                for key in draw_arr.iter_mut() {
                    if let Some(Value::Array(offsets)) =
                        key.as_object_mut().and_then(|o| o.get_mut("offsets"))
                    {
                        offsets.retain(|o| {
                            o.get("slot")
                                .and_then(Value::as_str)
                                .is_some_and(|s| valid_slots.contains(s))
                        });
                    }
                }
                if draw_arr.is_empty() {
                    anim.remove("drawOrder");
                }
            }
            if let Some(Value::Array(ev_arr)) = anim.get_mut("events") {
                ev_arr.retain(|e| {
                    e.get("name")
                        .and_then(Value::as_str)
                        .is_some_and(|n| valid_events.contains(n))
                });
                if ev_arr.is_empty() {
                    anim.remove("events");
                }
            }
        }
    }

    Value::Object(root)
}

/// Render a standalone HTML document embedding the 4.3.26 `.skel`, `.atlas`, and `.png`
/// pages as Base64 data URIs for either Spine Web Player or Spine Web Components.
pub fn render_standalone_html(
    assets: &HtmlEmbeddedAssets,
    options: &HtmlExportOptions,
) -> Result<String, String> {
    let mode = HtmlExportMode::from_str_lossy(&options.html_type);
    let raw_uris = build_raw_data_uri_map(assets);
    let title = escape_html_text(&assets.title);
    let hex_bg = normalize_hex_color(&options.background_color);
    let css_bg = if options.transparent_background {
        "transparent".to_owned()
    } else {
        hex_bg.clone()
    };

    match mode {
        HtmlExportMode::Player => {
            let mut config = serde_json::Map::new();
            config.insert(
                "skeleton".to_owned(),
                serde_json::Value::String(assets.skeleton_filename.clone()),
            );
            config.insert(
                "atlas".to_owned(),
                serde_json::Value::String(assets.atlas_filename.clone()),
            );
            config.insert(
                "rawDataURIs".to_owned(),
                serde_json::to_value(&raw_uris).map_err(|e| e.to_string())?,
            );
            if let Some(anim) = assets.animation.as_deref().filter(|s| !s.is_empty()) {
                config.insert(
                    "animation".to_owned(),
                    serde_json::Value::String(anim.to_owned()),
                );
            }
            if assets.skins.len() == 1 {
                config.insert(
                    "skin".to_owned(),
                    serde_json::Value::String(assets.skins[0].clone()),
                );
            } else if assets.skins.len() > 1 {
                config.insert(
                    "skin".to_owned(),
                    serde_json::Value::Array(
                        assets
                            .skins
                            .iter()
                            .cloned()
                            .map(serde_json::Value::String)
                            .collect(),
                    ),
                );
            }
            config.insert(
                "showControls".to_owned(),
                serde_json::Value::Bool(options.show_controls),
            );
            if options.debug {
                config.insert("debug".to_owned(), serde_json::Value::Bool(true));
                config.insert(
                    "viewport".to_owned(),
                    serde_json::json!({ "debugRender": true }),
                );
            }
            if options.transparent_background {
                config.insert("alpha".to_owned(), serde_json::Value::Bool(true));
                config.insert(
                    "backgroundColor".to_owned(),
                    serde_json::Value::String("#00000000".to_owned()),
                );
            } else {
                config.insert("alpha".to_owned(), serde_json::Value::Bool(false));
                config.insert(
                    "backgroundColor".to_owned(),
                    serde_json::Value::String(hex_bg),
                );
            }

            let config_json = serde_json::to_string_pretty(&serde_json::Value::Object(config))
                .map_err(|e| e.to_string())?;
            let safe_config = escape_inline_script_json(&config_json);

            Ok(format!(
                r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>{title}</title>
  <link rel="stylesheet" href="{SPINE_PLAYER_CSS_CDN}">
  <script src="{SPINE_PLAYER_JS_CDN}"></script>
  <style>
    html, body {{
      margin: 0;
      padding: 0;
      width: 100%;
      height: 100%;
      overflow: hidden;
      background: {css_bg};
    }}
    #spine-player {{
      width: 100%;
      height: 100%;
    }}
  </style>
</head>
<body>
  <div id="spine-player"></div>
  <script>
    new spine.SpinePlayer("spine-player", {safe_config});
  </script>
</body>
</html>
"#
            ))
        }
        HtmlExportMode::WebComponents => {
            let mut attrs = Vec::new();
            attrs.push(format!(
                r#"skeleton="{}""#,
                escape_html_text(&assets.skeleton_filename)
            ));
            attrs.push(format!(
                r#"atlas="{}""#,
                escape_html_text(&assets.atlas_filename)
            ));
            if let Some(anim) = assets.animation.as_deref().filter(|s| !s.is_empty()) {
                attrs.push(format!(r#"animation="{}""#, escape_html_text(anim)));
            }
            if !assets.skins.is_empty() {
                attrs.push(format!(
                    r#"skin="{}""#,
                    escape_html_text(&assets.skins.join(","))
                ));
            }
            let fit = normalize_wc_fit(&options.wc_fit);
            attrs.push(format!(r#"fit="{fit}""#));
            let scale = if options.wc_scale.is_finite() && options.wc_scale > 0.0 {
                options.wc_scale
            } else {
                1.0
            };
            if (scale - 1.0).abs() > 1e-4 {
                attrs.push(format!(r#"scale="{scale}""#));
            }
            if options.debug {
                attrs.push("debug".to_owned());
            }
            if options.wc_clip {
                attrs.push("clip".to_owned());
            }
            if options.wc_drag {
                attrs.push("drag".to_owned());
            }
            if options.wc_interactive {
                attrs.push("interactive".to_owned());
            }
            if options.wc_auto_calculate_bounds {
                attrs.push("auto-calculate-bounds".to_owned());
            }
            let raw_data_json = serde_json::to_string(&raw_uris).map_err(|e| e.to_string())?;
            let escaped_raw_data = escape_html_text(&raw_data_json);
            attrs.push(format!(r#"raw-data="{escaped_raw_data}""#));

            let attr_block = attrs.join("\n    ");
            Ok(format!(
                r#"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>{title}</title>
  <script src="{SPINE_WEBCOMPONENTS_JS_CDN}"></script>
  <style>
    html, body {{
      margin: 0;
      padding: 0;
      width: 100%;
      height: 100%;
      overflow: hidden;
      background: {css_bg};
    }}
    spine-skeleton {{
      display: block;
      width: 100%;
      height: 100%;
    }}
  </style>
</head>
<body>
  <spine-skeleton
    {attr_block}
  ></spine-skeleton>
</body>
</html>
"#
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_backend::{dispatch_command, GuiSession};
    use std::sync::Mutex;

    fn sample_assets() -> HtmlEmbeddedAssets {
        HtmlEmbeddedAssets {
            title: "hero".to_owned(),
            skeleton_filename: "hero.json".to_owned(),
            skeleton_bytes: br#"{"skeleton":{"spine":"4.3.26"}}"#.to_vec(),
            atlas_filename: "hero.atlas".to_owned(),
            atlas_text:
                "hero.png\nsize: 64, 64\nfilter: Linear, Linear\nhead\n  bounds: 0, 0, 32, 32\n"
                    .to_owned(),
            texture_pages: vec![("hero.png".to_owned(), vec![0x89, b'P', b'N', b'G'])],
            animation: Some("emotes/wave".to_owned()),
            skins: vec!["skinA".to_owned(), "skinB".to_owned()],
        }
    }

    fn default_opts(html_type: &str) -> HtmlExportOptions {
        HtmlExportOptions {
            input: String::new(),
            atlas: None,
            output_path: "hero.html".to_owned(),
            html_type: html_type.to_owned(),
            animation: Some("emotes/wave".to_owned()),
            skin_mode: "current".to_owned(),
            skin_name: None,
            show_controls: true,
            debug: true,
            background_color: "#112233".to_owned(),
            transparent_background: false,
            warnings: true,
            export_all: false,
            open_after_export: false,
            pack_settings: None,
            wc_fit: "contain".to_owned(),
            wc_scale: 1.0,
            wc_clip: false,
            wc_drag: false,
            wc_interactive: false,
            wc_auto_calculate_bounds: false,
        }
    }

    #[test]
    fn renders_player_and_webcomponents_standalone_html() {
        let assets = sample_assets();

        let player_html = render_standalone_html(&assets, &default_opts("player")).unwrap();
        assert!(player_html.contains(SPINE_PLAYER_CSS_CDN));
        assert!(player_html.contains(SPINE_PLAYER_JS_CDN));
        assert!(player_html.contains(r#"new spine.SpinePlayer("spine-player""#));
        assert!(player_html.contains(r#""skeleton": "hero.json""#));
        assert!(player_html.contains(r#""atlas": "hero.atlas""#));
        assert!(player_html.contains(r#""showControls": true"#));
        assert!(player_html.contains(r#""debug": true"#));
        assert!(player_html.contains(r##""backgroundColor": "#112233""##));
        assert!(player_html.contains("data:application/json;base64,"));
        assert!(player_html.contains("data:image/png;base64,iVBORw=="));

        let mut wc_opts = default_opts("webcomponents");
        wc_opts.wc_fit = "scaleDown".to_owned();
        wc_opts.wc_scale = 1.5;
        wc_opts.wc_clip = true;
        wc_opts.wc_drag = true;
        wc_opts.wc_interactive = true;
        wc_opts.wc_auto_calculate_bounds = true;
        wc_opts.transparent_background = true;

        let wc_html = render_standalone_html(&assets, &wc_opts).unwrap();
        assert!(wc_html.contains(SPINE_WEBCOMPONENTS_JS_CDN));
        assert!(wc_html.contains("<spine-skeleton"));
        assert!(wc_html.contains(r#"skeleton="hero.json""#));
        assert!(wc_html.contains(r#"atlas="hero.atlas""#));
        assert!(wc_html.contains(r#"animation="emotes/wave""#));
        assert!(wc_html.contains(r#"skin="skinA,skinB""#));
        assert!(wc_html.contains(r#"fit="scaleDown""#));
        assert!(wc_html.contains(r#"scale="1.5""#));
        assert!(wc_html.contains("\n    debug\n"));
        assert!(wc_html.contains("\n    clip\n"));
        assert!(wc_html.contains("\n    drag\n"));
        assert!(wc_html.contains("\n    interactive\n"));
        assert!(wc_html.contains("\n    auto-calculate-bounds\n"));
        assert!(wc_html.contains("background: transparent;"));
        assert!(wc_html.contains("raw-data=\""));
    }

    #[test]
    fn export_html_locks_version_to_4326_and_respects_export_all() {
        let dir = tempfile::tempdir().unwrap();
        let png_path = dir.path().join("demo.png");
        image::RgbaImage::from_pixel(32, 32, image::Rgba([255, 255, 255, 255]))
            .save(&png_path)
            .unwrap();

        // Source is Spine 3.8.75 JSON + 3.8 atlas; HTML export must upgrade & lock to 4.3.26!
        let atlas_path = dir.path().join("demo.atlas");
        std::fs::write(
            &atlas_path,
            "\ndemo.png\nsize: 32,32\nformat: RGBA8888\nfilter: Linear,Linear\nrepeat: none\n\
             body\n  rotate: false\n  xy: 0, 0\n  size: 16, 16\n  orig: 16, 16\n  offset: 0, 0\n  index: -1\n\
             hidden_part\n  rotate: false\n  xy: 16, 0\n  size: 16, 16\n  orig: 16, 16\n  offset: 0, 0\n  index: -1\n",
        )
        .unwrap();

        let json_path = dir.path().join("demo.json");
        let doc = serde_json::json!({
            "skeleton": { "spine": "3.8.75" },
            "bones": [{ "name": "root" }],
            "slots": [
                { "name": "body", "bone": "root", "attachment": "body" },
                { "name": "extra", "bone": "root", "attachment": "hidden_part" }
            ],
            "skins": [
                {
                    "name": "default",
                    "attachments": {
                        "body": { "body": { "width": 16, "height": 16 } },
                        "extra": { "hidden_part": { "width": 16, "height": 16, "export": false } }
                    }
                }
            ],
            "animations": {
                "idle": {}
            }
        });
        std::fs::write(&json_path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();

        let state = Mutex::new(GuiSession::default());

        // 1. Player export with exportAll = false -> skips hidden_part, locks to 4.3.26
        let out_player = dir.path().join("demo_player.html");
        let res = dispatch_command(
            &state,
            "export_html",
            serde_json::json!({
                "options": {
                    "input": json_path.to_str().unwrap(),
                    "atlas": atlas_path.to_str().unwrap(),
                    "outputPath": out_player.to_str().unwrap(),
                    "htmlType": "player",
                    "animation": "idle",
                    "skinMode": "single",
                    "skinName": "",
                    "showControls": true,
                    "debug": false,
                    "backgroundColor": "#000000",
                    "warnings": true,
                    "exportAll": false
                }
            }),
        )
        .expect("export_html player");
        assert_eq!(res["files"].as_array().unwrap().len(), 1);
        assert!(res["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w.as_str().unwrap_or("").contains("Export = false")));

        let html_text = std::fs::read_to_string(&out_player).unwrap();
        assert!(html_text.contains(SPINE_PLAYER_JS_CDN));
        let marker = r#""demo.json": "data:application/json;base64,"#;
        let start = html_text.find(marker).expect("embedded .json data URI") + marker.len();
        let end = html_text[start..].find('"').unwrap() + start;
        let json_bytes = base64::engine::general_purpose::STANDARD
            .decode(&html_text[start..end])
            .expect("decode embedded .json base64");
        let decoded: Value = serde_json::from_slice(&json_bytes)
            .expect("embedded .json must be valid Spine 4.3 JSON");
        assert_eq!(
            decoded["skeleton"]["spine"].as_str(),
            Some(HTML_EXPORT_SPINE_VERSION)
        );
        // hidden_part was pruned because exportAll = false
        assert!(decoded["skins"][0]["attachments"].get("extra").is_none());

        // 2. Web Components export with exportAll = true -> preserves hidden_part
        let out_wc = dir.path().join("demo_wc.html");
        let res_wc = dispatch_command(
            &state,
            "export_html",
            serde_json::json!({
                "options": {
                    "input": json_path.to_str().unwrap(),
                    "atlas": atlas_path.to_str().unwrap(),
                    "outputPath": out_wc.to_str().unwrap(),
                    "htmlType": "webcomponents",
                    "animation": "idle",
                    "skinMode": "current",
                    "debug": true,
                    "wcFit": "contain",
                    "wcClip": true,
                    "exportAll": true
                }
            }),
        )
        .expect("export_html webcomponents");
        assert_eq!(res_wc["files"].as_array().unwrap().len(), 1);
        let wc_text = std::fs::read_to_string(&out_wc).unwrap();
        assert!(wc_text.contains(SPINE_WEBCOMPONENTS_JS_CDN));
        assert!(wc_text.contains("<spine-skeleton"));
        assert!(wc_text.contains("clip"));
        assert!(wc_text.contains("debug"));
    }

    #[test]
    fn adapts_43_web_runtime_json_and_prunes_missing_atlas_regions() {
        let doc = serde_json::json!({
            "skeleton": { "spine": "4.3.26" },
            "bones": [{ "name": "root" }, { "name": "b1", "parent": "root" }],
            "slots": [
                { "name": "body", "bone": "root", "attachment": "body" },
                { "name": "cape", "bone": "b1", "attachment": "cape_att" }
            ],
            "constraints": [
                { "name": "ik1", "type": "ik", "bones": ["b1"], "target": "root", "uniform": true }
            ],
            "skins": [
                {
                    "name": "default",
                    "attachments": {
                        "body": { "body": { "width": 16, "height": 16 } },
                        "cape": {
                            "cape_att": {
                                "type": "mesh",
                                "path": "Hammerdon/cape-majmafia2",
                                "uvs": [0, 0, 1, 0, 1, 1],
                                "vertices": [0, 0, 10, 0, 10, 10],
                                "triangles": [0, 1, 2],
                                "hull": 3
                            }
                        }
                    }
                },
                {
                    "name": "alt",
                    "constraints": ["ik1"],
                    "attachments": {
                        "cape": {
                            "cape_linked": {
                                "type": "linkedmesh",
                                "path": "body",
                                "parent": "cape_att"
                            }
                        }
                    }
                }
            ],
            "animations": {
                "idle": {
                    "attachments": {
                        "default": {
                            "cape": {
                                "cape_att": {
                                    "deform": [{ "time": 0, "vertices": [1, 2] }]
                                }
                            }
                        }
                    }
                }
            }
        });
        let regions: HashSet<String> = ["body".to_owned()].into_iter().collect();
        let mut warnings = Vec::new();
        let adapted = adapt_json_for_spine_43_web_runtime(&doc, &regions, &mut warnings);

        // IK `uniform: true` -> `scaleY: "Uniform"`
        assert_eq!(adapted["constraints"][0]["scaleY"], "Uniform");
        assert!(adapted["constraints"][0].get("uniform").is_none());

        // `skin.constraints` split into typed `skin.ik`
        assert_eq!(adapted["skins"][1]["ik"], serde_json::json!(["ik1"]));
        assert!(adapted["skins"][1].get("constraints").is_none());

        // Missing region `Hammerdon/cape-majmafia2` and dependent linkedmesh pruned cleanly
        assert!(adapted["skins"][0]["attachments"].get("cape").is_none());
        assert!(adapted["skins"][1]["attachments"].get("cape").is_none());
        // Orphan deform timeline pruned cleanly so SkeletonJson@4.3 never throws
        assert!(adapted["animations"]["idle"].get("attachments").is_none());
        assert!(warnings
            .iter()
            .any(|w| w.contains("region was not found in atlas")));
    }

    #[test]
    fn export_html_works_on_real_fixtures_and_optional_repro_dir() {
        let dir = tempfile::tempdir().unwrap();
        let state = Mutex::new(GuiSession::default());

        let v38_dir =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("3.8.75 export data test");
        let v38_skel = v38_dir.join("spearton.skel");
        let v38_atlas = v38_dir.join("spearton.atlas");
        if v38_skel.is_file() && v38_atlas.is_file() {
            let out_p = dir.path().join("spearton_player.html");
            let res = dispatch_command(
                &state,
                "export_html",
                serde_json::json!({
                    "options": {
                        "input": v38_skel.to_str().unwrap(),
                        "atlas": v38_atlas.to_str().unwrap(),
                        "outputPath": out_p.to_str().unwrap(),
                        "htmlType": "player",
                        "warnings": true
                    }
                }),
            )
            .expect("export_html spearton player");
            assert_eq!(res["files"].as_array().unwrap().len(), 1);
            assert!(std::fs::read_to_string(&out_p)
                .unwrap()
                .contains("data:application/json;base64,"));
        }

        if let Ok(repro_dir) = std::env::var("SEDE_REPRO_HTML_DIR") {
            let rdir = std::path::PathBuf::from(&repro_dir);
            let skel = rdir.join("skeleton.skel");
            let atlas = rdir.join("skeleton.atlas");
            if skel.is_file() && atlas.is_file() {
                for (mode, fname) in [
                    ("player", "repro_rust_player.html"),
                    ("webcomponents", "repro_rust_wc.html"),
                ] {
                    let out = rdir.join(fname);
                    let res = dispatch_command(
                        &state,
                        "export_html",
                        serde_json::json!({
                            "options": {
                                "input": skel.to_str().unwrap(),
                                "atlas": atlas.to_str().unwrap(),
                                "outputPath": out.to_str().unwrap(),
                                "htmlType": mode,
                                "warnings": true
                            }
                        }),
                    )
                    .expect("export_html repro");
                    eprintln!("repro {mode} warnings: {:?}", res["warnings"]);
                }
            }
        }
    }
}
