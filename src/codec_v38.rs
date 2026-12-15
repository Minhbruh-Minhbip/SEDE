//! Pure-Rust Spine `3.8.x` binary (`.skel`) reader and writer.
//!
//! Decodes Spine 3.8 binary skeleton files into canonical Spine 3.8 JSON
//! (`serde_json::Value`) and encodes Spine 3.8 JSON documents back into
//! Spine 3.8 binary `.skel` payloads without any native C/C++ dependencies.

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Map, Value};
use std::collections::HashMap;

// ── Spine 3.8 binary timeline & curve tags ────────────────────────────────────

const BONE_ROTATE: u8 = 0;
const BONE_TRANSLATE: u8 = 1;
const BONE_SCALE: u8 = 2;
const BONE_SHEAR: u8 = 3;

const SLOT_ATTACHMENT: u8 = 0;
const SLOT_COLOR: u8 = 1;
const SLOT_TWO_COLOR: u8 = 2;

const PATH_POSITION: i8 = 0;
const PATH_SPACING: i8 = 1;
const PATH_MIX: i8 = 2;

const CURVE_LINEAR: u8 = 0;
const CURVE_STEPPED: u8 = 1;
const CURVE_BEZIER: u8 = 2;

const ATT_REGION: u8 = 0;
const ATT_BOUNDINGBOX: u8 = 1;
const ATT_MESH: u8 = 2;
const ATT_LINKEDMESH: u8 = 3;
const ATT_PATH: u8 = 4;
const ATT_POINT: u8 = 5;
const ATT_CLIPPING: u8 = 6;

// ── Enum string conversions ───────────────────────────────────────────────────

fn transform_mode_to_str(v: i32) -> &'static str {
    match v {
        1 => "onlyTranslation",
        2 => "noRotationOrReflection",
        3 => "noScale",
        4 => "noScaleOrReflection",
        _ => "normal",
    }
}

fn transform_mode_from_str(s: &str) -> i32 {
    match s {
        "onlyTranslation" => 1,
        "noRotationOrReflection" => 2,
        "noScale" => 3,
        "noScaleOrReflection" => 4,
        _ => 0,
    }
}

fn blend_mode_to_str(v: i32) -> &'static str {
    match v {
        1 => "additive",
        2 => "multiply",
        3 => "screen",
        _ => "normal",
    }
}

fn blend_mode_from_str(s: &str) -> i32 {
    match s {
        "additive" => 1,
        "multiply" => 2,
        "screen" => 3,
        _ => 0,
    }
}

fn position_mode_to_str(v: i32) -> &'static str {
    match v {
        0 => "fixed",
        _ => "percent",
    }
}

fn position_mode_from_str(s: &str) -> i32 {
    match s {
        "fixed" => 0,
        _ => 1,
    }
}

fn spacing_mode_to_str(v: i32) -> &'static str {
    match v {
        1 => "fixed",
        2 => "percent",
        _ => "length",
    }
}

fn spacing_mode_from_str(s: &str) -> i32 {
    match s {
        "fixed" => 1,
        "percent" => 2,
        _ => 0,
    }
}

fn rotate_mode_to_str(v: i32) -> &'static str {
    match v {
        1 => "chain",
        2 => "chainScale",
        _ => "tangent",
    }
}

fn rotate_mode_from_str(s: &str) -> i32 {
    match s {
        "chain" => 1,
        "chainScale" => 2,
        _ => 0,
    }
}

// ── Binary reader primitive ───────────────────────────────────────────────────

struct Reader38<'a> {
    data: &'a [u8],
    pos: usize,
    strings: Vec<String>,
}

impl<'a> Reader38<'a> {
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
            .ok_or_else(|| anyhow!("Unexpected EOF in Spine 3.8 binary at offset {}", self.pos))?;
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
        bail!("Malformed Spine 3.8 varint at offset {}", self.pos)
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
        let s = std::str::from_utf8(slice)
            .with_context(|| format!("Invalid UTF-8 string in Spine 3.8 binary at {}", self.pos))?;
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
            .ok_or_else(|| anyhow!("Spine 3.8 string ref {idx} out of bounds"))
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

    fn read_vertices_json(&mut self, vertex_count: usize) -> Result<Vec<Value>> {
        let weighted = self.read_bool()?;
        if !weighted {
            let floats = self.read_float_array(vertex_count * 2)?;
            return Ok(floats.into_iter().map(f32_json).collect());
        }
        let mut out = Vec::with_capacity(vertex_count * 9);
        for _ in 0..vertex_count {
            let bone_count = self.read_varint(true)? as usize;
            out.push(json!(bone_count));
            for _ in 0..bone_count {
                let bone_idx = self.read_varint(true)?;
                let x = self.read_f32()?;
                let y = self.read_f32()?;
                let w = self.read_f32()?;
                out.push(json!(bone_idx));
                out.push(f32_json(x));
                out.push(f32_json(y));
                out.push(f32_json(w));
            }
        }
        Ok(out)
    }

    fn read_curve_into(&mut self, frame: &mut Map<String, Value>) -> Result<()> {
        match self.read_u8()? {
            CURVE_LINEAR => {}
            CURVE_STEPPED => {
                frame.insert("curve".to_owned(), json!("stepped"));
            }
            CURVE_BEZIER => {
                let cx1 = self.read_f32()?;
                let cy1 = self.read_f32()?;
                let cx2 = self.read_f32()?;
                let cy2 = self.read_f32()?;
                frame.insert("curve".to_owned(), f32_json(cx1));
                frame.insert("c2".to_owned(), f32_json(cy1));
                frame.insert("c3".to_owned(), f32_json(cx2));
                frame.insert("c4".to_owned(), f32_json(cy2));
            }
            other => bail!("Invalid Spine 3.8 curve tag {other} at offset {}", self.pos),
        }
        Ok(())
    }
}

fn f32_json(v: f32) -> Value {
    if !v.is_finite() || v == 0.0 {
        json!(0.0)
    } else {
        json!(v)
    }
}

fn rgba_hex(c: [u8; 4]) -> String {
    format!("{:02x}{:02x}{:02x}{:02x}", c[0], c[1], c[2], c[3])
}

fn rgb_hex(r: u8, g: u8, b: u8) -> String {
    format!("{r:02x}{g:02x}{b:02x}")
}

