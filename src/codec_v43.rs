//! Spine `4.3.26` binary `.skel` codec, version auto-detector, and
//! bidirectional `4.3.26 <-> 3.8.75` skeleton JSON converter.

use anyhow::{bail, Context, Result};
use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
#[cfg(test)]
use std::fs;
use std::path::Path;

/// Logical Spine runtime major/target version supported for Import and Export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum SpineVersion {
    #[default]
    V38,
    V41,
    V43,
}

impl SpineVersion {
    pub fn export_str(self) -> &'static str {
        match self {
            SpineVersion::V38 => "3.8.75",
            SpineVersion::V41 => "4.1.24",
            SpineVersion::V43 => "4.3.26",
        }
    }

    pub fn from_arg(raw: &str) -> Result<Self> {
        let t = raw.trim().to_ascii_lowercase();
        if t.starts_with("4.1") || t == "v41" || t == "v4.1" {
            Ok(SpineVersion::V41)
        } else if t.starts_with("4.3") || t == "4" || t == "v43" || t == "v4.3" {
            Ok(SpineVersion::V43)
        } else if t.starts_with("3.8") || t == "3" || t == "v38" || t == "v3.8" {
            Ok(SpineVersion::V38)
        } else {
            bail!("Phiên bản export không hợp lệ: `{raw}`. Chọn `3.8.75`, `4.1.24` hoặc `4.3.26`.")
        }
    }
}

/// Detect version & optional raw version string from a parsed skeleton JSON document.
pub fn detect_json_version(doc: &Value) -> (SpineVersion, Option<String>) {
    if let Some(ver) = doc
        .get("skeleton")
        .and_then(|s| s.get("spine"))
        .and_then(Value::as_str)
    {
        let trimmed = ver.trim().to_owned();
        if crate::codec_v41::is_spine_41_version(&trimmed) {
            return (SpineVersion::V41, Some(trimmed));
        }
        if trimmed.starts_with("4.3.") {
            return (SpineVersion::V43, Some(trimmed));
        }
        if trimmed.starts_with("3.") {
            return (SpineVersion::V38, Some(trimmed));
        }
        return (SpineVersion::V38, Some(trimmed));
    }
    if doc.get("constraints").and_then(Value::as_array).is_some() {
        return (SpineVersion::V43, None);
    }
    (SpineVersion::V38, None)
}

fn peek_varint(bytes: &[u8], pos: &mut usize) -> Option<usize> {
    let mut r = 0usize;
    let mut shift = 0usize;
    for _ in 0..5 {
        let b = *bytes.get(*pos)?;
        *pos += 1;
        r |= usize::from(b & 0x7F) << shift;
        if (b & 0x80) == 0 {
            return Some(r);
        }
        shift += 7;
    }
    None
}

fn peek_str(bytes: &[u8], pos: &mut usize) -> Option<String> {
    let len = peek_varint(bytes, pos)?;
    if len == 0 {
        return None;
    }
    if len == 1 {
        return Some(String::new());
    }
    let byte_len = len - 1;
    let slice = bytes.get(*pos..(*pos + byte_len))?;
    *pos += byte_len;
    std::str::from_utf8(slice).ok().map(str::to_owned)
}

/// Detect whether raw `.skel` binary bytes belong to Spine `4.x` or Spine `3.8`.
pub fn detect_skel_version_bytes(bytes: &[u8]) -> (SpineVersion, Option<String>) {
    // Spine 4.x starts with 8 raw hash bytes followed by varint-prefixed version string.
    if bytes.len() > 10 {
        let mut p4 = 8usize;
        if let Some(ver) = peek_str(bytes, &mut p4) {
            if ver.len() <= 32 {
                if crate::codec_v41::is_spine_41_version(&ver) {
                    return (SpineVersion::V41, Some(ver));
                }
                if ver.starts_with("4.3.") {
                    return (SpineVersion::V43, Some(ver));
                }
            }
        }
    }
    // Spine 3.8 starts with varint-prefixed hash string followed by version string.
    let mut p3 = 0usize;
    if peek_str(bytes, &mut p3).is_some() {
        if let Some(ver) = peek_str(bytes, &mut p3) {
            if ver.starts_with("3.") && ver.len() <= 32 {
                return (SpineVersion::V38, Some(ver));
            }
            return (SpineVersion::V38, Some(ver));
        }
    }
    (SpineVersion::V38, None)
}

/// Fast scan of a JSON prefix for `"skeleton": { ... "spine": "<ver>" }`.
/// Returns `Some(version_str)` when the header field is found without constructing a JSON AST.
fn extract_json_spine_version_fast(bytes: &[u8]) -> Option<String> {
    let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let text = std::str::from_utf8(trimmed).ok()?;
    let mut cur = text.trim_start();
    if !cur.starts_with('{') {
        return None;
    }
    let skel_pos = cur.find("\"skeleton\"")?;
    cur = &cur[skel_pos + "\"skeleton\"".len()..];
    cur = cur.trim_start();
    if !cur.starts_with(':') {
        return None;
    }
    cur = cur[1..].trim_start();
    if !cur.starts_with('{') {
        return None;
    }
    // Find matching closing brace of the `"skeleton"` object (respecting string literals)
    let mut depth = 0usize;
    let mut in_str = false;
    let mut escaped = false;
    let mut end_idx = cur.len();
    for (i, ch) in cur.char_indices() {
        if in_str {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => depth += 1,
            '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    end_idx = i + 1;
                    break;
                }
            }
            _ => {}
        }
    }
    let skel_block = &cur[..end_idx];
    let spine_pos = skel_block.find("\"spine\"")?;
    let mut rest = skel_block[spine_pos + "\"spine\"".len()..].trim_start();
    if !rest.starts_with(':') {
        return None;
    }
    rest = rest[1..].trim_start();
    if !rest.starts_with('"') {
        return None;
    }
    rest = &rest[1..];
    let close = rest.find('"')?;
    let ver = rest[..close].trim();
    if ver.is_empty() || ver.len() > 64 || ver.contains('\\') {
        return None;
    }
    Some(ver.to_owned())
}

/// Classify a raw Spine version string (e.g. `"3.8.75"`, `"4.1.24"`, `"4.3.26"`).
pub fn classify_version_str(ver: &str) -> (SpineVersion, Option<String>) {
    let trimmed = ver.trim();
    if trimmed.is_empty() {
        return (SpineVersion::V38, None);
    }
    if crate::codec_v41::is_spine_41_version(trimmed) {
        (SpineVersion::V41, Some(trimmed.to_owned()))
    } else if trimmed.starts_with("4.3.") || trimmed == "4.3" {
        (SpineVersion::V43, Some(trimmed.to_owned()))
    } else {
        (SpineVersion::V38, Some(trimmed.to_owned()))
    }
}

/// Auto-detect version of a skeleton file (`.json`, `.skel`, `.spine`) using header-only reads.
pub fn detect_skeleton_version(path: &Path) -> Result<(SpineVersion, Option<String>)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "json" {
        // Fast path: read only the first 32 KiB to extract `skeleton.spine` without parsing multi-MB JSON.
        let prefix = crate::vfs::read_prefix(path, 32 * 1024)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        if let Some(ver) = extract_json_spine_version_fast(&prefix) {
            return Ok(classify_version_str(&ver));
        }
        // Fallback: read the full file if `"skeleton"` wasn't in the first 32 KiB.
        let full =
            crate::vfs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
        let trimmed = full.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(&full);
        let val: Value = serde_json::from_slice(trimmed)
            .with_context(|| format!("Invalid JSON in {}", path.display()))?;
        Ok(detect_json_version(&val))
    } else {
        // Binary header is always within the first 512 bytes (8-byte hash + short version string).
        let hdr = crate::vfs::read_prefix(path, 512)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        Ok(detect_skel_version_bytes(&hdr))
    }
}

// ── Binary Reader/Writer primitives ───────────────────────────────────────────

struct BinReader<'a> {
    b: &'a [u8],
    pos: usize,
    strings: Vec<String>,
}

impl<'a> BinReader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self {
            b,
            pos: 0,
            strings: Vec::new(),
        }
    }

    fn read_u8(&mut self) -> Result<u8> {
        let v = *self
            .b
            .get(self.pos)
            .ok_or_else(|| anyhow::anyhow!("Unexpected EOF at {}", self.pos))?;
        self.pos += 1;
        Ok(v)
    }

    fn read_bool(&mut self) -> Result<bool> {
        Ok(self.read_u8()? != 0)
    }

    fn read_f32(&mut self) -> Result<f32> {
        let slice = self
            .b
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| anyhow::anyhow!("Unexpected EOF reading f32 at {}", self.pos))?;
        self.pos += 4;
        Ok(f32::from_be_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn read_varint(&mut self, optimize_positive: bool) -> Result<i32> {
        let mut r = 0u32;
        let mut shift = 0u32;
        for _ in 0..5 {
            let b = self.read_u8()?;
            r |= u32::from(b & 0x7F) << shift;
            if (b & 0x80) == 0 {
                return Ok(if optimize_positive {
                    r as i32
                } else {
                    ((r >> 1) ^ (-(r as i32 & 1)) as u32) as i32
                });
            }
            shift += 7;
        }
        bail!("Malformed varint at {}", self.pos)
    }

    fn read_string(&mut self) -> Result<Option<String>> {
        let n = self.read_varint(true)? as usize;
        if n == 0 {
            return Ok(None);
        }
        if n == 1 {
            return Ok(Some(String::new()));
        }
        let len = n - 1;
        let slice = self
            .b
            .get(self.pos..self.pos + len)
            .ok_or_else(|| anyhow::anyhow!("Unexpected EOF reading string at {}", self.pos))?;
        self.pos += len;
        let s = std::str::from_utf8(slice)
            .with_context(|| format!("Invalid UTF-8 string in skel at {}", self.pos - len))?;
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
            .ok_or_else(|| anyhow::anyhow!("String ref {idx} out of bounds"))
    }

    fn read_rgba_hex(&mut self) -> Result<String> {
        let r = self.read_u8()?;
        let g = self.read_u8()?;
        let b = self.read_u8()?;
        let a = self.read_u8()?;
        Ok(format!("{r:02x}{g:02x}{b:02x}{a:02x}"))
    }

    fn read_rgb_bytes(&mut self) -> Result<[u8; 3]> {
        Ok([self.read_u8()?, self.read_u8()?, self.read_u8()?])
    }

    fn read_bytes(&mut self, n: usize) -> Result<&'a [u8]> {
        let slice = self
            .b
            .get(self.pos..self.pos + n)
            .ok_or_else(|| anyhow::anyhow!("Unexpected EOF at {}", self.pos))?;
        self.pos += n;
        Ok(slice)
    }

    fn read_curve(&mut self, fi: usize, dims: usize) -> Result<Option<Value>> {
        if fi == 0 {
            return Ok(None);
        }
        match self.read_u8()? {
            0 => Ok(None),
            1 => Ok(Some(Value::String("stepped".to_owned()))),
            2 => {
                let mut arr = Vec::with_capacity(4 * dims);
                for _ in 0..(4 * dims) {
                    arr.push(f32_json(self.read_f32()?));
                }
                Ok(Some(Value::Array(arr)))
            }
            other => bail!("Unknown curve type {other} at {}", self.pos - 1),
        }
    }
}

struct BinWriter {
    b: Vec<u8>,
    string_map: HashMap<String, usize>,
    strings: Vec<String>,
}

impl BinWriter {
    fn new() -> Self {
        Self {
            b: Vec::with_capacity(8192),
            string_map: HashMap::new(),
            strings: Vec::new(),
        }
    }

    fn intern_opt(&mut self, s: Option<&str>) {
        if let Some(text) = s {
            if !self.string_map.contains_key(text) {
                let idx = self.strings.len() + 1;
                self.strings.push(text.to_owned());
                self.string_map.insert(text.to_owned(), idx);
            }
        }
    }

    fn write_u8(&mut self, v: u8) {
        self.b.push(v);
    }

    fn write_bool(&mut self, v: bool) {
        self.b.push(if v { 1 } else { 0 });
    }

    fn write_f32(&mut self, v: f32) {
        self.b.extend_from_slice(&v.to_be_bytes());
    }

    fn write_varint(&mut self, val: i32, optimize_positive: bool) {
        let mut v = if optimize_positive {
            val as u32
        } else {
            ((val << 1) ^ (val >> 31)) as u32
        };
        loop {
            if (v & !0x7F) == 0 {
                self.b.push(v as u8);
                break;
            }
            self.b.push(((v & 0x7F) | 0x80) as u8);
            v >>= 7;
        }
    }

    fn write_string(&mut self, s: Option<&str>) {
        match s {
            None => self.write_varint(0, true),
            Some("") => self.write_varint(1, true),
            Some(text) => {
                let bytes = text.as_bytes();
                self.write_varint((bytes.len() + 1) as i32, true);
                self.b.extend_from_slice(bytes);
            }
        }
    }

    fn write_string_ref(&mut self, s: Option<&str>) {
        match s.and_then(|t| self.string_map.get(t).copied()) {
            Some(idx) => self.write_varint(idx as i32, true),
            None => self.write_varint(0, true),
        }
    }

    fn write_rgba_bytes(&mut self, rgba: [u8; 4]) {
        self.b.extend_from_slice(&rgba);
    }

    fn write_rgb_bytes(&mut self, rgb: [u8; 3]) {
        self.b.extend_from_slice(&rgb);
    }

    fn write_curve_bytes(&mut self, curve: Option<&Value>, dims: usize) {
        match curve {
            None => self.write_u8(0),
            Some(Value::String(s)) if s == "stepped" => self.write_u8(1),
            Some(Value::String(s)) if s == "linear" => self.write_u8(0),
            Some(Value::Array(arr)) if arr.len() >= 4 => {
                self.write_u8(2);
                for d in 0..dims {
                    let base = (d * 4).min(arr.len() - 4);
                    for k in 0..4 {
                        self.write_f32(
                            arr.get(base + k).and_then(Value::as_f64).unwrap_or(0.0) as f32
                        );
                    }
                }
            }
            _ => self.write_u8(0),
        }
    }
}

fn f32_json(v: f32) -> Value {
    json!(f64::from(v))
}

fn parse_hex_rgba(s: &str, default: [u8; 4]) -> [u8; 4] {
    let clean = s.trim().trim_start_matches('#');
    if clean.len() == 8 {
        if let Ok(v) = u32::from_str_radix(clean, 16) {
            return v.to_be_bytes();
        }
    } else if clean.len() == 6 {
        if let Ok(v) = u32::from_str_radix(clean, 16) {
            let b = v.to_be_bytes();
            return [b[1], b[2], b[3], 0xff];
        }
    }
    default
}

fn parse_hex_rgb(s: &str, default: [u8; 3]) -> [u8; 3] {
    let [r, g, b, _] = parse_hex_rgba(s, [default[0], default[1], default[2], 0xff]);
    [r, g, b]
}

fn count_bezier(frames: &[Value], dims: usize) -> usize {
    frames
        .iter()
        .take(frames.len().saturating_sub(1))
        .filter(|f| f.get("curve").and_then(Value::as_array).is_some())
        .count()
        * dims
}

// ── Const lookup tables ───────────────────────────────────────────────────────

const INHERIT_NAMES: [&str; 5] = [
    "normal",
    "onlyTranslation",
    "noRotationOrReflection",
    "noScale",
    "noScaleOrReflection",
];

const BLEND_NAMES: [&str; 4] = ["normal", "additive", "multiply", "screen"];

const TR_PROP_NAMES: [&str; 6] = ["rotate", "x", "y", "scaleX", "scaleY", "shearY"];
const TR_OFF_NAMES: [&str; 6] = ["rotation", "x", "y", "scaleX", "scaleY", "shearY"];
const TR_MIX_NAMES: [&str; 6] = [
    "mixRotate",
    "mixX",
    "mixY",
    "mixScaleX",
    "mixScaleY",
    "mixShearY",
];

const PHYS_NAMES: [&str; 6] = ["x", "y", "rotate", "scaleX", "shearX", "limit"];
const PHYS_GLOBAL_KEYS: [&str; 7] = [
    "inertiaGlobal",
    "strengthGlobal",
    "dampingGlobal",
    "massGlobal",
    "windGlobal",
    "gravityGlobal",
    "mixGlobal",
];
const PHYS_TL_NAMES: [&str; 8] = [
    "inertia", "strength", "damping", "mass", "wind", "gravity", "mix", "reset",
];

fn inherit_to_idx(name: &str) -> u8 {
    INHERIT_NAMES.iter().position(|&x| x == name).unwrap_or(0) as u8
}

fn blend_to_idx(name: &str) -> i32 {
    BLEND_NAMES.iter().position(|&x| x == name).unwrap_or(0) as i32
}

fn tr_prop_id(name: &str) -> u8 {
    TR_PROP_NAMES.iter().position(|&x| x == name).unwrap_or(0) as u8
}

// ── Spine 4.3 Binary Reader ───────────────────────────────────────────────────

fn read_vertices_43(r: &mut BinReader<'_>, weighted: bool) -> Result<(usize, Vec<Value>)> {
    let vc = r.read_varint(true)? as usize;
    let mut verts = Vec::new();
    if weighted {
        let _wlen = r.read_varint(true)?;
        for _ in 0..vc {
            let bc = r.read_varint(true)? as usize;
            verts.push(json!(bc as f64));
            for _ in 0..bc {
                let bi = r.read_varint(true)?;
                let vx = r.read_f32()?;
                let vy = r.read_f32()?;
                let w = r.read_f32()?;
                verts.push(json!(bi as f64));
                verts.push(f32_json(vx));
                verts.push(f32_json(vy));
                verts.push(f32_json(w));
            }
        }
    } else {
        verts.reserve(vc * 2);
        for _ in 0..(vc * 2) {
            verts.push(f32_json(r.read_f32()?));
        }
    }
    Ok((vc, verts))
}

fn read_skin_slots_43(
    r: &mut BinReader<'_>,
    slot_cnt: usize,
    slots: &[String],
    skin_names: &[String],
    noness: bool,
) -> Result<Map<String, Value>> {
    let mut slots_obj = Map::new();
    for _ in 0..slot_cnt {
        let si = r.read_varint(true)? as usize;
        let slot_name = slots
            .get(si)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Slot index {si} out of range"))?;
        let ac = r.read_varint(true)? as usize;
        let mut att_map = Map::new();
        for _ in 0..ac {
            let key = r
                .read_string_ref()?
                .ok_or_else(|| anyhow::anyhow!("Null attachment key"))?;
            let flags = r.read_u8()?;
            let atype = flags & 0x07;
            let name = if (flags & 0x08) != 0 {
                r.read_string_ref()?
            } else {
                None
            };
            let mut obj = Map::new();
            if let Some(ref n) = name {
                if n != &key {
                    obj.insert("name".to_owned(), Value::String(n.clone()));
                }
            }
            match atype {
                0 => {
                    // Region
                    if (flags & 0x10) != 0 {
                        if let Some(p) = r.read_string_ref()? {
                            obj.insert("path".to_owned(), Value::String(p));
                        }
                    }
                    if (flags & 0x20) != 0 {
                        let c = r.read_rgba_hex()?;
                        if c != "ffffffff" {
                            obj.insert("color".to_owned(), Value::String(c));
                        }
                    }
                    if (flags & 0x40) != 0 {
                        // Sequence placeholder if ever encountered
                        let count = r.read_varint(true)?;
                        let start = r.read_varint(true)?;
                        let digits = r.read_varint(true)?;
                        let setup = r.read_varint(true)?;
                        obj.insert(
                            "sequence".to_owned(),
                            json!({ "count": count, "start": start, "digits": digits, "setupIndex": setup }),
                        );
                    }
                    let rot = if (flags & 0x80) != 0 {
                        r.read_f32()?
                    } else {
                        0.0
                    };
                    let x = r.read_f32()?;
                    let y = r.read_f32()?;
                    let sx = r.read_f32()?;
                    let sy = r.read_f32()?;
                    let w = r.read_f32()?;
                    let h = r.read_f32()?;
                    if x.abs() > 1e-6 {
                        obj.insert("x".to_owned(), f32_json(x));
                    }
                    if y.abs() > 1e-6 {
                        obj.insert("y".to_owned(), f32_json(y));
                    }
                    if rot.abs() > 1e-6 {
                        obj.insert("rotation".to_owned(), f32_json(rot));
                    }
                    if (sx - 1.0).abs() > 1e-6 {
                        obj.insert("scaleX".to_owned(), f32_json(sx));
                    }
                    if (sy - 1.0).abs() > 1e-6 {
                        obj.insert("scaleY".to_owned(), f32_json(sy));
                    }
                    obj.insert("width".to_owned(), f32_json(w));
                    obj.insert("height".to_owned(), f32_json(h));
                }
                1 => {
                    // BoundingBox
                    obj.insert("type".to_owned(), json!("boundingbox"));
                    let color = if (flags & 0x20) != 0 {
                        Some(r.read_rgba_hex()?)
                    } else {
                        None
                    };
                    let (vc, verts) = read_vertices_43(r, (flags & 0x80) != 0)?;
                    let trail_col = if noness && (flags & 0x20) == 0 {
                        Some(r.read_rgba_hex()?)
                    } else {
                        None
                    };
                    obj.insert("vertexCount".to_owned(), json!(vc));
                    obj.insert("vertices".to_owned(), Value::Array(verts));
                    if let Some(c) = color.or(trail_col) {
                        if c != "ffffffff" && c != "60f000ff" {
                            obj.insert("color".to_owned(), Value::String(c));
                        }
                    }
                }
                2 => {
                    // Mesh
                    obj.insert("type".to_owned(), json!("mesh"));
                    if (flags & 0x10) != 0 {
                        if let Some(p) = r.read_string_ref()? {
                            obj.insert("path".to_owned(), Value::String(p));
                        }
                    }
                    if (flags & 0x20) != 0 {
                        let c = r.read_rgba_hex()?;
                        if c != "ffffffff" {
                            obj.insert("color".to_owned(), Value::String(c));
                        }
                    }
                    let hull = r.read_varint(true)? as usize;
                    let (vc, verts) = read_vertices_43(r, (flags & 0x80) != 0)?;
                    let mut uvs = Vec::with_capacity(vc * 2);
                    for _ in 0..(vc * 2) {
                        uvs.push(f32_json(r.read_f32()?));
                    }
                    let tc = (vc * 2).saturating_sub(hull + 2) * 3;
                    let mut tris = Vec::with_capacity(tc);
                    for _ in 0..tc {
                        tris.push(json!(r.read_varint(true)?));
                    }
                    let seq_flag = r.read_u8()?;
                    if seq_flag != 0 {
                        let count = r.read_varint(true)?;
                        let start = r.read_varint(true)?;
                        let digits = r.read_varint(true)?;
                        let setup = r.read_varint(true)?;
                        obj.insert(
                            "sequence".to_owned(),
                            json!({ "count": count, "start": start, "digits": digits, "setupIndex": setup }),
                        );
                    }
                    let ec = r.read_varint(true)? as usize;
                    let mut edges = Vec::with_capacity(ec);
                    for _ in 0..ec {
                        edges.push(json!(r.read_varint(true)?));
                    }
                    obj.insert("uvs".to_owned(), Value::Array(uvs));
                    obj.insert("triangles".to_owned(), Value::Array(tris));
                    obj.insert("vertices".to_owned(), Value::Array(verts));
                    obj.insert("hull".to_owned(), json!(hull));
                    if !edges.is_empty() {
                        obj.insert("edges".to_owned(), Value::Array(edges));
                    }
                    if noness {
                        obj.insert("width".to_owned(), f32_json(r.read_f32()?));
                        obj.insert("height".to_owned(), f32_json(r.read_f32()?));
                    }
                }
                3 => {
                    // LinkedMesh
                    obj.insert("type".to_owned(), json!("linkedmesh"));
                    if (flags & 0x10) != 0 {
                        if let Some(p) = r.read_string_ref()? {
                            obj.insert("path".to_owned(), Value::String(p));
                        }
                    }
                    if (flags & 0x20) != 0 {
                        let c = r.read_rgba_hex()?;
                        if c != "ffffffff" {
                            obj.insert("color".to_owned(), Value::String(c));
                        }
                    }
                    let skin_idx = r.read_varint(true)? as usize;
                    if let Some(sn) = skin_names.get(skin_idx) {
                        obj.insert("skin".to_owned(), Value::String(sn.clone()));
                    }
                    if let Some(src) = r.read_string_ref()? {
                        obj.insert("source".to_owned(), Value::String(src));
                    }
                    if (flags & 0x80) == 0 {
                        obj.insert("timelines".to_owned(), Value::Bool(false));
                    }
                    if (flags & 0x40) != 0 {
                        let count = r.read_varint(true)?;
                        let start = r.read_varint(true)?;
                        let digits = r.read_varint(true)?;
                        let setup = r.read_varint(true)?;
                        obj.insert(
                            "sequence".to_owned(),
                            json!({ "count": count, "start": start, "digits": digits, "setupIndex": setup }),
                        );
                    }
                    if noness {
                        obj.insert("width".to_owned(), f32_json(r.read_f32()?));
                        obj.insert("height".to_owned(), f32_json(r.read_f32()?));
                    }
                }
                4 => {
                    // Path attachment
                    obj.insert("type".to_owned(), json!("path"));
                    let closed = (flags & 0x10) != 0;
                    let const_speed = (flags & 0x20) != 0;
                    let (vc, verts) = read_vertices_43(r, (flags & 0x80) != 0)?;
                    let lc = vc / 3;
                    let mut lengths = Vec::with_capacity(lc);
                    for _ in 0..lc {
                        lengths.push(f32_json(r.read_f32()?));
                    }
                    if closed {
                        obj.insert("closed".to_owned(), json!(true));
                    }
                    if !const_speed {
                        obj.insert("constantSpeed".to_owned(), json!(false));
                    }
                    obj.insert("lengths".to_owned(), Value::Array(lengths));
                    obj.insert("vertexCount".to_owned(), json!(vc));
                    obj.insert("vertices".to_owned(), Value::Array(verts));
                    if noness {
                        let c = r.read_rgba_hex()?;
                        if c != "ff7f00ff" {
                            obj.insert("color".to_owned(), Value::String(c));
                        }
                    }
                }
                5 => {
                    // Point
                    obj.insert("type".to_owned(), json!("point"));
                    let rot = r.read_f32()?;
                    let x = r.read_f32()?;
                    let y = r.read_f32()?;
                    if x.abs() > 1e-6 {
                        obj.insert("x".to_owned(), f32_json(x));
                    }
                    if y.abs() > 1e-6 {
                        obj.insert("y".to_owned(), f32_json(y));
                    }
                    if rot.abs() > 1e-6 {
                        obj.insert("rotation".to_owned(), f32_json(rot));
                    }
                    if noness {
                        let c = r.read_rgba_hex()?;
                        if c != "f1f100ff" {
                            obj.insert("color".to_owned(), Value::String(c));
                        }
                    }
                }
                6 => {
                    // Clipping
                    obj.insert("type".to_owned(), json!("clipping"));
                    let end_idx = r.read_varint(true)? as usize;
                    if let Some(es) = slots.get(end_idx) {
                        obj.insert("end".to_owned(), Value::String(es.clone()));
                    }
                    let (vc, verts) = read_vertices_43(r, (flags & 0x80) != 0)?;
                    obj.insert("vertexCount".to_owned(), json!(vc));
                    obj.insert("vertices".to_owned(), Value::Array(verts));
                    if noness {
                        let c = r.read_rgba_hex()?;
                        obj.insert("color".to_owned(), Value::String(c));
                    }
                }
                other => bail!("Unsupported Spine 4.3 attachment type {other}"),
            }
            att_map.insert(key, Value::Object(obj));
        }
        slots_obj.insert(slot_name, Value::Object(att_map));
    }
    Ok(slots_obj)
}

