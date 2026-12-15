//! Version-independent Spine Document Model.
//!
//! `SpineDocument` provides a standardized inspection and editing surface across
//! all supported Spine schema versions (`3.8.x`, `4.1.x`, `4.3.x`) while keeping
//! the underlying native JSON structure intact so version-specific fields
//! (such as 4.3 `physics` constraints, `inherit` modes, split axis timelines,
//! 4.1 skin bone/constraint lists, or custom metadata) are preserved losslessly.

use crate::codec_v41;
use crate::codec_v43::{self, SpineVersion};
use crate::pipeline;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Normalized skeleton header metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentSkeletonMeta {
    pub spine: Option<String>,
    pub hash: Option<String>,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub fps: f64,
    pub images: Option<String>,
    pub audio: Option<String>,
}

/// Version-independent normalized view of a bone in setup pose.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentBone {
    pub name: String,
    pub parent: Option<String>,
    pub length: f64,
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub shear_x: f64,
    pub shear_y: f64,
    /// Normalized inherit/transform mode (`"normal"`, `"onlyTranslation"`, `"noRotationOrReflection"`, `"noScale"`, `"noScaleOrReflection"`).
    pub inherit_mode: String,
    pub skin: bool,
    pub color: Option<String>,
}

/// Version-independent normalized view of a slot in draw order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentSlot {
    pub name: String,
    pub bone: String,
    pub color: String,
    pub dark: Option<String>,
    pub attachment: Option<String>,
    pub blend: String,
}

/// Version-independent normalized view of a single skin attachment entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentAttachment {
    pub skin: String,
    pub slot: String,
    pub key: String,
    pub actual_name: String,
    pub region_path: String,
    pub kind: String,
    pub weighted: bool,
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub color: Option<String>,
    pub vertex_count: usize,
    pub triangle_count: usize,
}

/// Version-independent normalized view of a skin (unifies 3.8 object maps and 4.x skin arrays).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentSkin {
    pub name: String,
    pub bones: Vec<String>,
    pub ik: Vec<String>,
    pub transform: Vec<String>,
    pub path: Vec<String>,
    pub physics: Vec<String>,
    pub attachments: Vec<DocumentAttachment>,
}

/// Version-independent normalized view of a constraint (unifies 3.8/4.1 split arrays and 4.3 unified `constraints`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentConstraint {
    pub kind: String,
    pub name: String,
    pub order: i64,
    pub skin: bool,
    pub bones: Vec<String>,
    pub target: Option<String>,
    pub fields: BTreeMap<String, Value>,
}

/// Version-independent normalized view of an event definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocumentEvent {
    pub name: String,
    pub int_value: i64,
    pub float_value: f64,
    pub string_value: String,
    pub audio: Option<String>,
    pub volume: f64,
    pub balance: f64,
}

/// Normalized bone transform edit payload.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoneTransformEdit {
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub scale_x: f32,
    pub scale_y: f32,
}

/// Normalized bone property edit payload.
#[derive(Debug, Clone, Default)]
pub struct BonePropertiesEdit<'a> {
    pub bone_name: &'a str,
    pub inherit_mode: Option<&'a str>,
    pub color: Option<&'a str>,
    pub clear_color: bool,
    pub parent: Option<&'a str>,
    pub clear_parent: bool,
    pub new_name: Option<&'a str>,
}

/// Normalized slot property edit payload.
#[derive(Debug, Clone, Default)]
pub struct SlotEdit<'a> {
    pub slot_name: &'a str,
    pub color: Option<[f32; 4]>,
    pub attachment: Option<Option<&'a str>>,
    pub blend: Option<&'a str>,
    pub bone: Option<&'a str>,
}

/// Normalized attachment property edit payload.
#[derive(Debug, Clone, Default)]
pub struct AttachmentPropertiesEdit<'a> {
    pub skin_name: &'a str,
    pub slot_name: &'a str,
    pub attachment_name: &'a str,
    pub path: Option<&'a str>,
    pub clear_path: bool,
    pub color: Option<&'a str>,
    pub clear_color: bool,
    pub export: Option<bool>,
    pub new_name: Option<&'a str>,
}

/// A version-independent Spine document backed by the asset's native JSON representation.
#[derive(Debug, Clone, PartialEq)]
pub struct SpineDocument {
    version: SpineVersion,
    raw_version: Option<String>,
    root: Value,
}

impl SpineDocument {
    /// Wrap a native JSON value, detecting the Spine version automatically if not specified.
    pub fn from_json(root: Value) -> Self {
        let (version, raw_version) = codec_v43::detect_json_version(&root);
        Self {
            version,
            raw_version,
            root,
        }
    }