fn parse_hex_rgba(s: &str, default: [u8; 4]) -> [u8; 4] {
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

fn parse_hex_rgb(s: &str) -> Option<[u8; 3]> {
    let t = s.trim().trim_start_matches('#');
    if t.len() >= 6 {
        let r = u8::from_str_radix(&t[0..2], 16).ok()?;
        let g = u8::from_str_radix(&t[2..4], 16).ok()?;
        let b = u8::from_str_radix(&t[4..6], 16).ok()?;
        return Some([r, g, b]);
    }
    None
}

// ── Spine 3.8 Binary -> JSON Reader ───────────────────────────────────────────

/// Decode a Spine `3.8.x` binary `.skel` payload directly into Spine 3.8 JSON.
pub fn read_skel_38_to_json(bytes: &[u8]) -> Result<Value> {
    let mut r = Reader38::new(bytes);

    let hash = r.read_string()?.unwrap_or_default();
    let version = r
        .read_string()?
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "3.8.75".to_owned());
    let x = r.read_f32()?;
    let y = r.read_f32()?;
    let width = r.read_f32()?;
    let height = r.read_f32()?;
    let nonessential = r.read_bool()?;

    let mut skel_obj = Map::new();
    if !hash.is_empty() {
        skel_obj.insert("hash".to_owned(), json!(hash));
    }
    skel_obj.insert("spine".to_owned(), json!(version));
    skel_obj.insert("x".to_owned(), f32_json(x));
    skel_obj.insert("y".to_owned(), f32_json(y));
    skel_obj.insert("width".to_owned(), f32_json(width));
    skel_obj.insert("height".to_owned(), f32_json(height));
    if nonessential {
        let fps = r.read_f32()?;
        let images = r.read_string()?.unwrap_or_default();
        let audio = r.read_string()?.unwrap_or_default();
        skel_obj.insert("fps".to_owned(), f32_json(fps));
        skel_obj.insert("images".to_owned(), json!(images));
        skel_obj.insert("audio".to_owned(), json!(audio));
    } else {
        skel_obj.insert("fps".to_owned(), json!(30.0));
        skel_obj.insert("images".to_owned(), json!(""));
        skel_obj.insert("audio".to_owned(), json!(""));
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
    let mut bone_names: Vec<String> = Vec::with_capacity(num_bones);
    let mut bones_json: Vec<Value> = Vec::with_capacity(num_bones);
    for i in 0..num_bones {
        let name = r.read_string()?.unwrap_or_default();
        let parent_name = if i == 0 {
            None
        } else {
            let p_idx = r.read_varint(true)? as usize;
            Some(
                bone_names
                    .get(p_idx)
                    .cloned()
                    .ok_or_else(|| anyhow!("Bone parent index {p_idx} out of bounds"))?,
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
        let transform_mode = r.read_varint(true)?;
        let skin_required = r.read_bool()?;
        let color = if nonessential {
            Some(r.read_u32_be()?)
        } else {
            None
        };

        let mut bobj = Map::new();
        bobj.insert("name".to_owned(), json!(name));
        if let Some(p) = parent_name {
            bobj.insert("parent".to_owned(), json!(p));
        }
        if length != 0.0 {
            bobj.insert("length".to_owned(), f32_json(length));
        }
        if bx != 0.0 {
            bobj.insert("x".to_owned(), f32_json(bx));
        }
        if by != 0.0 {
            bobj.insert("y".to_owned(), f32_json(by));
        }
        if rotation != 0.0 {
            bobj.insert("rotation".to_owned(), f32_json(rotation));
        }
        if scale_x != 1.0 {
            bobj.insert("scaleX".to_owned(), f32_json(scale_x));
        }
        if scale_y != 1.0 {
            bobj.insert("scaleY".to_owned(), f32_json(scale_y));
        }
        if shear_x != 0.0 {
            bobj.insert("shearX".to_owned(), f32_json(shear_x));
        }
        if shear_y != 0.0 {
            bobj.insert("shearY".to_owned(), f32_json(shear_y));
        }
        if transform_mode != 0 {
            bobj.insert(
                "transform".to_owned(),
                json!(transform_mode_to_str(transform_mode)),
            );
        }
        if skin_required {
            bobj.insert("skin".to_owned(), json!(true));
        }
        if let Some(col) = color {
            if col != 0x9b9b9bff && col != 0 {
                bobj.insert("color".to_owned(), json!(format!("{col:08x}")));
            }
        }
        bone_names.push(name);
        bones_json.push(Value::Object(bobj));
    }

    // Slots
    let num_slots = r.read_varint(true)? as usize;
    let mut slot_names: Vec<String> = Vec::with_capacity(num_slots);
    let mut slots_json: Vec<Value> = Vec::with_capacity(num_slots);
    for _ in 0..num_slots {
        let name = r.read_string()?.unwrap_or_default();
        let bone_idx = r.read_varint(true)? as usize;
        let bone_name = bone_names
            .get(bone_idx)
            .cloned()
            .ok_or_else(|| anyhow!("Slot `{name}` bone index {bone_idx} out of bounds"))?;
        let color = r.read_rgba()?;
        let dark = r.read_rgba()?;
        let attachment = r.read_string_ref()?;
        let blend = r.read_varint(true)?;

        let mut sobj = Map::new();
        sobj.insert("name".to_owned(), json!(name));
        sobj.insert("bone".to_owned(), json!(bone_name));
        if color != [255, 255, 255, 255] {
            sobj.insert("color".to_owned(), json!(rgba_hex(color)));
        }
        if dark != [255, 255, 255, 255] {
            sobj.insert("dark".to_owned(), json!(rgb_hex(dark[0], dark[1], dark[2])));
        }
        if let Some(att) = attachment.filter(|s| !s.is_empty()) {
            sobj.insert("attachment".to_owned(), json!(att));
        }
        if blend != 0 {
            sobj.insert("blend".to_owned(), json!(blend_mode_to_str(blend)));
        }
        slot_names.push(name);
        slots_json.push(Value::Object(sobj));
    }

    // IK constraints
    let num_ik = r.read_varint(true)? as usize;
    let mut ik_names: Vec<String> = Vec::with_capacity(num_ik);
    let mut ik_json: Vec<Value> = Vec::with_capacity(num_ik);
    for _ in 0..num_ik {
        let name = r.read_string()?.unwrap_or_default();
        let order = r.read_varint(true)?;
        let skin_required = r.read_bool()?;
        let bcount = r.read_varint(true)? as usize;
        let mut cbones = Vec::with_capacity(bcount);
        for _ in 0..bcount {
            let bi = r.read_varint(true)? as usize;
            cbones.push(json!(bone_names
                .get(bi)
                .cloned()
                .ok_or_else(|| anyhow!("IK bone index {bi} out of bounds"))?));
        }
        let target_idx = r.read_varint(true)? as usize;
        let target = bone_names
            .get(target_idx)
            .cloned()
            .ok_or_else(|| anyhow!("IK target index {target_idx} out of bounds"))?;
        let mix = r.read_f32()?;
        let softness = r.read_f32()?;
        let bend = r.read_i8()?;
        let compress = r.read_bool()?;
        let stretch = r.read_bool()?;
        let uniform = r.read_bool()?;

        let mut obj = Map::new();
        obj.insert("name".to_owned(), json!(name));
        obj.insert("order".to_owned(), json!(order));
        if skin_required {
            obj.insert("skin".to_owned(), json!(true));
        }
        obj.insert("bones".to_owned(), Value::Array(cbones));
        obj.insert("target".to_owned(), json!(target));
        if mix != 1.0 {
            obj.insert("mix".to_owned(), f32_json(mix));
        }
        if softness != 0.0 {
            obj.insert("softness".to_owned(), f32_json(softness));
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
    let mut tc_names: Vec<String> = Vec::with_capacity(num_tc);
    let mut tc_json: Vec<Value> = Vec::with_capacity(num_tc);
    for _ in 0..num_tc {
        let name = r.read_string()?.unwrap_or_default();
        let order = r.read_varint(true)?;
        let skin_required = r.read_bool()?;
        let bcount = r.read_varint(true)? as usize;
        let mut cbones = Vec::with_capacity(bcount);
        for _ in 0..bcount {
            let bi = r.read_varint(true)? as usize;
            cbones.push(json!(bone_names.get(bi).cloned().ok_or_else(
                || anyhow!("Transform bone index {bi} out of bounds")
            )?));
        }
        let target_idx = r.read_varint(true)? as usize;
        let target = bone_names
            .get(target_idx)
            .cloned()
            .ok_or_else(|| anyhow!("Transform target index {target_idx} out of bounds"))?;
        let local = r.read_bool()?;
        let relative = r.read_bool()?;
        let off_rot = r.read_f32()?;
        let off_x = r.read_f32()?;
        let off_y = r.read_f32()?;
        let off_sx = r.read_f32()?;
        let off_sy = r.read_f32()?;
        let off_shy = r.read_f32()?;
        let rot_mix = r.read_f32()?;
        let tr_mix = r.read_f32()?;
        let sc_mix = r.read_f32()?;
        let sh_mix = r.read_f32()?;

        let mut obj = Map::new();
        obj.insert("name".to_owned(), json!(name));
        obj.insert("order".to_owned(), json!(order));
        if skin_required {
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
            obj.insert("rotation".to_owned(), f32_json(off_rot));
        }
        if off_x != 0.0 {
            obj.insert("x".to_owned(), f32_json(off_x));
        }
        if off_y != 0.0 {
            obj.insert("y".to_owned(), f32_json(off_y));
        }
        if off_sx != 0.0 {
            obj.insert("scaleX".to_owned(), f32_json(off_sx));
        }
        if off_sy != 0.0 {
            obj.insert("scaleY".to_owned(), f32_json(off_sy));
        }
        if off_shy != 0.0 {
            obj.insert("shearY".to_owned(), f32_json(off_shy));
        }
        if rot_mix != 1.0 {
            obj.insert("rotateMix".to_owned(), f32_json(rot_mix));
        }
        if tr_mix != 1.0 {
            obj.insert("translateMix".to_owned(), f32_json(tr_mix));
        }
        if sc_mix != 1.0 {
            obj.insert("scaleMix".to_owned(), f32_json(sc_mix));
        }
        if sh_mix != 1.0 {
            obj.insert("shearMix".to_owned(), f32_json(sh_mix));
        }
        tc_names.push(name);
        tc_json.push(Value::Object(obj));
    }

    // Path constraints
    let num_pc = r.read_varint(true)? as usize;
    let mut pc_names: Vec<String> = Vec::with_capacity(num_pc);
    let mut pc_json: Vec<Value> = Vec::with_capacity(num_pc);
    for _ in 0..num_pc {
        let name = r.read_string()?.unwrap_or_default();
        let order = r.read_varint(true)?;
        let skin_required = r.read_bool()?;
        let bcount = r.read_varint(true)? as usize;
        let mut cbones = Vec::with_capacity(bcount);
        for _ in 0..bcount {
            let bi = r.read_varint(true)? as usize;
            cbones
                .push(json!(bone_names.get(bi).cloned().ok_or_else(
                    || anyhow!("Path bone index {bi} out of bounds")
                )?));
        }
        let target_slot_idx = r.read_varint(true)? as usize;
        let target = slot_names
            .get(target_slot_idx)
            .cloned()
            .ok_or_else(|| anyhow!("Path target slot index {target_slot_idx} out of bounds"))?;
        let pos_mode = r.read_varint(true)?;
        let sp_mode = r.read_varint(true)?;
        let rot_mode = r.read_varint(true)?;
        let off_rot = r.read_f32()?;
        let position = r.read_f32()?;
        let spacing = r.read_f32()?;
        let rot_mix = r.read_f32()?;
        let tr_mix = r.read_f32()?;

        let mut obj = Map::new();
        obj.insert("name".to_owned(), json!(name));
        obj.insert("order".to_owned(), json!(order));
        if skin_required {
            obj.insert("skin".to_owned(), json!(true));
        }
        obj.insert("bones".to_owned(), Value::Array(cbones));
        obj.insert("target".to_owned(), json!(target));
        if pos_mode != 1 {
            obj.insert(
                "positionMode".to_owned(),
                json!(position_mode_to_str(pos_mode)),
            );
        }
        if sp_mode != 0 {
            obj.insert(
                "spacingMode".to_owned(),
                json!(spacing_mode_to_str(sp_mode)),
            );
        }
        if rot_mode != 0 {
            obj.insert("rotateMode".to_owned(), json!(rotate_mode_to_str(rot_mode)));
        }
        if off_rot != 0.0 {
            obj.insert("rotation".to_owned(), f32_json(off_rot));
        }
        if position != 0.0 {
            obj.insert("position".to_owned(), f32_json(position));
        }
        if spacing != 0.0 {
            obj.insert("spacing".to_owned(), f32_json(spacing));
        }
        if rot_mix != 1.0 {
            obj.insert("rotateMix".to_owned(), f32_json(rot_mix));
        }
        if tr_mix != 1.0 {
            obj.insert("translateMix".to_owned(), f32_json(tr_mix));
        }
        pc_names.push(name);
        pc_json.push(Value::Object(obj));
    }

    // Skins (default skin + named skins)
    let mut skin_names: Vec<String> = Vec::new();
    let mut skins_json: Vec<Value> = Vec::new();

    if let Some(default_skin) = read_skin_38(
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
        skins_json.push(default_skin);
    }

    let num_skins = r.read_varint(true)? as usize;
    for _ in 0..num_skins {
        let skin = read_skin_38(
            &mut r,
            false,
            nonessential,
            &bone_names,
            &slot_names,
            &ik_names,
            &tc_names,
            &pc_names,
        )?
        .ok_or_else(|| anyhow!("Unexpected empty named skin in Spine 3.8 binary"))?;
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
        let int_val = r.read_varint(false)?;
        let float_val = r.read_f32()?;
        let str_val = r.read_string()?.unwrap_or_default();
        let audio = r.read_string()?.unwrap_or_default();
        let has_audio = !audio.is_empty();
        let (volume, balance) = if has_audio {
            (r.read_f32()?, r.read_f32()?)
        } else {
            (1.0, 0.0)
        };
        let mut eobj = Map::new();
        if int_val != 0 {
            eobj.insert("int".to_owned(), json!(int_val));
        }
        if float_val != 0.0 {
            eobj.insert("float".to_owned(), f32_json(float_val));
        }
        if !str_val.is_empty() {
            eobj.insert("string".to_owned(), json!(str_val));
        }
        if has_audio {
            eobj.insert("audio".to_owned(), json!(audio));
            if volume != 1.0 {
                eobj.insert("volume".to_owned(), f32_json(volume));
            }
            if balance != 0.0 {
                eobj.insert("balance".to_owned(), f32_json(balance));
            }
        }
        event_defs.push((name.clone(), str_val, has_audio));
        events_map.insert(name, Value::Object(eobj));
    }

    // Animations
    let num_anims = r.read_varint(true)? as usize;
    let mut anims_map = Map::new();
    for _ in 0..num_anims {
        let anim_name = r.read_string()?.unwrap_or_default();
        let anim_val = read_animation_38(
            &mut r,
            &bone_names,
            &slot_names,
            &ik_names,
            &tc_names,
            &pc_names,
            &skin_names,
            &event_defs,
        )?;
        anims_map.insert(anim_name, anim_val);
    }

    let mut root = Map::new();
    root.insert("skeleton".to_owned(), Value::Object(skel_obj));
    root.insert("bones".to_owned(), Value::Array(bones_json));
    root.insert("slots".to_owned(), Value::Array(slots_json));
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
fn read_skin_38(
    r: &mut Reader38<'_>,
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

    let mut atts_by_slot = Map::new();
    for _ in 0..slot_count {
        let slot_idx = r.read_varint(true)? as usize;
        let slot_name = slot_names
            .get(slot_idx)
            .cloned()
            .ok_or_else(|| anyhow!("Skin attachment slot index {slot_idx} out of bounds"))?;
        let att_count = r.read_varint(true)? as usize;
        let mut slot_map = Map::new();
        for _ in 0..att_count {
            let key_name = r.read_string_ref()?.unwrap_or_default();
            let att = read_attachment_38(r, &key_name, nonessential, slot_names)?;
            slot_map.insert(key_name, att);
        }
        atts_by_slot.insert(slot_name, Value::Object(slot_map));
    }
    sobj.insert("attachments".to_owned(), Value::Object(atts_by_slot));
    Ok(Some(Value::Object(sobj)))
}

fn read_attachment_38(
    r: &mut Reader38<'_>,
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
        ATT_REGION => {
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
            if path != actual_name {
                obj.insert("path".to_owned(), json!(path));
            }
            if x != 0.0 {
                obj.insert("x".to_owned(), f32_json(x));
            }
            if y != 0.0 {
                obj.insert("y".to_owned(), f32_json(y));
            }
            if scale_x != 1.0 {
                obj.insert("scaleX".to_owned(), f32_json(scale_x));
            }
            if scale_y != 1.0 {
                obj.insert("scaleY".to_owned(), f32_json(scale_y));
            }
            if rotation != 0.0 {
                obj.insert("rotation".to_owned(), f32_json(rotation));
            }
            obj.insert("width".to_owned(), f32_json(width));
            obj.insert("height".to_owned(), f32_json(height));
            if color != [255, 255, 255, 255] {
                obj.insert("color".to_owned(), json!(rgba_hex(color)));
            }
        }
        ATT_BOUNDINGBOX => {
            obj.insert("type".to_owned(), json!("boundingbox"));
            let vc = r.read_varint(true)? as usize;
            let verts = r.read_vertices_json(vc)?;
            if nonessential {
                let col = r.read_u32_be()?;
                if col != 0 && col != 0xffffffff {
                    obj.insert("color".to_owned(), json!(format!("{col:08x}")));
                }
            }
            obj.insert("vertexCount".to_owned(), json!(vc));
            obj.insert("vertices".to_owned(), Value::Array(verts));
        }
        ATT_MESH => {
            obj.insert("type".to_owned(), json!("mesh"));
            let path = r
                .read_string_ref()?
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| actual_name.clone());
            let color = r.read_rgba()?;
            let vc = r.read_varint(true)? as usize;
            let uvs = r.read_float_array(vc * 2)?;
            let triangles = r.read_short_array()?;
            let verts = r.read_vertices_json(vc)?;
            let hull = r.read_varint(true)? as usize;
            let (edges, width, height) = if nonessential {
                (r.read_short_array()?, r.read_f32()?, r.read_f32()?)
            } else {
                (Vec::new(), 0.0, 0.0)
            };
            if path != actual_name {
                obj.insert("path".to_owned(), json!(path));
            }
            if color != [255, 255, 255, 255] {
                obj.insert("color".to_owned(), json!(rgba_hex(color)));
            }
            obj.insert(
                "uvs".to_owned(),
                Value::Array(uvs.into_iter().map(f32_json).collect()),
            );
            obj.insert(
                "triangles".to_owned(),
                Value::Array(triangles.into_iter().map(|v| json!(v)).collect()),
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
                obj.insert("width".to_owned(), f32_json(width));
            }
            if height > 0.0 {
                obj.insert("height".to_owned(), f32_json(height));
            }
        }
        ATT_LINKEDMESH => {
            obj.insert("type".to_owned(), json!("linkedmesh"));
            let path = r
                .read_string_ref()?
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| actual_name.clone());
            let color = r.read_rgba()?;
            let skin_name = r.read_string_ref()?.unwrap_or_default();
            let parent = r.read_string_ref()?.unwrap_or_default();
            let inherit_deform = r.read_bool()?;
            let (width, height) = if nonessential {
                (r.read_f32()?, r.read_f32()?)
            } else {
                (0.0, 0.0)
            };
            if path != actual_name {
                obj.insert("path".to_owned(), json!(path));
            }
            if color != [255, 255, 255, 255] {
                obj.insert("color".to_owned(), json!(rgba_hex(color)));
            }
            if !skin_name.is_empty() {
                obj.insert("skin".to_owned(), json!(skin_name));
            }
            obj.insert("parent".to_owned(), json!(parent));
            if !inherit_deform {
                obj.insert("deform".to_owned(), json!(false));
            }
            if width > 0.0 {
                obj.insert("width".to_owned(), f32_json(width));
            }
            if height > 0.0 {
                obj.insert("height".to_owned(), f32_json(height));
            }
        }
        ATT_PATH => {
            obj.insert("type".to_owned(), json!("path"));
            let closed = r.read_bool()?;
            let constant_speed = r.read_bool()?;
            let vc = r.read_varint(true)? as usize;
            let verts = r.read_vertices_json(vc)?;
            let lengths = r.read_float_array(vc / 3)?;
            if nonessential {
                let col = r.read_u32_be()?;
                if col != 0 && col != 0xffffffff {
                    obj.insert("color".to_owned(), json!(format!("{col:08x}")));
                }
            }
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
                Value::Array(lengths.into_iter().map(f32_json).collect()),
            );
        }
        ATT_POINT => {
            obj.insert("type".to_owned(), json!("point"));
            let rotation = r.read_f32()?;
            let x = r.read_f32()?;
            let y = r.read_f32()?;
            if nonessential {
                let col = r.read_u32_be()?;
                if col != 0 && col != 0xffffffff {
                    obj.insert("color".to_owned(), json!(format!("{col:08x}")));
                }
            }
            if x != 0.0 {
                obj.insert("x".to_owned(), f32_json(x));
            }
            if y != 0.0 {
                obj.insert("y".to_owned(), f32_json(y));
            }
            if rotation != 0.0 {
                obj.insert("rotation".to_owned(), f32_json(rotation));
            }
        }
        ATT_CLIPPING => {
            obj.insert("type".to_owned(), json!("clipping"));
            let end_idx = r.read_varint(true)? as usize;
            let vc = r.read_varint(true)? as usize;
            let verts = r.read_vertices_json(vc)?;
            if nonessential {
                let col = r.read_u32_be()?;
                if col != 0 && col != 0xffffffff {
                    obj.insert("color".to_owned(), json!(format!("{col:08x}")));
                }
            }
            if let Some(end_name) = slot_names.get(end_idx) {
                obj.insert("end".to_owned(), json!(end_name));
            }
            obj.insert("vertexCount".to_owned(), json!(vc));
            obj.insert("vertices".to_owned(), Value::Array(verts));
        }
        other => bail!("Unknown Spine 3.8 attachment type {other}"),
    }
    Ok(Value::Object(obj))
}

#[allow(clippy::too_many_arguments)]
fn read_animation_38(
    r: &mut Reader38<'_>,
    bone_names: &[String],
    slot_names: &[String],
    ik_names: &[String],
    tc_names: &[String],
    pc_names: &[String],
    skin_names: &[String],
    event_defs: &[(String, String, bool)],
) -> Result<Value> {
    let mut anim = Map::new();

    // 1. Slot timelines
    let n_slots = r.read_varint(true)? as usize;
    if n_slots > 0 {
        let mut slots_tl = Map::new();
        for _ in 0..n_slots {
            let slot_idx = r.read_varint(true)? as usize;
            let slot_name = slot_names
                .get(slot_idx)
                .cloned()
                .ok_or_else(|| anyhow!("Anim slot index {slot_idx} out of bounds"))?;
            let n_tls = r.read_varint(true)? as usize;
            let mut st_map = Map::new();
            for _ in 0..n_tls {
                let tl_type = r.read_u8()?;
                let fc = r.read_varint(true)? as usize;
                match tl_type {
                    SLOT_ATTACHMENT => {
                        let mut frames = Vec::with_capacity(fc);
                        for _ in 0..fc {
                            let time = r.read_f32()?;
                            let name = r.read_string_ref()?;
                            let mut f = Map::new();
                            f.insert("time".to_owned(), f32_json(time));
                            f.insert(
                                "name".to_owned(),
                                match name.filter(|s| !s.is_empty()) {
                                    Some(n) => json!(n),
                                    None => Value::Null,
                                },
                            );
                            frames.push(Value::Object(f));
                        }
                        st_map.insert("attachment".to_owned(), Value::Array(frames));
                    }
                    SLOT_COLOR => {
                        let mut frames = Vec::with_capacity(fc);
                        for fi in 0..fc {
                            let time = r.read_f32()?;
                            let rgba = r.read_rgba()?;
                            let mut f = Map::new();
                            f.insert("time".to_owned(), f32_json(time));
                            f.insert("color".to_owned(), json!(rgba_hex(rgba)));
                            if fi + 1 < fc {
                                r.read_curve_into(&mut f)?;
                            }
                            frames.push(Value::Object(f));
                        }
                        st_map.insert("color".to_owned(), Value::Array(frames));
                    }
                    SLOT_TWO_COLOR => {
                        let mut frames = Vec::with_capacity(fc);
                        for fi in 0..fc {
                            let time = r.read_f32()?;
                            let light = r.read_rgba()?;
                            let dark_u32 = r.read_u32_be()?; // 0x00rrggbb
                            let dr = ((dark_u32 >> 16) & 0xff) as u8;
                            let dg = ((dark_u32 >> 8) & 0xff) as u8;
                            let db = (dark_u32 & 0xff) as u8;
                            let mut f = Map::new();
                            f.insert("time".to_owned(), f32_json(time));
                            f.insert("light".to_owned(), json!(rgba_hex(light)));
                            f.insert("dark".to_owned(), json!(rgb_hex(dr, dg, db)));
                            if fi + 1 < fc {
                                r.read_curve_into(&mut f)?;
                            }
                            frames.push(Value::Object(f));
                        }
                        st_map.insert("twoColor".to_owned(), Value::Array(frames));
                    }
                    other => bail!("Invalid Spine 3.8 slot timeline type {other}"),
                }
            }
            slots_tl.insert(slot_name, Value::Object(st_map));
        }
        anim.insert("slots".to_owned(), Value::Object(slots_tl));
    }

    // 2. Bone timelines
    let n_bones = r.read_varint(true)? as usize;
    if n_bones > 0 {
        let mut bones_tl = Map::new();
        for _ in 0..n_bones {
            let bone_idx = r.read_varint(true)? as usize;
            let bone_name = bone_names
                .get(bone_idx)
                .cloned()
                .ok_or_else(|| anyhow!("Anim bone index {bone_idx} out of bounds"))?;
            let n_tls = r.read_varint(true)? as usize;
            let mut bt_map = Map::new();
            for _ in 0..n_tls {
                let tl_type = r.read_u8()?;
                let fc = r.read_varint(true)? as usize;
                match tl_type {
                    BONE_ROTATE => {
                        let mut frames = Vec::with_capacity(fc);
                        for fi in 0..fc {
                            let time = r.read_f32()?;
                            let angle = r.read_f32()?;
                            let mut f = Map::new();
                            f.insert("time".to_owned(), f32_json(time));
                            f.insert("angle".to_owned(), f32_json(angle));
                            if fi + 1 < fc {
                                r.read_curve_into(&mut f)?;
                            }
                            frames.push(Value::Object(f));
                        }
                        bt_map.insert("rotate".to_owned(), Value::Array(frames));
                    }
                    BONE_TRANSLATE | BONE_SCALE | BONE_SHEAR => {
                        let key = match tl_type {
                            BONE_SCALE => "scale",
                            BONE_SHEAR => "shear",
                            _ => "translate",
                        };
                        let mut frames = Vec::with_capacity(fc);
                        for fi in 0..fc {
                            let time = r.read_f32()?;
                            let x = r.read_f32()?;
                            let y = r.read_f32()?;
                            let mut f = Map::new();
                            f.insert("time".to_owned(), f32_json(time));
                            f.insert("x".to_owned(), f32_json(x));
                            f.insert("y".to_owned(), f32_json(y));
                            if fi + 1 < fc {
                                r.read_curve_into(&mut f)?;
                            }
                            frames.push(Value::Object(f));
                        }
                        bt_map.insert(key.to_owned(), Value::Array(frames));
                    }
                    other => bail!("Invalid Spine 3.8 bone timeline type {other}"),
                }
            }
            bones_tl.insert(bone_name, Value::Object(bt_map));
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
            let mut frames = Vec::with_capacity(fc);
            for fi in 0..fc {
                let time = r.read_f32()?;
                let mix = r.read_f32()?;
                let softness = r.read_f32()?;
                let bend = r.read_i8()?;
                let compress = r.read_bool()?;
                let stretch = r.read_bool()?;
                let mut f = Map::new();
                f.insert("time".to_owned(), f32_json(time));
                f.insert("mix".to_owned(), f32_json(mix));
                f.insert("softness".to_owned(), f32_json(softness));
                f.insert("bendPositive".to_owned(), json!(bend >= 0));
                f.insert("compress".to_owned(), json!(compress));
                f.insert("stretch".to_owned(), json!(stretch));
                if fi + 1 < fc {
                    r.read_curve_into(&mut f)?;
                }
                frames.push(Value::Object(f));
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
            let mut frames = Vec::with_capacity(fc);
            for fi in 0..fc {
                let time = r.read_f32()?;
                let rot_mix = r.read_f32()?;
                let tr_mix = r.read_f32()?;
                let sc_mix = r.read_f32()?;
                let sh_mix = r.read_f32()?;
                let mut f = Map::new();
                f.insert("time".to_owned(), f32_json(time));
                f.insert("rotateMix".to_owned(), f32_json(rot_mix));
                f.insert("translateMix".to_owned(), f32_json(tr_mix));
                f.insert("scaleMix".to_owned(), f32_json(sc_mix));
                f.insert("shearMix".to_owned(), f32_json(sh_mix));
                if fi + 1 < fc {
                    r.read_curve_into(&mut f)?;
                }
                frames.push(Value::Object(f));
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
                    PATH_POSITION | PATH_SPACING => {
                        let key = if tl_type == PATH_SPACING {
                            "spacing"
                        } else {
                            "position"
                        };
                        let mut frames = Vec::with_capacity(fc);
                        for fi in 0..fc {
                            let time = r.read_f32()?;
                            let val = r.read_f32()?;
                            let mut f = Map::new();
                            f.insert("time".to_owned(), f32_json(time));
                            f.insert(key.to_owned(), f32_json(val));
                            if fi + 1 < fc {
                                r.read_curve_into(&mut f)?;
                            }
                            frames.push(Value::Object(f));
                        }
                        pm.insert(key.to_owned(), Value::Array(frames));
                    }
                    PATH_MIX => {
                        let mut frames = Vec::with_capacity(fc);
                        for fi in 0..fc {
                            let time = r.read_f32()?;
                            let rot_mix = r.read_f32()?;
                            let tr_mix = r.read_f32()?;
                            let mut f = Map::new();
                            f.insert("time".to_owned(), f32_json(time));
                            f.insert("rotateMix".to_owned(), f32_json(rot_mix));
                            f.insert("translateMix".to_owned(), f32_json(tr_mix));
                            if fi + 1 < fc {
                                r.read_curve_into(&mut f)?;
                            }
                            frames.push(Value::Object(f));
                        }
                        pm.insert("mix".to_owned(), Value::Array(frames));
                    }
                    other => bail!("Invalid Spine 3.8 path timeline type {other}"),
                }
            }
            pc_tl.insert(name, Value::Object(pm));
        }
        anim.insert("path".to_owned(), Value::Object(pc_tl));
    }

    // 6. Deform timelines
    let n_deform = r.read_varint(true)? as usize;
    if n_deform > 0 {
        let mut deform_skins = Map::new();
        for _ in 0..n_deform {
            let skin_idx = r.read_varint(true)? as usize;
            let skin_name = skin_names
                .get(skin_idx)
                .cloned()
                .ok_or_else(|| anyhow!("Deform skin index {skin_idx} out of bounds"))?;
            let n_sl = r.read_varint(true)? as usize;
            let mut slot_map = Map::new();
            for _ in 0..n_sl {
                let slot_idx = r.read_varint(true)? as usize;
                let slot_name = slot_names
                    .get(slot_idx)
                    .cloned()
                    .ok_or_else(|| anyhow!("Deform slot index {slot_idx} out of bounds"))?;
                let n_att = r.read_varint(true)? as usize;
                let mut att_map = Map::new();
                for _ in 0..n_att {
                    let att_name = r.read_string_ref()?.unwrap_or_default();
                    let fc = r.read_varint(true)? as usize;
                    let mut frames = Vec::with_capacity(fc);
                    for fi in 0..fc {
                        let time = r.read_f32()?;
                        let count = r.read_varint(true)? as usize;
                        let mut f = Map::new();
                        f.insert("time".to_owned(), f32_json(time));
                        if count > 0 {
                            let start = r.read_varint(true)? as usize;
                            let verts = r.read_float_array(count)?;
                            if start > 0 {
                                f.insert("offset".to_owned(), json!(start));
                            }
                            f.insert(
                                "vertices".to_owned(),
                                Value::Array(verts.into_iter().map(f32_json).collect()),
                            );
                        }
                        if fi + 1 < fc {
                            r.read_curve_into(&mut f)?;
                        }
                        frames.push(Value::Object(f));
                    }
                    att_map.insert(att_name, Value::Array(frames));
                }
                slot_map.insert(slot_name, Value::Object(att_map));
            }
            deform_skins.insert(skin_name, Value::Object(slot_map));
        }
        anim.insert("deform".to_owned(), Value::Object(deform_skins));
    }

    // 7. Draw order timeline
    let n_do = r.read_varint(true)? as usize;
    if n_do > 0 {
        let mut frames = Vec::with_capacity(n_do);
        for _ in 0..n_do {
            let time = r.read_f32()?;
            let offset_count = r.read_varint(true)? as usize;
            let mut f = Map::new();
            f.insert("time".to_owned(), f32_json(time));
            if offset_count > 0 {
                let mut offsets = Vec::with_capacity(offset_count);
                for _ in 0..offset_count {
                    let slot_idx = r.read_varint(true)? as usize;
                    let offset = r.read_varint(true)?;
                    let slot_name = slot_names
                        .get(slot_idx)
                        .cloned()
                        .ok_or_else(|| anyhow!("DrawOrder slot index {slot_idx} out of bounds"))?;
                    offsets.push(json!({ "slot": slot_name, "offset": offset }));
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
            let int_val = r.read_varint(false)?;
            let float_val = r.read_f32()?;
            let custom_str = r.read_bool()?;
            let str_val = if custom_str {
                r.read_string()?.unwrap_or_default()
            } else {
                def_str.clone()
            };
            let mut f = Map::new();
            f.insert("time".to_owned(), f32_json(time));
            f.insert("name".to_owned(), json!(ev_name));
            f.insert("int".to_owned(), json!(int_val));
            f.insert("float".to_owned(), f32_json(float_val));
            if !str_val.is_empty() {
                f.insert("string".to_owned(), json!(str_val));
            }
            if *has_audio {
                let volume = r.read_f32()?;
                let balance = r.read_f32()?;
                f.insert("volume".to_owned(), f32_json(volume));
                f.insert("balance".to_owned(), f32_json(balance));
            }
            frames.push(Value::Object(f));
        }
        anim.insert("events".to_owned(), Value::Array(frames));
    }

    Ok(Value::Object(anim))
}

// ── Binary writer primitive ───────────────────────────────────────────────────

struct Writer38 {
    body: Vec<u8>,
    strings: Vec<String>,
    string_map: HashMap<String, i32>,
}

impl Writer38 {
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

    fn write_vertices_from_json(&mut self, verts: &[Value], vertex_count: usize) {
        let unweighted_len = vertex_count * 2;
        if verts.len() == unweighted_len {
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
                let bone_idx = verts.get(cursor).and_then(Value::as_i64).unwrap_or(0) as i32;
                let x = verts.get(cursor + 1).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let y = verts.get(cursor + 2).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let w = verts.get(cursor + 3).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                cursor += 4;
                Self::write_varint(&mut self.body, bone_idx, true);
                Self::write_f32(&mut self.body, x);
                Self::write_f32(&mut self.body, y);
                Self::write_f32(&mut self.body, w);
            }
        }
    }

    fn write_curve_from_frame(&mut self, frame: &Map<String, Value>) {
        match frame.get("curve") {
            Some(Value::String(s)) if s == "stepped" => {
                Self::write_u8(&mut self.body, CURVE_STEPPED);
            }
            Some(Value::Array(arr)) if arr.len() >= 4 => {
                let cx1 = (arr[0].as_f64().unwrap_or(0.0) as f32).clamp(0.0, 1.0);
                let cy1 = arr[1].as_f64().unwrap_or(0.0) as f32;
                let cx2 = (arr[2].as_f64().unwrap_or(1.0) as f32).clamp(0.0, 1.0);
                let cy2 = arr[3].as_f64().unwrap_or(1.0) as f32;
                Self::write_u8(&mut self.body, CURVE_BEZIER);
                Self::write_f32(&mut self.body, cx1);
                Self::write_f32(&mut self.body, cy1);
                Self::write_f32(&mut self.body, cx2);
                Self::write_f32(&mut self.body, cy2);
            }
            Some(Value::Number(n)) => {
                let cx1 = (n.as_f64().unwrap_or(0.0) as f32).clamp(0.0, 1.0);
                let cy1 = frame.get("c2").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let cx2 =
                    (frame.get("c3").and_then(Value::as_f64).unwrap_or(1.0) as f32).clamp(0.0, 1.0);
                let cy2 = frame.get("c4").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                Self::write_u8(&mut self.body, CURVE_BEZIER);
                Self::write_f32(&mut self.body, cx1);
                Self::write_f32(&mut self.body, cy1);
                Self::write_f32(&mut self.body, cx2);
                Self::write_f32(&mut self.body, cy2);
            }
            _ => {
                Self::write_u8(&mut self.body, CURVE_LINEAR);
            }
        }
    }
}

fn j_f32(obj: &Map<String, Value>, key: &str, default: f32) -> f32 {
    obj.get(key)
        .and_then(Value::as_f64)
        .map(|v| v as f32)
        .unwrap_or(default)
}

fn j_bool(obj: &Map<String, Value>, key: &str, default: bool) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn j_str<'a>(obj: &'a Map<String, Value>, key: &str) -> &'a str {
    obj.get(key).and_then(Value::as_str).unwrap_or("")
}

fn compute_fallback_hash_38(body: &[u8]) -> String {
    let mut h1: u64 = 14695981039346656037;
    let mut h2: u64 = 0x9e3779b97f4a7c15;
    let mut h3: u32 = 0x811c9dc5;
    for &b in body {
        h1 ^= u64::from(b);
        h1 = h1.wrapping_mul(1099511628211);
        h2 = h2.wrapping_mul(6364136223846793005) ^ u64::from(b).wrapping_add(0x9e3779b97f4a7c15);
        h3 = (h3 ^ u32::from(b)).wrapping_mul(16777619);
    }
    let mut digest = [0u8; 20];
    digest[0..8].copy_from_slice(&h1.to_le_bytes());
    digest[8..16].copy_from_slice(&h2.to_le_bytes());
    digest[16..20].copy_from_slice(&h3.to_le_bytes());
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)
}