/// Decode a Spine `4.3.x` binary `.skel` byte slice into a Spine `4.3.x` JSON document.
pub fn read_skel_43_to_json(bytes: &[u8]) -> Result<Value> {
    let mut r = BinReader::new(bytes);
    let hash_bytes = r.read_bytes(8)?;
    let hash_b64 = STANDARD_NO_PAD.encode(hash_bytes);
    let version = r.read_string()?.unwrap_or_else(|| "4.3.26".to_owned());
    let x = r.read_f32()?;
    let y = r.read_f32()?;
    let width = r.read_f32()?;
    let height = r.read_f32()?;
    let ref_scale = r.read_f32()?;
    let noness = r.read_bool()?;
    let (fps, images, audio) = if noness {
        (r.read_f32()?, r.read_string()?, r.read_string()?)
    } else {
        (30.0, None, None)
    };

    let mut skel_obj = Map::new();
    skel_obj.insert("hash".to_owned(), Value::String(hash_b64));
    skel_obj.insert("spine".to_owned(), Value::String(version));
    if x != 0.0 {
        skel_obj.insert("x".to_owned(), f32_json(x));
    }
    if y != 0.0 {
        skel_obj.insert("y".to_owned(), f32_json(y));
    }
    if width != 0.0 {
        skel_obj.insert("width".to_owned(), f32_json(width));
    }
    if height != 0.0 {
        skel_obj.insert("height".to_owned(), f32_json(height));
    }
    if (ref_scale - 100.0).abs() > 1e-4 {
        skel_obj.insert("referenceScale".to_owned(), f32_json(ref_scale));
    }
    if (fps - 30.0).abs() > 1e-4 {
        skel_obj.insert("fps".to_owned(), f32_json(fps));
    }
    if let Some(imgs) = images {
        skel_obj.insert("images".to_owned(), Value::String(imgs));
    }
    match audio {
        Some(a) => {
            skel_obj.insert("audio".to_owned(), Value::String(a));
        }
        None if noness => {
            skel_obj.insert("audio".to_owned(), Value::Null);
        }
        None => {}
    }

    let str_count = r.read_varint(true)? as usize;
    let mut strings = Vec::with_capacity(str_count);
    for _ in 0..str_count {
        strings.push(r.read_string()?.unwrap_or_default());
    }
    r.strings = strings;

    // Bones
    let bone_count = r.read_varint(true)? as usize;
    let mut bone_names: Vec<String> = Vec::with_capacity(bone_count);
    let mut bones_json = Vec::with_capacity(bone_count);
    for i in 0..bone_count {
        let name = r.read_string()?.unwrap_or_default();
        let parent_idx = if i > 0 {
            Some(r.read_varint(true)? as usize)
        } else {
            None
        };
        let rot = r.read_f32()?;
        let bx = r.read_f32()?;
        let by = r.read_f32()?;
        let sx = r.read_f32()?;
        let sy = r.read_f32()?;
        let shx = r.read_f32()?;
        let shy = r.read_f32()?;
        let inherit = r.read_u8()? as usize;
        let len = r.read_f32()?;
        let skin_req = r.read_bool()?;
        let (color, icon, visible) = if noness {
            let col = r.read_rgba_hex()?;
            let ic = r.read_string()?;
            let _f1 = r.read_f32()?;
            let _f2 = r.read_f32()?;
            let vis = r.read_bool()?;
            (Some(col), ic, vis)
        } else {
            (None, None, true)
        };

        let mut bobj = Map::new();
        bobj.insert("name".to_owned(), Value::String(name.clone()));
        if let Some(pi) = parent_idx {
            if let Some(pname) = bone_names.get(pi) {
                bobj.insert("parent".to_owned(), Value::String(pname.clone()));
            }
        }
        if len.abs() > 1e-6 {
            bobj.insert("length".to_owned(), f32_json(len));
        }
        if rot.abs() > 1e-6 {
            bobj.insert("rotation".to_owned(), f32_json(rot));
        }
        if bx.abs() > 1e-6 {
            bobj.insert("x".to_owned(), f32_json(bx));
        }
        if by.abs() > 1e-6 {
            bobj.insert("y".to_owned(), f32_json(by));
        }
        if (sx - 1.0).abs() > 1e-6 {
            bobj.insert("scaleX".to_owned(), f32_json(sx));
        }
        if (sy - 1.0).abs() > 1e-6 {
            bobj.insert("scaleY".to_owned(), f32_json(sy));
        }
        if shx.abs() > 1e-6 {
            bobj.insert("shearX".to_owned(), f32_json(shx));
        }
        if shy.abs() > 1e-6 {
            bobj.insert("shearY".to_owned(), f32_json(shy));
        }
        if inherit != 0 {
            if let Some(iname) = INHERIT_NAMES.get(inherit) {
                bobj.insert("inherit".to_owned(), json!(iname));
            }
        }
        if skin_req {
            bobj.insert("skin".to_owned(), json!(true));
        }
        if let Some(c) = color {
            if c != "9b9b9bff" {
                bobj.insert("color".to_owned(), Value::String(c));
            }
        }
        if let Some(ic) = icon {
            if !ic.is_empty() {
                bobj.insert("icon".to_owned(), Value::String(ic));
            }
        }
        if !visible {
            bobj.insert("visible".to_owned(), json!(false));
        }

        bone_names.push(name);
        bones_json.push(Value::Object(bobj));
    }

    // Slots
    let slot_count = r.read_varint(true)? as usize;
    let mut slot_names = Vec::with_capacity(slot_count);
    let mut slots_json = Vec::with_capacity(slot_count);
    for _ in 0..slot_count {
        let name = r.read_string()?.unwrap_or_default();
        let bi = r.read_varint(true)? as usize;
        let col = r.read_rgba_hex()?;
        let dark = r.read_rgba_hex()?;
        let att = r.read_string_ref()?;
        let blend = r.read_varint(true)? as usize;
        let vis = if noness { r.read_bool()? } else { true };

        let mut sobj = Map::new();
        sobj.insert("name".to_owned(), Value::String(name.clone()));
        if let Some(bn) = bone_names.get(bi) {
            sobj.insert("bone".to_owned(), Value::String(bn.clone()));
        }
        if col != "ffffffff" {
            sobj.insert("color".to_owned(), Value::String(col));
        }
        if dark != "ffffffff" {
            sobj.insert("dark".to_owned(), Value::String(dark[..6].to_owned()));
        }
        if let Some(an) = att {
            sobj.insert("attachment".to_owned(), Value::String(an));
        }
        if blend != 0 {
            if let Some(bm) = BLEND_NAMES.get(blend) {
                sobj.insert("blend".to_owned(), json!(bm));
            }
        }
        if !vis {
            sobj.insert("visible".to_owned(), json!(false));
        }
        slot_names.push(name);
        slots_json.push(Value::Object(sobj));
    }

    // Constraints
    let con_count = r.read_varint(true)? as usize;
    let mut constraint_names = Vec::with_capacity(con_count);
    let mut constraint_types = Vec::with_capacity(con_count);
    let mut constraints_json = Vec::with_capacity(con_count);
    for _ in 0..con_count {
        let cname = r.read_string()?.unwrap_or_default();
        let ctype = r.read_u8()?;
        let mut cobj = Map::new();
        match ctype {
            0 => {
                cobj.insert("type".to_owned(), json!("ik"));
                cobj.insert("name".to_owned(), Value::String(cname.clone()));
                let nb = r.read_varint(true)? as usize;
                let mut cb = Vec::with_capacity(nb);
                for _ in 0..nb {
                    let bi = r.read_varint(true)? as usize;
                    cb.push(Value::String(bone_names[bi].clone()));
                }
                let target = bone_names[r.read_varint(true)? as usize].clone();
                cobj.insert("target".to_owned(), Value::String(target));
                cobj.insert("bones".to_owned(), Value::Array(cb));
                let flags = r.read_u8()?;
                if (flags & 0x01) != 0 {
                    cobj.insert("skin".to_owned(), json!(true));
                }
                if (flags & 0x02) != 0 {
                    cobj.insert("uniform".to_owned(), json!(true));
                }
                if (flags & 0x04) != 0 {
                    cobj.insert("bendPositive".to_owned(), json!(false));
                }
                if (flags & 0x08) != 0 {
                    cobj.insert("compress".to_owned(), json!(true));
                }
                if (flags & 0x10) != 0 {
                    cobj.insert("stretch".to_owned(), json!(true));
                }
                let mix = if (flags & 0x20) != 0 {
                    1.0
                } else if (flags & 0x40) != 0 {
                    0.0
                } else {
                    r.read_f32()?
                };
                if (mix - 1.0).abs() > 1e-6 {
                    cobj.insert("mix".to_owned(), f32_json(mix));
                }
                if (flags & 0x80) != 0 {
                    let soft = r.read_f32()?;
                    if soft.abs() > 1e-6 {
                        cobj.insert("softness".to_owned(), f32_json(soft));
                    }
                }
                constraint_types.push(0);
            }
            1 => {
                cobj.insert("type".to_owned(), json!("path"));
                cobj.insert("name".to_owned(), Value::String(cname.clone()));
                let nb = r.read_varint(true)? as usize;
                let mut cb = Vec::with_capacity(nb);
                for _ in 0..nb {
                    let bi = r.read_varint(true)? as usize;
                    cb.push(Value::String(bone_names[bi].clone()));
                }
                let si = r.read_varint(true)? as usize;
                cobj.insert("slot".to_owned(), Value::String(slot_names[si].clone()));
                cobj.insert("bones".to_owned(), Value::Array(cb));
                let flags = r.read_u8()?;
                if (flags & 0x01) != 0 {
                    cobj.insert("skin".to_owned(), json!(true));
                }
                let pos_mode = (flags >> 1) & 0x01;
                let spc_mode = (flags >> 2) & 0x03;
                let rot_mode = (flags >> 4) & 0x03;
                if pos_mode == 0 {
                    cobj.insert("positionMode".to_owned(), json!("fixed"));
                }
                if let Some(sm) =
                    ["length", "fixed", "percent", "proportional"].get(spc_mode as usize)
                {
                    if *sm != "length" {
                        cobj.insert("spacingMode".to_owned(), json!(sm));
                    }
                }
                if let Some(rm) = ["tangent", "chain", "chainScale"].get(rot_mode as usize) {
                    if *rm != "tangent" {
                        cobj.insert("rotateMode".to_owned(), json!(rm));
                    }
                }
                if (flags & 0x40) != 0 {
                    cobj.insert("rotation".to_owned(), f32_json(r.read_f32()?));
                }
                let position = r.read_f32()?;
                let spacing = r.read_f32()?;
                let mix_rot = r.read_f32()?;
                let mix_x = r.read_f32()?;
                let mix_y = r.read_f32()?;
                if position.abs() > 1e-6 {
                    cobj.insert("position".to_owned(), f32_json(position));
                }
                if spacing.abs() > 1e-6 {
                    cobj.insert("spacing".to_owned(), f32_json(spacing));
                }
                if (mix_rot - 1.0).abs() > 1e-6 {
                    cobj.insert("mixRotate".to_owned(), f32_json(mix_rot));
                }
                if (mix_x - 1.0).abs() > 1e-6 {
                    cobj.insert("mixX".to_owned(), f32_json(mix_x));
                }
                if (mix_y - 1.0).abs() > 1e-6 {
                    cobj.insert("mixY".to_owned(), f32_json(mix_y));
                }
                constraint_types.push(1);
            }
            2 => {
                cobj.insert("type".to_owned(), json!("transform"));
                cobj.insert("name".to_owned(), Value::String(cname.clone()));
                let nb = r.read_varint(true)? as usize;
                let mut cb = Vec::with_capacity(nb);
                for _ in 0..nb {
                    let bi = r.read_varint(true)? as usize;
                    cb.push(Value::String(bone_names[bi].clone()));
                }
                let src = bone_names[r.read_varint(true)? as usize].clone();
                let flags = r.read_u8()?;
                if (flags & 0x01) != 0 {
                    cobj.insert("skin".to_owned(), json!(true));
                }
                if (flags & 0x02) != 0 {
                    cobj.insert("localSource".to_owned(), json!(true));
                }
                if (flags & 0x04) != 0 {
                    cobj.insert("localTarget".to_owned(), json!(true));
                }
                if (flags & 0x08) != 0 {
                    cobj.insert("additive".to_owned(), json!(true));
                }
                if (flags & 0x10) != 0 {
                    cobj.insert("clamp".to_owned(), json!(true));
                }
                cobj.insert("source".to_owned(), Value::String(src));
                cobj.insert("bones".to_owned(), Value::Array(cb));

                let pcount = (flags >> 5) as usize;
                let mut props_obj = Map::new();
                let mut active_props = [false; 6];
                for _ in 0..pcount {
                    let from_id = r.read_u8()? as usize;
                    let from_off = r.read_f32()?;
                    let tc = r.read_varint(true)? as usize;
                    let mut to_obj = Map::new();
                    for _ in 0..tc {
                        let to_id = r.read_u8()? as usize;
                        let to_off = r.read_f32()?;
                        let tmax = r.read_f32()?;
                        let tscale = r.read_f32()?;
                        let to_name = TR_PROP_NAMES.get(to_id).copied().unwrap_or("rotate");
                        let mut one_to = Map::new();
                        if to_off.abs() > 1e-6 {
                            one_to.insert("offset".to_owned(), f32_json(to_off));
                        }
                        if (tmax - 1.0).abs() > 1e-6 {
                            one_to.insert("max".to_owned(), f32_json(tmax));
                        }
                        if (tscale - 1.0).abs() > 1e-6 {
                            one_to.insert("scale".to_owned(), f32_json(tscale));
                        }
                        to_obj.insert(to_name.to_owned(), Value::Object(one_to));
                    }
                    let from_name = TR_PROP_NAMES.get(from_id).copied().unwrap_or("rotate");
                    if from_id < 6 {
                        active_props[from_id] = true;
                    }
                    let mut one_from = Map::new();
                    if from_off.abs() > 1e-6 {
                        one_from.insert("offset".to_owned(), f32_json(from_off));
                    }
                    one_from.insert("to".to_owned(), Value::Object(to_obj));
                    props_obj.insert(from_name.to_owned(), Value::Object(one_from));
                }
                let off_mask = r.read_u8()?;
                for (bit, key) in TR_OFF_NAMES.iter().enumerate() {
                    if (off_mask & (1 << bit)) != 0 {
                        let v = r.read_f32()?;
                        if v.abs() > 1e-6 {
                            cobj.insert((*key).to_owned(), f32_json(v));
                        }
                    }
                }
                if !props_obj.is_empty() {
                    cobj.insert("properties".to_owned(), Value::Object(props_obj));
                }
                let mix_mask = r.read_u8()?;
                for (bit, key) in TR_MIX_NAMES.iter().enumerate() {
                    if (mix_mask & (1 << bit)) != 0 {
                        let v = r.read_f32()?;
                        if (v - 1.0).abs() > 1e-6 {
                            cobj.insert((*key).to_owned(), f32_json(v));
                        }
                    } else if active_props[bit] {
                        cobj.insert((*key).to_owned(), json!(0));
                    }
                }
                constraint_types.push(2);
            }
            3 => {
                cobj.insert("type".to_owned(), json!("physics"));
                cobj.insert("name".to_owned(), Value::String(cname.clone()));
                let bi = r.read_varint(true)? as usize;
                cobj.insert("bone".to_owned(), Value::String(bone_names[bi].clone()));
                let flags = r.read_u8()?;
                if (flags & 0x01) != 0 {
                    cobj.insert("skin".to_owned(), json!(true));
                }
                for (idx, key) in PHYS_NAMES.iter().enumerate() {
                    let mask = 1u8 << (idx + 1);
                    if (flags & mask) != 0 {
                        let v = r.read_f32()?;
                        cobj.insert((*key).to_owned(), f32_json(v));
                    }
                }
                let step = r.read_u8()?;
                if step != 60 && step > 0 {
                    cobj.insert("fps".to_owned(), json!(step));
                }
                let inertia = r.read_f32()?;
                let strength = r.read_f32()?;
                let damping = r.read_f32()?;
                let mass = if (flags & 0x80) != 0 {
                    r.read_f32()?
                } else {
                    1.0
                };
                let wind = r.read_f32()?;
                let gravity = r.read_f32()?;
                let flags2 = r.read_u8()?;
                let mix = if (flags2 & 0x80) != 0 {
                    r.read_f32()?
                } else {
                    1.0
                };
                if (inertia - 0.5).abs() > 1e-6 {
                    cobj.insert("inertia".to_owned(), f32_json(inertia));
                }
                if (strength - 100.0).abs() > 1e-4 {
                    cobj.insert("strength".to_owned(), f32_json(strength));
                }
                if (damping - 0.85).abs() > 1e-4 {
                    cobj.insert("damping".to_owned(), f32_json(damping));
                }
                if (mass - 1.0).abs() > 1e-6 {
                    cobj.insert("mass".to_owned(), f32_json(mass));
                }
                if wind.abs() > 1e-6 {
                    cobj.insert("wind".to_owned(), f32_json(wind));
                }
                if gravity.abs() > 1e-6 {
                    cobj.insert("gravity".to_owned(), f32_json(gravity));
                }
                if (mix - 1.0).abs() > 1e-6 {
                    cobj.insert("mix".to_owned(), f32_json(mix));
                }
                for (bit, gkey) in PHYS_GLOBAL_KEYS.iter().enumerate() {
                    if (flags2 & (1 << bit)) != 0 {
                        cobj.insert((*gkey).to_owned(), json!(true));
                    }
                }
                constraint_types.push(3);
            }
            other => bail!("Unsupported Spine 4.3 constraint type {other} ({cname})"),
        }
        constraint_names.push(cname);
        constraints_json.push(Value::Object(cobj));
    }

    // Skins
    let mut skins_json = Vec::new();
    let default_slot_cnt = r.read_varint(true)? as usize;
    let extra_skin_start_pos = r.pos;
    // Collect skin names lazily? Wait: extra skins appear AFTER default skin, and LinkedMeshes reference skin indices!
    // Pre-collect skin_names list: ["default"] + scan? Wait in read_skin_slots_43 we only need skin_names for linkedmesh!
    // Simple two-step: default skin doesn't have a linkedmesh pointing forward unless extra skin points back to earlier skin;
    // keep `skin_names` growing as skins are read, or populate `"default"` first.
    let mut skin_names = vec!["default".to_owned()];
    let default_atts =
        read_skin_slots_43(&mut r, default_slot_cnt, &slot_names, &skin_names, noness)?;
    let _ = extra_skin_start_pos;
    let mut def_obj = Map::new();
    def_obj.insert("name".to_owned(), json!("default"));
    if !default_atts.is_empty() {
        def_obj.insert("attachments".to_owned(), Value::Object(default_atts));
    }
    skins_json.push(Value::Object(def_obj));

    let extra_skins = r.read_varint(true)? as usize;
    for _ in 0..extra_skins {
        let sname = r.read_string()?.unwrap_or_default();
        skin_names.push(sname.clone());
        let scolor = if noness {
            Some(r.read_rgba_hex()?)
        } else {
            None
        };
        let nb = r.read_varint(true)? as usize;
        let mut sbones = Vec::with_capacity(nb);
        for _ in 0..nb {
            let bi = r.read_varint(true)? as usize;
            sbones.push(Value::String(bone_names[bi].clone()));
        }
        let nc = r.read_varint(true)? as usize;
        let mut scons = Vec::with_capacity(nc);
        for _ in 0..nc {
            let ci = r.read_varint(true)? as usize;
            scons.push(Value::String(constraint_names[ci].clone()));
        }
        let nslots = r.read_varint(true)? as usize;
        let satts = read_skin_slots_43(&mut r, nslots, &slot_names, &skin_names, noness)?;
        let mut sobj = Map::new();
        sobj.insert("name".to_owned(), Value::String(sname));
        if let Some(c) = scolor {
            if c != "9b9b9bff" && c != "fe9e4fff" {
                sobj.insert("color".to_owned(), Value::String(c));
            }
        }
        if !sbones.is_empty() {
            sobj.insert("bones".to_owned(), Value::Array(sbones));
        }
        if !scons.is_empty() {
            sobj.insert("constraints".to_owned(), Value::Array(scons));
        }
        if !satts.is_empty() {
            sobj.insert("attachments".to_owned(), Value::Object(satts));
        }
        skins_json.push(Value::Object(sobj));
    }

    // Events
    let ev_count = r.read_varint(true)? as usize;
    let mut event_names = Vec::with_capacity(ev_count);
    let mut events_map = Map::new();
    for _ in 0..ev_count {
        let ename = r.read_string()?.unwrap_or_default();
        let iv = r.read_varint(false)?;
        let fv = r.read_f32()?;
        let sv = r.read_string()?.unwrap_or_default();
        let ap = r.read_string()?;
        let mut eobj = Map::new();
        if iv != 0 {
            eobj.insert("int".to_owned(), json!(iv));
        }
        if fv != 0.0 {
            eobj.insert("float".to_owned(), f32_json(fv));
        }
        if !sv.is_empty() {
            eobj.insert("string".to_owned(), Value::String(sv));
        }
        if let Some(audio_path) = ap {
            let vol = r.read_f32()?;
            let bal = r.read_f32()?;
            eobj.insert("audio".to_owned(), Value::String(audio_path));
            if (vol - 1.0).abs() > 1e-6 {
                eobj.insert("volume".to_owned(), f32_json(vol));
            }
            if bal.abs() > 1e-6 {
                eobj.insert("balance".to_owned(), f32_json(bal));
            }
            event_names.push((ename.clone(), true));
        } else {
            event_names.push((ename.clone(), false));
        }
        events_map.insert(ename, Value::Object(eobj));
    }

    // Animations
    let anim_count = r.read_varint(true)? as usize;
    let mut anims_map = Map::new();
    for _ in 0..anim_count {
        let aname = r.read_string()?.unwrap_or_default();
        let _num_timelines = r.read_varint(true)?;
        let mut aobj = Map::new();

        // Slot timelines
        let sc = r.read_varint(true)? as usize;
        let mut slots_anim = Map::new();
        for _ in 0..sc {
            let si = r.read_varint(true)? as usize;
            let sname = slot_names[si].clone();
            let tc = r.read_varint(true)? as usize;
            let mut stmap = Map::new();
            for _ in 0..tc {
                let tt = r.read_u8()?;
                let fc = r.read_varint(true)? as usize;
                match tt {
                    0 => {
                        let mut frames = Vec::with_capacity(fc);
                        for _ in 0..fc {
                            let t = r.read_f32()?;
                            let att = r.read_string_ref()?;
                            let mut fobj = Map::new();
                            if t.abs() > 1e-6 {
                                fobj.insert("time".to_owned(), f32_json(t));
                            }
                            if let Some(a) = att {
                                fobj.insert("name".to_owned(), Value::String(a));
                            }
                            frames.push(Value::Object(fobj));
                        }
                        stmap.insert("attachment".to_owned(), Value::Array(frames));
                    }
                    1..=5 => {
                        let _bc = r.read_varint(true)?;
                        let dims = match tt {
                            1 => 4,
                            2 => 3,
                            3 => 7,
                            4 => 6,
                            _ => 1,
                        };
                        let key = match tt {
                            1 => "rgba",
                            2 => "rgb",
                            3 => "rgba2",
                            4 => "rgb2",
                            _ => "alpha",
                        };
                        let mut frames: Vec<Map<String, Value>> = Vec::with_capacity(fc);
                        for fi in 0..fc {
                            let t = r.read_f32()?;
                            let mut fobj = Map::new();
                            if t.abs() > 1e-6 {
                                fobj.insert("time".to_owned(), f32_json(t));
                            }
                            match tt {
                                1 => {
                                    fobj.insert(
                                        "color".to_owned(),
                                        Value::String(r.read_rgba_hex()?),
                                    );
                                }
                                2 => {
                                    let [c0, c1, c2] = r.read_rgb_bytes()?;
                                    fobj.insert(
                                        "color".to_owned(),
                                        json!(format!("{c0:02x}{c1:02x}{c2:02x}")),
                                    );
                                }
                                3 => {
                                    let light = r.read_rgba_hex()?;
                                    let [d0, d1, d2] = r.read_rgb_bytes()?;
                                    fobj.insert("light".to_owned(), Value::String(light));
                                    fobj.insert(
                                        "dark".to_owned(),
                                        json!(format!("{d0:02x}{d1:02x}{d2:02x}")),
                                    );
                                }
                                4 => {
                                    let [l0, l1, l2] = r.read_rgb_bytes()?;
                                    let [d0, d1, d2] = r.read_rgb_bytes()?;
                                    fobj.insert(
                                        "light".to_owned(),
                                        json!(format!("{l0:02x}{l1:02x}{l2:02x}")),
                                    );
                                    fobj.insert(
                                        "dark".to_owned(),
                                        json!(format!("{d0:02x}{d1:02x}{d2:02x}")),
                                    );
                                }
                                _ => {
                                    let a = r.read_u8()?;
                                    fobj.insert("alpha".to_owned(), f32_json(f32::from(a) / 255.0));
                                }
                            }
                            if let Some(curve) = r.read_curve(fi, dims)? {
                                if let Some(prev) = frames.last_mut() {
                                    prev.insert("curve".to_owned(), curve);
                                }
                            }
                            frames.push(fobj);
                        }
                        stmap.insert(
                            key.to_owned(),
                            Value::Array(frames.into_iter().map(Value::Object).collect()),
                        );
                    }
                    other => bail!("Unsupported Spine 4.3 slot timeline type {other}"),
                }
            }
            slots_anim.insert(sname, Value::Object(stmap));
        }
        if !slots_anim.is_empty() {
            aobj.insert("slots".to_owned(), Value::Object(slots_anim));
        }

        // Bone timelines
        let bc_t = r.read_varint(true)? as usize;
        let mut bones_anim = Map::new();
        for _ in 0..bc_t {
            let bi = r.read_varint(true)? as usize;
            let bname = bone_names[bi].clone();
            let tc = r.read_varint(true)? as usize;
            let mut btmap = Map::new();
            for _ in 0..tc {
                let tt = r.read_u8()?;
                let fc = r.read_varint(true)? as usize;
                if tt == 10 {
                    let mut frames = Vec::with_capacity(fc);
                    for _ in 0..fc {
                        let t = r.read_f32()?;
                        let inh = r.read_u8()? as usize;
                        let mut fobj = Map::new();
                        if t.abs() > 1e-6 {
                            fobj.insert("time".to_owned(), f32_json(t));
                        }
                        if let Some(inm) = INHERIT_NAMES.get(inh) {
                            fobj.insert("inherit".to_owned(), json!(inm));
                        }
                        frames.push(Value::Object(fobj));
                    }
                    btmap.insert("inherit".to_owned(), Value::Array(frames));
                    continue;
                }
                let _bc = r.read_varint(true)?;
                let (key, dims, def_val) = match tt {
                    0 => ("rotate", 1, 0.0f32),
                    1 => ("translate", 2, 0.0f32),
                    2 => ("translatex", 1, 0.0f32),
                    3 => ("translatey", 1, 0.0f32),
                    4 => ("scale", 2, 1.0f32),
                    5 => ("scalex", 1, 1.0f32),
                    6 => ("scaley", 1, 1.0f32),
                    7 => ("shear", 2, 0.0f32),
                    8 => ("shearx", 1, 0.0f32),
                    9 => ("sheary", 1, 0.0f32),
                    other => bail!("Unsupported Spine 4.3 bone timeline type {other}"),
                };
                let mut frames: Vec<Map<String, Value>> = Vec::with_capacity(fc);
                for fi in 0..fc {
                    let t = r.read_f32()?;
                    let mut fobj = Map::new();
                    if t.abs() > 1e-6 {
                        fobj.insert("time".to_owned(), f32_json(t));
                    }
                    if dims == 2 {
                        let vx = r.read_f32()?;
                        let vy = r.read_f32()?;
                        if (vx - def_val).abs() > 1e-6 {
                            fobj.insert("x".to_owned(), f32_json(vx));
                        }
                        if (vy - def_val).abs() > 1e-6 {
                            fobj.insert("y".to_owned(), f32_json(vy));
                        }
                    } else {
                        let val = r.read_f32()?;
                        if (val - def_val).abs() > 1e-6 {
                            fobj.insert("value".to_owned(), f32_json(val));
                        }
                    }
                    if let Some(curve) = r.read_curve(fi, dims)? {
                        if let Some(prev) = frames.last_mut() {
                            prev.insert("curve".to_owned(), curve);
                        }
                    }
                    frames.push(fobj);
                }
                btmap.insert(
                    key.to_owned(),
                    Value::Array(frames.into_iter().map(Value::Object).collect()),
                );
            }
            bones_anim.insert(bname, Value::Object(btmap));
        }
        if !bones_anim.is_empty() {
            aobj.insert("bones".to_owned(), Value::Object(bones_anim));
        }

        // IK timelines
        let ikc = r.read_varint(true)? as usize;
        let mut ik_anim = Map::new();
        for _ in 0..ikc {
            let ci = r.read_varint(true)? as usize;
            let cname = constraint_names[ci].clone();
            let fc = r.read_varint(true)? as usize;
            let _bc = r.read_varint(true)?;
            let mut frames: Vec<Map<String, Value>> = Vec::with_capacity(fc);
            for fi in 0..fc {
                let flags = r.read_u8()?;
                let t = r.read_f32()?;
                let mix = match flags & 0x03 {
                    1 => 1.0,
                    2 => 0.0,
                    3 => r.read_f32()?,
                    _ => 1.0,
                };
                let soft = if (flags & 0x04) != 0 {
                    r.read_f32()?
                } else {
                    0.0
                };
                let bend_pos = (flags & 0x08) != 0;
                let compress = (flags & 0x10) != 0;
                let stretch = (flags & 0x20) != 0;
                if fi > 0 {
                    let ctype = flags >> 6;
                    let curve = match ctype {
                        1 => Some(json!("stepped")),
                        2 => {
                            let mut arr = Vec::with_capacity(8);
                            for _ in 0..8 {
                                arr.push(f32_json(r.read_f32()?));
                            }
                            Some(Value::Array(arr))
                        }
                        _ => None,
                    };
                    if let (Some(c), Some(prev)) = (curve, frames.last_mut()) {
                        prev.insert("curve".to_owned(), c);
                    }
                }
                let mut fobj = Map::new();
                if t.abs() > 1e-6 {
                    fobj.insert("time".to_owned(), f32_json(t));
                }
                if (mix - 1.0).abs() > 1e-6 {
                    fobj.insert("mix".to_owned(), f32_json(mix));
                }
                if soft.abs() > 1e-6 {
                    fobj.insert("softness".to_owned(), f32_json(soft));
                }
                if !bend_pos {
                    fobj.insert("bendPositive".to_owned(), json!(false));
                }
                if compress {
                    fobj.insert("compress".to_owned(), json!(true));
                }
                if stretch {
                    fobj.insert("stretch".to_owned(), json!(true));
                }
                frames.push(fobj);
            }
            ik_anim.insert(
                cname,
                Value::Array(frames.into_iter().map(Value::Object).collect()),
            );
        }
        if !ik_anim.is_empty() {
            aobj.insert("ik".to_owned(), Value::Object(ik_anim));
        }

        // Transform timelines
        let trc = r.read_varint(true)? as usize;
        let mut tr_anim = Map::new();
        for _ in 0..trc {
            let ci = r.read_varint(true)? as usize;
            let cname = constraint_names[ci].clone();
            let active_mask = transform_active_mask(&constraints_json[ci]);
            let fc = r.read_varint(true)? as usize;
            let _bc = r.read_varint(true)?;
            let mut frames: Vec<Map<String, Value>> = Vec::with_capacity(fc);
            for fi in 0..fc {
                let t = r.read_f32()?;
                let mut fobj = Map::new();
                if t.abs() > 1e-6 {
                    fobj.insert("time".to_owned(), f32_json(t));
                }
                for (mi, mkey) in TR_MIX_NAMES.iter().enumerate() {
                    let mv = r.read_f32()?;
                    if (active_mask[mi] && (mv - 1.0).abs() > 1e-6)
                        || (!active_mask[mi] && mv.abs() > 1e-6)
                    {
                        fobj.insert((*mkey).to_owned(), f32_json(mv));
                    }
                }
                if let Some(curve) = r.read_curve(fi, 6)? {
                    if let Some(prev) = frames.last_mut() {
                        prev.insert("curve".to_owned(), curve);
                    }
                }
                frames.push(fobj);
            }
            tr_anim.insert(
                cname,
                Value::Array(frames.into_iter().map(Value::Object).collect()),
            );
        }
        if !tr_anim.is_empty() {
            aobj.insert("transform".to_owned(), Value::Object(tr_anim));
        }

        // Path timelines
        let pac = r.read_varint(true)? as usize;
        if pac > 0 {
            bail!("Path constraint animation timelines in 4.3 binary are not yet supported");
        }

        // Physics timelines
        let phc = r.read_varint(true)? as usize;
        let mut ph_anim = Map::new();
        for _ in 0..phc {
            let ci = r.read_varint(true)? as usize;
            let cname = constraint_names[ci].clone();
            let tc = r.read_varint(true)? as usize;
            let mut pmap = Map::new();
            for _ in 0..tc {
                let tt = r.read_u8()? as usize;
                let fc = r.read_varint(true)? as usize;
                let tname = PHYS_TL_NAMES.get(tt).copied().unwrap_or("mix");
                if tt == 7 {
                    let mut frames = Vec::with_capacity(fc);
                    for _ in 0..fc {
                        let t = r.read_f32()?;
                        let mut fobj = Map::new();
                        if t.abs() > 1e-6 {
                            fobj.insert("time".to_owned(), f32_json(t));
                        }
                        frames.push(Value::Object(fobj));
                    }
                    pmap.insert(tname.to_owned(), Value::Array(frames));
                } else {
                    let _bc = r.read_varint(true)?;
                    let mut frames: Vec<Map<String, Value>> = Vec::with_capacity(fc);
                    for fi in 0..fc {
                        let t = r.read_f32()?;
                        let v = r.read_f32()?;
                        let mut fobj = Map::new();
                        if t.abs() > 1e-6 {
                            fobj.insert("time".to_owned(), f32_json(t));
                        }
                        fobj.insert("value".to_owned(), f32_json(v));
                        if let Some(curve) = r.read_curve(fi, 1)? {
                            if let Some(prev) = frames.last_mut() {
                                prev.insert("curve".to_owned(), curve);
                            }
                        }
                        frames.push(fobj);
                    }
                    pmap.insert(
                        tname.to_owned(),
                        Value::Array(frames.into_iter().map(Value::Object).collect()),
                    );
                }
            }
            ph_anim.insert(cname, Value::Object(pmap));
        }
        if !ph_anim.is_empty() {
            aobj.insert("physics".to_owned(), Value::Object(ph_anim));
        }

        // Slider (reserved 0)
        let _slider_c = r.read_varint(true)?;

        // Attachments (Deform / Sequence)
        let atc = r.read_varint(true)? as usize;
        let mut att_anim = Map::new();
        for _ in 0..atc {
            let ski = r.read_varint(true)? as usize;
            let skin_name = skin_names
                .get(ski)
                .cloned()
                .unwrap_or_else(|| "default".to_owned());
            let sl_c = r.read_varint(true)? as usize;
            let mut slot_anim = Map::new();
            for _ in 0..sl_c {
                let sli = r.read_varint(true)? as usize;
                let sname = slot_names[sli].clone();
                let tc = r.read_varint(true)? as usize;
                let mut atmap = Map::new();
                for _ in 0..tc {
                    let att_key = r.read_string_ref()?.unwrap_or_default();
                    let tt = r.read_u8()?;
                    let fc = r.read_varint(true)? as usize;
                    if tt == 0 {
                        let _bc = r.read_varint(true)?;
                        let mut frames: Vec<Map<String, Value>> = Vec::with_capacity(fc);
                        for fi in 0..fc {
                            let t = r.read_f32()?;
                            if let Some(curve) = r.read_curve(fi, 1)? {
                                if let Some(prev) = frames.last_mut() {
                                    prev.insert("curve".to_owned(), curve);
                                }
                            }
                            let end = r.read_varint(true)? as usize;
                            let mut fobj = Map::new();
                            if t.abs() > 1e-6 {
                                fobj.insert("time".to_owned(), f32_json(t));
                            }
                            if end > 0 {
                                let start = r.read_varint(true)? as usize;
                                if start > 0 {
                                    fobj.insert("offset".to_owned(), json!(start));
                                }
                                let mut verts = Vec::with_capacity(end);
                                for _ in 0..end {
                                    verts.push(f32_json(r.read_f32()?));
                                }
                                fobj.insert("vertices".to_owned(), Value::Array(verts));
                            }
                            frames.push(fobj);
                        }
                        let mut inner = Map::new();
                        inner.insert(
                            "deform".to_owned(),
                            Value::Array(frames.into_iter().map(Value::Object).collect()),
                        );
                        atmap.insert(att_key, Value::Object(inner));
                    } else {
                        bail!("Unsupported attachment timeline type {tt}");
                    }
                }
                slot_anim.insert(sname, Value::Object(atmap));
            }
            att_anim.insert(skin_name, Value::Object(slot_anim));
        }
        if !att_anim.is_empty() {
            aobj.insert("attachments".to_owned(), Value::Object(att_anim));
        }

        // DrawOrder
        let doc_cnt = r.read_varint(true)? as usize;
        let mut draw_frames = Vec::with_capacity(doc_cnt);
        for _ in 0..doc_cnt {
            let t = r.read_f32()?;
            let oc = r.read_varint(true)? as usize;
            let mut fobj = Map::new();
            if t.abs() > 1e-6 {
                fobj.insert("time".to_owned(), f32_json(t));
            }
            if oc > 0 {
                let mut offs = Vec::with_capacity(oc);
                for _ in 0..oc {
                    let si = r.read_varint(true)? as usize;
                    let off = r.read_varint(true)?;
                    offs.push(json!({
                        "slot": slot_names[si],
                        "offset": off
                    }));
                }
                fobj.insert("offsets".to_owned(), Value::Array(offs));
            }
            draw_frames.push(Value::Object(fobj));
        }
        if !draw_frames.is_empty() {
            aobj.insert("drawOrder".to_owned(), Value::Array(draw_frames));
        }

        // Reserved count before events
        let _s8 = r.read_varint(true)?;

        // Events
        let ev_tl = r.read_varint(true)? as usize;
        let mut ev_frames = Vec::with_capacity(ev_tl);
        for _ in 0..ev_tl {
            let t = r.read_f32()?;
            let ei = r.read_varint(true)? as usize;
            let iv = r.read_varint(false)?;
            let fv = r.read_f32()?;
            let has_str = r.read_bool()?;
            let sv = if has_str { r.read_string()? } else { None };
            let (ename, has_audio) = &event_names[ei];
            if *has_audio {
                let _vol = r.read_f32()?;
                let _bal = r.read_f32()?;
            }
            let mut fobj = Map::new();
            if t.abs() > 1e-6 {
                fobj.insert("time".to_owned(), f32_json(t));
            }
            fobj.insert("name".to_owned(), Value::String(ename.clone()));
            if iv != 0 {
                fobj.insert("int".to_owned(), json!(iv));
            }
            if fv != 0.0 {
                fobj.insert("float".to_owned(), f32_json(fv));
            }
            if let Some(s) = sv {
                fobj.insert("string".to_owned(), Value::String(s));
            }
            ev_frames.push(Value::Object(fobj));
        }
        if !ev_frames.is_empty() {
            aobj.insert("events".to_owned(), Value::Array(ev_frames));
        }

        // End of animation sentinel (`-1` i32 = 0xffffffff)
        let _sentinel = r.read_bytes(4)?;

        anims_map.insert(aname, Value::Object(aobj));
    }

    let mut root = Map::new();
    root.insert("skeleton".to_owned(), Value::Object(skel_obj));
    root.insert("bones".to_owned(), Value::Array(bones_json));
    if !slots_json.is_empty() {
        root.insert("slots".to_owned(), Value::Array(slots_json));
    }
    if !constraints_json.is_empty() {
        root.insert("constraints".to_owned(), Value::Array(constraints_json));
    }
    root.insert("skins".to_owned(), Value::Array(skins_json));
    if !events_map.is_empty() {
        root.insert("events".to_owned(), Value::Object(events_map));
    }
    if !anims_map.is_empty() {
        root.insert("animations".to_owned(), Value::Object(anims_map));
    }
    Ok(Value::Object(root))
}