    /// Construct a `SpineDocument` with an explicit version and optional raw version string.
    pub fn new(version: SpineVersion, raw_version: Option<String>, root: Value) -> Self {
        let resolved_raw = raw_version.or_else(|| {
            root.get("skeleton")
                .and_then(|s| s.get("spine"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        });
        Self {
            version,
            raw_version: resolved_raw,
            root,
        }
    }

    /// Parse a Spine JSON string into a `SpineDocument`.
    pub fn parse_json_str(json: &str) -> Result<Self, String> {
        let trimmed = json.strip_prefix('\u{feff}').unwrap_or(json);
        let root: Value =
            serde_json::from_str(trimmed).map_err(|e| format!("Invalid Spine JSON: {e}"))?;
        Ok(Self::from_json(root))
    }

    /// Parse a Spine 4.3 binary `.skel` byte slice into a `SpineDocument`.
    pub fn from_skel_43_bytes(bytes: &[u8]) -> Result<Self, String> {
        let root = codec_v43::read_skel_43_to_json(bytes).map_err(|e| e.to_string())?;
        Ok(Self::from_json(root))
    }

    pub fn version(&self) -> SpineVersion {
        self.version
    }

    pub fn raw_version(&self) -> Option<&str> {
        self.raw_version.as_deref()
    }

    pub fn effective_version_str(&self) -> &str {
        self.raw_version
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.version.export_str())
    }

    pub fn as_value(&self) -> &Value {
        &self.root
    }

    pub fn as_value_mut(&mut self) -> &mut Value {
        &mut self.root
    }

    pub fn into_value(self) -> Value {
        self.root
    }

    /// Set the `skeleton.spine` tag in place.
    pub fn set_version_tag(&mut self, version_str: &str) {
        if let Some(root) = self.root.as_object_mut() {
            let skel = root
                .entry("skeleton".to_owned())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(obj) = skel.as_object_mut() {
                obj.insert(
                    "spine".to_owned(),
                    Value::String(version_str.trim().to_owned()),
                );
            }
        }
        self.raw_version = Some(version_str.trim().to_owned());
    }

    /// Convert this document to another Spine version, preserving native fields when the target matches.
    pub fn convert_to(
        &self,
        target_version: SpineVersion,
        target_version_str: Option<&str>,
    ) -> Self {
        let ver_str = target_version_str
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| target_version.export_str());

        if self.version == target_version {
            let mut cloned = self.clone();
            if target_version_str.is_some() {
                cloned.set_version_tag(ver_str);
            }
            return cloned;
        }

        let converted = match (self.version, target_version) {
            (SpineVersion::V43, SpineVersion::V38) => {
                let mut doc = codec_v43::convert_43_to_38(&self.root);
                set_spine_version_in_value(&mut doc, ver_str);
                doc
            }
            (SpineVersion::V43, SpineVersion::V41) => {
                codec_v41::convert_43_to_41(&self.root, ver_str)
            }
            (SpineVersion::V41, SpineVersion::V38) => {
                let mut doc = codec_v41::convert_41_to_38(&self.root);
                set_spine_version_in_value(&mut doc, ver_str);
                doc
            }
            (SpineVersion::V41, SpineVersion::V43) => {
                codec_v41::convert_41_to_43(&self.root, ver_str)
            }
            (SpineVersion::V38, SpineVersion::V41) => {
                codec_v41::convert_38_to_41(&self.root, ver_str)
            }
            (SpineVersion::V38, SpineVersion::V43) => {
                codec_v43::convert_38_to_43(&self.root, None, ver_str)
            }
            _ => self.root.clone(),
        };

        Self::new(target_version, Some(ver_str.to_owned()), converted)
    }

    // ── Standardized Inspection API ──────────────────────────────────────────