/// Normalize skins from either Spine 3.8 array format or legacy object-map format.
fn collect_skins_38(doc: &Value) -> Vec<(String, Map<String, Value>)> {
    let mut out = Vec::new();
    match doc.get("skins") {
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(obj) = item.as_object() {
                    let name = j_str(obj, "name").to_owned();
                    out.push((name, obj.clone()));
                }
            }
        }
        Some(Value::Object(map)) => {
            for (name, val) in map {
                let mut skin_obj = Map::new();
                skin_obj.insert("name".to_owned(), json!(name));
                skin_obj.insert("attachments".to_owned(), val.clone());
                out.push((name.clone(), skin_obj));
            }
        }
        _ => {}
    }
    out
}

/// Encode a Spine `3.8.x` JSON document into Spine 3.8 binary `.skel` bytes.
pub fn write_json_to_skel_38(doc: &Value, nonessential: bool) -> Result<Vec<u8>> {
    write_json_to_skel_38_with_atlas_sizes(doc, nonessential, None)
}

/// Encode a Spine `3.8.x` JSON document into Spine 3.8 binary `.skel` bytes,
/// optionally consulting `region_sizes` (`region_name -> (orig_width, orig_height)`)
/// when mesh attachments omit explicit nonessential `width`/`height`.
pub fn write_json_to_skel_38_with_atlas_sizes(
    doc: &Value,
    nonessential: bool,
    region_sizes: Option<&HashMap<String, (f32, f32)>>,
) -> Result<Vec<u8>> {
    let mut w = Writer38::new();

    // Index lookup tables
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
    Writer38::write_varint(&mut w.body, bones.len() as i32, true);
    for (i, bval) in bones.iter().enumerate() {
        let b = bval.as_object().cloned().unwrap_or_default();
        Writer38::write_string(&mut w.body, j_str(&b, "name"), false);
        if i > 0 {
            let p_idx = b
                .get("parent")
                .and_then(Value::as_str)
                .and_then(|p| bone_idx_map.get(p).copied())
                .unwrap_or(0);
            Writer38::write_varint(&mut w.body, p_idx, true);
        }
        Writer38::write_f32(&mut w.body, j_f32(&b, "rotation", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&b, "x", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&b, "y", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&b, "scaleX", 1.0));
        Writer38::write_f32(&mut w.body, j_f32(&b, "scaleY", 1.0));
        Writer38::write_f32(&mut w.body, j_f32(&b, "shearX", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&b, "shearY", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&b, "length", 0.0));
        Writer38::write_varint(
            &mut w.body,
            transform_mode_from_str(j_str(&b, "transform")),
            true,
        );
        Writer38::write_bool(&mut w.body, j_bool(&b, "skin", false));
        if nonessential {
            let rgba = b
                .get("color")
                .and_then(Value::as_str)
                .map(|s| parse_hex_rgba(s, [0x9b, 0x9b, 0x9b, 0xff]))
                .unwrap_or([0x9b, 0x9b, 0x9b, 0xff]);
            Writer38::write_u32(&mut w.body, u32::from_be_bytes(rgba));
        }
    }

    // Slots
    Writer38::write_varint(&mut w.body, slots.len() as i32, true);
    for sval in slots {
        let s = sval.as_object().cloned().unwrap_or_default();
        Writer38::write_string(&mut w.body, j_str(&s, "name"), false);
        let bi = bone_idx_map.get(j_str(&s, "bone")).copied().unwrap_or(0);
        Writer38::write_varint(&mut w.body, bi, true);
        let rgba = s
            .get("color")
            .and_then(Value::as_str)
            .map(|c| parse_hex_rgba(c, [255, 255, 255, 255]))
            .unwrap_or([255, 255, 255, 255]);
        w.body.extend_from_slice(&rgba);
        if let Some(rgb) = s
            .get("dark")
            .and_then(Value::as_str)
            .and_then(parse_hex_rgb)
        {
            w.body.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 0x00]);
        } else {
            w.body.extend_from_slice(&[0xff, 0xff, 0xff, 0xff]);
        }
        w.write_string_ref(j_str(&s, "attachment"));
        Writer38::write_varint(&mut w.body, blend_mode_from_str(j_str(&s, "blend")), true);
    }

    // IK constraints
    Writer38::write_varint(&mut w.body, iks.len() as i32, true);
    for cval in iks {
        let c = cval.as_object().cloned().unwrap_or_default();
        Writer38::write_string(&mut w.body, j_str(&c, "name"), false);
        let order = c.get("order").and_then(Value::as_i64).unwrap_or(0) as i32;
        Writer38::write_varint(&mut w.body, order, true);
        Writer38::write_bool(&mut w.body, j_bool(&c, "skin", false));
        let cbones = c
            .get("bones")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Writer38::write_varint(&mut w.body, cbones.len() as i32, true);
        for bn in cbones {
            let bi = bn
                .as_str()
                .and_then(|s| bone_idx_map.get(s).copied())
                .unwrap_or(0);
            Writer38::write_varint(&mut w.body, bi, true);
        }
        let target_bi = bone_idx_map.get(j_str(&c, "target")).copied().unwrap_or(0);
        Writer38::write_varint(&mut w.body, target_bi, true);
        Writer38::write_f32(&mut w.body, j_f32(&c, "mix", 1.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "softness", 0.0));
        let bend = if j_bool(&c, "bendPositive", true) {
            1i8
        } else {
            -1i8
        };
        Writer38::write_i8(&mut w.body, bend);
        Writer38::write_bool(&mut w.body, j_bool(&c, "compress", false));
        Writer38::write_bool(&mut w.body, j_bool(&c, "stretch", false));
        Writer38::write_bool(&mut w.body, j_bool(&c, "uniform", false));
    }

    // Transform constraints
    Writer38::write_varint(&mut w.body, tcs.len() as i32, true);
    for cval in tcs {
        let c = cval.as_object().cloned().unwrap_or_default();
        Writer38::write_string(&mut w.body, j_str(&c, "name"), false);
        let order = c.get("order").and_then(Value::as_i64).unwrap_or(0) as i32;
        Writer38::write_varint(&mut w.body, order, true);
        Writer38::write_bool(&mut w.body, j_bool(&c, "skin", false));
        let cbones = c
            .get("bones")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Writer38::write_varint(&mut w.body, cbones.len() as i32, true);
        for bn in cbones {
            let bi = bn
                .as_str()
                .and_then(|s| bone_idx_map.get(s).copied())
                .unwrap_or(0);
            Writer38::write_varint(&mut w.body, bi, true);
        }
        let target_bi = bone_idx_map.get(j_str(&c, "target")).copied().unwrap_or(0);
        Writer38::write_varint(&mut w.body, target_bi, true);
        Writer38::write_bool(&mut w.body, j_bool(&c, "local", false));
        Writer38::write_bool(&mut w.body, j_bool(&c, "relative", false));
        Writer38::write_f32(&mut w.body, j_f32(&c, "rotation", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "x", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "y", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "scaleX", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "scaleY", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "shearY", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "rotateMix", 1.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "translateMix", 1.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "scaleMix", 1.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "shearMix", 1.0));
    }

    // Path constraints
    Writer38::write_varint(&mut w.body, pcs.len() as i32, true);
    for cval in pcs {
        let c = cval.as_object().cloned().unwrap_or_default();
        Writer38::write_string(&mut w.body, j_str(&c, "name"), false);
        let order = c.get("order").and_then(Value::as_i64).unwrap_or(0) as i32;
        Writer38::write_varint(&mut w.body, order, true);
        Writer38::write_bool(&mut w.body, j_bool(&c, "skin", false));
        let cbones = c
            .get("bones")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Writer38::write_varint(&mut w.body, cbones.len() as i32, true);
        for bn in cbones {
            let bi = bn
                .as_str()
                .and_then(|s| bone_idx_map.get(s).copied())
                .unwrap_or(0);
            Writer38::write_varint(&mut w.body, bi, true);
        }
        let target_si = slot_idx_map.get(j_str(&c, "target")).copied().unwrap_or(0);
        Writer38::write_varint(&mut w.body, target_si, true);
        Writer38::write_varint(
            &mut w.body,
            position_mode_from_str(
                c.get("positionMode")
                    .and_then(Value::as_str)
                    .unwrap_or("percent"),
            ),
            true,
        );
        Writer38::write_varint(
            &mut w.body,
            spacing_mode_from_str(
                c.get("spacingMode")
                    .and_then(Value::as_str)
                    .unwrap_or("length"),
            ),
            true,
        );
        Writer38::write_varint(
            &mut w.body,
            rotate_mode_from_str(
                c.get("rotateMode")
                    .and_then(Value::as_str)
                    .unwrap_or("tangent"),
            ),
            true,
        );
        Writer38::write_f32(&mut w.body, j_f32(&c, "rotation", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "position", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "spacing", 0.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "rotateMix", 1.0));
        Writer38::write_f32(&mut w.body, j_f32(&c, "translateMix", 1.0));
    }

    // Skins
    let all_skins = collect_skins_38(doc);
    let default_skin = all_skins.iter().find(|(n, _)| n == "default");
    let other_skins: Vec<&(String, Map<String, Value>)> =
        all_skins.iter().filter(|(n, _)| n != "default").collect();

    let mut skin_idx_map: HashMap<String, i32> = HashMap::new();
    let mut bin_skin_idx = 0i32;

    let default_buckets = default_skin
        .map(|(_, obj)| collect_skin_buckets_38(obj, &slot_idx_map))
        .unwrap_or_default();
    if !default_buckets.is_empty() {
        skin_idx_map.insert("default".to_owned(), bin_skin_idx);
        bin_skin_idx += 1;
        write_skin_buckets_38(
            &mut w,
            &default_buckets,
            nonessential,
            &slot_idx_map,
            region_sizes,
        );
    } else {
        Writer38::write_varint(&mut w.body, 0, true);
    }

    Writer38::write_varint(&mut w.body, other_skins.len() as i32, true);
    for (sname, sobj) in other_skins {
        skin_idx_map.insert(sname.clone(), bin_skin_idx);
        bin_skin_idx += 1;
        w.write_string_ref(sname);

        let sb = sobj
            .get("bones")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let sb_idxs: Vec<i32> = sb
            .iter()
            .filter_map(|v| v.as_str().and_then(|n| bone_idx_map.get(n).copied()))
            .collect();
        Writer38::write_varint(&mut w.body, sb_idxs.len() as i32, true);
        for bi in sb_idxs {
            Writer38::write_varint(&mut w.body, bi, true);
        }

        let sik = sobj
            .get("ik")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let sik_idxs: Vec<i32> = sik
            .iter()
            .filter_map(|v| v.as_str().and_then(|n| ik_idx_map.get(n).copied()))
            .collect();
        Writer38::write_varint(&mut w.body, sik_idxs.len() as i32, true);
        for ci in sik_idxs {
            Writer38::write_varint(&mut w.body, ci, true);
        }

        let stc = sobj
            .get("transform")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let stc_idxs: Vec<i32> = stc
            .iter()
            .filter_map(|v| v.as_str().and_then(|n| tc_idx_map.get(n).copied()))
            .collect();
        Writer38::write_varint(&mut w.body, stc_idxs.len() as i32, true);
        for ci in stc_idxs {
            Writer38::write_varint(&mut w.body, ci, true);
        }

        let spc = sobj
            .get("path")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let spc_idxs: Vec<i32> = spc
            .iter()
            .filter_map(|v| v.as_str().and_then(|n| pc_idx_map.get(n).copied()))
            .collect();
        Writer38::write_varint(&mut w.body, spc_idxs.len() as i32, true);
        for ci in spc_idxs {
            Writer38::write_varint(&mut w.body, ci, true);
        }

        let buckets = collect_skin_buckets_38(sobj, &slot_idx_map);
        write_skin_buckets_38(&mut w, &buckets, nonessential, &slot_idx_map, region_sizes);
    }

    // Events
    type EventDef38 = (i32, i32, f32, String, bool, f32, f32);
    let mut event_idx_map: HashMap<String, EventDef38> = HashMap::new();
    let events_obj = doc.get("events").and_then(Value::as_object);
    let ev_len = events_obj.map(Map::len).unwrap_or(0);
    Writer38::write_varint(&mut w.body, ev_len as i32, true);
    if let Some(ev_map) = events_obj {
        for (idx, (ename, eval)) in ev_map.iter().enumerate() {
            let e = eval.as_object().cloned().unwrap_or_default();
            let int_val = e.get("int").and_then(Value::as_i64).unwrap_or(0) as i32;
            let float_val = j_f32(&e, "float", 0.0);
            let str_val = j_str(&e, "string").to_owned();
            let audio = j_str(&e, "audio").to_owned();
            let has_audio = !audio.is_empty();
            let vol = j_f32(&e, "volume", 1.0);
            let bal = j_f32(&e, "balance", 0.0);

            w.write_string_ref(ename);
            Writer38::write_varint(&mut w.body, int_val, false);
            Writer38::write_f32(&mut w.body, float_val);
            Writer38::write_string(&mut w.body, &str_val, false);
            Writer38::write_string(&mut w.body, &audio, true);
            if has_audio {
                Writer38::write_f32(&mut w.body, vol);
                Writer38::write_f32(&mut w.body, bal);
            }
            event_idx_map.insert(
                ename.clone(),
                (idx as i32, int_val, float_val, str_val, has_audio, vol, bal),
            );
        }
    }

    // Animations
    let anims_obj = doc.get("animations").and_then(Value::as_object);
    let anim_len = anims_obj.map(Map::len).unwrap_or(0);
    Writer38::write_varint(&mut w.body, anim_len as i32, true);
    if let Some(anims) = anims_obj {
        for (anim_name, anim_val) in anims {
            write_animation_38(
                &mut w,
                anim_name,
                anim_val,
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

    // Build header + string table + body
    let skel = doc.get("skeleton").and_then(Value::as_object);
    let hash = skel
        .and_then(|s| s.get("hash"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| compute_fallback_hash_38(&w.body));
    let version = skel
        .and_then(|s| s.get("spine"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("3.8.75");
    let sx = skel
        .and_then(|s| s.get("x"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    let sy = skel
        .and_then(|s| s.get("y"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    let sw = skel
        .and_then(|s| s.get("width"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;
    let sh = skel
        .and_then(|s| s.get("height"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0) as f32;

    let mut out = Vec::with_capacity(w.body.len() + 2048);
    Writer38::write_string(&mut out, &hash, false);
    Writer38::write_string(&mut out, version, false);
    Writer38::write_f32(&mut out, sx);
    Writer38::write_f32(&mut out, sy);
    Writer38::write_f32(&mut out, sw);
    Writer38::write_f32(&mut out, sh);
    Writer38::write_bool(&mut out, nonessential);
    if nonessential {
        let fps = skel
            .and_then(|s| s.get("fps"))
            .and_then(Value::as_f64)
            .map(|v| v as f32)
            .filter(|&v| v > 0.0)
            .unwrap_or(30.0);
        let images = skel
            .and_then(|s| s.get("images"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let audio = skel
            .and_then(|s| s.get("audio"))
            .and_then(Value::as_str)
            .unwrap_or("");
        Writer38::write_f32(&mut out, fps);
        Writer38::write_string(&mut out, images, false);
        Writer38::write_string(&mut out, audio, false);
    }

    Writer38::write_varint(&mut out, w.strings.len() as i32, true);
    for s in &w.strings {
        Writer38::write_string(&mut out, s, false);
    }
    out.extend_from_slice(&w.body);
    Ok(out)
}

type SlotBucket38<'a> = (i32, Vec<(&'a str, &'a Map<String, Value>)>);

fn collect_skin_buckets_38<'a>(
    skin_obj: &'a Map<String, Value>,
    slot_idx_map: &HashMap<String, i32>,
) -> Vec<SlotBucket38<'a>> {
    let mut out = Vec::new();
    let Some(atts) = skin_obj.get("attachments").and_then(Value::as_object) else {
        return out;
    };
    for (slot_name, slot_val) in atts {
        let Some(&slot_idx) = slot_idx_map.get(slot_name) else {
            continue;
        };
        let Some(slot_map) = slot_val.as_object() else {
            continue;
        };
        let mut items = Vec::new();
        for (att_key, att_val) in slot_map {
            if let Some(att_obj) = att_val.as_object() {
                items.push((att_key.as_str(), att_obj));
            }
        }
        if !items.is_empty() {
            out.push((slot_idx, items));
        }
    }
    out
}

fn lookup_region_size(
    region_sizes: Option<&HashMap<String, (f32, f32)>>,
    path: &str,
) -> Option<(f32, f32)> {
    let map = region_sizes?;
    if let Some(&sz) = map.get(path) {
        return Some(sz);
    }
    let stripped = path
        .strip_suffix(".png")
        .or_else(|| path.strip_suffix(".PNG"));
    stripped.and_then(|s| map.get(s).copied())
}

fn write_skin_buckets_38(
    w: &mut Writer38,
    buckets: &[SlotBucket38<'_>],
    nonessential: bool,
    slot_idx_map: &HashMap<String, i32>,
    region_sizes: Option<&HashMap<String, (f32, f32)>>,
) {
    Writer38::write_varint(&mut w.body, buckets.len() as i32, true);
    for (slot_idx, items) in buckets {
        Writer38::write_varint(&mut w.body, *slot_idx, true);
        Writer38::write_varint(&mut w.body, items.len() as i32, true);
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
                    Writer38::write_u8(&mut w.body, ATT_BOUNDINGBOX);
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
                    Writer38::write_varint(&mut w.body, vc as i32, true);
                    w.write_vertices_from_json(verts, vc);
                    if nonessential {
                        let c = att
                            .get("color")
                            .and_then(Value::as_str)
                            .map(|s| parse_hex_rgba(s, [0x60, 0xf0, 0x00, 0xff]))
                            .unwrap_or([0xff, 0xff, 0xff, 0xff]);
                        Writer38::write_u32(&mut w.body, u32::from_be_bytes(c));
                    }
                }
                "mesh" => {
                    Writer38::write_u8(&mut w.body, ATT_MESH);
                    let path = att
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(actual_name);
                    w.write_string_ref(if path == actual_name { "" } else { path });
                    let rgba = att
                        .get("color")
                        .and_then(Value::as_str)
                        .map(|s| parse_hex_rgba(s, [255, 255, 255, 255]))
                        .unwrap_or([255, 255, 255, 255]);
                    w.body.extend_from_slice(&rgba);

                    let uvs = att
                        .get("uvs")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let vc = uvs.len() / 2;
                    Writer38::write_varint(&mut w.body, vc as i32, true);
                    for u in uvs.iter().take(vc * 2) {
                        Writer38::write_f32(&mut w.body, u.as_f64().unwrap_or(0.0) as f32);
                    }
                    let tris: Vec<u16> = att
                        .get("triangles")
                        .and_then(Value::as_array)
                        .map(|arr| arr.iter().map(|v| v.as_u64().unwrap_or(0) as u16).collect())
                        .unwrap_or_default();
                    w.write_short_array(&tris);
                    let verts = att
                        .get("vertices")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    w.write_vertices_from_json(verts, vc);
                    let hull = att.get("hull").and_then(Value::as_u64).unwrap_or(0) as usize;
                    Writer38::write_varint(&mut w.body, hull as i32, true);
                    if nonessential {
                        let mut edges: Vec<u16> = att
                            .get("edges")
                            .and_then(Value::as_array)
                            .map(|arr| arr.iter().map(|v| v.as_u64().unwrap_or(0) as u16).collect())
                            .unwrap_or_default();
                        if edges.is_empty() && hull >= 2 && hull <= vc {
                            edges.reserve(hull * 2);
                            edges.push(0);
                            edges.push(((hull - 1) * 2) as u16);
                            for hi in 0..(hull - 1) {
                                edges.push((hi * 2) as u16);
                                edges.push(((hi + 1) * 2) as u16);
                            }
                        }
                        w.write_short_array(&edges);
                        let mut mw = j_f32(att, "width", 0.0);
                        let mut mh = j_f32(att, "height", 0.0);
                        if mw <= 0.0 || mh <= 0.0 {
                            if let Some((rw, rh)) = lookup_region_size(region_sizes, path) {
                                if mw <= 0.0 {
                                    mw = rw;
                                }
                                if mh <= 0.0 {
                                    mh = rh;
                                }
                            }
                        }
                        Writer38::write_f32(&mut w.body, mw);
                        Writer38::write_f32(&mut w.body, mh);
                    }
                }
                "linkedmesh" => {
                    Writer38::write_u8(&mut w.body, ATT_LINKEDMESH);
                    let path = att
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(actual_name);
                    w.write_string_ref(if path == actual_name { "" } else { path });
                    let rgba = att
                        .get("color")
                        .and_then(Value::as_str)
                        .map(|s| parse_hex_rgba(s, [255, 255, 255, 255]))
                        .unwrap_or([255, 255, 255, 255]);
                    w.body.extend_from_slice(&rgba);
                    let skin_name = j_str(att, "skin");
                    w.write_string_ref(if skin_name == "default" {
                        ""
                    } else {
                        skin_name
                    });
                    w.write_string_ref(j_str(att, "parent"));
                    let inherit = att
                        .get("deform")
                        .or_else(|| att.get("timelines"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    Writer38::write_bool(&mut w.body, inherit);
                    if nonessential {
                        let mut mw = j_f32(att, "width", 0.0);
                        let mut mh = j_f32(att, "height", 0.0);
                        if mw <= 0.0 || mh <= 0.0 {
                            if let Some((rw, rh)) = lookup_region_size(region_sizes, path) {
                                if mw <= 0.0 {
                                    mw = rw;
                                }
                                if mh <= 0.0 {
                                    mh = rh;
                                }
                            }
                        }
                        Writer38::write_f32(&mut w.body, mw);
                        Writer38::write_f32(&mut w.body, mh);
                    }
                }
                "path" => {
                    Writer38::write_u8(&mut w.body, ATT_PATH);
                    Writer38::write_bool(&mut w.body, j_bool(att, "closed", false));
                    Writer38::write_bool(&mut w.body, j_bool(att, "constantSpeed", true));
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
                    Writer38::write_varint(&mut w.body, vc as i32, true);
                    w.write_vertices_from_json(verts, vc);
                    let lengths = att
                        .get("lengths")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let lc = vc / 3;
                    for i in 0..lc {
                        let lv = lengths.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                        Writer38::write_f32(&mut w.body, lv);
                    }
                    if nonessential {
                        let c = att
                            .get("color")
                            .and_then(Value::as_str)
                            .map(|s| parse_hex_rgba(s, [0xff, 0x7f, 0x00, 0xff]))
                            .unwrap_or([0xff, 0xff, 0xff, 0xff]);
                        Writer38::write_u32(&mut w.body, u32::from_be_bytes(c));
                    }
                }
                "point" => {
                    Writer38::write_u8(&mut w.body, ATT_POINT);
                    Writer38::write_f32(&mut w.body, j_f32(att, "rotation", 0.0));
                    Writer38::write_f32(&mut w.body, j_f32(att, "x", 0.0));
                    Writer38::write_f32(&mut w.body, j_f32(att, "y", 0.0));
                    if nonessential {
                        let c = att
                            .get("color")
                            .and_then(Value::as_str)
                            .map(|s| parse_hex_rgba(s, [0xf1, 0xf1, 0x00, 0xff]))
                            .unwrap_or([0xff, 0xff, 0xff, 0xff]);
                        Writer38::write_u32(&mut w.body, u32::from_be_bytes(c));
                    }
                }
                "clipping" => {
                    Writer38::write_u8(&mut w.body, ATT_CLIPPING);
                    let end_idx = slot_idx_map.get(j_str(att, "end")).copied().unwrap_or(0);
                    Writer38::write_varint(&mut w.body, end_idx, true);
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
                    Writer38::write_varint(&mut w.body, vc as i32, true);
                    w.write_vertices_from_json(verts, vc);
                    if nonessential {
                        let c = att
                            .get("color")
                            .and_then(Value::as_str)
                            .map(|s| parse_hex_rgba(s, [0xce, 0x3a, 0x3a, 0xff]))
                            .unwrap_or([0xff, 0xff, 0xff, 0xff]);
                        Writer38::write_u32(&mut w.body, u32::from_be_bytes(c));
                    }
                }
                _ => {
                    // Region (default)
                    Writer38::write_u8(&mut w.body, ATT_REGION);
                    let path = att
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .unwrap_or(actual_name);
                    w.write_string_ref(if path == actual_name { "" } else { path });
                    Writer38::write_f32(&mut w.body, j_f32(att, "rotation", 0.0));
                    Writer38::write_f32(&mut w.body, j_f32(att, "x", 0.0));
                    Writer38::write_f32(&mut w.body, j_f32(att, "y", 0.0));
                    Writer38::write_f32(&mut w.body, j_f32(att, "scaleX", 1.0));
                    Writer38::write_f32(&mut w.body, j_f32(att, "scaleY", 1.0));
                    Writer38::write_f32(&mut w.body, j_f32(att, "width", 0.0));
                    Writer38::write_f32(&mut w.body, j_f32(att, "height", 0.0));
                    let rgba = att
                        .get("color")
                        .and_then(Value::as_str)
                        .map(|s| parse_hex_rgba(s, [255, 255, 255, 255]))
                        .unwrap_or([255, 255, 255, 255]);
                    w.body.extend_from_slice(&rgba);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn write_animation_38(
    w: &mut Writer38,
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
    Writer38::write_string(&mut w.body, anim_name, false);
    let empty_map = Map::new();
    let anim = anim_val.as_object().unwrap_or(&empty_map);

    // 1. Slot timelines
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
                    "attachment" => SLOT_ATTACHMENT,
                    "color" => SLOT_COLOR,
                    "twoColor" => SLOT_TWO_COLOR,
                    _ => continue,
                };
                tls.push((tag, arr.as_slice()));
            }
            if !tls.is_empty() {
                slot_entries.push((si, tls));
            }
        }
    }
    Writer38::write_varint(&mut w.body, slot_entries.len() as i32, true);
    for (si, tls) in slot_entries {
        Writer38::write_varint(&mut w.body, si, true);
        Writer38::write_varint(&mut w.body, tls.len() as i32, true);
        for (tag, frames) in tls {
            Writer38::write_u8(&mut w.body, tag);
            Writer38::write_varint(&mut w.body, frames.len() as i32, true);
            let fc = frames.len();
            match tag {
                SLOT_ATTACHMENT => {
                    for fval in frames {
                        let f = fval.as_object().unwrap_or(&empty_map);
                        Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
                        let name = f.get("name").and_then(Value::as_str).unwrap_or("");
                        w.write_string_ref(name);
                    }
                }
                SLOT_COLOR => {
                    for (fi, fval) in frames.iter().enumerate() {
                        let f = fval.as_object().unwrap_or(&empty_map);
                        Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
                        let rgba = f
                            .get("color")
                            .and_then(Value::as_str)
                            .map(|s| parse_hex_rgba(s, [255, 255, 255, 255]))
                            .unwrap_or([255, 255, 255, 255]);
                        w.body.extend_from_slice(&rgba);
                        if fi + 1 < fc {
                            w.write_curve_from_frame(f);
                        }
                    }
                }
                SLOT_TWO_COLOR => {
                    for (fi, fval) in frames.iter().enumerate() {
                        let f = fval.as_object().unwrap_or(&empty_map);
                        Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
                        let light = f
                            .get("light")
                            .and_then(Value::as_str)
                            .map(|s| parse_hex_rgba(s, [255, 255, 255, 255]))
                            .unwrap_or([255, 255, 255, 255]);
                        w.body.extend_from_slice(&light);
                        let dark = f
                            .get("dark")
                            .and_then(Value::as_str)
                            .and_then(parse_hex_rgb)
                            .unwrap_or([0, 0, 0]);
                        let dark_u32 =
                            ((dark[0] as u32) << 16) | ((dark[1] as u32) << 8) | (dark[2] as u32);
                        Writer38::write_u32(&mut w.body, dark_u32);
                        if fi + 1 < fc {
                            w.write_curve_from_frame(f);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // 2. Bone timelines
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
                    "rotate" => BONE_ROTATE,
                    "translate" => BONE_TRANSLATE,
                    "scale" => BONE_SCALE,
                    "shear" => BONE_SHEAR,
                    _ => continue,
                };
                tls.push((tag, arr.as_slice()));
            }
            if !tls.is_empty() {
                bone_entries.push((bi, tls));
            }
        }
    }
    Writer38::write_varint(&mut w.body, bone_entries.len() as i32, true);
    for (bi, tls) in bone_entries {
        Writer38::write_varint(&mut w.body, bi, true);
        Writer38::write_varint(&mut w.body, tls.len() as i32, true);
        for (tag, frames) in tls {
            Writer38::write_u8(&mut w.body, tag);
            Writer38::write_varint(&mut w.body, frames.len() as i32, true);
            let fc = frames.len();
            if tag == BONE_ROTATE {
                for (fi, fval) in frames.iter().enumerate() {
                    let f = fval.as_object().unwrap_or(&empty_map);
                    Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
                    let angle = f
                        .get("angle")
                        .or_else(|| f.get("value"))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0) as f32;
                    Writer38::write_f32(&mut w.body, angle);
                    if fi + 1 < fc {
                        w.write_curve_from_frame(f);
                    }
                }
            } else {
                let default_xy = if tag == BONE_SCALE { 1.0 } else { 0.0 };
                for (fi, fval) in frames.iter().enumerate() {
                    let f = fval.as_object().unwrap_or(&empty_map);
                    Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
                    Writer38::write_f32(&mut w.body, j_f32(f, "x", default_xy));
                    Writer38::write_f32(&mut w.body, j_f32(f, "y", default_xy));
                    if fi + 1 < fc {
                        w.write_curve_from_frame(f);
                    }
                }
            }
        }
    }

    // 3. IK timelines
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
    Writer38::write_varint(&mut w.body, ik_entries.len() as i32, true);
    for (ci, frames) in ik_entries {
        Writer38::write_varint(&mut w.body, ci, true);
        Writer38::write_varint(&mut w.body, frames.len() as i32, true);
        let fc = frames.len();
        for (fi, fval) in frames.iter().enumerate() {
            let f = fval.as_object().unwrap_or(&empty_map);
            Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
            Writer38::write_f32(&mut w.body, j_f32(f, "mix", 1.0));
            Writer38::write_f32(&mut w.body, j_f32(f, "softness", 0.0));
            Writer38::write_i8(
                &mut w.body,
                if j_bool(f, "bendPositive", true) {
                    1
                } else {
                    -1
                },
            );
            Writer38::write_bool(&mut w.body, j_bool(f, "compress", false));
            Writer38::write_bool(&mut w.body, j_bool(f, "stretch", false));
            if fi + 1 < fc {
                w.write_curve_from_frame(f);
            }
        }
    }

    // 4. Transform timelines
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
    Writer38::write_varint(&mut w.body, tc_entries.len() as i32, true);
    for (ci, frames) in tc_entries {
        Writer38::write_varint(&mut w.body, ci, true);
        Writer38::write_varint(&mut w.body, frames.len() as i32, true);
        let fc = frames.len();
        for (fi, fval) in frames.iter().enumerate() {
            let f = fval.as_object().unwrap_or(&empty_map);
            Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
            Writer38::write_f32(&mut w.body, j_f32(f, "rotateMix", 1.0));
            Writer38::write_f32(&mut w.body, j_f32(f, "translateMix", 1.0));
            Writer38::write_f32(&mut w.body, j_f32(f, "scaleMix", 1.0));
            Writer38::write_f32(&mut w.body, j_f32(f, "shearMix", 1.0));
            if fi + 1 < fc {
                w.write_curve_from_frame(f);
            }
        }
    }

    // 5. Path timelines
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
                    "position" => PATH_POSITION,
                    "spacing" => PATH_SPACING,
                    "mix" => PATH_MIX,
                    _ => continue,
                };
                tls.push((tag, arr.as_slice()));
            }
            if !tls.is_empty() {
                pc_entries.push((ci, tls));
            }
        }
    }
    Writer38::write_varint(&mut w.body, pc_entries.len() as i32, true);
    for (ci, tls) in pc_entries {
        Writer38::write_varint(&mut w.body, ci, true);
        Writer38::write_varint(&mut w.body, tls.len() as i32, true);
        for (tag, frames) in tls {
            Writer38::write_i8(&mut w.body, tag);
            Writer38::write_varint(&mut w.body, frames.len() as i32, true);
            let fc = frames.len();
            if tag == PATH_MIX {
                for (fi, fval) in frames.iter().enumerate() {
                    let f = fval.as_object().unwrap_or(&empty_map);
                    Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
                    Writer38::write_f32(&mut w.body, j_f32(f, "rotateMix", 1.0));
                    Writer38::write_f32(&mut w.body, j_f32(f, "translateMix", 1.0));
                    if fi + 1 < fc {
                        w.write_curve_from_frame(f);
                    }
                }
            } else {
                let key = if tag == PATH_SPACING {
                    "spacing"
                } else {
                    "position"
                };
                for (fi, fval) in frames.iter().enumerate() {
                    let f = fval.as_object().unwrap_or(&empty_map);
                    Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
                    let v = f
                        .get(key)
                        .or_else(|| f.get("value"))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0) as f32;
                    Writer38::write_f32(&mut w.body, v);
                    if fi + 1 < fc {
                        w.write_curve_from_frame(f);
                    }
                }
            }
        }
    }

    // 6. Deform timelines
    let mut deform_entries: Vec<(i32, Vec<(i32, Vec<(&str, &[Value])>)>)> = Vec::new();
    if let Some(deform) = anim.get("deform").and_then(Value::as_object) {
        for (skin_name, slot_obj) in deform {
            let Some(&ski) = skin_idx_map.get(skin_name) else {
                continue;
            };
            let Some(slots_map) = slot_obj.as_object() else {
                continue;
            };
            let mut sl_vec = Vec::new();
            for (slot_name, att_obj) in slots_map {
                let Some(&sli) = slot_idx_map.get(slot_name) else {
                    continue;
                };
                let Some(atts_map) = att_obj.as_object() else {
                    continue;
                };
                let mut at_vec = Vec::new();
                for (att_name, fv) in atts_map {
                    if let Some(arr) = fv.as_array() {
                        if !arr.is_empty() {
                            at_vec.push((att_name.as_str(), arr.as_slice()));
                        }
                    }
                }
                if !at_vec.is_empty() {
                    sl_vec.push((sli, at_vec));
                }
            }
            if !sl_vec.is_empty() {
                deform_entries.push((ski, sl_vec));
            }
        }
    }
    Writer38::write_varint(&mut w.body, deform_entries.len() as i32, true);
    for (ski, sl_vec) in deform_entries {
        Writer38::write_varint(&mut w.body, ski, true);
        Writer38::write_varint(&mut w.body, sl_vec.len() as i32, true);
        for (sli, at_vec) in sl_vec {
            Writer38::write_varint(&mut w.body, sli, true);
            Writer38::write_varint(&mut w.body, at_vec.len() as i32, true);
            for (att_name, frames) in at_vec {
                w.write_string_ref(att_name);
                let fc = frames.len();
                Writer38::write_varint(&mut w.body, fc as i32, true);
                for (fi, fval) in frames.iter().enumerate() {
                    let f = fval.as_object().unwrap_or(&empty_map);
                    Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
                    let verts = f
                        .get("vertices")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    if verts.is_empty() {
                        Writer38::write_varint(&mut w.body, 0, true);
                    } else {
                        let start = f.get("offset").and_then(Value::as_u64).unwrap_or(0) as i32;
                        Writer38::write_varint(&mut w.body, verts.len() as i32, true);
                        Writer38::write_varint(&mut w.body, start, true);
                        for v in verts {
                            Writer38::write_f32(&mut w.body, v.as_f64().unwrap_or(0.0) as f32);
                        }
                    }
                    if fi + 1 < fc {
                        w.write_curve_from_frame(f);
                    }
                }
            }
        }
    }

    // 7. Draw order timeline
    let draw_order = anim
        .get("drawOrder")
        .or_else(|| anim.get("draworder"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    Writer38::write_varint(&mut w.body, draw_order.len() as i32, true);
    for fval in draw_order {
        let f = fval.as_object().unwrap_or(&empty_map);
        Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
        let offsets: Vec<(i32, i32)> = f
            .get("offsets")
            .and_then(Value::as_array)
            .map(|arr| {
                let mut v: Vec<(i32, i32)> = arr
                    .iter()
                    .filter_map(|item| {
                        let m = item.as_object()?;
                        let si = slot_idx_map.get(j_str(m, "slot")).copied()?;
                        let off = m.get("offset").and_then(Value::as_i64).unwrap_or(0) as i32;
                        Some((si, off))
                    })
                    .collect();
                v.sort_by_key(|&(si, _)| si);
                v
            })
            .unwrap_or_default();
        Writer38::write_varint(&mut w.body, offsets.len() as i32, true);
        for (si, off) in offsets {
            Writer38::write_varint(&mut w.body, si, true);
            Writer38::write_varint(&mut w.body, off, true);
        }
    }

    // 8. Event timeline
    let events: Vec<&Map<String, Value>> = anim
        .get("events")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_object)
                .filter(|m| event_idx_map.contains_key(j_str(m, "name")))
                .collect()
        })
        .unwrap_or_default();
    Writer38::write_varint(&mut w.body, events.len() as i32, true);
    for f in events {
        let ename = j_str(f, "name");
        let (ev_idx, def_i, def_f, def_s, has_audio, def_vol, def_bal) = &event_idx_map[ename];
        Writer38::write_f32(&mut w.body, j_f32(f, "time", 0.0));
        Writer38::write_varint(&mut w.body, *ev_idx, true);
        let iv = f
            .get("int")
            .and_then(Value::as_i64)
            .map(|v| v as i32)
            .unwrap_or(*def_i);
        let fv = j_f32(f, "float", *def_f);
        Writer38::write_varint(&mut w.body, iv, false);
        Writer38::write_f32(&mut w.body, fv);
        let sv = f.get("string").and_then(Value::as_str);
        let has_custom = sv.is_some_and(|s| s != def_s.as_str());
        Writer38::write_bool(&mut w.body, has_custom);
        if has_custom {
            Writer38::write_string(&mut w.body, sv.unwrap_or(""), false);
        }
        if *has_audio {
            Writer38::write_f32(&mut w.body, j_f32(f, "volume", *def_vol));
            Writer38::write_f32(&mut w.body, j_f32(f, "balance", *def_bal));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn pure_rust_38_roundtrips_real_spearton_skel() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("3.8.75 export data test")
            .join("spearton.skel");
        let raw = std::fs::read(&path).expect("read 3.8 spearton.skel");
        let json1 = read_skel_38_to_json(&raw).expect("decode 3.8 skel");
        assert_eq!(json1["skeleton"]["spine"].as_str(), Some("3.8.75"));
        let bones1 = json1["bones"].as_array().expect("bones");
        let slots1 = json1["slots"].as_array().expect("slots");
        let anims1 = json1["animations"].as_object().expect("animations");
        assert!(bones1.len() > 20);
        assert!(slots1.len() > 10);
        assert!(!anims1.is_empty());

        let encoded = write_json_to_skel_38(&json1, true).expect("re-encode 3.8 skel");
        let json2 = read_skel_38_to_json(&encoded).expect("re-decode 3.8 skel");
        assert_eq!(
            json1["bones"].as_array().unwrap().len(),
            json2["bones"].as_array().unwrap().len()
        );
        assert_eq!(
            json1["slots"].as_array().unwrap().len(),
            json2["slots"].as_array().unwrap().len()
        );
        assert_eq!(
            json1["animations"].as_object().unwrap().len(),
            json2["animations"].as_object().unwrap().len()
        );
    }
}