fn transform_active_mask(con: &Value) -> [bool; 6] {
    let mut mask = [false; 6];
    if let Some(props) = con.get("properties").and_then(Value::as_object) {
        for (i, key) in TR_PROP_NAMES.iter().enumerate() {
            if props.contains_key(*key) {
                mask[i] = true;
            }
        }
    }
    mask
}

// ── Spine 4.3 Binary Writer ───────────────────────────────────────────────────

fn collect_skin_strings(skin: &Value, w: &mut BinWriter) {
    let atts = skin.get("attachments").unwrap_or(skin);
    let Some(slots_obj) = atts.as_object() else {
        return;
    };
    for slot_atts in slots_obj.values() {
        let Some(att_map) = slot_atts.as_object() else {
            continue;
        };
        for (att_key, att_val) in att_map {
            w.intern_opt(Some(att_key.as_str()));
            if let Some(obj) = att_val.as_object() {
                w.intern_opt(obj.get("name").and_then(Value::as_str));
                w.intern_opt(obj.get("path").and_then(Value::as_str));
                w.intern_opt(obj.get("skin").and_then(Value::as_str));
                w.intern_opt(obj.get("source").and_then(Value::as_str));
            }
        }
    }
}

fn write_vertices_43(w: &mut BinWriter, verts: &[Value], vc: usize, weighted: bool) -> Result<()> {
    w.write_varint(vc as i32, true);
    if weighted {
        let mut cursor = 0usize;
        let mut total_bones_len = 0usize;
        while cursor < verts.len() {
            let bc = verts[cursor].as_f64().unwrap_or(0.0).round() as usize;
            total_bones_len += 1 + bc;
            cursor += 1 + bc * 4;
        }
        w.write_varint(total_bones_len as i32, true);
        cursor = 0;
        for _ in 0..vc {
            let bc = verts
                .get(cursor)
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .round() as usize;
            cursor += 1;
            w.write_varint(bc as i32, true);
            for _ in 0..bc {
                let bi = verts
                    .get(cursor)
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
                    .round() as i32;
                let vx = verts.get(cursor + 1).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let vy = verts.get(cursor + 2).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let wt = verts.get(cursor + 3).and_then(Value::as_f64).unwrap_or(1.0) as f32;
                cursor += 4;
                w.write_varint(bi, true);
                w.write_f32(vx);
                w.write_f32(vy);
                w.write_f32(wt);
            }
        }
    } else {
        for v in verts.iter().take(vc * 2) {
            w.write_f32(v.as_f64().unwrap_or(0.0) as f32);
        }
    }
    Ok(())
}

fn write_sequence_43(w: &mut BinWriter, seq: &Map<String, Value>) {
    w.write_varint(
        seq.get("count").and_then(Value::as_i64).unwrap_or(0) as i32,
        true,
    );
    w.write_varint(
        seq.get("start").and_then(Value::as_i64).unwrap_or(1) as i32,
        true,
    );
    w.write_varint(
        seq.get("digits").and_then(Value::as_i64).unwrap_or(0) as i32,
        true,
    );
    w.write_varint(
        seq.get("setupIndex").and_then(Value::as_i64).unwrap_or(0) as i32,
        true,
    );
}