    pub fn skeleton_meta(&self) -> DocumentSkeletonMeta {
        let skel = self.root.get("skeleton").and_then(Value::as_object);
        DocumentSkeletonMeta {
            spine: skel
                .and_then(|s| s.get("spine"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            hash: skel
                .and_then(|s| s.get("hash"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            x: skel
                .and_then(|s| s.get("x"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            y: skel
                .and_then(|s| s.get("y"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            width: skel
                .and_then(|s| s.get("width"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            height: skel
                .and_then(|s| s.get("height"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0),
            fps: skel
                .and_then(|s| s.get("fps"))
                .and_then(Value::as_f64)
                .unwrap_or(30.0),
            images: skel
                .and_then(|s| s.get("images"))
                .and_then(Value::as_str)
                .map(str::to_owned),
            audio: skel
                .and_then(|s| s.get("audio"))
                .and_then(Value::as_str)
                .map(str::to_owned),
        }
    }

    pub fn bones(&self) -> Vec<DocumentBone> {
        let Some(items) = self.root.get("bones").and_then(Value::as_array) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let Some(name) = obj.get("name").and_then(Value::as_str) else {
                continue;
            };
            let inherit_mode = match self.version {
                SpineVersion::V43 => obj.get("inherit").or_else(|| obj.get("transform")),
                SpineVersion::V38 | SpineVersion::V41 => {
                    obj.get("transform").or_else(|| obj.get("inherit"))
                }
            }
            .and_then(Value::as_str)
            .unwrap_or("normal")
            .to_owned();
            out.push(DocumentBone {
                name: name.to_owned(),
                parent: obj
                    .get("parent")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                length: obj.get("length").and_then(Value::as_f64).unwrap_or(0.0),
                x: obj.get("x").and_then(Value::as_f64).unwrap_or(0.0),
                y: obj.get("y").and_then(Value::as_f64).unwrap_or(0.0),
                rotation: obj.get("rotation").and_then(Value::as_f64).unwrap_or(0.0),
                scale_x: obj.get("scaleX").and_then(Value::as_f64).unwrap_or(1.0),
                scale_y: obj.get("scaleY").and_then(Value::as_f64).unwrap_or(1.0),
                shear_x: obj.get("shearX").and_then(Value::as_f64).unwrap_or(0.0),
                shear_y: obj.get("shearY").and_then(Value::as_f64).unwrap_or(0.0),
                inherit_mode,
                skin: obj.get("skin").and_then(Value::as_bool).unwrap_or(false),
                color: obj
                    .get("color")
                    .and_then(Value::as_str)
                    .map(str::to_ascii_lowercase),
            });
        }
        out
    }

    pub fn slots(&self) -> Vec<DocumentSlot> {
        let Some(items) = self.root.get("slots").and_then(Value::as_array) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let Some(name) = obj.get("name").and_then(Value::as_str) else {
                continue;
            };
            out.push(DocumentSlot {
                name: name.to_owned(),
                bone: obj
                    .get("bone")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                color: normalize_slot_color_hex(obj.get("color").and_then(Value::as_str)),
                dark: obj
                    .get("dark")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase()),
                attachment: obj
                    .get("attachment")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                blend: obj
                    .get("blend")
                    .and_then(Value::as_str)
                    .unwrap_or("normal")
                    .to_owned(),
            });
        }
        out
    }

    pub fn skins(&self) -> Vec<DocumentSkin> {
        let Some(skins_val) = self.root.get("skins") else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Some(arr) = skins_val.as_array() {
            for skin in arr {
                let Some(obj) = skin.as_object() else {
                    continue;
                };
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("default")
                    .to_owned();
                let mut attachments = Vec::new();
                if let Some(atts_map) = obj.get("attachments").and_then(Value::as_object) {
                    collect_skin_attachments(&name, atts_map, &mut attachments);
                }
                out.push(DocumentSkin {
                    name,
                    bones: read_string_vec(obj.get("bones")),
                    ik: read_string_vec(obj.get("ik")),
                    transform: read_string_vec(obj.get("transform")),
                    path: read_string_vec(obj.get("path")),
                    physics: read_string_vec(obj.get("physics")),
                    attachments,
                });
            }
        } else if let Some(map) = skins_val.as_object() {
            for (name, slots_val) in map {
                let mut attachments = Vec::new();
                if let Some(atts_map) = slots_val.as_object() {
                    collect_skin_attachments(name, atts_map, &mut attachments);
                }
                out.push(DocumentSkin {
                    name: name.clone(),
                    bones: Vec::new(),
                    ik: Vec::new(),
                    transform: Vec::new(),
                    path: Vec::new(),
                    physics: Vec::new(),
                    attachments,
                });
            }
        }
        out
    }

    pub fn constraints(&self) -> Vec<DocumentConstraint> {
        let mut out = Vec::new();
        if let Some(unified) = self.root.get("constraints").and_then(Value::as_array) {
            for (idx, item) in unified.iter().enumerate() {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let Some(name) = obj.get("name").and_then(Value::as_str) else {
                    continue;
                };
                let kind = obj
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("ik")
                    .to_owned();
                out.push(build_document_constraint(&kind, name, idx as i64, obj));
            }
        }
        for kind in ["ik", "transform", "path", "physics"] {
            if let Some(items) = self.root.get(kind).and_then(Value::as_array) {
                for (idx, item) in items.iter().enumerate() {
                    let Some(obj) = item.as_object() else {
                        continue;
                    };
                    let Some(name) = obj.get("name").and_then(Value::as_str) else {
                        continue;
                    };
                    out.push(build_document_constraint(kind, name, idx as i64, obj));
                }
            }
        }
        out
    }

    pub fn events(&self) -> Vec<DocumentEvent> {
        let Some(events_map) = self.root.get("events").and_then(Value::as_object) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(events_map.len());
        for (name, val) in events_map {
            let obj = val.as_object();
            out.push(DocumentEvent {
                name: name.clone(),
                int_value: obj
                    .and_then(|o| o.get("int"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
                float_value: obj
                    .and_then(|o| o.get("float"))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                string_value: obj
                    .and_then(|o| o.get("string"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                audio: obj
                    .and_then(|o| o.get("audio"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                volume: obj
                    .and_then(|o| o.get("volume"))
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0),
                balance: obj
                    .and_then(|o| o.get("balance"))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
            });
        }
        out
    }

    pub fn animation_names(&self) -> Vec<String> {
        self.root
            .get("animations")
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub fn bone_colors(&self) -> HashMap<String, String> {
        pipeline::extract_json_bone_colors(&self.root)
    }

    pub fn bone_inherit_modes(&self) -> HashMap<String, String> {
        pipeline::read_bone_transforms_for_version(self.version, &self.root)
    }

    // ── Standardized Version-Independent Editing API ─────────────────────────

    /// Set a single numeric setup-pose property on a bone (`x`, `y`, `rotation`, `length`, `scale_x`/`scaleX`, `scale_y`/`scaleY`, `shear_x`/`shearX`, `shear_y`/`shearY`).
    pub fn set_bone_number(
        &mut self,
        bone_name: &str,
        property: &str,
        value: f32,
    ) -> Result<(), String> {
        if !value.is_finite() {
            return Err("Bone property value must be finite.".to_owned());
        }
        let key = match property {
            "length" => "length",
            "x" => "x",
            "y" => "y",
            "rotation" => "rotation",
            "scale_x" | "scaleX" => "scaleX",
            "scale_y" | "scaleY" => "scaleY",
            "shear_x" | "shearX" => "shearX",
            "shear_y" | "shearY" => "shearY",
            other => return Err(format!("Unsupported bone numeric property `{other}`.")),
        };
        let bones = self
            .root
            .get_mut("bones")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| "Document has no `bones` array.".to_owned())?;
        let target = bones
            .iter_mut()
            .find(|b| b.get("name").and_then(Value::as_str) == Some(bone_name))
            .ok_or_else(|| format!("Bone `{bone_name}` not found."))?;
        let obj = target
            .as_object_mut()
            .ok_or_else(|| format!("Bone `{bone_name}` entry is not a JSON object."))?;
        let rounded = ((f64::from(value)) * 10000.0).round() / 10000.0;
        let is_default = if matches!(key, "scaleX" | "scaleY") {
            (rounded - 1.0).abs() < 1e-6
        } else {
            rounded.abs() < 1e-6
        };
        if is_default {
            obj.remove(key);
        } else {
            obj.insert(key.to_owned(), json!(rounded));
        }
        Ok(())
    }

    /// Set bone setup-pose transform (`x`, `y`, `rotation`, `scale_x`, `scale_y`).
    pub fn set_bone_transform(
        &mut self,
        bone_name: &str,
        edit: BoneTransformEdit,
    ) -> Result<(), String> {
        self.set_bone_number(bone_name, "x", edit.x)?;
        self.set_bone_number(bone_name, "y", edit.y)?;
        self.set_bone_number(bone_name, "rotation", edit.rotation)?;
        self.set_bone_number(bone_name, "scaleX", edit.scale_x)?;
        self.set_bone_number(bone_name, "scaleY", edit.scale_y)?;
        Ok(())
    }

    /// Update bone properties (inherit/transform mode, color, parent, rename) using the native rules of this document's Spine version.
    pub fn set_bone_properties(&mut self, edit: BonePropertiesEdit<'_>) -> Result<(), String> {
        match self.version {
            SpineVersion::V38 => pipeline::v38::set_bone_properties(
                &mut self.root,
                edit.bone_name,
                edit.inherit_mode,
                edit.color,
                edit.clear_color,
                edit.parent,
                edit.clear_parent,
                edit.new_name,
            ),
            SpineVersion::V41 => pipeline::v41::set_bone_properties(
                &mut self.root,
                edit.bone_name,
                edit.inherit_mode,
                edit.color,
                edit.clear_color,
                edit.parent,
                edit.clear_parent,
                edit.new_name,
            ),
            SpineVersion::V43 => pipeline::v43::set_bone_properties(
                &mut self.root,
                edit.bone_name,
                edit.inherit_mode,
                edit.color,
                edit.clear_color,
                edit.parent,
                edit.clear_parent,
                edit.new_name,
            ),
        }
    }

    /// Rename a bone across hierarchy, slots, constraints (including 4.3 `constraints` & 4.1 `skins[].bones`), and animations.
    pub fn rename_bone(&mut self, old_name: &str, new_name: &str) -> Result<(), String> {
        match self.version {
            SpineVersion::V38 => pipeline::v38::rename_bone(&mut self.root, old_name, new_name),
            SpineVersion::V41 => pipeline::v41::rename_bone(&mut self.root, old_name, new_name),
            SpineVersion::V43 => pipeline::v43::rename_bone(&mut self.root, old_name, new_name),
        }
    }

    /// Delete a bone and safely cascade across slots, weighted attachments, constraints, skins, and animations.
    pub fn delete_bone(&mut self, name: &str) -> Result<(), String> {
        match self.version {
            SpineVersion::V38 => pipeline::v38::delete_bone(&mut self.root, name),
            SpineVersion::V41 => pipeline::v41::delete_bone(&mut self.root, name),
            SpineVersion::V43 => pipeline::v43::delete_bone(&mut self.root, name),
        }
    }

    /// Update slot properties (color, active setup attachment, blend mode, parent bone).
    pub fn set_slot_properties(&mut self, edit: SlotEdit<'_>) -> Result<(), String> {
        if let Some(bone_name) = edit.bone {
            let exists = self
                .root
                .get("bones")
                .and_then(Value::as_array)
                .is_some_and(|bones| {
                    bones
                        .iter()
                        .any(|b| b.get("name").and_then(Value::as_str) == Some(bone_name))
                });
            if !exists {
                return Err(format!("Parent bone `{bone_name}` not found."));
            }
        }
        let slots = self
            .root
            .get_mut("slots")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| "Document has no `slots` array.".to_owned())?;
        let slot = slots
            .iter_mut()
            .find(|s| s.get("name").and_then(Value::as_str) == Some(edit.slot_name))
            .ok_or_else(|| format!("Slot `{}` not found.", edit.slot_name))?;
        let obj = slot
            .as_object_mut()
            .ok_or_else(|| format!("Slot `{}` is not a JSON object.", edit.slot_name))?;

        if let Some([r, g, b, a]) = edit.color {
            if ![r, g, b, a].into_iter().all(f32::is_finite) {
                return Err("Slot color values must be finite.".to_owned());
            }
            let hex = format!(
                "{:02x}{:02x}{:02x}{:02x}",
                (r.clamp(0.0, 1.0) * 255.0).round() as u8,
                (g.clamp(0.0, 1.0) * 255.0).round() as u8,
                (b.clamp(0.0, 1.0) * 255.0).round() as u8,
                (a.clamp(0.0, 1.0) * 255.0).round() as u8
            );
            if hex == "ffffffff" {
                obj.remove("color");
            } else {
                obj.insert("color".to_owned(), Value::String(hex));
            }
        }

        if let Some(att_opt) = edit.attachment {
            match att_opt.map(str::trim).filter(|s| !s.is_empty()) {
                Some(name) => {
                    obj.insert("attachment".to_owned(), Value::String(name.to_owned()));
                }
                None => {
                    obj.remove("attachment");
                }
            }
        }

        if let Some(blend) = edit.blend {
            let trimmed = blend.trim();
            if !matches!(trimmed, "normal" | "additive" | "multiply" | "screen") {
                return Err(format!("Unsupported slot blend mode `{trimmed}`."));
            }
            if trimmed == "normal" {
                obj.remove("blend");
            } else {
                obj.insert("blend".to_owned(), Value::String(trimmed.to_owned()));
            }
        }

        if let Some(bone_name) = edit.bone {
            obj.insert("bone".to_owned(), Value::String(bone_name.to_owned()));
        }

        Ok(())
    }

    /// Reorder setup draw order (`slots` array) by an explicit list of slot names.
    pub fn reorder_draw_order(&mut self, slot_order: &[String]) -> Result<(), String> {
        let slots = self
            .root
            .get_mut("slots")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| "Document has no `slots` array.".to_owned())?;
        if slots.len() != slot_order.len() {
            return Err(format!(
                "Draw order length mismatch: expected {}, got {}.",
                slots.len(),
                slot_order.len()
            ));
        }
        let mut by_name: HashMap<String, Value> = HashMap::with_capacity(slots.len());
        for s in slots.drain(..) {
            let name = s
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| "Slot entry missing `name`.".to_owned())?
                .to_owned();
            by_name.insert(name, s);
        }
        let mut next = Vec::with_capacity(slot_order.len());
        for name in slot_order {
            let entry = by_name
                .remove(name)
                .ok_or_else(|| format!("Slot `{name}` not found or duplicated in draw order."))?;
            next.push(entry);
        }
        *slots = next;
        Ok(())
    }

    /// Update a constraint property across both 3.8/4.1 split arrays and 4.3 unified `constraints`.
    pub fn set_constraint_property(
        &mut self,
        kind: &str,
        name: &str,
        property: &str,
        value: Value,
    ) -> Result<(), String> {
        if self.version == SpineVersion::V43 {
            if let Some(unified) = self
                .root
                .get_mut("constraints")
                .and_then(Value::as_array_mut)
            {
                if let Some(item) = unified.iter_mut().find(|c| {
                    c.get("name").and_then(Value::as_str) == Some(name)
                        && c.get("type").and_then(Value::as_str).unwrap_or("ik") == kind
                }) {
                    let obj = item
                        .as_object_mut()
                        .ok_or_else(|| format!("Constraint `{name}` is not a JSON object."))?;
                    // Map legacy "target" -> "source" for 4.3 transform constraints, "slot" for path constraints
                    let native_key = match (kind, property) {
                        ("transform", "target") => "source",
                        ("path", "target") => "slot",
                        _ => property,
                    };
                    obj.insert(native_key.to_owned(), value);
                    return Ok(());
                }
            }
        }

        let items = self
            .root
            .get_mut(kind)
            .and_then(Value::as_array_mut)
            .ok_or_else(|| format!("Constraint list `{kind}` not found."))?;
        let item = items
            .iter_mut()
            .find(|c| c.get("name").and_then(Value::as_str) == Some(name))
            .ok_or_else(|| format!("Constraint `{kind}:{name}` not found."))?;
        let obj = item
            .as_object_mut()
            .ok_or_else(|| format!("Constraint `{kind}:{name}` is not a JSON object."))?;
        let native_key = match (kind, property) {
            ("transform", "source") => "target",
            ("path", "slot") => "target",
            _ => property,
        };
        obj.insert(native_key.to_owned(), value);
        Ok(())
    }

    /// Update attachment properties and optional rename, dispatching version-specific deform timelines.
    pub fn set_attachment_properties(
        &mut self,
        edit: AttachmentPropertiesEdit<'_>,
    ) -> Result<(), String> {
        match self.version {
            SpineVersion::V38 => pipeline::set_attachment_properties_shared(
                &mut self.root,
                edit.skin_name,
                edit.slot_name,
                edit.attachment_name,
                edit.path,
                edit.clear_path,
                edit.color,
                edit.clear_color,
                edit.export,
                edit.new_name,
                pipeline::v38::rename_deform_timelines,
            ),
            SpineVersion::V41 => pipeline::set_attachment_properties_shared(
                &mut self.root,
                edit.skin_name,
                edit.slot_name,
                edit.attachment_name,
                edit.path,
                edit.clear_path,
                edit.color,
                edit.clear_color,
                edit.export,
                edit.new_name,
                pipeline::v41::rename_deform_timelines,
            ),
            SpineVersion::V43 => pipeline::set_attachment_properties_shared(
                &mut self.root,
                edit.skin_name,
                edit.slot_name,
                edit.attachment_name,
                edit.path,
                edit.clear_path,
                edit.color,
                edit.clear_color,
                edit.export,
                edit.new_name,
                pipeline::v43::rename_deform_timelines,
            ),
        }
    }

    /// Rename an attachment across skins, slots, linked meshes, and version-specific timelines.
    pub fn rename_attachment(
        &mut self,
        skin_name: &str,
        slot_name: &str,
        old_name: &str,
        new_name: &str,
    ) -> Result<(), String> {
        match self.version {
            SpineVersion::V38 => pipeline::rename_attachment_shared(
                &mut self.root,
                skin_name,
                slot_name,
                old_name,
                new_name,
                pipeline::v38::rename_deform_timelines,
            ),
            SpineVersion::V41 => pipeline::rename_attachment_shared(
                &mut self.root,
                skin_name,
                slot_name,
                old_name,
                new_name,
                pipeline::v41::rename_deform_timelines,
            ),
            SpineVersion::V43 => pipeline::rename_attachment_shared(
                &mut self.root,
                skin_name,
                slot_name,
                old_name,
                new_name,
                pipeline::v43::rename_deform_timelines,
            ),
        }
    }

    /// Delete an attachment and prune its references/timelines safely.
    pub fn delete_attachment(
        &mut self,
        skin_name: &str,
        slot_name: &str,
        attachment_name: &str,
    ) -> Result<(), String> {
        match self.version {
            SpineVersion::V38 => pipeline::delete_attachment_shared(
                &mut self.root,
                skin_name,
                slot_name,
                attachment_name,
                pipeline::v38::prune_deform_timelines_for_attachment,
            ),
            SpineVersion::V41 => pipeline::delete_attachment_shared(
                &mut self.root,
                skin_name,
                slot_name,
                attachment_name,
                pipeline::v41::prune_deform_timelines_for_attachment,
            ),
            SpineVersion::V43 => pipeline::delete_attachment_shared(
                &mut self.root,
                skin_name,
                slot_name,
                attachment_name,
                pipeline::v43::prune_deform_timelines_for_attachment,
            ),
        }
    }

    /// Duplicate an attachment while keeping its original atlas region path.
    pub fn duplicate_attachment(
        &mut self,
        skin_name: &str,
        slot_name: &str,
        attachment_name: &str,
    ) -> Result<String, String> {
        pipeline::duplicate_attachment_shared(&mut self.root, skin_name, slot_name, attachment_name)
    }

    /// Upsert a slot attachment keyframe in the specified animation at `time`.
    pub fn set_slot_attachment_keyframe(
        &mut self,
        animation: &str,
        slot_name: &str,
        time: f32,
        attachment: Option<&str>,
    ) -> Result<(), String> {
        if !time.is_finite() || time < 0.0 {
            return Err("Keyframe time must be finite and >= 0.".to_owned());
        }
        let t = ((f64::from(time)) * 10000.0).round() / 10000.0;
        let root = self
            .root
            .as_object_mut()
            .ok_or_else(|| "Document root is not a JSON object.".to_owned())?;
        let animations = root
            .entry("animations".to_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| "`animations` field is not a JSON object.".to_owned())?;
        let anim_obj = animations
            .entry(animation.to_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| format!("Animation `{animation}` is not a JSON object."))?;
        let slots_map = anim_obj
            .entry("slots".to_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| "Animation `slots` field is not a JSON object.".to_owned())?;
        let slot_map = slots_map
            .entry(slot_name.to_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| format!("Slot timeline `{slot_name}` is not a JSON object."))?;
        let frames = slot_map
            .entry("attachment".to_owned())
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(|| "Slot `attachment` timeline is not a JSON array.".to_owned())?;

        let mut frame = Map::new();
        if t.abs() > 1e-6 {
            frame.insert("time".to_owned(), json!(t));
        }
        if let Some(att_name) = attachment.map(str::trim).filter(|s| !s.is_empty()) {
            frame.insert("name".to_owned(), Value::String(att_name.to_owned()));
        } else if self.version == SpineVersion::V38 {
            frame.insert("name".to_owned(), Value::Null);
        }

        if let Some(existing) = frames.iter_mut().find(|f| {
            let ft = f.get("time").and_then(Value::as_f64).unwrap_or(0.0);
            (ft - t).abs() < 1e-4
        }) {
            *existing = Value::Object(frame);
        } else {
            frames.push(Value::Object(frame));
            frames.sort_by(|a, b| {
                let ta = a.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                let tb = b.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                ta.total_cmp(&tb)
            });
        }
        Ok(())
    }

    /// Create an empty animation.
    pub fn create_animation(&mut self, name: &str) -> Result<(), String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("Animation name must not be empty.".to_owned());
        }
        let root = self
            .root
            .as_object_mut()
            .ok_or_else(|| "Document root is not a JSON object.".to_owned())?;
        let anims = root
            .entry("animations".to_owned())
            .or_insert_with(|| json!({}))
            .as_object_mut()
            .ok_or_else(|| "`animations` field is not a JSON object.".to_owned())?;
        if anims.contains_key(trimmed) {
            return Err(format!("Animation `{trimmed}` already exists."));
        }
        anims.insert(trimmed.to_owned(), json!({}));
        Ok(())
    }

    /// Rename an animation.
    pub fn rename_animation(&mut self, old_name: &str, new_name: &str) -> Result<(), String> {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return Err("Animation name must not be empty.".to_owned());
        }
        if trimmed == old_name {
            return Ok(());
        }
        let anims = self
            .root
            .get_mut("animations")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| "Document has no `animations` map.".to_owned())?;
        if anims.contains_key(trimmed) {
            return Err(format!("Animation `{trimmed}` already exists."));
        }
        let entry = anims
            .remove(old_name)
            .ok_or_else(|| format!("Animation `{old_name}` not found."))?;
        anims.insert(trimmed.to_owned(), entry);
        Ok(())
    }

    /// Delete an animation.
    pub fn delete_animation(&mut self, name: &str) -> Result<(), String> {
        let anims = self
            .root
            .get_mut("animations")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| "Document has no `animations` map.".to_owned())?;
        if anims.remove(name).is_none() {
            return Err(format!("Animation `{name}` not found."));
        }
        Ok(())
    }

    /// Scale setup-pose bone positions & lengths uniformly while preserving version-specific keys.
    pub fn scale_skeleton(&mut self, factor: f32) -> Result<(), String> {
        if !factor.is_finite() || factor <= 0.0 {
            return Err("Scale factor must be finite and > 0.".to_owned());
        }
        let f = f64::from(factor);
        if let Some(skel) = self.root.get_mut("skeleton").and_then(Value::as_object_mut) {
            for key in ["x", "y", "width", "height"] {
                if let Some(val) = skel.get(key).and_then(Value::as_f64) {
                    skel.insert(
                        key.to_owned(),
                        json!(((val * f) * 10000.0).round() / 10000.0),
                    );
                }
            }
        }
        let bones = self
            .root
            .get_mut("bones")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| "Document has no `bones` array.".to_owned())?;
        for bone in bones {
            let Some(obj) = bone.as_object_mut() else {
                continue;
            };
            for key in ["length", "x", "y"] {
                if let Some(val) = obj.get(key).and_then(Value::as_f64) {
                    obj.insert(
                        key.to_owned(),
                        json!(((val * f) * 10000.0).round() / 10000.0),
                    );
                }
            }
        }
        Ok(())
    }

    /// Validate structural integrity (acyclic bone hierarchy, valid slot->bone refs, valid constraint bone refs).
    pub fn validate_structure(&self) -> Result<(), Vec<String>> {
        let mut errors = Vec::new();
        let bones = self.bones();
        if bones.is_empty() {
            errors.push("Skeleton must contain at least one bone.".to_owned());
        }
        let mut bone_names = HashSet::with_capacity(bones.len());
        let mut parent_map = HashMap::with_capacity(bones.len());
        for bone in &bones {
            if !bone_names.insert(bone.name.as_str()) {
                errors.push(format!("Duplicate bone name `{}`.", bone.name));
            }
            if let Some(parent) = bone.parent.as_deref() {
                parent_map.insert(bone.name.as_str(), parent);
            }
        }
        for bone in &bones {
            if let Some(parent) = bone.parent.as_deref() {
                if !bone_names.contains(parent) {
                    errors.push(format!(
                        "Bone `{}` references missing parent `{parent}`.",
                        bone.name
                    ));
                    continue;
                }
                // Cycle check
                let mut visited = HashSet::new();
                let mut cursor = Some(bone.name.as_str());
                while let Some(cur) = cursor {
                    if !visited.insert(cur) {
                        errors.push(format!(
                            "Cycle detected in bone hierarchy at `{}`.",
                            bone.name
                        ));
                        break;
                    }
                    cursor = parent_map.get(cur).copied();
                }
            }
        }

        let mut slot_names = HashSet::new();
        for slot in self.slots() {
            if !slot_names.insert(slot.name.clone()) {
                errors.push(format!("Duplicate slot name `{}`.", slot.name));
            }
            if !bone_names.contains(slot.bone.as_str()) {
                errors.push(format!(
                    "Slot `{}` references missing bone `{}`.",
                    slot.name, slot.bone
                ));
            }
        }

        for constraint in self.constraints() {
            for b in &constraint.bones {
                if !bone_names.contains(b.as_str()) {
                    errors.push(format!(
                        "Constraint `{}:{}` references missing bone `{b}`.",
                        constraint.kind, constraint.name
                    ));
                }
            }
            if let Some(target) = constraint.target.as_deref() {
                let valid = if constraint.kind == "path" {
                    slot_names.contains(target)
                } else {
                    bone_names.contains(target)
                };
                if !valid {
                    errors.push(format!(
                        "Constraint `{}:{}` references missing target `{target}`.",
                        constraint.kind, constraint.name
                    ));
                }
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

fn set_spine_version_in_value(doc: &mut Value, ver_str: &str) {
    if let Some(root) = doc.as_object_mut() {
        let skel = root
            .entry("skeleton".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(obj) = skel.as_object_mut() {
            obj.insert("spine".to_owned(), Value::String(ver_str.to_owned()));
        }
    }
}

fn normalize_slot_color_hex(hex: Option<&str>) -> String {
    let Some(raw) = hex.map(str::trim) else {
        return "ffffffff".to_owned();
    };
    let lower = raw.to_ascii_lowercase();
    match lower.len() {
        8 => lower,
        6 => format!("{lower}ff"),
        _ => "ffffffff".to_owned(),
    }
}

fn read_string_vec(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn collect_skin_attachments(
    skin_name: &str,
    atts_map: &Map<String, Value>,
    out: &mut Vec<DocumentAttachment>,
) {
    for (slot_name, slot_val) in atts_map {
        let Some(slot_map) = slot_val.as_object() else {
            continue;
        };
        for (att_key, att_val) in slot_map {
            let Some(obj) = att_val.as_object() else {
                continue;
            };
            let kind = obj
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or(if obj.contains_key("triangles") {
                    "mesh"
                } else {
                    "region"
                })
                .to_owned();
            let weighted = pipeline::is_weighted_vertices_for_obj(obj);
            let vertex_count = if kind == "mesh" {
                obj.get("uvs")
                    .and_then(Value::as_array)
                    .map_or(0, |u| u.len() / 2)
            } else {
                obj.get("vertexCount")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                    .unwrap_or_else(|| {
                        obj.get("vertices")
                            .and_then(Value::as_array)
                            .map_or(0, |v| v.len() / 2)
                    })
            };
            let triangle_count = obj
                .get("triangles")
                .and_then(Value::as_array)
                .map_or(0, |t| t.len() / 3);
            out.push(DocumentAttachment {
                skin: skin_name.to_owned(),
                slot: slot_name.clone(),
                key: att_key.clone(),
                actual_name: pipeline::effective_attachment_name(att_key, obj),
                region_path: pipeline::effective_region_name(att_key, obj),
                kind,
                weighted,
                x: obj.get("x").and_then(Value::as_f64).unwrap_or(0.0),
                y: obj.get("y").and_then(Value::as_f64).unwrap_or(0.0),
                rotation: obj.get("rotation").and_then(Value::as_f64).unwrap_or(0.0),
                scale_x: obj.get("scaleX").and_then(Value::as_f64).unwrap_or(1.0),
                scale_y: obj.get("scaleY").and_then(Value::as_f64).unwrap_or(1.0),
                width: obj.get("width").and_then(Value::as_f64),
                height: obj.get("height").and_then(Value::as_f64),
                color: obj
                    .get("color")
                    .and_then(Value::as_str)
                    .map(str::to_ascii_lowercase),
                vertex_count,
                triangle_count,
            });
        }
    }
}

fn build_document_constraint(
    kind: &str,
    name: &str,
    fallback_order: i64,
    obj: &Map<String, Value>,
) -> DocumentConstraint {
    let mut bones = read_string_vec(obj.get("bones"));
    if bones.is_empty() {
        if let Some(bone) = obj.get("bone").and_then(Value::as_str) {
            bones.push(bone.to_owned());
        }
    }
    let target = match kind {
        "transform" => obj.get("source").or_else(|| obj.get("target")),
        "path" => obj.get("slot").or_else(|| obj.get("target")),
        _ => obj.get("target"),
    }
    .and_then(Value::as_str)
    .map(str::to_owned);

    let mut fields = BTreeMap::new();
    for (k, v) in obj {
        if matches!(
            k.as_str(),
            "name" | "type" | "order" | "skin" | "bones" | "bone" | "target" | "source" | "slot"
        ) {
            continue;
        }
        fields.insert(k.clone(), v.clone());
    }

    DocumentConstraint {
        kind: kind.to_owned(),
        name: name.to_owned(),
        order: obj
            .get("order")
            .and_then(Value::as_i64)
            .unwrap_or(fallback_order),
        skin: obj.get("skin").and_then(Value::as_bool).unwrap_or(false),
        bones,
        target,
        fields,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn standardized_edits_preserve_version_specific_schema_features() {
        // 4.3 document with `inherit`, unified `constraints` including `physics`, and custom metadata
        let mut doc43 = SpineDocument::from_json(json!({
            "skeleton": { "spine": "4.3.26", "width": 100, "height": 200 },
            "bones": [
                { "name": "root" },
                { "name": "arm", "parent": "root", "length": 40, "x": 10, "y": 5, "inherit": "normal" },
                { "name": "target_b", "parent": "root", "x": 50, "y": 0 }
            ],
            "slots": [
                { "name": "arm_slot", "bone": "arm", "attachment": "arm_img" },
                { "name": "body_slot", "bone": "root", "attachment": "body_img" }
            ],
            "constraints": [
                { "type": "ik", "name": "arm_ik", "order": 0, "bones": ["arm"], "target": "target_b", "mix": 0.8 },
                { "type": "physics", "name": "cape_phys", "order": 1, "bone": "arm", "inertia": 1.25, "strength": 85.0 }
            ],
            "skins": [
                {
                    "name": "default",
                    "attachments": {
                        "arm_slot": { "arm_img": { "width": 32, "height": 16 } },
                        "body_slot": { "body_img": { "width": 64, "height": 64 } }
                    }
                }
            ],
            "animations": {
                "idle": {
                    "bones": {
                        "arm": { "translatex": [{ "value": 4.0 }] }
                    }
                }
            },
            "customStudioTag": { "pipeline": "keep-me" }
        }));

        assert_eq!(doc43.version(), SpineVersion::V43);
        doc43.validate_structure().expect("valid 4.3 structure");

        // Standardized bone property edit writes `"inherit"` (not `"transform"`) on 4.3
        doc43
            .set_bone_properties(BonePropertiesEdit {
                bone_name: "arm",
                inherit_mode: Some("noRotationOrReflection"),
                color: Some("#ff00aa"),
                new_name: Some("upper_arm"),
                ..Default::default()
            })
            .expect("set bone props 4.3");

        let bones = doc43.bones();
        let renamed = bones.iter().find(|b| b.name == "upper_arm").unwrap();
        assert_eq!(renamed.inherit_mode, "noRotationOrReflection");
        assert_eq!(
            doc43.as_value()["bones"][1]["inherit"],
            "noRotationOrReflection"
        );
        assert!(doc43.as_value()["bones"][1].get("transform").is_none());

        // Physics constraint bone reference was updated & physics parameters preserved!
        let constraints = doc43.constraints();
        let phys = constraints.iter().find(|c| c.name == "cape_phys").unwrap();
        assert_eq!(phys.kind, "physics");
        assert_eq!(phys.bones, vec!["upper_arm"]);
        assert_eq!(
            phys.fields.get("inertia").and_then(Value::as_f64),
            Some(1.25)
        );
        assert_eq!(
            phys.fields.get("strength").and_then(Value::as_f64),
            Some(85.0)
        );

        // 4.3 split timeline `translatex` key survived bone rename untouched
        assert!(
            doc43.as_value()["animations"]["idle"]["bones"]["upper_arm"]["translatex"].is_array()
        );
        // Unknown custom field preserved
        assert_eq!(doc43.as_value()["customStudioTag"]["pipeline"], "keep-me");

        // Same standardized API on 3.8 writes `"transform"` instead of `"inherit"`
        let mut doc38 = SpineDocument::from_json(json!({
            "skeleton": { "spine": "3.8.75" },
            "bones": [
                { "name": "root" },
                { "name": "arm", "parent": "root", "length": 30 }
            ],
            "slots": [
                { "name": "s1", "bone": "arm", "attachment": "img1" }
            ],
            "skins": {
                "default": { "s1": { "img1": { "width": 20, "height": 20 } } }
            },
            "animations": {}
        }));
        assert_eq!(doc38.version(), SpineVersion::V38);
        doc38
            .set_bone_properties(BonePropertiesEdit {
                bone_name: "arm",
                inherit_mode: Some("noScale"),
                ..Default::default()
            })
            .expect("set bone props 3.8");
        assert_eq!(doc38.as_value()["bones"][1]["transform"], "noScale");
        assert!(doc38.as_value()["bones"][1].get("inherit").is_none());
        assert_eq!(doc38.bones()[1].inherit_mode, "noScale");

        // Standardized slot & draw-order edits
        doc43
            .set_slot_properties(SlotEdit {
                slot_name: "arm_slot",
                color: Some([0.5, 1.0, 0.25, 0.75]),
                blend: Some("additive"),
                ..Default::default()
            })
            .expect("set slot props");
        doc43
            .reorder_draw_order(&["body_slot".into(), "arm_slot".into()])
            .expect("reorder draw order");
        let slots = doc43.slots();
        assert_eq!(slots[0].name, "body_slot");
        assert_eq!(slots[1].name, "arm_slot");
        assert_eq!(slots[1].blend, "additive");
        doc43.validate_structure().expect("still valid after edits");
    }
}