fn write_skin_slots_43(
    w: &mut BinWriter,
    skin: &Value,
    slot_idx_map: &HashMap<String, usize>,
    skin_idx_map: &HashMap<String, usize>,
    noness: bool,
) -> Result<()> {
    let atts = skin.get("attachments").unwrap_or(skin);
    let Some(slots_obj) = atts.as_object() else {
        w.write_varint(0, true);
        return Ok(());
    };
    let mut valid_slots: Vec<(&String, &Map<String, Value>)> = Vec::new();
    for (sname, val) in slots_obj {
        if let Some(amap) = val.as_object() {
            if !amap.is_empty() && slot_idx_map.contains_key(sname) {
                valid_slots.push((sname, amap));
            }
        }
    }
    w.write_varint(valid_slots.len() as i32, true);
    for (sname, amap) in valid_slots {
        w.write_varint(slot_idx_map[sname] as i32, true);
        w.write_varint(amap.len() as i32, true);
        for (att_key, att_val) in amap {
            let obj = att_val
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("Attachment must be object"))?;
            w.write_string_ref(Some(att_key.as_str()));
            let atype_str = obj.get("type").and_then(Value::as_str).unwrap_or("region");
            let atype: u8 = match atype_str {
                "region" => 0,
                "boundingbox" => 1,
                "mesh" => 2,
                "linkedmesh" => 3,
                "path" => 4,
                "point" => 5,
                "clipping" => 6,
                other => bail!("Unsupported attachment type for 4.3 skel: {other}"),
            };
            let explicit_name = obj
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| *n != att_key.as_str());
            let mut flags = atype;
            if explicit_name.is_some() {
                flags |= 0x08;
            }
            match atype {
                0 => {
                    let path = obj.get("path").and_then(Value::as_str);
                    let col = obj
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|c| !c.eq_ignore_ascii_case("ffffffff"));
                    let seq = obj.get("sequence").and_then(Value::as_object);
                    let rot = obj.get("rotation").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                    if path.is_some() {
                        flags |= 0x10;
                    }
                    if col.is_some() {
                        flags |= 0x20;
                    }
                    if seq.is_some() {
                        flags |= 0x40;
                    }
                    if rot.abs() > 1e-6 {
                        flags |= 0x80;
                    }
                    w.write_u8(flags);
                    if let Some(n) = explicit_name {
                        w.write_string_ref(Some(n));
                    }
                    if let Some(p) = path {
                        w.write_string_ref(Some(p));
                    }
                    if let Some(c) = col {
                        w.write_rgba_bytes(parse_hex_rgba(c, [0xff; 4]));
                    }
                    if let Some(s) = seq {
                        write_sequence_43(w, s);
                    }
                    if rot.abs() > 1e-6 {
                        w.write_f32(rot);
                    }
                    w.write_f32(obj.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                    w.write_f32(obj.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                    w.write_f32(obj.get("scaleX").and_then(Value::as_f64).unwrap_or(1.0) as f32);
                    w.write_f32(obj.get("scaleY").and_then(Value::as_f64).unwrap_or(1.0) as f32);
                    w.write_f32(obj.get("width").and_then(Value::as_f64).unwrap_or(32.0) as f32);
                    w.write_f32(obj.get("height").and_then(Value::as_f64).unwrap_or(32.0) as f32);
                }
                1 => {
                    let verts = obj
                        .get("vertices")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let vc = obj
                        .get("vertexCount")
                        .and_then(Value::as_u64)
                        .unwrap_or((verts.len() / 2) as u64) as usize;
                    let weighted = verts.len() > vc * 2;
                    let col = obj.get("color").and_then(Value::as_str);
                    if weighted {
                        flags |= 0x80;
                    }
                    w.write_u8(flags);
                    if let Some(n) = explicit_name {
                        w.write_string_ref(Some(n));
                    }
                    write_vertices_43(w, verts, vc, weighted)?;
                    if noness {
                        w.write_rgba_bytes(
                            col.map(|c| parse_hex_rgba(c, [0x60, 0xf0, 0x00, 0xff]))
                                .unwrap_or([0x60, 0xf0, 0x00, 0xff]),
                        );
                    }
                }
                2 => {
                    let path = obj.get("path").and_then(Value::as_str);
                    let col = obj
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|c| !c.eq_ignore_ascii_case("ffffffff"));
                    let uvs = obj
                        .get("uvs")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let verts = obj
                        .get("vertices")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let tris = obj
                        .get("triangles")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let vc = uvs.len() / 2;
                    let weighted = verts.len() > vc * 2;
                    if path.is_some() {
                        flags |= 0x10;
                    }
                    if col.is_some() {
                        flags |= 0x20;
                    }
                    if weighted {
                        flags |= 0x80;
                    }
                    w.write_u8(flags);
                    if let Some(n) = explicit_name {
                        w.write_string_ref(Some(n));
                    }
                    if let Some(p) = path {
                        w.write_string_ref(Some(p));
                    }
                    if let Some(c) = col {
                        w.write_rgba_bytes(parse_hex_rgba(c, [0xff; 4]));
                    }
                    let raw_hull = obj.get("hull").and_then(Value::as_u64).unwrap_or(0) as usize;
                    // Ensure Euler formula `(2*vc - hull - 2) * 3 == tris.len()` matches reader expectation
                    let expected_tris = (2 * vc).saturating_sub(raw_hull + 2) * 3;
                    let hull = if expected_tris == tris.len() {
                        raw_hull
                    } else if tris.len() % 3 == 0 {
                        (2 * vc).saturating_sub(2 + tris.len() / 3)
                    } else {
                        raw_hull
                    };
                    w.write_varint(hull as i32, true);
                    write_vertices_43(w, verts, vc, weighted)?;
                    for u in uvs.iter().take(vc * 2) {
                        w.write_f32(u.as_f64().unwrap_or(0.0) as f32);
                    }
                    for t in tris {
                        w.write_varint(t.as_i64().unwrap_or(0) as i32, true);
                    }
                    if let Some(seq) = obj.get("sequence").and_then(Value::as_object) {
                        w.write_u8(1);
                        write_sequence_43(w, seq);
                    } else {
                        w.write_u8(0);
                    }
                    let edges = obj
                        .get("edges")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    w.write_varint(edges.len() as i32, true);
                    for e in edges {
                        w.write_varint(e.as_i64().unwrap_or(0) as i32, true);
                    }
                    if noness {
                        w.write_f32(obj.get("width").and_then(Value::as_f64).unwrap_or(32.0) as f32);
                        w.write_f32(
                            obj.get("height").and_then(Value::as_f64).unwrap_or(32.0) as f32
                        );
                    }
                }
                3 => {
                    let path = obj.get("path").and_then(Value::as_str);
                    let col = obj
                        .get("color")
                        .and_then(Value::as_str)
                        .filter(|c| !c.eq_ignore_ascii_case("ffffffff"));
                    let seq = obj.get("sequence").and_then(Value::as_object);
                    let timelines = obj
                        .get("timelines")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    if path.is_some() {
                        flags |= 0x10;
                    }
                    if col.is_some() {
                        flags |= 0x20;
                    }
                    if seq.is_some() {
                        flags |= 0x40;
                    }
                    if timelines {
                        flags |= 0x80;
                    }
                    w.write_u8(flags);
                    if let Some(n) = explicit_name {
                        w.write_string_ref(Some(n));
                    }
                    if let Some(p) = path {
                        w.write_string_ref(Some(p));
                    }
                    if let Some(c) = col {
                        w.write_rgba_bytes(parse_hex_rgba(c, [0xff; 4]));
                    }
                    let skin_name = obj.get("skin").and_then(Value::as_str).unwrap_or("default");
                    let skin_i = skin_idx_map.get(skin_name).copied().unwrap_or(0);
                    w.write_varint(skin_i as i32, true);
                    w.write_string_ref(obj.get("source").and_then(Value::as_str));
                    if let Some(s) = seq {
                        write_sequence_43(w, s);
                    }
                    if noness {
                        w.write_f32(obj.get("width").and_then(Value::as_f64).unwrap_or(32.0) as f32);
                        w.write_f32(
                            obj.get("height").and_then(Value::as_f64).unwrap_or(32.0) as f32
                        );
                    }
                }
                4 => {
                    let closed = obj.get("closed").and_then(Value::as_bool).unwrap_or(false);
                    let const_speed = obj
                        .get("constantSpeed")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let verts = obj
                        .get("vertices")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let vc = obj
                        .get("vertexCount")
                        .and_then(Value::as_u64)
                        .unwrap_or((verts.len() / 2) as u64) as usize;
                    let weighted = verts.len() > vc * 2;
                    if closed {
                        flags |= 0x10;
                    }
                    if const_speed {
                        flags |= 0x20;
                    }
                    if weighted {
                        flags |= 0x80;
                    }
                    w.write_u8(flags);
                    if let Some(n) = explicit_name {
                        w.write_string_ref(Some(n));
                    }
                    write_vertices_43(w, verts, vc, weighted)?;
                    let lengths = obj
                        .get("lengths")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    for i in 0..(vc / 3) {
                        let l = lengths.get(i).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                        w.write_f32(l);
                    }
                    if noness {
                        let col = obj.get("color").and_then(Value::as_str);
                        w.write_rgba_bytes(
                            col.map(|c| parse_hex_rgba(c, [0xff, 0x7f, 0x00, 0xff]))
                                .unwrap_or([0xff, 0x7f, 0x00, 0xff]),
                        );
                    }
                }
                5 => {
                    w.write_u8(flags);
                    if let Some(n) = explicit_name {
                        w.write_string_ref(Some(n));
                    }
                    w.write_f32(obj.get("rotation").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                    w.write_f32(obj.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                    w.write_f32(obj.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                    if noness {
                        let col = obj.get("color").and_then(Value::as_str);
                        w.write_rgba_bytes(
                            col.map(|c| parse_hex_rgba(c, [0xf1, 0xf1, 0x00, 0xff]))
                                .unwrap_or([0xf1, 0xf1, 0x00, 0xff]),
                        );
                    }
                }
                6 => {
                    let verts = obj
                        .get("vertices")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let vc = obj
                        .get("vertexCount")
                        .and_then(Value::as_u64)
                        .unwrap_or((verts.len() / 2) as u64) as usize;
                    let weighted = verts.len() > vc * 2;
                    if weighted {
                        flags |= 0x80;
                    }
                    w.write_u8(flags);
                    if let Some(n) = explicit_name {
                        w.write_string_ref(Some(n));
                    }
                    let end_idx = obj
                        .get("end")
                        .and_then(Value::as_str)
                        .and_then(|s| slot_idx_map.get(s).copied())
                        .unwrap_or(0);
                    w.write_varint(end_idx as i32, true);
                    write_vertices_43(w, verts, vc, weighted)?;
                    if noness {
                        let col = obj
                            .get("color")
                            .and_then(Value::as_str)
                            .map(|c| parse_hex_rgba(c, [0xce, 0x3a, 0x3a, 0xff]))
                            .unwrap_or([0xce, 0x3a, 0x3a, 0xff]);
                        w.write_rgba_bytes(col);
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    Ok(())
}

/// Encode a Spine `4.3.x` JSON document into Spine `4.3.x` binary `.skel` bytes.
pub fn write_json_to_skel_43(doc: &Value, nonessential: bool) -> Result<Vec<u8>> {
    let mut w = BinWriter::new();

    // Index lookups
    let bones = doc
        .get("bones")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow::anyhow!("Missing `bones` array"))?;
    let mut bone_idx: HashMap<String, usize> = HashMap::new();
    for (i, b) in bones.iter().enumerate() {
        if let Some(n) = b.get("name").and_then(Value::as_str) {
            bone_idx.insert(n.to_owned(), i);
        }
    }

    let slots = doc
        .get("slots")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut slot_idx: HashMap<String, usize> = HashMap::new();
    for (i, s) in slots.iter().enumerate() {
        if let Some(n) = s.get("name").and_then(Value::as_str) {
            slot_idx.insert(n.to_owned(), i);
        }
        w.intern_opt(s.get("attachment").and_then(Value::as_str));
    }

    let constraints = doc
        .get("constraints")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut con_idx: HashMap<String, usize> = HashMap::new();
    for (i, c) in constraints.iter().enumerate() {
        if let Some(n) = c.get("name").and_then(Value::as_str) {
            con_idx.insert(n.to_owned(), i);
        }
    }

    // Collect skin strings & skin indices
    let skins = doc
        .get("skins")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut skin_idx: HashMap<String, usize> = HashMap::new();
    let mut ordered_skins: Vec<&Value> = Vec::with_capacity(skins.len());
    if let Some(def) = skins
        .iter()
        .find(|s| s.get("name").and_then(Value::as_str) == Some("default"))
    {
        ordered_skins.push(def);
    }
    for s in skins {
        if s.get("name").and_then(Value::as_str) != Some("default") {
            ordered_skins.push(s);
        }
    }
    for (i, s) in ordered_skins.iter().enumerate() {
        let name = s.get("name").and_then(Value::as_str).unwrap_or("default");
        skin_idx.insert(name.to_owned(), i);
        collect_skin_strings(s, &mut w);
    }

    let events = doc.get("events").and_then(Value::as_object);
    let mut event_list: Vec<(&String, &Value)> = Vec::new();
    let mut event_idx: HashMap<String, usize> = HashMap::new();
    if let Some(ev_map) = events {
        for (k, v) in ev_map {
            event_idx.insert(k.clone(), event_list.len());
            event_list.push((k, v));
        }
    }

    let anims = doc.get("animations").and_then(Value::as_object);
    if let Some(amap) = anims {
        for aval in amap.values() {
            if let Some(sl_map) = aval.get("slots").and_then(Value::as_object) {
                for tl_map in sl_map.values() {
                    if let Some(arr) = tl_map.get("attachment").and_then(Value::as_array) {
                        for kf in arr {
                            w.intern_opt(kf.get("name").and_then(Value::as_str));
                        }
                    }
                }
            }
            if let Some(att_map) = aval.get("attachments").and_then(Value::as_object) {
                for sl_map in att_map.values() {
                    if let Some(slots_inner) = sl_map.as_object() {
                        for atts_inner in slots_inner.values() {
                            if let Some(m) = atts_inner.as_object() {
                                for att_k in m.keys() {
                                    w.intern_opt(Some(att_k.as_str()));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Header
    let skel_obj = doc.get("skeleton").and_then(Value::as_object);
    let hash_bytes: [u8; 8] = skel_obj
        .and_then(|s| s.get("hash"))
        .and_then(Value::as_str)
        .and_then(|h| STANDARD_NO_PAD.decode(h.trim_end_matches('=')).ok())
        .and_then(|b| b.try_into().ok())
        .unwrap_or_else(|| {
            // Deterministic 64-bit FNV-1a fallback
            let mut h: u64 = 0xcbf29ce484222325;
            for byte in doc.to_string().as_bytes() {
                h ^= u64::from(*byte);
                h = h.wrapping_mul(0x100000001b3);
            }
            h.to_be_bytes()
        });
    w.b.extend_from_slice(&hash_bytes);

    let spine_ver = skel_obj
        .and_then(|s| s.get("spine"))
        .and_then(Value::as_str)
        .unwrap_or("4.3.26");
    w.write_string(Some(spine_ver));
    w.write_f32(
        skel_obj
            .and_then(|s| s.get("x"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32,
    );
    w.write_f32(
        skel_obj
            .and_then(|s| s.get("y"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32,
    );
    w.write_f32(
        skel_obj
            .and_then(|s| s.get("width"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32,
    );
    w.write_f32(
        skel_obj
            .and_then(|s| s.get("height"))
            .and_then(Value::as_f64)
            .unwrap_or(0.0) as f32,
    );
    w.write_f32(
        skel_obj
            .and_then(|s| s.get("referenceScale"))
            .and_then(Value::as_f64)
            .unwrap_or(100.0) as f32,
    );
    w.write_bool(nonessential);
    if nonessential {
        w.write_f32(
            skel_obj
                .and_then(|s| s.get("fps"))
                .and_then(Value::as_f64)
                .unwrap_or(30.0) as f32,
        );
        w.write_string(
            skel_obj
                .and_then(|s| s.get("images"))
                .and_then(Value::as_str),
        );
        w.write_string(
            skel_obj
                .and_then(|s| s.get("audio"))
                .and_then(Value::as_str),
        );
    }

    // String table
    w.write_varint(w.strings.len() as i32, true);
    let table_copy = w.strings.clone();
    for s in table_copy {
        w.write_string(Some(&s));
    }

    // Bones
    w.write_varint(bones.len() as i32, true);
    for (i, bone) in bones.iter().enumerate() {
        w.write_string(bone.get("name").and_then(Value::as_str));
        if i > 0 {
            let par = bone
                .get("parent")
                .and_then(Value::as_str)
                .and_then(|p| bone_idx.get(p).copied())
                .unwrap_or(0);
            w.write_varint(par as i32, true);
        }
        w.write_f32(bone.get("rotation").and_then(Value::as_f64).unwrap_or(0.0) as f32);
        w.write_f32(bone.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32);
        w.write_f32(bone.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32);
        w.write_f32(bone.get("scaleX").and_then(Value::as_f64).unwrap_or(1.0) as f32);
        w.write_f32(bone.get("scaleY").and_then(Value::as_f64).unwrap_or(1.0) as f32);
        w.write_f32(bone.get("shearX").and_then(Value::as_f64).unwrap_or(0.0) as f32);
        w.write_f32(bone.get("shearY").and_then(Value::as_f64).unwrap_or(0.0) as f32);
        let inherit = bone
            .get("inherit")
            .or_else(|| bone.get("transform"))
            .and_then(Value::as_str)
            .map(inherit_to_idx)
            .unwrap_or(0);
        w.write_u8(inherit);
        w.write_f32(bone.get("length").and_then(Value::as_f64).unwrap_or(0.0) as f32);
        w.write_bool(bone.get("skin").and_then(Value::as_bool).unwrap_or(false));
        if nonessential {
            let col = bone
                .get("color")
                .and_then(Value::as_str)
                .map(|c| parse_hex_rgba(c, [0x9b, 0x9b, 0x9b, 0xff]))
                .unwrap_or([0x9b, 0x9b, 0x9b, 0xff]);
            w.write_rgba_bytes(col);
            w.write_string(bone.get("icon").and_then(Value::as_str));
            w.write_f32(1.0);
            w.write_f32(0.0);
            w.write_bool(bone.get("visible").and_then(Value::as_bool).unwrap_or(true));
        }
    }

    // Slots
    w.write_varint(slots.len() as i32, true);
    for slot in slots {
        w.write_string(slot.get("name").and_then(Value::as_str));
        let bi = slot
            .get("bone")
            .and_then(Value::as_str)
            .and_then(|b| bone_idx.get(b).copied())
            .unwrap_or(0);
        w.write_varint(bi as i32, true);
        let col = slot
            .get("color")
            .and_then(Value::as_str)
            .map(|c| parse_hex_rgba(c, [0xff; 4]))
            .unwrap_or([0xff; 4]);
        w.write_rgba_bytes(col);
        let dark = slot
            .get("dark")
            .and_then(Value::as_str)
            .map(|c| parse_hex_rgba(c, [0xff; 4]))
            .unwrap_or([0xff; 4]);
        w.write_rgba_bytes(dark);
        w.write_string_ref(slot.get("attachment").and_then(Value::as_str));
        let blend = slot
            .get("blend")
            .and_then(Value::as_str)
            .map(blend_to_idx)
            .unwrap_or(0);
        w.write_varint(blend, true);
        if nonessential {
            w.write_bool(slot.get("visible").and_then(Value::as_bool).unwrap_or(true));
        }
    }

    // Constraints
    w.write_varint(constraints.len() as i32, true);
    for c in constraints {
        let cname = c.get("name").and_then(Value::as_str);
        w.write_string(cname);
        let ctype = c.get("type").and_then(Value::as_str).unwrap_or("ik");
        match ctype {
            "ik" => {
                w.write_u8(0);
                let cb = c
                    .get("bones")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                w.write_varint(cb.len() as i32, true);
                for b in cb {
                    let bi = b
                        .as_str()
                        .and_then(|s| bone_idx.get(s).copied())
                        .unwrap_or(0);
                    w.write_varint(bi as i32, true);
                }
                let ti = c
                    .get("target")
                    .and_then(Value::as_str)
                    .and_then(|s| bone_idx.get(s).copied())
                    .unwrap_or(0);
                w.write_varint(ti as i32, true);
                let mut flags = 0u8;
                if c.get("skin").and_then(Value::as_bool).unwrap_or(false) {
                    flags |= 0x01;
                }
                if c.get("uniform").and_then(Value::as_bool).unwrap_or(false) {
                    flags |= 0x02;
                }
                if !c
                    .get("bendPositive")
                    .and_then(Value::as_bool)
                    .unwrap_or(true)
                {
                    flags |= 0x04;
                }
                if c.get("compress").and_then(Value::as_bool).unwrap_or(false) {
                    flags |= 0x08;
                }
                if c.get("stretch").and_then(Value::as_bool).unwrap_or(false) {
                    flags |= 0x10;
                }
                let mix = c.get("mix").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                let custom_mix = if (mix - 1.0).abs() < 1e-6 {
                    flags |= 0x20;
                    false
                } else if mix.abs() < 1e-6 {
                    flags |= 0x40;
                    false
                } else {
                    true
                };
                let soft = c.get("softness").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                if soft.abs() > 1e-6 {
                    flags |= 0x80;
                }
                w.write_u8(flags);
                if custom_mix {
                    w.write_f32(mix);
                }
                if soft.abs() > 1e-6 {
                    w.write_f32(soft);
                }
            }
            "path" => {
                w.write_u8(1);
                let cb = c
                    .get("bones")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                w.write_varint(cb.len() as i32, true);
                for b in cb {
                    let bi = b
                        .as_str()
                        .and_then(|s| bone_idx.get(s).copied())
                        .unwrap_or(0);
                    w.write_varint(bi as i32, true);
                }
                let si = c
                    .get("slot")
                    .or_else(|| c.get("target"))
                    .and_then(Value::as_str)
                    .and_then(|s| slot_idx.get(s).copied())
                    .unwrap_or(0);
                w.write_varint(si as i32, true);
                let mut flags = 0u8;
                if c.get("skin").and_then(Value::as_bool).unwrap_or(false) {
                    flags |= 0x01;
                }
                let pos_mode = match c.get("positionMode").and_then(Value::as_str) {
                    Some("fixed") => 0u8,
                    _ => 1u8,
                };
                let spc_mode = match c.get("spacingMode").and_then(Value::as_str) {
                    Some("fixed") => 1u8,
                    Some("percent") => 2u8,
                    Some("proportional") => 3u8,
                    _ => 0u8,
                };
                let rot_mode = match c.get("rotateMode").and_then(Value::as_str) {
                    Some("chain") => 1u8,
                    Some("chainScale") => 2u8,
                    _ => 0u8,
                };
                flags |= (pos_mode & 0x01) << 1;
                flags |= (spc_mode & 0x03) << 2;
                flags |= (rot_mode & 0x03) << 4;
                let rot = c.get("rotation").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                if rot.abs() > 1e-6 {
                    flags |= 0x40;
                }
                w.write_u8(flags);
                if rot.abs() > 1e-6 {
                    w.write_f32(rot);
                }
                w.write_f32(c.get("position").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                w.write_f32(c.get("spacing").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                w.write_f32(c.get("mixRotate").and_then(Value::as_f64).unwrap_or(1.0) as f32);
                w.write_f32(c.get("mixX").and_then(Value::as_f64).unwrap_or(1.0) as f32);
                w.write_f32(
                    c.get("mixY")
                        .or_else(|| c.get("mixX"))
                        .and_then(Value::as_f64)
                        .unwrap_or(1.0) as f32,
                );
            }
            "transform" => {
                w.write_u8(2);
                let cb = c
                    .get("bones")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                w.write_varint(cb.len() as i32, true);
                for b in cb {
                    let bi = b
                        .as_str()
                        .and_then(|s| bone_idx.get(s).copied())
                        .unwrap_or(0);
                    w.write_varint(bi as i32, true);
                }
                let src = c
                    .get("source")
                    .or_else(|| c.get("target"))
                    .and_then(Value::as_str)
                    .and_then(|s| bone_idx.get(s).copied())
                    .unwrap_or(0);
                w.write_varint(src as i32, true);
                let mut flags = 0u8;
                if c.get("skin").and_then(Value::as_bool).unwrap_or(false) {
                    flags |= 0x01;
                }
                if c.get("localSource")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    flags |= 0x02;
                }
                if c.get("localTarget")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    flags |= 0x04;
                }
                if c.get("additive").and_then(Value::as_bool).unwrap_or(false) {
                    flags |= 0x08;
                }
                if c.get("clamp").and_then(Value::as_bool).unwrap_or(false) {
                    flags |= 0x10;
                }
                let props_opt = c.get("properties").and_then(Value::as_object);
                let ordered_props: Vec<(&str, &Map<String, Value>)> = props_opt
                    .map(|pmap| {
                        TR_PROP_NAMES
                            .iter()
                            .filter_map(|&k| pmap.get(k).and_then(Value::as_object).map(|m| (k, m)))
                            .collect()
                    })
                    .unwrap_or_default();
                flags |= ((ordered_props.len().min(7)) as u8) << 5;
                w.write_u8(flags);

                let mut active = [false; 6];
                for (fname, fobj) in &ordered_props {
                    let fid = tr_prop_id(fname);
                    if (fid as usize) < 6 {
                        active[fid as usize] = true;
                    }
                    w.write_u8(fid);
                    w.write_f32(fobj.get("offset").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                    let to_map = fobj.get("to").and_then(Value::as_object);
                    let mut to_entries: Vec<(&str, &Value)> = Vec::new();
                    if let Some(tm) = to_map {
                        for &k in &TR_PROP_NAMES {
                            if let Some(v) = tm.get(k) {
                                to_entries.push((k, v));
                            }
                        }
                    }
                    w.write_varint(to_entries.len() as i32, true);
                    for (tname, tval) in to_entries {
                        w.write_u8(tr_prop_id(tname));
                        w.write_f32(
                            tval.get("offset").and_then(Value::as_f64).unwrap_or(0.0) as f32
                        );
                        let def_max = if matches!(tname, "scaleX" | "scaleY") {
                            1.0
                        } else {
                            100.0
                        };
                        w.write_f32(
                            tval.get("max").and_then(Value::as_f64).unwrap_or(def_max) as f32
                        );
                        w.write_f32(
                            tval.get("scale").and_then(Value::as_f64).unwrap_or(1.0) as f32,
                        );
                    }
                }

                let mut off_mask = 0u8;
                let mut off_vals = Vec::new();
                for (bit, key) in TR_OFF_NAMES.iter().enumerate() {
                    let v = c.get(*key).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                    if v.abs() > 1e-6 {
                        off_mask |= 1 << bit;
                        off_vals.push(v);
                    }
                }
                w.write_u8(off_mask);
                for v in off_vals {
                    w.write_f32(v);
                }

                let mut mix_mask = 0u8;
                let mut mix_vals = Vec::new();
                for (bit, key) in TR_MIX_NAMES.iter().enumerate() {
                    let raw_opt = c.get(*key).and_then(Value::as_f64);
                    let effective = if let Some(v) = raw_opt {
                        v as f32
                    } else if bit == 2 && active[2] {
                        c.get("mixX").and_then(Value::as_f64).unwrap_or(1.0) as f32
                    } else if bit == 4 && active[4] {
                        c.get("mixScaleX").and_then(Value::as_f64).unwrap_or(1.0) as f32
                    } else if active[bit] {
                        1.0
                    } else {
                        0.0
                    };
                    if effective.abs() > 1e-6 {
                        mix_mask |= 1 << bit;
                        mix_vals.push(effective);
                    }
                }
                w.write_u8(mix_mask);
                for v in mix_vals {
                    w.write_f32(v);
                }
            }
            "physics" => {
                w.write_u8(3);
                let bi = c
                    .get("bone")
                    .and_then(Value::as_str)
                    .and_then(|s| bone_idx.get(s).copied())
                    .unwrap_or(0);
                w.write_varint(bi as i32, true);
                let mut flags = 0u8;
                if c.get("skin").and_then(Value::as_bool).unwrap_or(false) {
                    flags |= 0x01;
                }
                let mut opt_vals = Vec::new();
                for (idx, key) in PHYS_NAMES.iter().enumerate() {
                    if let Some(v) = c.get(*key).and_then(Value::as_f64) {
                        flags |= 1u8 << (idx + 1);
                        opt_vals.push(v as f32);
                    }
                }
                let mass = c.get("mass").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                if (mass - 1.0).abs() > 1e-6 {
                    flags |= 0x80;
                }
                w.write_u8(flags);
                for v in opt_vals {
                    w.write_f32(v);
                }
                let fps = c.get("fps").and_then(Value::as_u64).unwrap_or(60).min(255) as u8;
                w.write_u8(fps);
                w.write_f32(c.get("inertia").and_then(Value::as_f64).unwrap_or(0.5) as f32);
                w.write_f32(c.get("strength").and_then(Value::as_f64).unwrap_or(100.0) as f32);
                w.write_f32(c.get("damping").and_then(Value::as_f64).unwrap_or(0.85) as f32);
                if (flags & 0x80) != 0 {
                    w.write_f32(mass);
                }
                w.write_f32(c.get("wind").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                w.write_f32(c.get("gravity").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                let mut flags2 = 0u8;
                for (bit, gkey) in PHYS_GLOBAL_KEYS.iter().enumerate() {
                    if c.get(*gkey).and_then(Value::as_bool).unwrap_or(false) {
                        flags2 |= 1 << bit;
                    }
                }
                let mix = c.get("mix").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                if (mix - 1.0).abs() > 1e-6 {
                    flags2 |= 0x80;
                }
                w.write_u8(flags2);
                if (flags2 & 0x80) != 0 {
                    w.write_f32(mix);
                }
            }
            other => bail!("Unsupported Spine 4.3 constraint type `{other}`"),
        }
    }

    // Skins
    if let Some(def_skin) = ordered_skins.first() {
        write_skin_slots_43(&mut w, def_skin, &slot_idx, &skin_idx, nonessential)?;
    } else {
        w.write_varint(0, true);
    }
    let extra_cnt = ordered_skins.len().saturating_sub(1);
    w.write_varint(extra_cnt as i32, true);
    for skin in ordered_skins.iter().skip(1) {
        w.write_string(skin.get("name").and_then(Value::as_str));
        if nonessential {
            let col = skin
                .get("color")
                .and_then(Value::as_str)
                .map(|c| parse_hex_rgba(c, [0xfe, 0x9e, 0x4f, 0xff]))
                .unwrap_or([0xfe, 0x9e, 0x4f, 0xff]);
            w.write_rgba_bytes(col);
        }
        let sbones = skin
            .get("bones")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        w.write_varint(sbones.len() as i32, true);
        for b in sbones {
            let bi = b
                .as_str()
                .and_then(|s| bone_idx.get(s).copied())
                .unwrap_or(0);
            w.write_varint(bi as i32, true);
        }
        let scons = skin
            .get("constraints")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        w.write_varint(scons.len() as i32, true);
        for cn in scons {
            let ci = cn
                .as_str()
                .and_then(|s| con_idx.get(s).copied())
                .unwrap_or(0);
            w.write_varint(ci as i32, true);
        }
        write_skin_slots_43(&mut w, skin, &slot_idx, &skin_idx, nonessential)?;
    }

    // Events
    w.write_varint(event_list.len() as i32, true);
    for (ename, eval) in &event_list {
        w.write_string(Some(ename.as_str()));
        w.write_varint(
            eval.get("int").and_then(Value::as_i64).unwrap_or(0) as i32,
            false,
        );
        w.write_f32(eval.get("float").and_then(Value::as_f64).unwrap_or(0.0) as f32);
        let sv = eval.get("string").and_then(Value::as_str);
        w.write_string(sv.or(Some("")));
        let ap = eval.get("audio").and_then(Value::as_str);
        w.write_string(ap);
        if ap.is_some() {
            w.write_f32(eval.get("volume").and_then(Value::as_f64).unwrap_or(1.0) as f32);
            w.write_f32(eval.get("balance").and_then(Value::as_f64).unwrap_or(0.0) as f32);
        }
    }

    // Animations
    let anim_entries: Vec<(&String, &Value)> =
        anims.map(|m| m.iter().collect()).unwrap_or_default();
    w.write_varint(anim_entries.len() as i32, true);
    for (aname, aval) in anim_entries {
        w.write_string(Some(aname.as_str()));
        let slots_map = aval.get("slots").and_then(Value::as_object);
        let bones_map = aval.get("bones").and_then(Value::as_object);
        let ik_map = aval.get("ik").and_then(Value::as_object);
        let tr_map = aval.get("transform").and_then(Value::as_object);
        let ph_map = aval.get("physics").and_then(Value::as_object);
        let att_map = aval.get("attachments").and_then(Value::as_object);
        let draw_arr = aval.get("drawOrder").and_then(Value::as_array);
        let ev_arr = aval.get("events").and_then(Value::as_array);

        let mut nt = 0usize;
        if let Some(m) = slots_map {
            for tl in m.values() {
                nt += tl.as_object().map(|o| o.len()).unwrap_or(0);
            }
        }
        if let Some(m) = bones_map {
            for tl in m.values() {
                nt += tl.as_object().map(|o| o.len()).unwrap_or(0);
            }
        }
        nt += ik_map.map(|m| m.len()).unwrap_or(0);
        nt += tr_map.map(|m| m.len()).unwrap_or(0);
        if let Some(m) = ph_map {
            for tl in m.values() {
                nt += tl.as_object().map(|o| o.len()).unwrap_or(0);
            }
        }
        if let Some(m) = att_map {
            for sl in m.values() {
                if let Some(sl_obj) = sl.as_object() {
                    for atts_obj in sl_obj.values() {
                        nt += atts_obj.as_object().map(|o| o.len()).unwrap_or(0);
                    }
                }
            }
        }
        if draw_arr.is_some_and(|a| !a.is_empty()) {
            nt += 1;
        }
        if ev_arr.is_some_and(|a| !a.is_empty()) {
            nt += 1;
        }
        w.write_varint(nt as i32, true);

        // Slot timelines
        let valid_slots: Vec<(&String, &Map<String, Value>)> = slots_map
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| {
                        slot_idx
                            .contains_key(k)
                            .then(|| v.as_object().map(|o| (k, o)))
                            .flatten()
                    })
                    .collect()
            })
            .unwrap_or_default();
        w.write_varint(valid_slots.len() as i32, true);
        for (sname, tl_map) in valid_slots {
            w.write_varint(slot_idx[sname] as i32, true);
            w.write_varint(tl_map.len() as i32, true);
            for (tt_name, frames_val) in tl_map {
                let frames = frames_val.as_array().map(Vec::as_slice).unwrap_or(&[]);
                match tt_name.as_str() {
                    "attachment" => {
                        w.write_u8(0);
                        w.write_varint(frames.len() as i32, true);
                        for kf in frames {
                            w.write_f32(
                                kf.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32
                            );
                            w.write_string_ref(kf.get("name").and_then(Value::as_str));
                        }
                    }
                    "rgba" | "rgb" | "rgba2" | "rgb2" | "alpha" => {
                        let (tt_id, dims) = match tt_name.as_str() {
                            "rgba" => (1u8, 4usize),
                            "rgb" => (2u8, 3usize),
                            "rgba2" => (3u8, 7usize),
                            "rgb2" => (4u8, 6usize),
                            _ => (5u8, 1usize),
                        };
                        w.write_u8(tt_id);
                        w.write_varint(frames.len() as i32, true);
                        w.write_varint(count_bezier(frames, dims) as i32, true);
                        for (fi, kf) in frames.iter().enumerate() {
                            w.write_f32(
                                kf.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32
                            );
                            match tt_id {
                                1 => {
                                    let c = kf
                                        .get("color")
                                        .and_then(Value::as_str)
                                        .unwrap_or("ffffffff");
                                    w.write_rgba_bytes(parse_hex_rgba(c, [0xff; 4]));
                                }
                                2 => {
                                    let c =
                                        kf.get("color").and_then(Value::as_str).unwrap_or("ffffff");
                                    w.write_rgb_bytes(parse_hex_rgb(c, [0xff; 3]));
                                }
                                3 => {
                                    let lc = kf
                                        .get("light")
                                        .and_then(Value::as_str)
                                        .unwrap_or("ffffffff");
                                    let dc =
                                        kf.get("dark").and_then(Value::as_str).unwrap_or("000000");
                                    w.write_rgba_bytes(parse_hex_rgba(lc, [0xff; 4]));
                                    w.write_rgb_bytes(parse_hex_rgb(dc, [0; 3]));
                                }
                                4 => {
                                    let lc =
                                        kf.get("light").and_then(Value::as_str).unwrap_or("ffffff");
                                    let dc =
                                        kf.get("dark").and_then(Value::as_str).unwrap_or("000000");
                                    w.write_rgb_bytes(parse_hex_rgb(lc, [0xff; 3]));
                                    w.write_rgb_bytes(parse_hex_rgb(dc, [0; 3]));
                                }
                                _ => {
                                    let a = (kf.get("alpha").and_then(Value::as_f64).unwrap_or(1.0)
                                        * 255.0)
                                        .round()
                                        .clamp(0.0, 255.0)
                                        as u8;
                                    w.write_u8(a);
                                }
                            }
                            if fi > 0 {
                                w.write_curve_bytes(frames[fi - 1].get("curve"), dims);
                            }
                        }
                    }
                    other => bail!("Unsupported Spine 4.3 slot timeline `{other}`"),
                }
            }
        }

        // Bone timelines
        let valid_bones: Vec<(&String, &Map<String, Value>)> = bones_map
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| {
                        bone_idx
                            .contains_key(k)
                            .then(|| v.as_object().map(|o| (k, o)))
                            .flatten()
                    })
                    .collect()
            })
            .unwrap_or_default();
        w.write_varint(valid_bones.len() as i32, true);
        for (bname, tl_map) in valid_bones {
            w.write_varint(bone_idx[bname] as i32, true);
            w.write_varint(tl_map.len() as i32, true);
            for (tt_name, frames_val) in tl_map {
                let frames = frames_val.as_array().map(Vec::as_slice).unwrap_or(&[]);
                if tt_name == "inherit" {
                    w.write_u8(10);
                    w.write_varint(frames.len() as i32, true);
                    for kf in frames {
                        w.write_f32(kf.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                        let inh = kf
                            .get("inherit")
                            .and_then(Value::as_str)
                            .map(inherit_to_idx)
                            .unwrap_or(0);
                        w.write_u8(inh);
                    }
                    continue;
                }
                let (tt_id, dims, def_val) = match tt_name.as_str() {
                    "rotate" => (0u8, 1usize, 0.0f32),
                    "translate" => (1u8, 2usize, 0.0f32),
                    "translatex" => (2u8, 1usize, 0.0f32),
                    "translatey" => (3u8, 1usize, 0.0f32),
                    "scale" => (4u8, 2usize, 1.0f32),
                    "scalex" => (5u8, 1usize, 1.0f32),
                    "scaley" => (6u8, 1usize, 1.0f32),
                    "shear" => (7u8, 2usize, 0.0f32),
                    "shearx" => (8u8, 1usize, 0.0f32),
                    "sheary" => (9u8, 1usize, 0.0f32),
                    other => bail!("Unsupported Spine 4.3 bone timeline `{other}`"),
                };
                w.write_u8(tt_id);
                w.write_varint(frames.len() as i32, true);
                w.write_varint(count_bezier(frames, dims) as i32, true);
                for (fi, kf) in frames.iter().enumerate() {
                    w.write_f32(kf.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                    if dims == 2 {
                        w.write_f32(
                            kf.get("x")
                                .and_then(Value::as_f64)
                                .unwrap_or(f64::from(def_val)) as f32,
                        );
                        w.write_f32(
                            kf.get("y")
                                .and_then(Value::as_f64)
                                .unwrap_or(f64::from(def_val)) as f32,
                        );
                    } else {
                        let v = kf
                            .get("value")
                            .or_else(|| kf.get("angle"))
                            .and_then(Value::as_f64)
                            .unwrap_or(f64::from(def_val)) as f32;
                        w.write_f32(v);
                    }
                    if fi > 0 {
                        w.write_curve_bytes(frames[fi - 1].get("curve"), dims);
                    }
                }
            }
        }

        // IK timelines
        let valid_ik: Vec<(&String, &[Value])> = ik_map
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| {
                        con_idx
                            .contains_key(k)
                            .then(|| v.as_array().map(|a| (k, a.as_slice())))
                            .flatten()
                    })
                    .collect()
            })
            .unwrap_or_default();
        w.write_varint(valid_ik.len() as i32, true);
        for (cname, frames) in valid_ik {
            let ci = con_idx[cname];
            let con_def_bend = constraints
                .get(ci)
                .and_then(|c| c.get("bendPositive"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            w.write_varint(ci as i32, true);
            w.write_varint(frames.len() as i32, true);
            w.write_varint(count_bezier(frames, 2) as i32, true);
            for (fi, kf) in frames.iter().enumerate() {
                let mix = kf.get("mix").and_then(Value::as_f64).unwrap_or(1.0) as f32;
                let soft = kf.get("softness").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                let bend = kf
                    .get("bendPositive")
                    .and_then(Value::as_bool)
                    .unwrap_or(con_def_bend);
                let comp = kf.get("compress").and_then(Value::as_bool).unwrap_or(false);
                let stretch = kf.get("stretch").and_then(Value::as_bool).unwrap_or(false);

                let mut fl = if (mix - 1.0).abs() < 1e-6 {
                    0x01
                } else if mix.abs() < 1e-6 {
                    0x02
                } else {
                    0x03
                };
                if soft.abs() > 1e-6 {
                    fl |= 0x04;
                }
                if bend {
                    fl |= 0x08;
                }
                if comp {
                    fl |= 0x10;
                }
                if stretch {
                    fl |= 0x20;
                }
                if fi > 0 {
                    let prev_curve = frames[fi - 1].get("curve");
                    match prev_curve {
                        Some(Value::String(s)) if s == "stepped" => fl |= 1 << 6,
                        Some(Value::Array(_)) => fl |= 2 << 6,
                        _ => {}
                    }
                }
                w.write_u8(fl);
                w.write_f32(kf.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                if (fl & 0x03) == 0x03 {
                    w.write_f32(mix);
                }
                if (fl & 0x04) != 0 {
                    w.write_f32(soft);
                }
                if fi > 0 && (fl >> 6) == 2 {
                    if let Some(Value::Array(arr)) = frames[fi - 1].get("curve") {
                        for d in 0..2 {
                            let base = (d * 4).min(arr.len().saturating_sub(4));
                            for k in 0..4 {
                                w.write_f32(
                                    arr.get(base + k).and_then(Value::as_f64).unwrap_or(0.0) as f32,
                                );
                            }
                        }
                    }
                }
            }
        }

        // Transform timelines
        let valid_tr: Vec<(&String, &[Value])> = tr_map
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| {
                        con_idx
                            .contains_key(k)
                            .then(|| v.as_array().map(|a| (k, a.as_slice())))
                            .flatten()
                    })
                    .collect()
            })
            .unwrap_or_default();
        w.write_varint(valid_tr.len() as i32, true);
        for (cname, frames) in valid_tr {
            let ci = con_idx[cname];
            let active = transform_active_mask(&constraints[ci]);
            w.write_varint(ci as i32, true);
            w.write_varint(frames.len() as i32, true);
            w.write_varint(count_bezier(frames, 6) as i32, true);
            for (fi, kf) in frames.iter().enumerate() {
                w.write_f32(kf.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                for (mi, mkey) in TR_MIX_NAMES.iter().enumerate() {
                    let v = if let Some(val) = kf.get(*mkey).and_then(Value::as_f64) {
                        val as f32
                    } else if mi == 2 && active[2] {
                        kf.get("mixX").and_then(Value::as_f64).unwrap_or(1.0) as f32
                    } else if mi == 4 && active[4] {
                        kf.get("mixScaleX").and_then(Value::as_f64).unwrap_or(1.0) as f32
                    } else if active[mi] {
                        1.0
                    } else {
                        0.0
                    };
                    w.write_f32(v);
                }
                if fi > 0 {
                    w.write_curve_bytes(frames[fi - 1].get("curve"), 6);
                }
            }
        }

        // Path (0)
        w.write_varint(0, true);

        // Physics timelines
        let valid_ph: Vec<(&String, &Map<String, Value>)> = ph_map
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| {
                        con_idx
                            .contains_key(k)
                            .then(|| v.as_object().map(|o| (k, o)))
                            .flatten()
                    })
                    .collect()
            })
            .unwrap_or_default();
        w.write_varint(valid_ph.len() as i32, true);
        for (cname, pmap) in valid_ph {
            w.write_varint(con_idx[cname] as i32, true);
            w.write_varint(pmap.len() as i32, true);
            for (tname, frames_val) in pmap {
                let tt_id = PHYS_TL_NAMES
                    .iter()
                    .position(|&x| x == tname.as_str())
                    .unwrap_or(6) as u8;
                let frames = frames_val.as_array().map(Vec::as_slice).unwrap_or(&[]);
                w.write_u8(tt_id);
                w.write_varint(frames.len() as i32, true);
                if tt_id == 7 {
                    for kf in frames {
                        w.write_f32(kf.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                    }
                } else {
                    w.write_varint(count_bezier(frames, 1) as i32, true);
                    for (fi, kf) in frames.iter().enumerate() {
                        w.write_f32(kf.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                        w.write_f32(kf.get("value").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                        if fi > 0 {
                            w.write_curve_bytes(frames[fi - 1].get("curve"), 1);
                        }
                    }
                }
            }
        }

        // Slider (0)
        w.write_varint(0, true);

        // Attachments (Deform)
        let valid_skins: Vec<(&String, &Map<String, Value>)> = att_map
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| {
                        skin_idx
                            .contains_key(k)
                            .then(|| v.as_object().map(|o| (k, o)))
                            .flatten()
                    })
                    .collect()
            })
            .unwrap_or_default();
        w.write_varint(valid_skins.len() as i32, true);
        for (sk_name, sl_map) in valid_skins {
            w.write_varint(skin_idx[sk_name] as i32, true);
            let valid_sl: Vec<(&String, &Map<String, Value>)> = sl_map
                .iter()
                .filter_map(|(k, v)| {
                    slot_idx
                        .contains_key(k)
                        .then(|| v.as_object().map(|o| (k, o)))
                        .flatten()
                })
                .collect();
            w.write_varint(valid_sl.len() as i32, true);
            for (sl_name, at_map) in valid_sl {
                w.write_varint(slot_idx[sl_name] as i32, true);
                w.write_varint(at_map.len() as i32, true);
                for (att_key, att_tl) in at_map {
                    w.write_string_ref(Some(att_key.as_str()));
                    let frames = att_tl
                        .get("deform")
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    w.write_u8(0);
                    w.write_varint(frames.len() as i32, true);
                    w.write_varint(count_bezier(frames, 1) as i32, true);
                    for (fi, kf) in frames.iter().enumerate() {
                        w.write_f32(kf.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32);
                        if fi > 0 {
                            w.write_curve_bytes(frames[fi - 1].get("curve"), 1);
                        }
                        let verts = kf
                            .get("vertices")
                            .and_then(Value::as_array)
                            .map(Vec::as_slice)
                            .unwrap_or(&[]);
                        w.write_varint(verts.len() as i32, true);
                        if !verts.is_empty() {
                            let start =
                                kf.get("offset").and_then(Value::as_u64).unwrap_or(0) as i32;
                            w.write_varint(start, true);
                            for v in verts {
                                w.write_f32(v.as_f64().unwrap_or(0.0) as f32);
                            }
                        }
                    }
                }
            }
        }

        // DrawOrder
        let do_frames = draw_arr.map(Vec::as_slice).unwrap_or(&[]);
        w.write_varint(do_frames.len() as i32, true);
        for kf in do_frames {
            w.write_f32(kf.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32);
            let offs = kf
                .get("offsets")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            w.write_varint(offs.len() as i32, true);
            for off in offs {
                let si = off
                    .get("slot")
                    .and_then(Value::as_str)
                    .and_then(|s| slot_idx.get(s).copied())
                    .unwrap_or(0);
                let delta = off.get("offset").and_then(Value::as_i64).unwrap_or(0) as i32;
                w.write_varint(si as i32, true);
                w.write_varint(delta, true);
            }
        }

        // Reserved s8 (0)
        w.write_varint(0, true);

        // Events
        let ev_frames = ev_arr.map(Vec::as_slice).unwrap_or(&[]);
        w.write_varint(ev_frames.len() as i32, true);
        for kf in ev_frames {
            w.write_f32(kf.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32);
            let ename = kf.get("name").and_then(Value::as_str).unwrap_or("");
            let ei = event_idx.get(ename).copied().unwrap_or(0);
            w.write_varint(ei as i32, true);
            let def_ev = event_list.get(ei).map(|(_, v)| *v);
            let iv = kf.get("int").and_then(Value::as_i64).unwrap_or_else(|| {
                def_ev
                    .and_then(|v| v.get("int"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
            }) as i32;
            let fv = kf.get("float").and_then(Value::as_f64).unwrap_or_else(|| {
                def_ev
                    .and_then(|v| v.get("float"))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0)
            }) as f32;
            w.write_varint(iv, false);
            w.write_f32(fv);
            let str_opt = kf.get("string").and_then(Value::as_str);
            w.write_bool(str_opt.is_some());
            if let Some(s) = str_opt {
                w.write_string(Some(s));
            }
            if let Some(dev) = def_ev {
                if dev.get("audio").and_then(Value::as_str).is_some() {
                    w.write_f32(
                        kf.get("volume")
                            .or_else(|| dev.get("volume"))
                            .and_then(Value::as_f64)
                            .unwrap_or(1.0) as f32,
                    );
                    w.write_f32(
                        kf.get("balance")
                            .or_else(|| dev.get("balance"))
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0) as f32,
                    );
                }
            }
        }

        // End of animation sentinel
        w.b.extend_from_slice(&(-1i32).to_be_bytes());
    }

    Ok(w.b)
}

// ── Bezier Curve Conversion Helpers ───────────────────────────────────────────

fn world_curve_to_38(
    curve: Option<&Value>,
    t0: f64,
    t1: f64,
    v0: &[f64],
    v1: &[f64],
) -> Option<Value> {
    let curve = curve?;
    if curve.as_str() == Some("stepped") {
        return Some(json!("stepped"));
    }
    let arr = curve.as_array()?;
    if arr.len() < 4 {
        return None;
    }
    let dt = t1 - t0;
    if dt.abs() < 1e-6 {
        return None;
    }
    let dims = (arr.len() / 4).min(v0.len()).min(v1.len());
    if dims == 0 {
        return None;
    }
    // Average normalized (cx, cy) across dimensions whose endpoints actually change
    let (mut nx1_sum, mut ny1_sum, mut nx2_sum, mut ny2_sum) = (0.0, 0.0, 0.0, 0.0);
    let mut active = 0usize;
    for d in 0..dims {
        let base = d * 4;
        let cx1 = arr[base].as_f64().unwrap_or(t0);
        let cy1 = arr[base + 1].as_f64().unwrap_or(v0[d]);
        let cx2 = arr[base + 2].as_f64().unwrap_or(t1);
        let cy2 = arr[base + 3].as_f64().unwrap_or(v1[d]);
        let dv = v1[d] - v0[d];
        if dv.abs() > 1e-4 {
            let nx1 = ((cx1 - t0) / dt).clamp(0.0, 1.0);
            let nx2 = ((cx2 - t0) / dt).clamp(0.0, 1.0);
            let ny1 = (cy1 - v0[d]) / dv;
            let ny2 = (cy2 - v0[d]) / dv;
            if nx1.is_finite() && ny1.is_finite() && nx2.is_finite() && ny2.is_finite() {
                nx1_sum += nx1;
                ny1_sum += ny1.clamp(-25.0, 25.0);
                nx2_sum += nx2;
                ny2_sum += ny2.clamp(-25.0, 25.0);
                active += 1;
            }
        }
    }
    let (nx1, ny1, nx2, ny2) = if active == 0 {
        let cx1 = arr[0].as_f64().unwrap_or(t0);
        let cx2 = arr[2].as_f64().unwrap_or(t1);
        let x1 = ((cx1 - t0) / dt).clamp(0.0, 1.0);
        let x2 = ((cx2 - t0) / dt).clamp(0.0, 1.0);
        (x1, 0.0, x2, 1.0)
    } else {
        let n = active as f64;
        (
            (nx1_sum / n).clamp(0.0, 1.0),
            ny1_sum / n,
            (nx2_sum / n).clamp(0.0, 1.0),
            ny2_sum / n,
        )
    };
    if !nx1.is_finite() || !ny1.is_finite() || !nx2.is_finite() || !ny2.is_finite() {
        return None;
    }
    if (nx1 - ny1).abs() < 1e-4 && (nx2 - ny2).abs() < 1e-4 {
        return None;
    }
    Some(json!([nx1, ny1, nx2, ny2]))
}

fn extract_38_curve_value(kf: &Value) -> Option<Value> {
    let curve = kf.get("curve")?;
    if curve.as_str() == Some("stepped") {
        return Some(json!("stepped"));
    }
    if curve.is_array() {
        return Some(curve.clone());
    }
    let c1 = curve.as_f64()?;
    let c2 = kf.get("c2").and_then(Value::as_f64).unwrap_or(0.0);
    let c3 = kf.get("c3").and_then(Value::as_f64).unwrap_or(1.0);
    let c4 = kf.get("c4").and_then(Value::as_f64).unwrap_or(1.0);
    Some(json!([c1, c2, c3, c4]))
}

pub(crate) fn curve_38_to_world(
    curve: Option<&Value>,
    t0: f64,
    t1: f64,
    v0: &[f64],
    v1: &[f64],
) -> Option<Value> {
    let curve = curve?;
    if curve.as_str() == Some("stepped") {
        return Some(json!("stepped"));
    }
    let arr = curve.as_array()?;
    if arr.len() < 4 {
        return None;
    }
    let nx1 = arr[0].as_f64().unwrap_or(0.0);
    let ny1 = arr[1].as_f64().unwrap_or(0.0);
    let nx2 = arr[2].as_f64().unwrap_or(1.0);
    let ny2 = arr[3].as_f64().unwrap_or(1.0);
    let dt = t1 - t0;
    let cx1 = t0 + dt * nx1;
    let cx2 = t0 + dt * nx2;
    let mut out = Vec::with_capacity(v0.len() * 4);
    for d in 0..v0.len() {
        let dv = v1[d] - v0[d];
        out.push(json!(cx1));
        out.push(json!(v0[d] + dv * ny1));
        out.push(json!(cx2));
        out.push(json!(v0[d] + dv * ny2));
    }
    Some(Value::Array(out))
}

fn rgba_to_f64s(hex: &str, default: [u8; 4]) -> [f64; 4] {
    let b = parse_hex_rgba(hex, default);
    [
        f64::from(b[0]) / 255.0,
        f64::from(b[1]) / 255.0,
        f64::from(b[2]) / 255.0,
        f64::from(b[3]) / 255.0,
    ]
}

fn rgb_to_f64s(hex: &str, default: [u8; 3]) -> [f64; 3] {
    let b = parse_hex_rgb(hex, default);
    [
        f64::from(b[0]) / 255.0,
        f64::from(b[1]) / 255.0,
        f64::from(b[2]) / 255.0,
    ]
}

// ── 4.3 JSON -> 3.8 JSON Converter ─────────────────────────────────────────────

/// Convert a Spine `4.3.x` JSON document into Spine `3.8.75` JSON compatible with the 3.8 runtime & exporter.
pub fn convert_43_to_38(v43: &Value) -> Value {
    let mut out = Map::new();

    // skeleton
    if let Some(skel) = v43.get("skeleton").and_then(Value::as_object) {
        let mut s = Map::new();
        if let Some(h) = skel.get("hash") {
            s.insert("hash".to_owned(), h.clone());
        }
        s.insert("spine".to_owned(), json!("3.8.75"));
        for k in ["x", "y", "width", "height", "fps", "images", "audio"] {
            if let Some(v) = skel.get(k) {
                if !v.is_null() {
                    s.insert(k.to_owned(), v.clone());
                }
            }
        }
        out.insert("skeleton".to_owned(), Value::Object(s));
    }

    // bones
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

    // slots
    if let Some(slots) = v43.get("slots").and_then(Value::as_array) {
        let mapped: Vec<Value> = slots
            .iter()
            .filter_map(|sl| {
                let mut obj = sl.as_object()?.clone();
                obj.remove("visible");
                Some(Value::Object(obj))
            })
            .collect();
        out.insert("slots".to_owned(), Value::Array(mapped));
    }

    // constraints -> split ik, transform, path (preserving dense 0..N-1 order)
    let mut con_kind_map: HashMap<String, &'static str> = HashMap::new();
    let mut ik_defaults: HashMap<String, IkDefaults43> = HashMap::new();
    let mut tr_active_masks: HashMap<String, [bool; 6]> = HashMap::new();
    let mut ik_out = Vec::new();
    let mut tr_out = Vec::new();
    let mut path_out = Vec::new();
    let mut next_order: usize = 0;
    if let Some(cons) = v43.get("constraints").and_then(Value::as_array) {
        for c in cons {
            let Some(obj) = c.as_object() else {
                continue;
            };
            let cname = obj.get("name").and_then(Value::as_str).unwrap_or("");
            match obj.get("type").and_then(Value::as_str) {
                Some("ik") => {
                    con_kind_map.insert(cname.to_owned(), "ik");
                    ik_defaults.insert(
                        cname.to_owned(),
                        IkDefaults43 {
                            mix: obj.get("mix").and_then(Value::as_f64).unwrap_or(1.0),
                            softness: obj.get("softness").and_then(Value::as_f64).unwrap_or(0.0),
                            bend_positive: obj
                                .get("bendPositive")
                                .and_then(Value::as_bool)
                                .unwrap_or(true),
                            compress: obj
                                .get("compress")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            stretch: obj.get("stretch").and_then(Value::as_bool).unwrap_or(false),
                        },
                    );
                    let mut m = obj.clone();
                    m.remove("type");
                    m.remove("scaleY");
                    m.insert("order".to_owned(), json!(next_order));
                    next_order += 1;
                    ik_out.push(Value::Object(m));
                }
                Some("transform") => {
                    con_kind_map.insert(cname.to_owned(), "transform");
                    let active = transform_active_mask(c);
                    tr_active_masks.insert(cname.to_owned(), active);
                    let mut m = Map::new();
                    m.insert("name".to_owned(), json!(cname));
                    if let Some(b) = obj.get("bones") {
                        m.insert("bones".to_owned(), b.clone());
                    }
                    if let Some(src) = obj.get("source").or_else(|| obj.get("target")) {
                        m.insert("target".to_owned(), src.clone());
                    }
                    if let Some(skin) = obj.get("skin") {
                        m.insert("skin".to_owned(), skin.clone());
                    }
                    let mix_rot = obj
                        .get("mixRotate")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[0] { 1.0 } else { 0.0 });
                    let mix_x = obj
                        .get("mixX")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[1] { 1.0 } else { 0.0 });
                    let mix_y = obj.get("mixY").and_then(Value::as_f64).unwrap_or(mix_x);
                    let mix_sx = obj
                        .get("mixScaleX")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[3] { 1.0 } else { 0.0 });
                    let mix_sy = obj
                        .get("mixScaleY")
                        .and_then(Value::as_f64)
                        .unwrap_or(mix_sx);
                    let mix_sh = obj
                        .get("mixShearY")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[5] { 1.0 } else { 0.0 });
                    let tr_mix = (mix_x + mix_y) * 0.5;
                    let sc_mix = (mix_sx + mix_sy) * 0.5;
                    if (mix_rot - 1.0).abs() > 1e-6 {
                        m.insert("rotateMix".to_owned(), json!(mix_rot));
                    }
                    if (tr_mix - 1.0).abs() > 1e-6 {
                        m.insert("translateMix".to_owned(), json!(tr_mix));
                    }
                    if (sc_mix - 1.0).abs() > 1e-6 {
                        m.insert("scaleMix".to_owned(), json!(sc_mix));
                    }
                    if (mix_sh - 1.0).abs() > 1e-6 {
                        m.insert("shearMix".to_owned(), json!(mix_sh));
                    }
                    for k in ["rotation", "x", "y", "scaleX", "scaleY", "shearY"] {
                        if let Some(v) = obj.get(k) {
                            m.insert(k.to_owned(), v.clone());
                        }
                    }
                    if obj.get("additive").and_then(Value::as_bool) == Some(true) {
                        m.insert("relative".to_owned(), json!(true));
                    }
                    if obj.get("localSource").and_then(Value::as_bool) == Some(true)
                        || obj.get("localTarget").and_then(Value::as_bool) == Some(true)
                    {
                        m.insert("local".to_owned(), json!(true));
                    }
                    m.insert("order".to_owned(), json!(next_order));
                    next_order += 1;
                    tr_out.push(Value::Object(m));
                }
                Some("path") => {
                    con_kind_map.insert(cname.to_owned(), "path");
                    let mut m = Map::new();
                    m.insert("name".to_owned(), json!(cname));
                    if let Some(b) = obj.get("bones") {
                        m.insert("bones".to_owned(), b.clone());
                    }
                    if let Some(sl) = obj.get("slot").or_else(|| obj.get("target")) {
                        m.insert("target".to_owned(), sl.clone());
                    }
                    if let Some(skin) = obj.get("skin") {
                        m.insert("skin".to_owned(), skin.clone());
                    }
                    for k in ["positionMode", "rotateMode", "position", "spacing"] {
                        if let Some(v) = obj.get(k) {
                            m.insert(k.to_owned(), v.clone());
                        }
                    }
                    if let Some(sm) = obj.get("spacingMode").and_then(Value::as_str) {
                        let mapped = if sm == "proportional" { "percent" } else { sm };
                        m.insert("spacingMode".to_owned(), json!(mapped));
                    }
                    if let Some(rot) = obj.get("rotation") {
                        m.insert("rotation".to_owned(), rot.clone());
                    }
                    if let Some(mr) = obj.get("mixRotate") {
                        m.insert("rotateMix".to_owned(), mr.clone());
                    }
                    if let Some(mx) = obj.get("mixX").and_then(Value::as_f64) {
                        let my = obj.get("mixY").and_then(Value::as_f64).unwrap_or(mx);
                        m.insert("translateMix".to_owned(), json!((mx + my) * 0.5));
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

    // skins
    if let Some(skins) = v43.get("skins").and_then(Value::as_array) {
        let mut skins38 = Vec::with_capacity(skins.len());
        for s in skins {
            let Some(obj) = s.as_object() else {
                continue;
            };
            let mut m = Map::new();
            m.insert(
                "name".to_owned(),
                obj.get("name").cloned().unwrap_or_else(|| json!("default")),
            );
            if let Some(b) = obj.get("bones") {
                m.insert("bones".to_owned(), b.clone());
            }
            if let Some(cons) = obj.get("constraints").and_then(Value::as_array) {
                let mut sik = Vec::new();
                let mut str_c = Vec::new();
                let mut spath = Vec::new();
                for cn in cons {
                    if let Some(name) = cn.as_str() {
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
                let mut new_atts = Map::new();
                for (sl_name, sl_val) in atts {
                    if let Some(sl_obj) = sl_val.as_object() {
                        let mut new_sl = Map::new();
                        for (ak, av) in sl_obj {
                            if let Some(mut aobj) = av.as_object().cloned() {
                                if aobj.get("type").and_then(Value::as_str) == Some("linkedmesh") {
                                    if let Some(src) = aobj.remove("source") {
                                        aobj.insert("parent".to_owned(), src);
                                    }
                                    if let Some(tl) = aobj.remove("timelines") {
                                        aobj.insert("deform".to_owned(), tl);
                                    }
                                }
                                if let Some(seq_obj) =
                                    aobj.remove("sequence").and_then(|v| v.as_object().cloned())
                                {
                                    // Resolve Spine 4.x sequence attachment to its setup-frame atlas region so Spine 3.8 can load it.
                                    let start =
                                        seq_obj.get("start").and_then(Value::as_i64).unwrap_or(1);
                                    let digits =
                                        seq_obj.get("digits").and_then(Value::as_u64).unwrap_or(0)
                                            as usize;
                                    let setup_idx = seq_obj
                                        .get("setupIndex")
                                        .and_then(Value::as_i64)
                                        .unwrap_or(0);
                                    let frame_num = start + setup_idx;
                                    let base_path = aobj
                                        .get("path")
                                        .and_then(Value::as_str)
                                        .or_else(|| aobj.get("name").and_then(Value::as_str))
                                        .unwrap_or(ak.as_str())
                                        .to_owned();
                                    let resolved = if digits > 0 {
                                        format!("{base_path}{frame_num:0digits$}")
                                    } else {
                                        format!("{base_path}{frame_num}")
                                    };
                                    aobj.insert("path".to_owned(), Value::String(resolved));
                                }
                                new_sl.insert(ak.clone(), Value::Object(aobj));
                            }
                        }
                        if !new_sl.is_empty() {
                            new_atts.insert(sl_name.clone(), Value::Object(new_sl));
                        }
                    }
                }
                m.insert("attachments".to_owned(), Value::Object(new_atts));
            } else {
                m.insert("attachments".to_owned(), Value::Object(Map::new()));
            }
            skins38.push(Value::Object(m));
        }
        out.insert("skins".to_owned(), Value::Array(skins38));
    }

    if let Some(ev) = v43.get("events") {
        out.insert("events".to_owned(), ev.clone());
    }

    // animations
    if let Some(anims) = v43.get("animations").and_then(Value::as_object) {
        let mut anims38 = Map::new();
        for (aname, aval) in anims {
            anims38.insert(
                aname.clone(),
                convert_anim_43_to_38(aval, &tr_active_masks, &ik_defaults),
            );
        }
        out.insert("animations".to_owned(), Value::Object(anims38));
    }

    Value::Object(out)
}

#[derive(Clone, Copy)]
struct IkDefaults43 {
    mix: f64,
    softness: f64,
    bend_positive: bool,
    compress: bool,
    stretch: bool,
}

#[derive(Clone, Copy)]
enum AxisCurveSeg {
    Inactive([f64; 4]),
    Linear([f64; 4]),
    Bezier([f64; 4]),
    Stepped([f64; 4]),
}

impl AxisCurveSeg {
    fn pts(self) -> [f64; 4] {
        match self {
            Self::Inactive(p) | Self::Linear(p) | Self::Bezier(p) | Self::Stepped(p) => p,
        }
    }
    fn is_stepped(self) -> bool {
        matches!(self, Self::Stepped(_))
    }
    fn is_inactive(self) -> bool {
        matches!(self, Self::Inactive(_))
    }
    fn is_bezier(self) -> bool {
        matches!(self, Self::Bezier(_))
    }
}

fn bezier_cubic(p0: f64, p1: f64, p2: f64, p3: f64, s: f64) -> f64 {
    let u = 1.0 - s;
    u * u * u * p0 + 3.0 * u * u * s * p1 + 3.0 * u * s * s * p2 + s * s * s * p3
}

fn bezier_cubic_deriv(p0: f64, p1: f64, p2: f64, p3: f64, s: f64) -> f64 {
    let u = 1.0 - s;
    3.0 * u * u * (p1 - p0) + 6.0 * u * s * (p2 - p1) + 3.0 * s * s * (p3 - p2)
}

fn solve_bezier_s(t: f64, t0: f64, cx1: f64, cx2: f64, t1: f64) -> f64 {
    if t <= t0 {
        return 0.0;
    }
    if t >= t1 {
        return 1.0;
    }
    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..32 {
        let mid = 0.5 * (lo + hi);
        if bezier_cubic(t0, cx1, cx2, t1, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    0.5 * (lo + hi)
}

#[allow(clippy::too_many_arguments)]
fn eval_world_bezier_1d(
    time: f64,
    t0: f64,
    t1: f64,
    v0: f64,
    v1: f64,
    cx1: f64,
    cy1: f64,
    cx2: f64,
    cy2: f64,
) -> f64 {
    if (t1 - t0).abs() < 1e-9 {
        return v0;
    }
    let s = solve_bezier_s(time, t0, cx1, cx2, t1);
    bezier_cubic(v0, cy1, cy2, v1, s)
}

#[allow(clippy::too_many_arguments)]
fn subdivide_world_bezier_1d(
    t0: f64,
    t1: f64,
    v0: f64,
    v1: f64,
    cx1: f64,
    cy1: f64,
    cx2: f64,
    cy2: f64,
    ta: f64,
    tb: f64,
) -> [f64; 4] {
    let sa = solve_bezier_s(ta, t0, cx1, cx2, t1);
    let sb = solve_bezier_s(tb, t0, cx1, cx2, t1);
    if sb - sa < 1e-9 {
        let dt = tb - ta;
        let va = bezier_cubic(v0, cy1, cy2, v1, sa);
        let vb = bezier_cubic(v0, cy1, cy2, v1, sb);
        return [
            ta + dt / 3.0,
            va + (vb - va) / 3.0,
            tb - dt / 3.0,
            va + 2.0 * (vb - va) / 3.0,
        ];
    }
    let ds = (sb - sa) / 3.0;
    let xa = bezier_cubic(t0, cx1, cx2, t1, sa);
    let ya = bezier_cubic(v0, cy1, cy2, v1, sa);
    let xb = bezier_cubic(t0, cx1, cx2, t1, sb);
    let yb = bezier_cubic(v0, cy1, cy2, v1, sb);
    let dtx_a = bezier_cubic_deriv(t0, cx1, cx2, t1, sa);
    let dvy_a = bezier_cubic_deriv(v0, cy1, cy2, v1, sa);
    let dtx_b = bezier_cubic_deriv(t0, cx1, cx2, t1, sb);
    let dvy_b = bezier_cubic_deriv(v0, cy1, cy2, v1, sb);
    [
        xa + dtx_a * ds,
        ya + dvy_a * ds,
        xb - dtx_b * ds,
        yb - dvy_b * ds,
    ]
}

fn sample_scalar_track_43(frames: &[Value], time: f64, def_val: f64) -> f64 {
    if frames.is_empty() {
        return def_val;
    }
    let first_t = frames[0].get("time").and_then(Value::as_f64).unwrap_or(0.0);
    if time <= first_t + 1e-6 {
        return frames[0]
            .get("value")
            .and_then(Value::as_f64)
            .unwrap_or(def_val);
    }
    for i in 0..frames.len().saturating_sub(1) {
        let t0 = frames[i].get("time").and_then(Value::as_f64).unwrap_or(0.0);
        let t1 = frames[i + 1]
            .get("time")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if time <= t1 + 1e-6 {
            let v0 = frames[i]
                .get("value")
                .and_then(Value::as_f64)
                .unwrap_or(def_val);
            let v1 = frames[i + 1]
                .get("value")
                .and_then(Value::as_f64)
                .unwrap_or(def_val);
            let curve = frames[i].get("curve");
            if curve.and_then(Value::as_str) == Some("stepped") || (t1 - t0).abs() < 1e-6 {
                return v0;
            }
            if let Some(arr) = curve.and_then(Value::as_array) {
                if arr.len() >= 4 {
                    let cx1 = arr[0].as_f64().unwrap_or(t0);
                    let cy1 = arr[1].as_f64().unwrap_or(v0);
                    let cx2 = arr[2].as_f64().unwrap_or(t1);
                    let cy2 = arr[3].as_f64().unwrap_or(v1);
                    return eval_world_bezier_1d(time, t0, t1, v0, v1, cx1, cy1, cx2, cy2);
                }
            }
            let u = ((time - t0) / (t1 - t0)).clamp(0.0, 1.0);
            return v0 + (v1 - v0) * u;
        }
    }
    frames
        .last()
        .and_then(|f| f.get("value"))
        .and_then(Value::as_f64)
        .unwrap_or(def_val)
}

fn segment_curve_for_axis(frames: &[Value], ta: f64, tb: f64, def_val: f64) -> AxisCurveSeg {
    let dt = tb - ta;
    let va = sample_scalar_track_43(frames, ta, def_val);
    let vb = sample_scalar_track_43(frames, tb, def_val);
    let linear_pts = [
        ta + dt / 3.0,
        va + (vb - va) / 3.0,
        tb - dt / 3.0,
        va + 2.0 * (vb - va) / 3.0,
    ];
    if frames.len() < 2 {
        return AxisCurveSeg::Inactive(linear_pts);
    }
    let first_t = frames[0].get("time").and_then(Value::as_f64).unwrap_or(0.0);
    let last_t = frames
        .last()
        .and_then(|f| f.get("time"))
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    if tb <= first_t + 1e-6 || ta >= last_t - 1e-6 {
        return AxisCurveSeg::Inactive(linear_pts);
    }
    for i in 0..frames.len().saturating_sub(1) {
        let t0 = frames[i].get("time").and_then(Value::as_f64).unwrap_or(0.0);
        let t1 = frames[i + 1]
            .get("time")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if ta >= t0 - 1e-5 && tb <= t1 + 1e-5 {
            let v0 = frames[i]
                .get("value")
                .and_then(Value::as_f64)
                .unwrap_or(def_val);
            let v1 = frames[i + 1]
                .get("value")
                .and_then(Value::as_f64)
                .unwrap_or(def_val);
            let curve = frames[i].get("curve");
            if curve.and_then(Value::as_str) == Some("stepped") {
                if tb >= t1 - 1e-5 && (v1 - v0).abs() > 1e-6 {
                    return AxisCurveSeg::Stepped([tb - dt * 0.01, va, tb, va]);
                }
                return AxisCurveSeg::Inactive(linear_pts);
            }
            if let Some(arr) = curve.and_then(Value::as_array) {
                if arr.len() >= 4 {
                    let cx1 = arr[0].as_f64().unwrap_or(t0);
                    let cy1 = arr[1].as_f64().unwrap_or(v0);
                    let cx2 = arr[2].as_f64().unwrap_or(t1);
                    let cy2 = arr[3].as_f64().unwrap_or(v1);
                    let pts = if (ta - t0).abs() < 1e-5 && (tb - t1).abs() < 1e-5 {
                        [cx1, cy1, cx2, cy2]
                    } else {
                        subdivide_world_bezier_1d(t0, t1, v0, v1, cx1, cy1, cx2, cy2, ta, tb)
                    };
                    return AxisCurveSeg::Bezier(pts);
                }
            }
            return AxisCurveSeg::Linear(linear_pts);
        }
    }
    AxisCurveSeg::Inactive(linear_pts)
}

fn merge_split_axis_track_43(
    x_frames: Option<&Vec<Value>>,
    y_frames: Option<&Vec<Value>>,
    def_val: f64,
) -> Option<Vec<Value>> {
    if x_frames.is_none() && y_frames.is_none() {
        return None;
    }
    let xf = x_frames.map(Vec::as_slice).unwrap_or(&[]);
    let yf = y_frames.map(Vec::as_slice).unwrap_or(&[]);
    let mut times: Vec<f64> = xf
        .iter()
        .chain(yf.iter())
        .map(|f| f.get("time").and_then(Value::as_f64).unwrap_or(0.0))
        .collect();
    times.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut dedup: Vec<f64> = Vec::new();
    for t in times {
        if dedup.last().is_none_or(|&prev| (t - prev).abs() > 1e-5) {
            dedup.push(t);
        }
    }
    let mut combined = Vec::with_capacity(dedup.len());
    for (idx, &t) in dedup.iter().enumerate() {
        let mut obj = Map::new();
        if t.abs() > 1e-6 {
            obj.insert("time".to_owned(), json!(t));
        }
        let vx = sample_scalar_track_43(xf, t, def_val);
        let vy = sample_scalar_track_43(yf, t, def_val);
        if (vx - def_val).abs() > 1e-6 {
            obj.insert("x".to_owned(), json!(vx));
        }
        if (vy - def_val).abs() > 1e-6 {
            obj.insert("y".to_owned(), json!(vy));
        }
        if idx + 1 < dedup.len() {
            let tb = dedup[idx + 1];
            let sx = segment_curve_for_axis(xf, t, tb, def_val);
            let sy = segment_curve_for_axis(yf, t, tb, def_val);
            if (sx.is_stepped() && (sy.is_stepped() || sy.is_inactive()))
                || (sy.is_stepped() && (sx.is_stepped() || sx.is_inactive()))
            {
                obj.insert("curve".to_owned(), json!("stepped"));
            } else if sx.is_bezier() || sy.is_bezier() || sx.is_stepped() || sy.is_stepped() {
                let xp = sx.pts();
                let yp = sy.pts();
                obj.insert(
                    "curve".to_owned(),
                    json!([xp[0], xp[1], xp[2], xp[3], yp[0], yp[1], yp[2], yp[3]]),
                );
            }
        }
        combined.push(Value::Object(obj));
    }
    Some(combined)
}

fn convert_anim_43_to_38(
    aval: &Value,
    tr_active_masks: &HashMap<String, [bool; 6]>,
    ik_defaults: &HashMap<String, IkDefaults43>,
) -> Value {
    let mut out = Map::new();

    // slots
    if let Some(slots) = aval.get("slots").and_then(Value::as_object) {
        let mut s38 = Map::new();
        for (sname, tl_val) in slots {
            let Some(tl_map) = tl_val.as_object() else {
                continue;
            };
            let mut m = Map::new();
            if let Some(att_arr) = tl_map.get("attachment").and_then(Value::as_array) {
                if !att_arr.is_empty() {
                    let norm_att: Vec<Value> = att_arr
                        .iter()
                        .map(|kf| {
                            let mut f = kf.as_object().cloned().unwrap_or_default();
                            if !f.contains_key("name") {
                                f.insert("name".to_owned(), Value::Null);
                            }
                            Value::Object(f)
                        })
                        .collect();
                    m.insert("attachment".to_owned(), Value::Array(norm_att));
                }
            }
            if let Some(arr) = tl_map
                .get("rgba")
                .or_else(|| tl_map.get("rgb"))
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty())
            {
                let mut res = Vec::with_capacity(arr.len());
                for (i, kf) in arr.iter().enumerate() {
                    let mut f = Map::new();
                    if let Some(t) = kf.get("time") {
                        f.insert("time".to_owned(), t.clone());
                    }
                    let c = kf
                        .get("color")
                        .and_then(Value::as_str)
                        .unwrap_or("ffffffff");
                    let c_full = if c.len() == 6 {
                        format!("{c}ff")
                    } else {
                        c.to_owned()
                    };
                    f.insert("color".to_owned(), Value::String(c_full.clone()));
                    if i + 1 < arr.len() {
                        let t0 = kf.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                        let t1 = arr[i + 1]
                            .get("time")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0);
                        let c1 = arr[i + 1]
                            .get("color")
                            .and_then(Value::as_str)
                            .unwrap_or("ffffffff");
                        let v0 = rgba_to_f64s(&c_full, [0xff; 4]);
                        let v1 = rgba_to_f64s(c1, [0xff; 4]);
                        if let Some(nc) = world_curve_to_38(kf.get("curve"), t0, t1, &v0, &v1) {
                            f.insert("curve".to_owned(), nc);
                        }
                    }
                    res.push(Value::Object(f));
                }
                m.insert("color".to_owned(), Value::Array(res));
            }
            if !m.contains_key("color") {
                if let Some(arr) = tl_map
                    .get("alpha")
                    .and_then(Value::as_array)
                    .filter(|a| !a.is_empty())
                {
                    let mut res = Vec::with_capacity(arr.len());
                    for (i, kf) in arr.iter().enumerate() {
                        let mut f = Map::new();
                        if let Some(t) = kf.get("time") {
                            f.insert("time".to_owned(), t.clone());
                        }
                        let a0 = kf
                            .get("value")
                            .and_then(Value::as_f64)
                            .unwrap_or(1.0)
                            .clamp(0.0, 1.0);
                        let ab0 = (a0 * 255.0).round() as u8;
                        f.insert(
                            "color".to_owned(),
                            Value::String(format!("ffffff{ab0:02x}")),
                        );
                        if i + 1 < arr.len() {
                            let t0 = kf.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                            let t1 = arr[i + 1]
                                .get("time")
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0);
                            let a1 = arr[i + 1]
                                .get("value")
                                .and_then(Value::as_f64)
                                .unwrap_or(1.0)
                                .clamp(0.0, 1.0);
                            if let Some(nc) =
                                world_curve_to_38(kf.get("curve"), t0, t1, &[a0], &[a1])
                            {
                                f.insert("curve".to_owned(), nc);
                            }
                        }
                        res.push(Value::Object(f));
                    }
                    m.insert("color".to_owned(), Value::Array(res));
                }
            }
            if let Some(arr) = tl_map
                .get("rgba2")
                .or_else(|| tl_map.get("rgb2"))
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty())
            {
                let mut res = Vec::with_capacity(arr.len());
                for (i, kf) in arr.iter().enumerate() {
                    let mut f = Map::new();
                    if let Some(t) = kf.get("time") {
                        f.insert("time".to_owned(), t.clone());
                    }
                    let l0 = kf
                        .get("light")
                        .and_then(Value::as_str)
                        .unwrap_or("ffffffff");
                    let d0 = kf.get("dark").and_then(Value::as_str).unwrap_or("000000");
                    f.insert(
                        "light".to_owned(),
                        json!(if l0.len() == 6 {
                            format!("{l0}ff")
                        } else {
                            l0.to_owned()
                        }),
                    );
                    f.insert(
                        "dark".to_owned(),
                        json!(if d0.len() > 6 { &d0[..6] } else { d0 }),
                    );
                    if i + 1 < arr.len() {
                        let t0 = kf.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                        let t1 = arr[i + 1]
                            .get("time")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0);
                        let l1 = arr[i + 1]
                            .get("light")
                            .and_then(Value::as_str)
                            .unwrap_or("ffffffff");
                        let d1 = arr[i + 1]
                            .get("dark")
                            .and_then(Value::as_str)
                            .unwrap_or("000000");
                        let lv0 = rgba_to_f64s(l0, [0xff; 4]);
                        let dv0 = rgb_to_f64s(d0, [0; 3]);
                        let lv1 = rgba_to_f64s(l1, [0xff; 4]);
                        let dv1 = rgb_to_f64s(d1, [0; 3]);
                        let v0 = [lv0[0], lv0[1], lv0[2], lv0[3], dv0[0], dv0[1], dv0[2]];
                        let v1 = [lv1[0], lv1[1], lv1[2], lv1[3], dv1[0], dv1[1], dv1[2]];
                        if let Some(nc) = world_curve_to_38(kf.get("curve"), t0, t1, &v0, &v1) {
                            f.insert("curve".to_owned(), nc);
                        }
                    }
                    res.push(Value::Object(f));
                }
                m.insert("twoColor".to_owned(), Value::Array(res));
            }
            if !m.is_empty() {
                s38.insert(sname.clone(), Value::Object(m));
            }
        }
        if !s38.is_empty() {
            out.insert("slots".to_owned(), Value::Object(s38));
        }
    }

    // bones
    if let Some(bones) = aval.get("bones").and_then(Value::as_object) {
        let mut b38 = Map::new();
        for (bname, tl_val) in bones {
            let Some(tl_map) = tl_val.as_object() else {
                continue;
            };
            let mut m = Map::new();
            for (prop, x_key, y_key, def_val) in [
                ("rotate", "", "", 0.0f64),
                ("translate", "translatex", "translatey", 0.0f64),
                ("scale", "scalex", "scaley", 1.0f64),
                ("shear", "shearx", "sheary", 0.0f64),
            ] {
                let merged_split =
                    if tl_map.get(prop).and_then(Value::as_array).is_none() && !x_key.is_empty() {
                        merge_split_axis_track_43(
                            tl_map.get(x_key).and_then(Value::as_array),
                            tl_map.get(y_key).and_then(Value::as_array),
                            def_val,
                        )
                    } else {
                        None
                    };
                let arr_opt = tl_map
                    .get(prop)
                    .and_then(Value::as_array)
                    .or(merged_split.as_ref());
                if let Some(arr) = arr_opt {
                    let is_1d = prop == "rotate";
                    let mut res = Vec::with_capacity(arr.len());
                    for (i, kf) in arr.iter().enumerate() {
                        let mut f = Map::new();
                        if let Some(t) = kf.get("time") {
                            f.insert("time".to_owned(), t.clone());
                        }
                        let t0 = kf.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                        if is_1d {
                            let val0 = kf
                                .get("value")
                                .or_else(|| kf.get("angle"))
                                .and_then(Value::as_f64)
                                .unwrap_or(def_val);
                            if (val0 - def_val).abs() > 1e-6 {
                                f.insert("angle".to_owned(), json!(val0));
                            }
                            if i + 1 < arr.len() {
                                let t1 = arr[i + 1]
                                    .get("time")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(0.0);
                                let val1 = arr[i + 1]
                                    .get("value")
                                    .or_else(|| arr[i + 1].get("angle"))
                                    .and_then(Value::as_f64)
                                    .unwrap_or(def_val);
                                if let Some(nc) =
                                    world_curve_to_38(kf.get("curve"), t0, t1, &[val0], &[val1])
                                {
                                    f.insert("curve".to_owned(), nc);
                                }
                            }
                        } else {
                            let x0 = kf.get("x").and_then(Value::as_f64).unwrap_or(def_val);
                            let y0 = kf.get("y").and_then(Value::as_f64).unwrap_or(def_val);
                            if (x0 - def_val).abs() > 1e-6 {
                                f.insert("x".to_owned(), json!(x0));
                            }
                            if (y0 - def_val).abs() > 1e-6 {
                                f.insert("y".to_owned(), json!(y0));
                            }
                            if i + 1 < arr.len() {
                                let t1 = arr[i + 1]
                                    .get("time")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(0.0);
                                let x1 = arr[i + 1]
                                    .get("x")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(def_val);
                                let y1 = arr[i + 1]
                                    .get("y")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(def_val);
                                if let Some(nc) =
                                    world_curve_to_38(kf.get("curve"), t0, t1, &[x0, y0], &[x1, y1])
                                {
                                    f.insert("curve".to_owned(), nc);
                                }
                            }
                        }
                        res.push(Value::Object(f));
                    }
                    m.insert(prop.to_owned(), Value::Array(res));
                }
            }
            if !m.is_empty() {
                b38.insert(bname.clone(), Value::Object(m));
            }
        }
        if !b38.is_empty() {
            out.insert("bones".to_owned(), Value::Object(b38));
        }
    }

    // ik
    if let Some(ik) = aval.get("ik").and_then(Value::as_object) {
        let mut ik38 = Map::new();
        for (cname, arr_val) in ik {
            let Some(arr) = arr_val.as_array() else {
                continue;
            };
            let def = ik_defaults
                .get(cname.as_str())
                .copied()
                .unwrap_or(IkDefaults43 {
                    mix: 1.0,
                    softness: 0.0,
                    bend_positive: true,
                    compress: false,
                    stretch: false,
                });
            let mut res = Vec::with_capacity(arr.len());
            for (i, kf) in arr.iter().enumerate() {
                let mut f = kf.as_object().cloned().unwrap_or_default();
                if !f.contains_key("mix") && (def.mix - 1.0).abs() > 1e-6 {
                    f.insert("mix".to_owned(), json!(def.mix));
                }
                if !f.contains_key("softness") && def.softness.abs() > 1e-6 {
                    f.insert("softness".to_owned(), json!(def.softness));
                }
                if !f.contains_key("bendPositive") && !def.bend_positive {
                    f.insert("bendPositive".to_owned(), json!(false));
                }
                if !f.contains_key("compress") && def.compress {
                    f.insert("compress".to_owned(), json!(true));
                }
                if !f.contains_key("stretch") && def.stretch {
                    f.insert("stretch".to_owned(), json!(true));
                }
                let t0 = f.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                let m0 = f.get("mix").and_then(Value::as_f64).unwrap_or(1.0);
                let s0 = f.get("softness").and_then(Value::as_f64).unwrap_or(0.0);
                if i + 1 < arr.len() {
                    let t1 = arr[i + 1]
                        .get("time")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let m1 = arr[i + 1]
                        .get("mix")
                        .and_then(Value::as_f64)
                        .unwrap_or(def.mix);
                    let s1 = arr[i + 1]
                        .get("softness")
                        .and_then(Value::as_f64)
                        .unwrap_or(def.softness);
                    let c_old = f.remove("curve");
                    if let Some(nc) =
                        world_curve_to_38(c_old.as_ref(), t0, t1, &[m0, s0], &[m1, s1])
                    {
                        f.insert("curve".to_owned(), nc);
                    }
                } else {
                    f.remove("curve");
                }
                res.push(Value::Object(f));
            }
            ik38.insert(cname.clone(), Value::Array(res));
        }
        if !ik38.is_empty() {
            out.insert("ik".to_owned(), Value::Object(ik38));
        }
    }

    // transform
    if let Some(tr) = aval.get("transform").and_then(Value::as_object) {
        let mut tr38 = Map::new();
        for (cname, arr_val) in tr {
            let Some(arr) = arr_val.as_array() else {
                continue;
            };
            let active = tr_active_masks
                .get(cname.as_str())
                .copied()
                .unwrap_or([true; 6]);
            let mut res = Vec::with_capacity(arr.len());
            for (i, kf) in arr.iter().enumerate() {
                let mut f = Map::new();
                if let Some(t) = kf.get("time") {
                    f.insert("time".to_owned(), t.clone());
                }
                let t0 = kf.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                let read_mixes = |val: &Value| -> [f64; 6] {
                    let mx = val
                        .get("mixX")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[1] { 1.0 } else { 0.0 });
                    let msx = val
                        .get("mixScaleX")
                        .and_then(Value::as_f64)
                        .unwrap_or(if active[3] { 1.0 } else { 0.0 });
                    [
                        val.get("mixRotate")
                            .and_then(Value::as_f64)
                            .unwrap_or(if active[0] { 1.0 } else { 0.0 }),
                        mx,
                        val.get("mixY")
                            .and_then(Value::as_f64)
                            .unwrap_or(if active[2] {
                                if active[1] {
                                    mx
                                } else {
                                    1.0
                                }
                            } else {
                                0.0
                            }),
                        msx,
                        val.get("mixScaleY")
                            .and_then(Value::as_f64)
                            .unwrap_or(if active[4] {
                                if active[3] {
                                    msx
                                } else {
                                    1.0
                                }
                            } else {
                                0.0
                            }),
                        val.get("mixShearY")
                            .and_then(Value::as_f64)
                            .unwrap_or(if active[5] { 1.0 } else { 0.0 }),
                    ]
                };
                let m0 = read_mixes(kf);
                let tr_m0 = if active[1] || active[2] {
                    (m0[1] + m0[2]) * 0.5
                } else {
                    0.0
                };
                let sc_m0 = if active[3] || active[4] {
                    (m0[3] + m0[4]) * 0.5
                } else {
                    0.0
                };
                if (m0[0] - 1.0).abs() > 1e-6 {
                    f.insert("rotateMix".to_owned(), json!(m0[0]));
                }
                if (tr_m0 - 1.0).abs() > 1e-6 {
                    f.insert("translateMix".to_owned(), json!(tr_m0));
                }
                if (sc_m0 - 1.0).abs() > 1e-6 {
                    f.insert("scaleMix".to_owned(), json!(sc_m0));
                }
                if (m0[5] - 1.0).abs() > 1e-6 {
                    f.insert("shearMix".to_owned(), json!(m0[5]));
                }
                if i + 1 < arr.len() {
                    let t1 = arr[i + 1]
                        .get("time")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let m1 = read_mixes(&arr[i + 1]);
                    if let Some(nc) = world_curve_to_38(kf.get("curve"), t0, t1, &m0, &m1) {
                        f.insert("curve".to_owned(), nc);
                    }
                }
                res.push(Value::Object(f));
            }
            tr38.insert(cname.clone(), Value::Array(res));
        }
        if !tr38.is_empty() {
            out.insert("transform".to_owned(), Value::Object(tr38));
        }
    }

    // path
    if let Some(path) = aval.get("path").and_then(Value::as_object) {
        let mut path38 = Map::new();
        for (cname, pval) in path {
            let Some(pobj) = pval.as_object() else {
                continue;
            };
            let mut pm = Map::new();
            for prop in ["position", "spacing"] {
                if let Some(arr) = pobj
                    .get(prop)
                    .and_then(Value::as_array)
                    .filter(|a| !a.is_empty())
                {
                    let mut res = Vec::with_capacity(arr.len());
                    for (i, kf) in arr.iter().enumerate() {
                        let mut f = Map::new();
                        if let Some(t) = kf.get("time") {
                            f.insert("time".to_owned(), t.clone());
                        }
                        let v0 = kf
                            .get("value")
                            .or_else(|| kf.get(prop))
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0);
                        f.insert(prop.to_owned(), json!(v0));
                        if i + 1 < arr.len() {
                            let t0 = kf.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                            let t1 = arr[i + 1]
                                .get("time")
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0);
                            let v1 = arr[i + 1]
                                .get("value")
                                .or_else(|| arr[i + 1].get(prop))
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0);
                            if let Some(nc) =
                                world_curve_to_38(kf.get("curve"), t0, t1, &[v0], &[v1])
                            {
                                f.insert("curve".to_owned(), nc);
                            }
                        }
                        res.push(Value::Object(f));
                    }
                    pm.insert(prop.to_owned(), Value::Array(res));
                }
            }
            if let Some(arr) = pobj
                .get("mix")
                .and_then(Value::as_array)
                .filter(|a| !a.is_empty())
            {
                let mut res = Vec::with_capacity(arr.len());
                for (i, kf) in arr.iter().enumerate() {
                    let mut f = Map::new();
                    if let Some(t) = kf.get("time") {
                        f.insert("time".to_owned(), t.clone());
                    }
                    let r0 = kf
                        .get("mixRotate")
                        .or_else(|| kf.get("rotateMix"))
                        .and_then(Value::as_f64)
                        .unwrap_or(1.0);
                    let x0 = kf
                        .get("mixX")
                        .or_else(|| kf.get("translateMix"))
                        .and_then(Value::as_f64)
                        .unwrap_or(1.0);
                    let y0 = kf.get("mixY").and_then(Value::as_f64).unwrap_or(x0);
                    let tr0 = (x0 + y0) * 0.5;
                    f.insert("rotateMix".to_owned(), json!(r0));
                    f.insert("translateMix".to_owned(), json!(tr0));
                    if i + 1 < arr.len() {
                        let t0 = kf.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                        let t1 = arr[i + 1]
                            .get("time")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0);
                        let r1 = arr[i + 1]
                            .get("mixRotate")
                            .or_else(|| arr[i + 1].get("rotateMix"))
                            .and_then(Value::as_f64)
                            .unwrap_or(1.0);
                        let x1 = arr[i + 1]
                            .get("mixX")
                            .or_else(|| arr[i + 1].get("translateMix"))
                            .and_then(Value::as_f64)
                            .unwrap_or(1.0);
                        let y1 = arr[i + 1].get("mixY").and_then(Value::as_f64).unwrap_or(x1);
                        if let Some(nc) =
                            world_curve_to_38(kf.get("curve"), t0, t1, &[r0, x0, y0], &[r1, x1, y1])
                        {
                            f.insert("curve".to_owned(), nc);
                        }
                    }
                    res.push(Value::Object(f));
                }
                pm.insert("mix".to_owned(), Value::Array(res));
            }
            if !pm.is_empty() {
                path38.insert(cname.clone(), Value::Object(pm));
            }
        }
        if !path38.is_empty() {
            out.insert("path".to_owned(), Value::Object(path38));
        }
    }

    // deform (4.3 attachments -> 3.8 top-level deform)
    if let Some(att_map) = aval.get("attachments").and_then(Value::as_object) {
        let mut deform38 = Map::new();
        for (skin_name, sl_val) in att_map {
            let Some(sl_obj) = sl_val.as_object() else {
                continue;
            };
            let mut sl_out = Map::new();
            for (slot_name, at_val) in sl_obj {
                let Some(at_obj) = at_val.as_object() else {
                    continue;
                };
                let mut at_out = Map::new();
                for (att_name, tl_val) in at_obj {
                    let Some(arr) = tl_val.get("deform").and_then(Value::as_array) else {
                        continue;
                    };
                    let mut res = Vec::with_capacity(arr.len());
                    for (i, kf) in arr.iter().enumerate() {
                        let mut f = kf.as_object().cloned().unwrap_or_default();
                        let t0 = f.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                        let c_old = f.remove("curve");
                        if i + 1 < arr.len() {
                            let t1 = arr[i + 1]
                                .get("time")
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0);
                            if let Some(nc) =
                                world_curve_to_38(c_old.as_ref(), t0, t1, &[0.0], &[1.0])
                            {
                                f.insert("curve".to_owned(), nc);
                            }
                        }
                        res.push(Value::Object(f));
                    }
                    at_out.insert(att_name.clone(), Value::Array(res));
                }
                if !at_out.is_empty() {
                    sl_out.insert(slot_name.clone(), Value::Object(at_out));
                }
            }
            if !sl_out.is_empty() {
                deform38.insert(skin_name.clone(), Value::Object(sl_out));
            }
        }
        if !deform38.is_empty() {
            out.insert("deform".to_owned(), Value::Object(deform38));
        }
    }

    if let Some(d_ord) = aval.get("drawOrder") {
        out.insert("drawOrder".to_owned(), d_ord.clone());
    }
    if let Some(evs) = aval.get("events") {
        out.insert("events".to_owned(), evs.clone());
    }

    Value::Object(out)
}

// ── 3.8 JSON -> 4.3 JSON Converter ─────────────────────────────────────────────

/// Convert a Spine `3.8.75` JSON document into Spine `4.3.26` JSON.
/// If `base_v43` is supplied (from importing a 4.3 skeleton), preserved 4.3-only metadata
/// (bone `icon`/`visible`, slot `visible`, `physics` constraints, Transform `properties`,
/// and matching `physics` animation tracks) is restored cleanly.
pub fn convert_38_to_43(
    v38: &Value,
    base_v43: Option<&Value>,
    target_spine_version: &str,
) -> Value {
    let mut out = Map::new();

    // Base lookup tables for optional 4.3 preservation
    let base_bones: HashMap<&str, &Map<String, Value>> = base_v43
        .and_then(|v| v.get("bones"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|b| {
                    let obj = b.as_object()?;
                    Some((obj.get("name")?.as_str()?, obj))
                })
                .collect()
        })
        .unwrap_or_default();
    let base_slots: HashMap<&str, &Map<String, Value>> = base_v43
        .and_then(|v| v.get("slots"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|s| {
                    let obj = s.as_object()?;
                    Some((obj.get("name")?.as_str()?, obj))
                })
                .collect()
        })
        .unwrap_or_default();
    let base_cons: HashMap<&str, &Map<String, Value>> = base_v43
        .and_then(|v| v.get("constraints"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    let obj = c.as_object()?;
                    Some((obj.get("name")?.as_str()?, obj))
                })
                .collect()
        })
        .unwrap_or_default();

    // skeleton
    let mut skel = v38
        .get("skeleton")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    skel.insert("spine".to_owned(), json!(target_spine_version));
    if !skel.contains_key("images") {
        if let Some(img) = base_v43
            .and_then(|v| v.get("skeleton"))
            .and_then(|s| s.get("images"))
        {
            skel.insert("images".to_owned(), img.clone());
        }
    }
    if !skel.contains_key("audio") {
        skel.insert("audio".to_owned(), Value::Null);
    }
    if !skel.contains_key("referenceScale") {
        if let Some(rs) = base_v43
            .and_then(|v| v.get("skeleton"))
            .and_then(|s| s.get("referenceScale"))
        {
            skel.insert("referenceScale".to_owned(), rs.clone());
        }
    }
    // Preserve 8-byte compatible base64 hash if original was 11-char 4.3 hash, else compute
    let base_hash = base_v43
        .and_then(|v| v.get("skeleton"))
        .and_then(|s| s.get("hash"))
        .cloned();
    if let Some(h) = base_hash {
        skel.insert("hash".to_owned(), h);
    }
    out.insert("skeleton".to_owned(), Value::Object(skel));

    // bones
    if let Some(bones) = v38.get("bones").and_then(Value::as_array) {
        let mapped: Vec<Value> = bones
            .iter()
            .filter_map(|b| {
                let mut obj = b.as_object()?.clone();
                if let Some(tr) = obj.remove("transform") {
                    obj.insert("inherit".to_owned(), tr);
                }
                if let Some(bname) = obj.get("name").and_then(Value::as_str) {
                    if let Some(base_b) = base_bones.get(bname) {
                        for k in ["icon", "visible"] {
                            if !obj.contains_key(k) {
                                if let Some(v) = base_b.get(k) {
                                    obj.insert(k.to_owned(), v.clone());
                                }
                            }
                        }
                    }
                }
                Some(Value::Object(obj))
            })
            .collect();
        out.insert("bones".to_owned(), Value::Array(mapped));
    }

    // slots
    if let Some(slots) = v38.get("slots").and_then(Value::as_array) {
        let mapped: Vec<Value> = slots
            .iter()
            .filter_map(|s| {
                let mut obj = s.as_object()?.clone();
                if let Some(d) = obj.get("dark").and_then(Value::as_str) {
                    if d.len() > 6 {
                        obj.insert("dark".to_owned(), json!(&d[..6]));
                    }
                }
                if let Some(sname) = obj.get("name").and_then(Value::as_str) {
                    if let Some(base_s) = base_slots.get(sname) {
                        if let Some(v) = base_s.get("visible") {
                            obj.insert("visible".to_owned(), v.clone());
                        }
                    }
                }
                Some(Value::Object(obj))
            })
            .collect();
        out.insert("slots".to_owned(), Value::Array(mapped));
    }

    // constraints
    let mut cons43_ord: Vec<(usize, Value)> = Vec::new();
    let default_tr_props = || {
        json!({
            "rotate": { "to": { "rotate": { "max": 100 } } },
            "x": { "to": { "x": { "max": 100 } } },
            "y": { "to": { "y": { "max": 100 } } },
            "scaleX": { "to": { "scaleX": {} } },
            "scaleY": { "to": { "scaleY": {} } },
            "shearY": { "to": { "shearY": { "max": 100 } } }
        })
    };
    if let Some(ik) = v38.get("ik").and_then(Value::as_array) {
        for item in ik {
            if let Some(mut obj) = item.as_object().cloned() {
                let ord = obj
                    .remove("order")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(usize::MAX as u64) as usize;
                obj.insert("type".to_owned(), json!("ik"));
                cons43_ord.push((ord, Value::Object(obj)));
            }
        }
    }
    if let Some(tr) = v38.get("transform").and_then(Value::as_array) {
        for item in tr {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let ord = obj
                .get("order")
                .and_then(Value::as_u64)
                .unwrap_or(usize::MAX as u64) as usize;
            let cname = obj.get("name").and_then(Value::as_str).unwrap_or("");
            let base_c = base_cons.get(cname);
            let mut m = Map::new();
            m.insert("type".to_owned(), json!("transform"));
            m.insert("name".to_owned(), json!(cname));
            if let Some(src) = obj.get("target") {
                m.insert("source".to_owned(), src.clone());
            }
            if let Some(b) = obj.get("bones") {
                m.insert("bones".to_owned(), b.clone());
            }
            if let Some(sk) = obj.get("skin") {
                m.insert("skin".to_owned(), sk.clone());
            }
            for (k38, k43) in [
                ("offsetRotation", "rotation"),
                ("offsetX", "x"),
                ("offsetY", "y"),
                ("offsetScaleX", "scaleX"),
                ("offsetScaleY", "scaleY"),
                ("offsetShearY", "shearY"),
            ] {
                if let Some(v) = obj.get(k38) {
                    m.insert(k43.to_owned(), v.clone());
                }
            }
            let props = base_c
                .and_then(|bc| bc.get("properties").cloned())
                .unwrap_or_else(default_tr_props);
            let active = {
                let mut mask = [false; 6];
                if let Some(pm) = props.as_object() {
                    for (i, k) in TR_PROP_NAMES.iter().enumerate() {
                        if pm.contains_key(*k) {
                            mask[i] = true;
                        }
                    }
                }
                mask
            };
            m.insert("properties".to_owned(), props);

            let r_mix = obj.get("rotateMix").and_then(Value::as_f64).unwrap_or(1.0);
            let t_mix = obj
                .get("translateMix")
                .and_then(Value::as_f64)
                .unwrap_or(1.0);
            let sc_mix = obj.get("scaleMix").and_then(Value::as_f64).unwrap_or(1.0);
            let sh_mix = obj.get("shearMix").and_then(Value::as_f64).unwrap_or(1.0);
            if active[0] && (r_mix - 1.0).abs() > 1e-6 {
                m.insert("mixRotate".to_owned(), json!(r_mix));
            }
            if active[1] && (t_mix - 1.0).abs() > 1e-6 {
                m.insert("mixX".to_owned(), json!(t_mix));
            }
            if active[2] && (t_mix - 1.0).abs() > 1e-6 && !active[1] {
                m.insert("mixY".to_owned(), json!(t_mix));
            }
            if active[3] && (sc_mix - 1.0).abs() > 1e-6 {
                m.insert("mixScaleX".to_owned(), json!(sc_mix));
            }
            if active[4] && (sc_mix - 1.0).abs() > 1e-6 && !active[3] {
                m.insert("mixScaleY".to_owned(), json!(sc_mix));
            }
            if active[5] && (sh_mix - 1.0).abs() > 1e-6 {
                m.insert("mixShearY".to_owned(), json!(sh_mix));
            }
            if obj.get("relative").and_then(Value::as_bool) == Some(true)
                || base_c
                    .and_then(|bc| bc.get("additive"))
                    .and_then(Value::as_bool)
                    == Some(true)
            {
                m.insert("additive".to_owned(), json!(true));
            }
            if obj.get("local").and_then(Value::as_bool) == Some(true) {
                let had_src = base_c
                    .and_then(|bc| bc.get("localSource"))
                    .and_then(Value::as_bool)
                    == Some(true);
                let had_tgt = base_c
                    .and_then(|bc| bc.get("localTarget"))
                    .and_then(Value::as_bool)
                    == Some(true);
                if had_src || had_tgt {
                    if had_src {
                        m.insert("localSource".to_owned(), json!(true));
                    }
                    if had_tgt {
                        m.insert("localTarget".to_owned(), json!(true));
                    }
                } else {
                    m.insert("localSource".to_owned(), json!(true));
                    m.insert("localTarget".to_owned(), json!(true));
                }
            }
            if base_c
                .and_then(|bc| bc.get("clamp"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                m.insert("clamp".to_owned(), json!(true));
            }
            cons43_ord.push((ord, Value::Object(m)));
        }
    }
    if let Some(pa) = v38.get("path").and_then(Value::as_array) {
        for item in pa {
            let Some(obj) = item.as_object() else {
                continue;
            };
            let ord = obj
                .get("order")
                .and_then(Value::as_u64)
                .unwrap_or(usize::MAX as u64) as usize;
            let mut m = Map::new();
            m.insert("type".to_owned(), json!("path"));
            if let Some(n) = obj.get("name") {
                m.insert("name".to_owned(), n.clone());
            }
            if let Some(b) = obj.get("bones") {
                m.insert("bones".to_owned(), b.clone());
            }
            if let Some(tg) = obj.get("target") {
                m.insert("slot".to_owned(), tg.clone());
            }
            for k in [
                "skin",
                "positionMode",
                "spacingMode",
                "rotateMode",
                "position",
                "spacing",
            ] {
                if let Some(v) = obj.get(k) {
                    m.insert(k.to_owned(), v.clone());
                }
            }
            if let Some(v) = obj.get("offsetRotation") {
                m.insert("rotation".to_owned(), v.clone());
            }
            if let Some(v) = obj.get("rotateMix") {
                m.insert("mixRotate".to_owned(), v.clone());
            }
            if let Some(v) = obj.get("translateMix") {
                m.insert("mixX".to_owned(), v.clone());
            }
            cons43_ord.push((ord, Value::Object(m)));
        }
    }
    cons43_ord.sort_by_key(|(ord, _)| *ord);
    let mut cons43: Vec<Value> = cons43_ord.into_iter().map(|(_, v)| v).collect();
    if let Some(base) = base_v43 {
        if let Some(bcons) = base.get("constraints").and_then(Value::as_array) {
            for c in bcons {
                if c.get("type").and_then(Value::as_str) == Some("physics") {
                    cons43.push(c.clone());
                }
            }
            // Restore original interleaved constraint order when matching base_v43
            let mut ordered: Vec<Value> = Vec::with_capacity(cons43.len());
            let mut used = vec![false; cons43.len()];
            for bc in bcons {
                let bt = bc.get("type").and_then(Value::as_str);
                let bn = bc.get("name").and_then(Value::as_str);
                if let Some(pos) = cons43.iter().enumerate().position(|(idx, c)| {
                    !used[idx]
                        && c.get("type").and_then(Value::as_str) == bt
                        && c.get("name").and_then(Value::as_str) == bn
                }) {
                    used[pos] = true;
                    ordered.push(cons43[pos].clone());
                }
            }
            for (idx, c) in cons43.into_iter().enumerate() {
                if !used[idx] {
                    ordered.push(c);
                }
            }
            cons43 = ordered;
        }
    }
    if !cons43.is_empty() {
        out.insert("constraints".to_owned(), Value::Array(cons43));
    }

    // skins
    if let Some(skins) = v38.get("skins") {
        let mut skins43 = Vec::new();
        let convert_atts = |atts_val: &Value| -> Value {
            let Some(slots_obj) = atts_val.as_object() else {
                return Value::Object(Map::new());
            };
            let mut res = Map::new();
            for (sl_name, sl_val) in slots_obj {
                let Some(amap) = sl_val.as_object() else {
                    continue;
                };
                let mut m = Map::new();
                for (ak, av) in amap {
                    if let Some(mut aobj) = av.as_object().cloned() {
                        if aobj.get("type").and_then(Value::as_str) == Some("linkedmesh") {
                            if let Some(par) = aobj.remove("parent") {
                                aobj.insert("source".to_owned(), par);
                            }
                            if let Some(def) = aobj.remove("deform") {
                                aobj.insert("timelines".to_owned(), def);
                            }
                        }
                        m.insert(ak.clone(), Value::Object(aobj));
                    }
                }
                res.insert(sl_name.clone(), Value::Object(m));
            }
            Value::Object(res)
        };
        if let Some(arr) = skins.as_array() {
            for s in arr {
                let Some(obj) = s.as_object() else {
                    continue;
                };
                let mut m = Map::new();
                let sname = obj.get("name").and_then(Value::as_str).unwrap_or("default");
                m.insert("name".to_owned(), json!(sname));
                if let Some(b) = obj.get("bones") {
                    m.insert("bones".to_owned(), b.clone());
                }
                let mut scons = Vec::new();
                for k in ["ik", "transform", "path"] {
                    if let Some(a) = obj.get(k).and_then(Value::as_array) {
                        for item in a {
                            scons.push(item.clone());
                        }
                    }
                }
                if !scons.is_empty() {
                    m.insert("constraints".to_owned(), Value::Array(scons));
                }
                if let Some(atts) = obj.get("attachments") {
                    m.insert("attachments".to_owned(), convert_atts(atts));
                }
                skins43.push(Value::Object(m));
            }
        } else if let Some(obj) = skins.as_object() {
            for (sname, atts) in obj {
                skins43.push(json!({
                    "name": sname,
                    "attachments": convert_atts(atts),
                }));
            }
        }
        out.insert("skins".to_owned(), Value::Array(skins43));
    }

    if let Some(ev) = v38.get("events") {
        out.insert("events".to_owned(), ev.clone());
    }

    // animations
    let base_anims = base_v43
        .and_then(|v| v.get("animations"))
        .and_then(Value::as_object);
    if let Some(anims) = v38.get("animations").and_then(Value::as_object) {
        let mut anims43 = Map::new();
        for (aname, aval) in anims {
            let base_anim = base_anims.and_then(|m| m.get(aname));
            anims43.insert(
                aname.clone(),
                convert_anim_38_to_43(aval, base_anim, &base_cons),
            );
        }
        out.insert("animations".to_owned(), Value::Object(anims43));
    }

    Value::Object(out)
}

fn convert_anim_38_to_43(
    aval: &Value,
    base_anim: Option<&Value>,
    base_cons: &HashMap<&str, &Map<String, Value>>,
) -> Value {
    let mut out = Map::new();

    // slots
    if let Some(slots) = aval.get("slots").and_then(Value::as_object) {
        let mut s43 = Map::new();
        for (sname, tl_val) in slots {
            let Some(tl_map) = tl_val.as_object() else {
                continue;
            };
            let mut m = Map::new();
            if let Some(att) = tl_map.get("attachment") {
                m.insert("attachment".to_owned(), att.clone());
            }
            if let Some(arr) = tl_map
                .get("color")
                .or_else(|| tl_map.get("rgba"))
                .and_then(Value::as_array)
            {
                let mut res = Vec::with_capacity(arr.len());
                for (i, kf) in arr.iter().enumerate() {
                    let mut f = Map::new();
                    if let Some(t) = kf.get("time") {
                        f.insert("time".to_owned(), t.clone());
                    }
                    let c0 = kf
                        .get("color")
                        .and_then(Value::as_str)
                        .unwrap_or("ffffffff");
                    f.insert("color".to_owned(), json!(c0));
                    if i + 1 < arr.len() {
                        let t0 = kf.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                        let t1 = arr[i + 1]
                            .get("time")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0);
                        let c1 = arr[i + 1]
                            .get("color")
                            .and_then(Value::as_str)
                            .unwrap_or("ffffffff");
                        let v0 = rgba_to_f64s(c0, [0xff; 4]);
                        let v1 = rgba_to_f64s(c1, [0xff; 4]);
                        let c_val = extract_38_curve_value(kf);
                        if let Some(wc) = curve_38_to_world(c_val.as_ref(), t0, t1, &v0, &v1) {
                            f.insert("curve".to_owned(), wc);
                        }
                    }
                    res.push(Value::Object(f));
                }
                m.insert("rgba".to_owned(), Value::Array(res));
            }
            if let Some(arr) = tl_map
                .get("twoColor")
                .or_else(|| tl_map.get("rgba2"))
                .and_then(Value::as_array)
            {
                let mut res = Vec::with_capacity(arr.len());
                for (i, kf) in arr.iter().enumerate() {
                    let mut f = Map::new();
                    if let Some(t) = kf.get("time") {
                        f.insert("time".to_owned(), t.clone());
                    }
                    let l0 = kf
                        .get("light")
                        .and_then(Value::as_str)
                        .unwrap_or("ffffffff");
                    let d0 = kf.get("dark").and_then(Value::as_str).unwrap_or("000000");
                    f.insert("light".to_owned(), json!(l0));
                    f.insert(
                        "dark".to_owned(),
                        json!(if d0.len() > 6 { &d0[..6] } else { d0 }),
                    );
                    if i + 1 < arr.len() {
                        let t0 = kf.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                        let t1 = arr[i + 1]
                            .get("time")
                            .and_then(Value::as_f64)
                            .unwrap_or(0.0);
                        let l1 = arr[i + 1]
                            .get("light")
                            .and_then(Value::as_str)
                            .unwrap_or("ffffffff");
                        let d1 = arr[i + 1]
                            .get("dark")
                            .and_then(Value::as_str)
                            .unwrap_or("000000");
                        let lv0 = rgba_to_f64s(l0, [0xff; 4]);
                        let dv0 = rgb_to_f64s(d0, [0; 3]);
                        let lv1 = rgba_to_f64s(l1, [0xff; 4]);
                        let dv1 = rgb_to_f64s(d1, [0; 3]);
                        let v0 = [lv0[0], lv0[1], lv0[2], lv0[3], dv0[0], dv0[1], dv0[2]];
                        let v1 = [lv1[0], lv1[1], lv1[2], lv1[3], dv1[0], dv1[1], dv1[2]];
                        let c_val = extract_38_curve_value(kf);
                        if let Some(wc) = curve_38_to_world(c_val.as_ref(), t0, t1, &v0, &v1) {
                            f.insert("curve".to_owned(), wc);
                        }
                    }
                    res.push(Value::Object(f));
                }
                m.insert("rgba2".to_owned(), Value::Array(res));
            }
            if !m.is_empty() {
                s43.insert(sname.clone(), Value::Object(m));
            }
        }
        if !s43.is_empty() {
            out.insert("slots".to_owned(), Value::Object(s43));
        }
    }

    // bones
    if let Some(bones) = aval.get("bones").and_then(Value::as_object) {
        let mut b43 = Map::new();
        for (bname, tl_val) in bones {
            let Some(tl_map) = tl_val.as_object() else {
                continue;
            };
            let mut m = Map::new();
            for (prop, x_key, y_key, def_val) in [
                ("rotate", "", "", 0.0f64),
                ("translate", "translatex", "translatey", 0.0f64),
                ("scale", "scalex", "scaley", 1.0f64),
                ("shear", "shearx", "sheary", 0.0f64),
            ] {
                let merged_split =
                    if tl_map.get(prop).and_then(Value::as_array).is_none() && !x_key.is_empty() {
                        merge_split_axis_track_43(
                            tl_map.get(x_key).and_then(Value::as_array),
                            tl_map.get(y_key).and_then(Value::as_array),
                            def_val,
                        )
                    } else {
                        None
                    };
                let arr_opt = tl_map
                    .get(prop)
                    .and_then(Value::as_array)
                    .or(merged_split.as_ref());
                if let Some(arr) = arr_opt {
                    let is_1d = prop == "rotate";
                    let mut res = Vec::with_capacity(arr.len());
                    for (i, kf) in arr.iter().enumerate() {
                        let mut f = Map::new();
                        if let Some(t) = kf.get("time") {
                            f.insert("time".to_owned(), t.clone());
                        }
                        let t0 = kf.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                        if is_1d {
                            let val0 = kf
                                .get("angle")
                                .or_else(|| kf.get("value"))
                                .and_then(Value::as_f64)
                                .unwrap_or(def_val);
                            if (val0 - def_val).abs() > 1e-6 {
                                f.insert("value".to_owned(), json!(val0));
                            }
                            if i + 1 < arr.len() {
                                let t1 = arr[i + 1]
                                    .get("time")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(0.0);
                                let val1 = arr[i + 1]
                                    .get("angle")
                                    .or_else(|| arr[i + 1].get("value"))
                                    .and_then(Value::as_f64)
                                    .unwrap_or(def_val);
                                let c_val = extract_38_curve_value(kf);
                                if let Some(wc) =
                                    curve_38_to_world(c_val.as_ref(), t0, t1, &[val0], &[val1])
                                {
                                    f.insert("curve".to_owned(), wc);
                                }
                            }
                        } else {
                            let x0 = kf.get("x").and_then(Value::as_f64).unwrap_or(def_val);
                            let y0 = kf.get("y").and_then(Value::as_f64).unwrap_or(def_val);
                            if (x0 - def_val).abs() > 1e-6 {
                                f.insert("x".to_owned(), json!(x0));
                            }
                            if (y0 - def_val).abs() > 1e-6 {
                                f.insert("y".to_owned(), json!(y0));
                            }
                            if i + 1 < arr.len() {
                                let t1 = arr[i + 1]
                                    .get("time")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(0.0);
                                let x1 = arr[i + 1]
                                    .get("x")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(def_val);
                                let y1 = arr[i + 1]
                                    .get("y")
                                    .and_then(Value::as_f64)
                                    .unwrap_or(def_val);
                                let c_val = extract_38_curve_value(kf);
                                if let Some(wc) =
                                    curve_38_to_world(c_val.as_ref(), t0, t1, &[x0, y0], &[x1, y1])
                                {
                                    f.insert("curve".to_owned(), wc);
                                }
                            }
                        }
                        res.push(Value::Object(f));
                    }
                    m.insert(prop.to_owned(), Value::Array(res));
                }
            }
            if !m.is_empty() {
                b43.insert(bname.clone(), Value::Object(m));
            }
        }
        if !b43.is_empty() {
            out.insert("bones".to_owned(), Value::Object(b43));
        }
    }

    // ik
    if let Some(ik) = aval.get("ik").and_then(Value::as_object) {
        let mut ik43 = Map::new();
        for (cname, arr_val) in ik {
            let Some(arr) = arr_val.as_array() else {
                continue;
            };
            let mut res = Vec::with_capacity(arr.len());
            for (i, kf) in arr.iter().enumerate() {
                let mut f = kf.as_object().cloned().unwrap_or_default();
                let t0 = f.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                let m0 = f.get("mix").and_then(Value::as_f64).unwrap_or(1.0);
                let s0 = f.get("softness").and_then(Value::as_f64).unwrap_or(0.0);
                f.remove("curve");
                f.remove("c2");
                f.remove("c3");
                f.remove("c4");
                if i + 1 < arr.len() {
                    let t1 = arr[i + 1]
                        .get("time")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let m1 = arr[i + 1].get("mix").and_then(Value::as_f64).unwrap_or(1.0);
                    let s1 = arr[i + 1]
                        .get("softness")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let c_old = extract_38_curve_value(kf);
                    if let Some(wc) =
                        curve_38_to_world(c_old.as_ref(), t0, t1, &[m0, s0], &[m1, s1])
                    {
                        f.insert("curve".to_owned(), wc);
                    }
                }
                res.push(Value::Object(f));
            }
            ik43.insert(cname.clone(), Value::Array(res));
        }
        if !ik43.is_empty() {
            out.insert("ik".to_owned(), Value::Object(ik43));
        }
    }

    // transform
    if let Some(tr) = aval.get("transform").and_then(Value::as_object) {
        let mut tr43 = Map::new();
        for (cname, arr_val) in tr {
            let Some(arr) = arr_val.as_array() else {
                continue;
            };
            let active = base_cons
                .get(cname.as_str())
                .map(|c| transform_active_mask(&Value::Object((*c).clone())))
                .unwrap_or([true; 6]);
            let mut res = Vec::with_capacity(arr.len());
            for (i, kf) in arr.iter().enumerate() {
                let mut f = Map::new();
                if let Some(t) = kf.get("time") {
                    f.insert("time".to_owned(), t.clone());
                }
                let t0 = kf.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                let read38 = |val: &Value| -> [f64; 6] {
                    let rm = val.get("rotateMix").and_then(Value::as_f64).unwrap_or(1.0);
                    let tm = val
                        .get("translateMix")
                        .and_then(Value::as_f64)
                        .unwrap_or(1.0);
                    let sm = val.get("scaleMix").and_then(Value::as_f64).unwrap_or(1.0);
                    let shm = val.get("shearMix").and_then(Value::as_f64).unwrap_or(1.0);
                    [
                        if active[0] { rm } else { 0.0 },
                        if active[1] { tm } else { 0.0 },
                        if active[2] { tm } else { 0.0 },
                        if active[3] { sm } else { 0.0 },
                        if active[4] { sm } else { 0.0 },
                        if active[5] { shm } else { 0.0 },
                    ]
                };
                let m0 = read38(kf);
                for (idx, mkey) in TR_MIX_NAMES.iter().enumerate() {
                    if active[idx] && (m0[idx] - 1.0).abs() > 1e-6 {
                        f.insert((*mkey).to_owned(), json!(m0[idx]));
                    }
                }
                if i + 1 < arr.len() {
                    let t1 = arr[i + 1]
                        .get("time")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    let m1 = read38(&arr[i + 1]);
                    let c_val = extract_38_curve_value(kf);
                    if let Some(wc) = curve_38_to_world(c_val.as_ref(), t0, t1, &m0, &m1) {
                        f.insert("curve".to_owned(), wc);
                    }
                }
                res.push(Value::Object(f));
            }
            tr43.insert(cname.clone(), Value::Array(res));
        }
        if !tr43.is_empty() {
            out.insert("transform".to_owned(), Value::Object(tr43));
        }
    }

    // preserve physics timeline if present in base 4.3
    if let Some(ph) = base_anim.and_then(|ba| ba.get("physics")) {
        out.insert("physics".to_owned(), ph.clone());
    }

    // deform (3.8 top-level deform -> 4.3 attachments)
    if let Some(def38) = aval.get("deform").and_then(Value::as_object) {
        let mut att43 = Map::new();
        for (skin_name, sl_val) in def38 {
            let Some(sl_obj) = sl_val.as_object() else {
                continue;
            };
            let mut sl_out = Map::new();
            for (slot_name, at_val) in sl_obj {
                let Some(at_obj) = at_val.as_object() else {
                    continue;
                };
                let mut at_out = Map::new();
                for (att_name, arr_val) in at_obj {
                    let Some(arr) = arr_val.as_array() else {
                        continue;
                    };
                    let mut res = Vec::with_capacity(arr.len());
                    for (i, kf) in arr.iter().enumerate() {
                        let mut f = kf.as_object().cloned().unwrap_or_default();
                        let t0 = f.get("time").and_then(Value::as_f64).unwrap_or(0.0);
                        f.remove("curve");
                        f.remove("c2");
                        f.remove("c3");
                        f.remove("c4");
                        if i + 1 < arr.len() {
                            let t1 = arr[i + 1]
                                .get("time")
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0);
                            let c_old = extract_38_curve_value(kf);
                            if let Some(wc) =
                                curve_38_to_world(c_old.as_ref(), t0, t1, &[0.0], &[1.0])
                            {
                                f.insert("curve".to_owned(), wc);
                            }
                        }
                        res.push(Value::Object(f));
                    }
                    at_out.insert(att_name.clone(), json!({ "deform": Value::Array(res) }));
                }
                if !at_out.is_empty() {
                    sl_out.insert(slot_name.clone(), Value::Object(at_out));
                }
            }
            if !sl_out.is_empty() {
                att43.insert(skin_name.clone(), Value::Object(sl_out));
            }
        }
        if !att43.is_empty() {
            out.insert("attachments".to_owned(), Value::Object(att43));
        }
    }

    if let Some(d_ord) = aval.get("drawOrder") {
        out.insert("drawOrder".to_owned(), d_ord.clone());
    }
    if let Some(evs) = aval.get("events") {
        out.insert("events".to_owned(), evs.clone());
    }

    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_spearton_coin_spineboy_43_skel() {
        let samples = [
            (
                r"c:\Users\Minhbip\Downloads\Spearton\SkelTest\spearton.skel",
                Some(r"c:\Users\Minhbip\Downloads\Spearton\SkelTest\spearton.json"),
            ),
            (
                r"d:\SpineProject\spine-4.3-godot\example-v4\assets\coin\coin-pro.skel",
                Some(r"d:\SpineProject\spine-4.3-godot\example-v4\assets\coin\coin-pro.spine-json"),
            ),
            (
                r"d:\SpineProject\spine-4.3-godot\example-v4\assets\spineboy\spineboy-pro.skel",
                Some(
                    r"d:\SpineProject\spine-4.3-godot\example-v4\assets\spineboy\spineboy-pro.spine-json",
                ),
            ),
            (
                r"d:\SpineProject\spine-4.3-godot\example-v4\assets\raptor\raptor-pro.skel",
                None,
            ),
            (
                r"d:\SpineProject\spine-4.3-godot\example-v4\assets\celestial-circus\celestial-circus.skel",
                None,
            ),
        ];

        for (skel_p, json_p) in samples {
            let path = Path::new(skel_p);
            if !path.exists() {
                continue;
            }
            let (ver, raw_ver) = detect_skeleton_version(path).unwrap();
            assert_eq!(ver, SpineVersion::V43, "detect failed for {skel_p}");
            assert!(raw_ver.unwrap_or_default().starts_with("4.3"));

            let bytes = fs::read(path).unwrap();
            let decoded = read_skel_43_to_json(&bytes).unwrap();
            if let Some(jp) = json_p {
                let ref_json: Value =
                    serde_json::from_str(&fs::read_to_string(jp).unwrap()).unwrap();
                assert_eq!(
                    decoded["bones"].as_array().unwrap().len(),
                    ref_json["bones"].as_array().unwrap().len()
                );
                assert_eq!(
                    decoded["slots"].as_array().unwrap().len(),
                    ref_json["slots"].as_array().unwrap().len()
                );
                assert_eq!(
                    decoded["animations"].as_object().unwrap().len(),
                    ref_json["animations"].as_object().unwrap().len()
                );
            }

            // Write 4.3 skel back out and re-read it to verify round-trip stability!
            let written = write_json_to_skel_43(&decoded, true).unwrap();
            let (rt_ver, _) = detect_skel_version_bytes(&written);
            assert_eq!(rt_ver, SpineVersion::V43);
            let redecoded = read_skel_43_to_json(&written).unwrap();
            assert_eq!(decoded["bones"], redecoded["bones"]);
            assert_eq!(decoded["slots"], redecoded["slots"]);
            assert_eq!(decoded["constraints"], redecoded["constraints"]);
            assert_eq!(
                decoded["animations"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .collect::<Vec<_>>(),
                redecoded["animations"]
                    .as_object()
                    .unwrap()
                    .keys()
                    .collect::<Vec<_>>()
            );

            // Convert 4.3 -> 3.8 -> 4.3 and verify core structural survival
            let v38 = convert_43_to_38(&decoded);
            assert_eq!(detect_json_version(&v38).0, SpineVersion::V38);
            let back43 = convert_38_to_43(&v38, Some(&decoded), "4.3.26");
            assert_eq!(detect_json_version(&back43).0, SpineVersion::V43);
            assert_eq!(
                back43["bones"].as_array().unwrap().len(),
                decoded["bones"].as_array().unwrap().len()
            );
        }
    }

    fn collect_json_diffs(a: &Value, b: &Value, path: &str, out: &mut Vec<String>) {
        if out.len() >= 120 {
            return;
        }
        match (a, b) {
            (Value::Number(na), Value::Number(nb)) => {
                let fa = na.as_f64().unwrap_or(0.0);
                let fb = nb.as_f64().unwrap_or(0.0);
                if (fa - fb).abs() > 0.025 {
                    out.push(format!("{path}: {fa} != {fb}"));
                }
            }
            (Value::Array(aa), Value::Array(ab)) => {
                if aa.len() != ab.len() {
                    out.push(format!("{path}.len: {} != {}", aa.len(), ab.len()));
                } else {
                    for (i, (ia, ib)) in aa.iter().zip(ab.iter()).enumerate() {
                        collect_json_diffs(ia, ib, &format!("{path}[{i}]"), out);
                    }
                }
            }
            (Value::Object(oa), Value::Object(ob)) => {
                for (k, va) in oa {
                    match ob.get(k) {
                        Some(vb) => collect_json_diffs(va, vb, &format!("{path}.{k}"), out),
                        None => {
                            let is_def = va.is_null()
                                || va
                                    .as_f64()
                                    .is_some_and(|x| x.abs() <= 0.025 || (x - 1.0).abs() <= 0.025)
                                || va.as_bool() == Some(false);
                            if !is_def {
                                out.push(format!("{path}.{k}: {} vs MISSING", va));
                            }
                        }
                    }
                }
                for (k, vb) in ob {
                    if !oa.contains_key(k) {
                        let is_def = vb.is_null()
                            || vb
                                .as_f64()
                                .is_some_and(|x| x.abs() <= 0.025 || (x - 1.0).abs() <= 0.025)
                            || vb.as_bool() == Some(false);
                        if !is_def {
                            out.push(format!("{path}.{k}: MISSING vs {}", vb));
                        }
                    }
                }
            }
            _ => {
                if a != b {
                    out.push(format!("{path}: {a} != {b}"));
                }
            }
        }
    }

    #[test]
    fn spearton_43_schema_and_edit_roundtrip_parity() {
        let skel_p = r"c:\Users\Minhbip\Downloads\Spearton\SkelTest\spearton.skel";
        let json_p = r"c:\Users\Minhbip\Downloads\Spearton\SkelTest\spearton.json";
        if !Path::new(skel_p).exists() || !Path::new(json_p).exists() {
            return;
        }
        let orig_bytes = fs::read(skel_p).unwrap();
        let ref_json: Value = serde_json::from_str(&fs::read_to_string(json_p).unwrap()).unwrap();
        let dec = read_skel_43_to_json(&orig_bytes).unwrap();
        let mut diffs_dec = Vec::new();
        collect_json_diffs(&dec, &ref_json, "dec_vs_ref", &mut diffs_dec);
        assert!(
            diffs_dec.is_empty(),
            "Unexpected dec_vs_ref diffs: {diffs_dec:?}"
        );

        for noness in [true, false] {
            let rt_bytes = write_json_to_skel_43(&ref_json, noness).unwrap();
            let redec = read_skel_43_to_json(&rt_bytes).unwrap();
            assert_eq!(
                redec["bones"].as_array().unwrap().len(),
                ref_json["bones"].as_array().unwrap().len()
            );
            assert_eq!(
                redec["slots"].as_array().unwrap().len(),
                ref_json["slots"].as_array().unwrap().len()
            );
            assert_eq!(
                redec["constraints"].as_array().unwrap().len(),
                ref_json["constraints"].as_array().unwrap().len()
            );
            assert_eq!(
                redec["animations"].as_object().unwrap().len(),
                ref_json["animations"].as_object().unwrap().len()
            );
            if noness {
                let mut diffs_re = Vec::new();
                collect_json_diffs(&redec, &ref_json, "redec_vs_ref", &mut diffs_re);
                assert!(
                    diffs_re.is_empty(),
                    "Unexpected redec_vs_ref diffs: {diffs_re:?}"
                );
            }
        }

        // Verify 4.3 -> 3.8 preserves transform inactive mask (root-misc scaleMix=0, shearMix=0)
        // and 3.8 -> 4.3 preserves interleaved constraint order & properties.
        let v38 = convert_43_to_38(&ref_json);
        let root_misc_death = &v38["animations"]["death"]["transform"]["root-misc"][0];
        assert_eq!(
            root_misc_death.get("scaleMix").and_then(Value::as_f64),
            Some(0.0)
        );
        assert_eq!(
            root_misc_death.get("shearMix").and_then(Value::as_f64),
            Some(0.0)
        );

        let back43 = convert_38_to_43(&v38, Some(&ref_json), "4.3.26");
        let mut diffs_b43 = Vec::new();
        collect_json_diffs(&back43, &ref_json, "back43_vs_ref", &mut diffs_b43);
        assert!(
            diffs_b43.is_empty(),
            "Unexpected back43_vs_ref diffs: {diffs_b43:?}"
        );
    }

    #[test]
    fn v43_to_38_constraint_order_ik_defaults_and_split_axis_curves() {
        let doc43 = json!({
            "skeleton": { "spine": "4.3.26" },
            "bones": [
                { "name": "root" },
                { "name": "a", "parent": "root", "length": 10.0 },
                { "name": "b", "parent": "a", "x": 10.0, "length": 10.0 },
                { "name": "t", "parent": "root", "x": 15.0, "y": 5.0 }
            ],
            "constraints": [
                { "type": "ik", "name": "ik0", "bones": ["a", "b"], "target": "t", "bendPositive": false, "mix": 0.8, "compress": true },
                { "type": "physics", "name": "phys0", "bone": "b" },
                { "type": "transform", "name": "tf0", "bones": ["t"], "source": "root", "properties": { "x": { "to": { "x": { "max": 100 } } } } },
                { "type": "ik", "name": "ik1", "bones": ["b"], "target": "t" }
            ],
            "animations": {
                "anim": {
                    "bones": {
                        "t": {
                            "translatex": [
                                { "time": 0.0, "value": 0.0, "curve": [0.25, 0.0, 0.75, 100.0] },
                                { "time": 1.0, "value": 100.0 }
                            ],
                            "translatey": [
                                { "time": 0.0, "value": 10.0, "curve": "stepped" },
                                { "time": 0.5, "value": 30.0 }
                            ]
                        }
                    },
                    "ik": {
                        "ik0": [
                            { "time": 0.0 },
                            { "time": 0.5, "mix": 1.0 }
                        ]
                    }
                }
            }
        });
        let v38 = convert_43_to_38(&doc43);
        // Contiguous 0, 1, 2 order skipping physics
        assert_eq!(v38["ik"][0]["order"], 0);
        assert_eq!(v38["transform"][0]["order"], 1);
        assert_eq!(v38["ik"][1]["order"], 2);
        // Inherit setup bendPositive/mix/compress on omitted ik0 keyframes
        let ik0_f0 = &v38["animations"]["anim"]["ik"]["ik0"][0];
        assert_eq!(
            ik0_f0.get("bendPositive").and_then(Value::as_bool),
            Some(false)
        );
        assert_eq!(ik0_f0.get("compress").and_then(Value::as_bool), Some(true));
        assert!((ik0_f0["mix"].as_f64().unwrap() - 0.8).abs() < 1e-6);

        // Merged translatex/translatey evaluates Bezier midpoint > linear (50.0) or differs cleanly
        let tr = v38["animations"]["anim"]["bones"]["t"]["translate"]
            .as_array()
            .unwrap();
        assert_eq!(tr.len(), 3);
        let mid_x = tr[1]["x"].as_f64().unwrap();
        assert!(
            (mid_x - 50.0).abs() < 1e-4,
            "symmetric cubic bezier at t=0.5 should hit 50, got {mid_x}"
        );
        assert!(tr[0].get("curve").and_then(Value::as_array).is_some());

        // Roundtrip 3.8 -> 4.3 without base_v43 strips `order` while keeping interleaved order
        let rt43 = convert_38_to_43(&v38, None, "4.3.26");
        let rt_cons = rt43["constraints"].as_array().unwrap();
        assert_eq!(rt_cons[0]["name"], "ik0");
        assert_eq!(rt_cons[1]["name"], "tf0");
        assert_eq!(rt_cons[2]["name"], "ik1");
        assert!(rt_cons[0].get("order").is_none());
    }
}
