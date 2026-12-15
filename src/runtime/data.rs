//! Pure Rust Spine skeleton data model (supporting Spine 3.8 and Spine 4.1).
//!
//! Parses Spine JSON documents (including binary `.skel` files decoded via
//! `codec_v38` or `codec_v41`) into indexed, zero-FFI runtime structures while
//! retaining the canonical JSON document for lossless export.

use crate::runtime::atlas::{RuntimeAtlas, RuntimeAtlasRegion};
use anyhow::{anyhow, Result};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::sync::Arc;

/// Which Spine runtime semantics a loaded skeleton uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpineRuntimeVersion {
    V38,
    V41,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransformMode {
    Normal,
    OnlyTranslation,
    NoRotationOrReflection,
    NoScale,
    NoScaleOrReflection,
}

impl TransformMode {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "onlytranslation" => Self::OnlyTranslation,
            "norotationorreflection" => Self::NoRotationOrReflection,
            "noscale" => Self::NoScale,
            "noscaleorreflection" => Self::NoScaleOrReflection,
            _ => Self::Normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlendMode {
    Normal = 0,
    Additive = 1,
    Multiply = 2,
    Screen = 3,
}

impl BlendMode {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "additive" => Self::Additive,
            "multiply" => Self::Multiply,
            "screen" => Self::Screen,
            _ => Self::Normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PositionMode {
    Fixed,
    Percent,
}

impl PositionMode {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "fixed" => Self::Fixed,
            _ => Self::Percent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpacingMode {
    Length,
    Fixed,
    Percent,
    Proportional,
}

impl SpacingMode {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "fixed" => Self::Fixed,
            "percent" => Self::Percent,
            "proportional" => Self::Proportional,
            _ => Self::Length,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotateMode {
    Tangent,
    Chain,
    ChainScale,
}

impl RotateMode {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "chain" => Self::Chain,
            "chainscale" => Self::ChainScale,
            _ => Self::Tangent,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SequenceMode {
    Hold = 0,
    Once = 1,
    Loop = 2,
    PingPong = 3,
    OnceReverse = 4,
    LoopReverse = 5,
    PingPongReverse = 6,
}

impl SequenceMode {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "once" => Self::Once,
            "loop" => Self::Loop,
            "pingpong" => Self::PingPong,
            "oncereverse" => Self::OnceReverse,
            "loopreverse" => Self::LoopReverse,
            "pingpongreverse" => Self::PingPongReverse,
            _ => Self::Hold,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rgba {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Rgba {
    pub const WHITE: Self = Self {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };

    pub fn from_hex(hex: &str) -> Self {
        let h = hex.trim().trim_start_matches('#');
        let byte = |i: usize| -> u8 {
            h.get(i..i + 2)
                .and_then(|s| u8::from_str_radix(s, 16).ok())
                .unwrap_or(255)
        };
        let r = byte(0) as f32 / 255.0;
        let g = byte(2) as f32 / 255.0;
        let b = byte(4) as f32 / 255.0;
        let a = if h.len() >= 8 {
            byte(6) as f32 / 255.0
        } else {
            1.0
        };
        Self { r, g, b, a }
    }

    pub fn to_hex(self) -> String {
        let c = |v: f32| -> u8 { (v.clamp(0.0, 1.0) * 255.0).round() as u8 };
        format!(
            "{:02x}{:02x}{:02x}{:02x}",
            c(self.r),
            c(self.g),
            c(self.b),
            c(self.a)
        )
    }
}

pub fn parse_rgb_hex(hex: &str) -> [f32; 3] {
    let h = hex.trim().trim_start_matches('#');
    let byte = |i: usize| -> u8 {
        h.get(i..i + 2)
            .and_then(|s| u8::from_str_radix(s, 16).ok())
            .unwrap_or(0)
    };
    [
        byte(0) as f32 / 255.0,
        byte(2) as f32 / 255.0,
        byte(4) as f32 / 255.0,
    ]
}

fn parse_u32_hex(hex: &str) -> u32 {
    let h = hex.trim().trim_start_matches('#');
    if h.len() == 6 {
        u32::from_str_radix(h, 16)
            .map(|rgb| (rgb << 8) | 0xff)
            .unwrap_or(0)
    } else {
        u32::from_str_radix(h, 16).unwrap_or(0)
    }
}

#[derive(Debug, Clone)]
pub struct BoneData {
    pub index: usize,
    pub name: String,
    pub parent: Option<usize>,
    pub length: f32,
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub shear_x: f32,
    pub shear_y: f32,
    pub transform_mode: TransformMode,
    pub skin_required: bool,
    pub color: u32,
}

#[derive(Debug, Clone)]
pub struct SlotData {
    pub index: usize,
    pub name: String,
    pub bone_index: usize,
    pub color: Rgba,
    pub dark_color: Option<[f32; 3]>,
    pub attachment_name: Option<String>,
    pub blend_mode: BlendMode,
}

#[derive(Debug, Clone)]
pub struct IkConstraintData {
    pub index: usize,
    pub name: String,
    pub order: i32,
    pub skin_required: bool,
    pub bones: Vec<usize>,
    pub target: usize,
    pub mix: f32,
    pub softness: f32,
    pub bend_direction: i32,
    pub compress: bool,
    pub stretch: bool,
    pub uniform: bool,
}

#[derive(Debug, Clone)]
pub struct TransformConstraintData {
    pub index: usize,
    pub name: String,
    pub order: i32,
    pub skin_required: bool,
    pub bones: Vec<usize>,
    pub target: usize,
    pub local: bool,
    pub relative: bool,
    pub offset_rotation: f32,
    pub offset_x: f32,
    pub offset_y: f32,
    pub offset_scale_x: f32,
    pub offset_scale_y: f32,
    pub offset_shear_y: f32,
    pub mix_rotate: f32,
    pub mix_x: f32,
    pub mix_y: f32,
    pub mix_scale_x: f32,
    pub mix_scale_y: f32,
    pub mix_shear_y: f32,
}

#[derive(Debug, Clone)]
pub struct PathConstraintData {
    pub index: usize,
    pub name: String,
    pub order: i32,
    pub skin_required: bool,
    pub bones: Vec<usize>,
    pub target: usize,
    pub position_mode: PositionMode,
    pub spacing_mode: SpacingMode,
    pub rotate_mode: RotateMode,
    pub offset_rotation: f32,
    pub position: f32,
    pub spacing: f32,
    pub mix_rotate: f32,
    pub mix_x: f32,
    pub mix_y: f32,
}

#[derive(Debug, Clone)]
pub struct SequenceData {
    pub id: usize,
    pub start: i32,
    pub digits: usize,
    pub setup_index: i32,
    pub region_indices: Vec<Option<usize>>,
}

#[derive(Debug, Clone)]
pub struct VertexData {
    pub world_vertices_length: usize,
    pub bones: Vec<usize>,
    pub vertices: Vec<f32>,
}

impl VertexData {
    /// Expected length of a deform array for this attachment.
    pub fn deform_length(&self) -> usize {
        if self.bones.is_empty() {
            self.world_vertices_length
        } else {
            (self.vertices.len() / 3) * 2
        }
    }
}

#[derive(Debug, Clone)]
pub struct RegionAttachmentData {
    pub id: usize,
    pub name: String,
    pub path: String,
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub width: f32,
    pub height: f32,
    pub color: Rgba,
    pub sequence: Option<SequenceData>,
    pub region_index: Option<usize>,
    /// Precomputed local offsets `[BLx, BLy, ULx, ULy, URx, URy, BRx, BRy]`.
    pub offset: [f32; 8],
    /// Precomputed texture UVs `[BLu, BLv, ULu, ULv, URu, URv, BRu, BRv]`.
    pub uvs: [f32; 8],
}

#[derive(Debug, Clone)]
pub struct MeshAttachmentData {
    pub id: usize,
    pub name: String,
    pub path: String,
    pub color: Rgba,
    pub region_uvs: Vec<f32>,
    pub uvs: Vec<f32>,
    pub triangles: Vec<u16>,
    pub vertices: VertexData,
    pub hull_length: usize,
    pub sequence: Option<SequenceData>,
    pub region_index: Option<usize>,
    pub is_linked: bool,
    pub timeline_attachment_id: usize,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone)]
pub struct BoundingBoxAttachmentData {
    pub id: usize,
    pub name: String,
    pub vertices: VertexData,
}

#[derive(Debug, Clone)]
pub struct PathAttachmentData {
    pub id: usize,
    pub name: String,
    pub closed: bool,
    pub constant_speed: bool,
    pub vertices: VertexData,
    pub lengths: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct PointAttachmentData {
    pub id: usize,
    pub name: String,
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
}

#[derive(Debug, Clone)]
pub struct ClippingAttachmentData {
    pub id: usize,
    pub name: String,
    pub end_slot: Option<usize>,
    pub vertices: VertexData,
}

#[derive(Debug, Clone)]
pub enum AttachmentData {
    Region(RegionAttachmentData),
    Mesh(MeshAttachmentData),
    BoundingBox(BoundingBoxAttachmentData),
    Path(PathAttachmentData),
    Point(PointAttachmentData),
    Clipping(ClippingAttachmentData),
}

impl AttachmentData {
    pub fn id(&self) -> usize {
        match self {
            Self::Region(a) => a.id,
            Self::Mesh(a) => a.id,
            Self::BoundingBox(a) => a.id,
            Self::Path(a) => a.id,
            Self::Point(a) => a.id,
            Self::Clipping(a) => a.id,
        }
    }

    pub fn name(&self) -> &str {
        match self {
            Self::Region(a) => &a.name,
            Self::Mesh(a) => &a.name,
            Self::BoundingBox(a) => &a.name,
            Self::Path(a) => &a.name,
            Self::Point(a) => &a.name,
            Self::Clipping(a) => &a.name,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Self::Region(_) => "region",
            Self::Mesh(m) => {
                if m.is_linked {
                    "linkedmesh"
                } else {
                    "mesh"
                }
            }
            Self::BoundingBox(_) => "boundingbox",
            Self::Path(_) => "path",
            Self::Point(_) => "point",
            Self::Clipping(_) => "clipping",
        }
    }

    pub fn vertex_data(&self) -> Option<&VertexData> {
        match self {
            Self::Mesh(a) => Some(&a.vertices),
            Self::BoundingBox(a) => Some(&a.vertices),
            Self::Path(a) => Some(&a.vertices),
            Self::Clipping(a) => Some(&a.vertices),
            _ => None,
        }
    }

    pub fn timeline_attachment_id(&self) -> usize {
        match self {
            Self::Mesh(m) => m.timeline_attachment_id,
            other => other.id(),
        }
    }

    pub fn sequence(&self) -> Option<&SequenceData> {
        match self {
            Self::Region(r) => r.sequence.as_ref(),
            Self::Mesh(m) => m.sequence.as_ref(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SkinAttachment {
    pub slot_index: usize,
    pub key: String,
    pub attachment: AttachmentData,
}

#[derive(Debug, Clone)]
pub struct SkinData {
    pub name: String,
    pub bones: Vec<usize>,
    pub ik: Vec<usize>,
    pub transform: Vec<usize>,
    pub path: Vec<usize>,
    pub attachments: Vec<SkinAttachment>,
    slot_lookup: HashMap<usize, HashMap<String, usize>>,
}

impl SkinData {
    pub fn find_attachment_index(&self, slot_index: usize, key: &str) -> Option<usize> {
        self.slot_lookup
            .get(&slot_index)
            .and_then(|map| map.get(key).copied())
    }

    pub fn find_attachment(&self, slot_index: usize, key: &str) -> Option<&AttachmentData> {
        self.find_attachment_index(slot_index, key)
            .and_then(|idx| self.attachments.get(idx))
            .map(|entry| &entry.attachment)
    }

    pub fn find_key_by_id(&self, slot_index: usize, attachment_id: usize) -> Option<&str> {
        self.attachments
            .iter()
            .find(|e| e.slot_index == slot_index && e.attachment.id() == attachment_id)
            .map(|e| e.key.as_str())
    }
}

#[derive(Debug, Clone)]
pub struct EventData {
    pub name: String,
    pub int_value: i32,
    pub float_value: f32,
    pub string_value: String,
    pub audio_path: String,
    pub volume: f32,
    pub balance: f32,
}

// ── Curves & Timelines ────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub enum Curve {
    Linear,
    Stepped,
    /// Spine 3.8 normalized cubic bezier `[cx1, cy1, cx2, cy2]` on `[0, 1]^2`.
    Bezier38([f32; 4]),
    /// Spine 4.1 per-dimension world-space cubic bezier `[(cx1, cy1, cx2, cy2); dims]`.
    Bezier41(Vec<[f32; 4]>),
}

#[derive(Debug, Clone)]
pub struct ScalarFrame {
    pub time: f32,
    pub value: f32,
    pub curve: Curve,
}

#[derive(Debug, Clone)]
pub struct Vec2Frame {
    pub time: f32,
    pub x: f32,
    pub y: f32,
    pub curve: Curve,
}

#[derive(Debug, Clone)]
pub struct ColorFrame {
    pub time: f32,
    pub rgba: [f32; 4],
    pub curve: Curve,
}

#[derive(Debug, Clone)]
pub struct RgbFrame {
    pub time: f32,
    pub rgb: [f32; 3],
    pub curve: Curve,
}

#[derive(Debug, Clone)]
pub struct TwoColorFrame {
    pub time: f32,
    pub light: [f32; 4],
    pub dark: [f32; 3],
    pub curve: Curve,
}

#[derive(Debug, Clone)]
pub struct Rgb2Frame {
    pub time: f32,
    pub light: [f32; 3],
    pub dark: [f32; 3],
    pub curve: Curve,
}

#[derive(Debug, Clone)]
pub struct IkFrame {
    pub time: f32,
    pub mix: f32,
    pub softness: f32,
    pub bend_direction: i32,
    pub compress: bool,
    pub stretch: bool,
    pub curve: Curve,
}

#[derive(Debug, Clone)]
pub struct TransformFrame {
    pub time: f32,
    pub mix_rotate: f32,
    pub mix_x: f32,
    pub mix_y: f32,
    pub mix_scale_x: f32,
    pub mix_scale_y: f32,
    pub mix_shear_y: f32,
    pub curve: Curve,
}

#[derive(Debug, Clone)]
pub struct PathMixFrame {
    pub time: f32,
    pub mix_rotate: f32,
    pub mix_x: f32,
    pub mix_y: f32,
    pub curve: Curve,
}

#[derive(Debug, Clone)]
pub struct DeformFrame {
    pub time: f32,
    pub vertices: Vec<f32>,
    pub curve: Curve,
}

#[derive(Debug, Clone)]
pub struct SequenceFrame {
    pub time: f32,
    pub mode: SequenceMode,
    pub index: i32,
    pub delay: f32,
}

#[derive(Debug, Clone)]
pub struct DrawOrderFrame {
    pub time: f32,
    pub draw_order: Option<Vec<usize>>,
}

#[derive(Debug, Clone)]
pub struct EventFrame {
    pub time: f32,
    pub event_index: usize,
    pub int_value: i32,
    pub float_value: f32,
    pub string_value: String,
    pub volume: f32,
    pub balance: f32,
}

#[derive(Debug, Clone)]
pub enum Timeline {
    Attachment {
        slot_index: usize,
        frames: Vec<(f32, Option<String>)>,
    },
    Rgba {
        slot_index: usize,
        frames: Vec<ColorFrame>,
    },
    Rgb {
        slot_index: usize,
        frames: Vec<RgbFrame>,
    },
    Rgba2 {
        slot_index: usize,
        frames: Vec<TwoColorFrame>,
    },
    Rgb2 {
        slot_index: usize,
        frames: Vec<Rgb2Frame>,
    },
    Alpha {
        slot_index: usize,
        frames: Vec<ScalarFrame>,
    },
    Rotate {
        bone_index: usize,
        frames: Vec<ScalarFrame>,
    },
    Translate {
        bone_index: usize,
        frames: Vec<Vec2Frame>,
    },
    TranslateX {
        bone_index: usize,
        frames: Vec<ScalarFrame>,
    },
    TranslateY {
        bone_index: usize,
        frames: Vec<ScalarFrame>,
    },
    Scale {
        bone_index: usize,
        frames: Vec<Vec2Frame>,
    },
    ScaleX {
        bone_index: usize,
        frames: Vec<ScalarFrame>,
    },
    ScaleY {
        bone_index: usize,
        frames: Vec<ScalarFrame>,
    },
    Shear {
        bone_index: usize,
        frames: Vec<Vec2Frame>,
    },
    ShearX {
        bone_index: usize,
        frames: Vec<ScalarFrame>,
    },
    ShearY {
        bone_index: usize,
        frames: Vec<ScalarFrame>,
    },
    Ik {
        ik_index: usize,
        frames: Vec<IkFrame>,
    },
    Transform {
        tc_index: usize,
        frames: Vec<TransformFrame>,
    },
    PathPosition {
        pc_index: usize,
        frames: Vec<ScalarFrame>,
    },
    PathSpacing {
        pc_index: usize,
        frames: Vec<ScalarFrame>,
    },
    PathMix {
        pc_index: usize,
        frames: Vec<PathMixFrame>,
    },
    Deform {
        slot_index: usize,
        attachment_id: usize,
        frames: Vec<DeformFrame>,
    },
    Sequence {
        slot_index: usize,
        attachment_id: usize,
        frames: Vec<SequenceFrame>,
    },
    DrawOrder {
        frames: Vec<DrawOrderFrame>,
    },
    Event {
        frames: Vec<EventFrame>,
    },
}

impl Timeline {
    pub fn duration(&self) -> f32 {
        match self {
            Self::Attachment { frames, .. } => frames.last().map(|f| f.0).unwrap_or(0.0),
            Self::Rgba { frames, .. } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::Rgb { frames, .. } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::Rgba2 { frames, .. } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::Rgb2 { frames, .. } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::Alpha { frames, .. }
            | Self::Rotate { frames, .. }
            | Self::TranslateX { frames, .. }
            | Self::TranslateY { frames, .. }
            | Self::ScaleX { frames, .. }
            | Self::ScaleY { frames, .. }
            | Self::ShearX { frames, .. }
            | Self::ShearY { frames, .. }
            | Self::PathPosition { frames, .. }
            | Self::PathSpacing { frames, .. } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::Translate { frames, .. }
            | Self::Scale { frames, .. }
            | Self::Shear { frames, .. } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::Ik { frames, .. } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::Transform { frames, .. } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::PathMix { frames, .. } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::Deform { frames, .. } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::Sequence { frames, .. } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::DrawOrder { frames } => frames.last().map(|f| f.time).unwrap_or(0.0),
            Self::Event { frames } => frames.last().map(|f| f.time).unwrap_or(0.0),
        }
    }
}

#[derive(Debug, Clone)]
pub struct AnimationData {
    pub name: String,
    pub duration: f32,
    pub timelines: Vec<Timeline>,
}

// ── Geometry & UV Helpers ─────────────────────────────────────────────────────

/// Compute `[BLx, BLy, ULx, ULy, URx, URy, BRx, BRy]` local offsets for a region attachment.
#[allow(clippy::too_many_arguments)]
pub fn compute_region_offsets(
    x: f32,
    y: f32,
    rotation: f32,
    scale_x: f32,
    scale_y: f32,
    width: f32,
    height: f32,
    region: Option<&RuntimeAtlasRegion>,
) -> [f32; 8] {
    let (local_x, local_y, local_x2, local_y2) = if let Some(r) = region {
        let orig_w = r.original_width.max(1) as f32;
        let orig_h = r.original_height.max(1) as f32;
        let rx = width / orig_w * scale_x;
        let ry = height / orig_h * scale_y;
        let lx = -width * 0.5 * scale_x + r.offset_x * rx;
        let ly = -height * 0.5 * scale_y + r.offset_y * ry;
        let lx2 = lx + r.width as f32 * rx;
        let ly2 = ly + r.height as f32 * ry;
        (lx, ly, lx2, ly2)
    } else {
        let hw = width * 0.5 * scale_x;
        let hh = height * 0.5 * scale_y;
        (-hw, -hh, hw, hh)
    };

    let rad = rotation.to_radians();
    let cos = rad.cos();
    let sin = rad.sin();
    let local_x_cos = local_x * cos + x;
    let local_x_sin = local_x * sin;
    let local_y_cos = local_y * cos + y;
    let local_y_sin = local_y * sin;
    let local_x2_cos = local_x2 * cos + x;
    let local_x2_sin = local_x2 * sin;
    let local_y2_cos = local_y2 * cos + y;
    let local_y2_sin = local_y2 * sin;

    [
        local_x_cos - local_y_sin,   // BLx
        local_y_cos + local_x_sin,   // BLy
        local_x_cos - local_y2_sin,  // ULx
        local_y2_cos + local_x_sin,  // ULy
        local_x2_cos - local_y2_sin, // URx
        local_y2_cos + local_x2_sin, // URy
        local_x2_cos - local_y_sin,  // BRx
        local_y_cos + local_x2_sin,  // BRy
    ]
}

/// Compute `[BLu, BLv, ULu, ULv, URu, URv, BRu, BRv]` texture UVs for a region attachment.
pub fn compute_region_uvs(region: Option<&RuntimeAtlasRegion>) -> [f32; 8] {
    let Some(r) = region else {
        return [0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0];
    };
    let (u, v, u2, v2) = (r.u, r.v, r.u2, r.v2);
    match r.degrees {
        90 => [u2, v2, u, v2, u, v, u2, v],
        180 => [u2, v, u2, v2, u, v2, u, v],
        270 => [u, v, u2, v, u2, v2, u, v2],
        _ => [u, v2, u, v, u2, v, u2, v2],
    }
}

/// Compute texture UVs for a mesh attachment from its normalized `region_uvs` and atlas region.
pub fn compute_mesh_uvs(
    region_uvs: &[f32],
    region: Option<&RuntimeAtlasRegion>,
    atlas: &RuntimeAtlas,
) -> Vec<f32> {
    let n = region_uvs.len();
    let Some(r) = region else {
        return region_uvs.to_vec();
    };
    let page = &atlas.pages[r.page_index];
    let pw = page.width.max(1) as f32;
    let ph = page.height.max(1) as f32;
    let orig_w = r.original_width.max(1) as f32;
    let orig_h = r.original_height.max(1) as f32;
    let packed_w = r.width as f32;
    let packed_h = r.height as f32;
    let off_x = r.offset_x;
    let off_y = r.offset_y;

    let mut out = vec![0.0f32; n];
    match r.degrees {
        90 => {
            let u = r.u - (orig_h - off_y - packed_h) / pw;
            let v = r.v - (orig_w - off_x - packed_w) / ph;
            let width = orig_h / pw;
            let height = orig_w / ph;
            for i in (0..n).step_by(2) {
                let ru = region_uvs[i];
                let rv = region_uvs[i + 1];
                out[i] = u + rv * width;
                out[i + 1] = v + (1.0 - ru) * height;
            }
        }
        180 => {
            let u = r.u - (orig_w - off_x - packed_w) / pw;
            let v = r.v - off_y / ph;
            let width = orig_w / pw;
            let height = orig_h / ph;
            for i in (0..n).step_by(2) {
                let ru = region_uvs[i];
                let rv = region_uvs[i + 1];
                out[i] = u + (1.0 - ru) * width;
                out[i + 1] = v + (1.0 - rv) * height;
            }
        }
        270 => {
            let u = r.u - off_y / pw;
            let v = r.v - off_x / ph;
            let width = orig_h / pw;
            let height = orig_w / ph;
            for i in (0..n).step_by(2) {
                let ru = region_uvs[i];
                let rv = region_uvs[i + 1];
                out[i] = u + (1.0 - rv) * width;
                out[i + 1] = v + ru * height;
            }
        }
        _ => {
            let u = r.u - off_x / pw;
            let v = r.v - (orig_h - off_y - packed_h) / ph;
            let width = orig_w / pw;
            let height = orig_h / ph;
            for i in (0..n).step_by(2) {
                let ru = region_uvs[i];
                let rv = region_uvs[i + 1];
                out[i] = u + ru * width;
                out[i + 1] = v + rv * height;
            }
        }
    }
    out
}

// ── SkeletonDataInner ─────────────────────────────────────────────────────────

/// Complete parsed Spine skeleton definition plus its source JSON document and atlas.
pub struct SkeletonDataInner {
    pub version: SpineRuntimeVersion,
    pub raw_version: Option<String>,
    pub nonessential: bool,
    pub atlas: Arc<RuntimeAtlas>,
    pub source_doc: Value,
    pub bones: Vec<BoneData>,
    pub bone_index: HashMap<String, usize>,
    pub slots: Vec<SlotData>,
    pub slot_index: HashMap<String, usize>,
    pub ik_constraints: Vec<IkConstraintData>,
    pub ik_index: HashMap<String, usize>,
    pub transform_constraints: Vec<TransformConstraintData>,
    pub transform_index: HashMap<String, usize>,
    pub path_constraints: Vec<PathConstraintData>,
    pub path_index: HashMap<String, usize>,
    pub skins: Vec<SkinData>,
    pub skin_index: HashMap<String, usize>,
    pub default_skin_index: Option<usize>,
    pub events: Vec<EventData>,
    pub event_index: HashMap<String, usize>,
    pub animations: Vec<AnimationData>,
    pub animation_index: HashMap<String, usize>,
}

struct PendingLinkedMesh {
    skin_idx: usize,
    attachment_idx: usize,
    slot_index: usize,
    parent_skin: String,
    parent_key: String,
    inherit_timelines: bool,
}

impl SkeletonDataInner {
    /// Parse a Spine 3.8 or Spine 4.1 skeleton from a `serde_json::Value` and a loaded `RuntimeAtlas`.
    pub fn from_json_value(
        atlas: Arc<RuntimeAtlas>,
        doc: Value,
        version: SpineRuntimeVersion,
    ) -> Result<Self> {
        let root = doc
            .as_object()
            .ok_or_else(|| anyhow!("Skeleton JSON root must be an object"))?;

        let skel_meta = root.get("skeleton").and_then(Value::as_object);
        let raw_version = skel_meta
            .and_then(|s| s.get("spine"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let nonessential = skel_meta
            .and_then(|s| s.get("_nonessential"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        // 1. Bones
        let mut bones = Vec::new();
        let mut bone_index = HashMap::new();
        if let Some(arr) = root.get("bones").and_then(Value::as_array) {
            bones.reserve(arr.len());
            for (idx, bval) in arr.iter().enumerate() {
                let obj = bval
                    .as_object()
                    .ok_or_else(|| anyhow!("Bone at index {idx} is not an object"))?;
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let parent = obj
                    .get("parent")
                    .and_then(Value::as_str)
                    .and_then(|pname| bone_index.get(pname).copied());
                let color = obj
                    .get("color")
                    .and_then(Value::as_str)
                    .map(parse_u32_hex)
                    .unwrap_or(0x9b9b_9bff);
                bone_index.insert(name.clone(), idx);
                bones.push(BoneData {
                    index: idx,
                    name,
                    parent,
                    length: f32_field(obj, "length", 0.0),
                    x: f32_field(obj, "x", 0.0),
                    y: f32_field(obj, "y", 0.0),
                    rotation: f32_field(obj, "rotation", 0.0),
                    scale_x: f32_field(obj, "scaleX", 1.0),
                    scale_y: f32_field(obj, "scaleY", 1.0),
                    shear_x: f32_field(obj, "shearX", 0.0),
                    shear_y: f32_field(obj, "shearY", 0.0),
                    transform_mode: obj
                        .get("transform")
                        .and_then(Value::as_str)
                        .map(TransformMode::parse)
                        .unwrap_or(TransformMode::Normal),
                    skin_required: bool_field(obj, "skin", false),
                    color,
                });
            }
        }

        // 2. Slots
        let mut slots = Vec::new();
        let mut slot_index = HashMap::new();
        if let Some(arr) = root.get("slots").and_then(Value::as_array) {
            slots.reserve(arr.len());
            for (idx, sval) in arr.iter().enumerate() {
                let obj = sval
                    .as_object()
                    .ok_or_else(|| anyhow!("Slot at index {idx} is not an object"))?;
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let bname = obj.get("bone").and_then(Value::as_str).unwrap_or("");
                let bidx = *bone_index
                    .get(bname)
                    .ok_or_else(|| anyhow!("Slot `{name}` references unknown bone `{bname}`"))?;
                let color = obj
                    .get("color")
                    .and_then(Value::as_str)
                    .map(Rgba::from_hex)
                    .unwrap_or(Rgba::WHITE);
                let dark_color = obj
                    .get("dark")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(parse_rgb_hex);
                let attachment_name = obj
                    .get("attachment")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let blend_mode = obj
                    .get("blend")
                    .and_then(Value::as_str)
                    .map(BlendMode::parse)
                    .unwrap_or(BlendMode::Normal);
                slot_index.insert(name.clone(), idx);
                slots.push(SlotData {
                    index: idx,
                    name,
                    bone_index: bidx,
                    color,
                    dark_color,
                    attachment_name,
                    blend_mode,
                });
            }
        }

        // 3. IK constraints
        let mut ik_constraints = Vec::new();
        let mut ik_index = HashMap::new();
        if let Some(arr) = root.get("ik").and_then(Value::as_array) {
            for (idx, val) in arr.iter().enumerate() {
                let Some(obj) = val.as_object() else {
                    continue;
                };
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let target_name = obj.get("target").and_then(Value::as_str).unwrap_or("");
                let Some(&target) = bone_index.get(target_name) else {
                    continue;
                };
                let cbones = obj
                    .get("bones")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().and_then(|bn| bone_index.get(bn).copied()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let bend_positive = bool_field(obj, "bendPositive", true);
                ik_index.insert(name.clone(), idx);
                ik_constraints.push(IkConstraintData {
                    index: idx,
                    name,
                    order: i32_field(obj, "order", 0),
                    skin_required: bool_field(obj, "skin", false),
                    bones: cbones,
                    target,
                    mix: f32_field(obj, "mix", 1.0),
                    softness: f32_field(obj, "softness", 0.0),
                    bend_direction: if bend_positive { 1 } else { -1 },
                    compress: bool_field(obj, "compress", false),
                    stretch: bool_field(obj, "stretch", false),
                    uniform: bool_field(obj, "uniform", false),
                });
            }
        }

        // 4. Transform constraints
        let mut transform_constraints = Vec::new();
        let mut transform_index = HashMap::new();
        if let Some(arr) = root.get("transform").and_then(Value::as_array) {
            for (idx, val) in arr.iter().enumerate() {
                let Some(obj) = val.as_object() else {
                    continue;
                };
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let target_name = obj.get("target").and_then(Value::as_str).unwrap_or("");
                let Some(&target) = bone_index.get(target_name) else {
                    continue;
                };
                let cbones = obj
                    .get("bones")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().and_then(|bn| bone_index.get(bn).copied()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();

                // Support both Spine 3.8 (rotateMix, translateMix, scaleMix, shearMix)
                // and Spine 4.1 (mixRotate, mixX, mixY, mixScaleX, mixScaleY, mixShearY).
                let mix_rotate = f32_opt(obj, "mixRotate")
                    .or_else(|| f32_opt(obj, "rotateMix"))
                    .unwrap_or(1.0);
                let mix_x = f32_opt(obj, "mixX")
                    .or_else(|| f32_opt(obj, "translateMix"))
                    .unwrap_or(1.0);
                let mix_y = f32_opt(obj, "mixY").unwrap_or(mix_x);
                let mix_scale_x = f32_opt(obj, "mixScaleX")
                    .or_else(|| f32_opt(obj, "scaleMix"))
                    .unwrap_or(1.0);
                let mix_scale_y = f32_opt(obj, "mixScaleY").unwrap_or(mix_scale_x);
                let mix_shear_y = f32_opt(obj, "mixShearY")
                    .or_else(|| f32_opt(obj, "shearMix"))
                    .unwrap_or(1.0);

                transform_index.insert(name.clone(), idx);
                transform_constraints.push(TransformConstraintData {
                    index: idx,
                    name,
                    order: i32_field(obj, "order", 0),
                    skin_required: bool_field(obj, "skin", false),
                    bones: cbones,
                    target,
                    local: bool_field(obj, "local", false),
                    relative: bool_field(obj, "relative", false),
                    offset_rotation: f32_field(obj, "rotation", 0.0),
                    offset_x: f32_field(obj, "x", 0.0),
                    offset_y: f32_field(obj, "y", 0.0),
                    offset_scale_x: f32_field(obj, "scaleX", 0.0),
                    offset_scale_y: f32_field(obj, "scaleY", 0.0),
                    offset_shear_y: f32_field(obj, "shearY", 0.0),
                    mix_rotate,
                    mix_x,
                    mix_y,
                    mix_scale_x,
                    mix_scale_y,
                    mix_shear_y,
                });
            }
        }

        // 5. Path constraints
        let mut path_constraints = Vec::new();
        let mut path_index = HashMap::new();
        if let Some(arr) = root.get("path").and_then(Value::as_array) {
            for (idx, val) in arr.iter().enumerate() {
                let Some(obj) = val.as_object() else {
                    continue;
                };
                let name = obj
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let target_slot_name = obj.get("target").and_then(Value::as_str).unwrap_or("");
                let Some(&target) = slot_index.get(target_slot_name) else {
                    continue;
                };
                let cbones = obj
                    .get("bones")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().and_then(|bn| bone_index.get(bn).copied()))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let position_mode = obj
                    .get("positionMode")
                    .and_then(Value::as_str)
                    .map(PositionMode::parse)
                    .unwrap_or(PositionMode::Percent);
                let spacing_mode = obj
                    .get("spacingMode")
                    .and_then(Value::as_str)
                    .map(SpacingMode::parse)
                    .unwrap_or(SpacingMode::Length);
                let rotate_mode = obj
                    .get("rotateMode")
                    .and_then(Value::as_str)
                    .map(RotateMode::parse)
                    .unwrap_or(RotateMode::Tangent);
                let mix_rotate = f32_opt(obj, "mixRotate")
                    .or_else(|| f32_opt(obj, "rotateMix"))
                    .unwrap_or(1.0);
                let mix_x = f32_opt(obj, "mixX")
                    .or_else(|| f32_opt(obj, "translateMix"))
                    .unwrap_or(1.0);
                let mix_y = f32_opt(obj, "mixY").unwrap_or(mix_x);

                path_index.insert(name.clone(), idx);
                path_constraints.push(PathConstraintData {
                    index: idx,
                    name,
                    order: i32_field(obj, "order", 0),
                    skin_required: bool_field(obj, "skin", false),
                    bones: cbones,
                    target,
                    position_mode,
                    spacing_mode,
                    rotate_mode,
                    offset_rotation: f32_field(obj, "rotation", 0.0),
                    position: f32_field(obj, "position", 0.0),
                    spacing: f32_field(obj, "spacing", 0.0),
                    mix_rotate,
                    mix_x,
                    mix_y,
                });
            }
        }

        // 6. Skins & Attachments
        let mut skins = Vec::new();
        let mut skin_index = HashMap::new();
        let mut default_skin_index = None;
        let mut next_att_id: usize = 1;
        let mut next_seq_id: usize = 1;
        let mut pending_linked: Vec<PendingLinkedMesh> = Vec::new();

        if let Some(skins_val) = root.get("skins") {
            match skins_val {
                Value::Array(arr) => {
                    for s_val in arr {
                        let Some(sobj) = s_val.as_object() else {
                            continue;
                        };
                        let sname = sobj
                            .get("name")
                            .and_then(Value::as_str)
                            .unwrap_or("default")
                            .to_owned();
                        let skin_idx = skins.len();
                        if sname == "default" {
                            default_skin_index = Some(skin_idx);
                        }
                        skin_index.insert(sname.clone(), skin_idx);

                        let sbones = parse_name_indices(sobj.get("bones"), &bone_index);
                        let sik = parse_name_indices(sobj.get("ik"), &ik_index);
                        let stransform =
                            parse_name_indices(sobj.get("transform"), &transform_index);
                        let spath = parse_name_indices(sobj.get("path"), &path_index);

                        let (attachments, slot_lookup) = parse_skin_attachments(
                            skin_idx,
                            sobj.get("attachments").and_then(Value::as_object),
                            &slot_index,
                            &atlas,
                            &mut next_att_id,
                            &mut next_seq_id,
                            &mut pending_linked,
                        );
                        skins.push(SkinData {
                            name: sname,
                            bones: sbones,
                            ik: sik,
                            transform: stransform,
                            path: spath,
                            attachments,
                            slot_lookup,
                        });
                    }
                }
                Value::Object(map) => {
                    // Legacy Spine 3.7/3.8 map format: { "default": { slot: { att: {...} } } }
                    for (sname, slot_map_val) in map {
                        let skin_idx = skins.len();
                        if sname == "default" {
                            default_skin_index = Some(skin_idx);
                        }
                        skin_index.insert(sname.clone(), skin_idx);
                        let (attachments, slot_lookup) = parse_skin_attachments(
                            skin_idx,
                            slot_map_val.as_object(),
                            &slot_index,
                            &atlas,
                            &mut next_att_id,
                            &mut next_seq_id,
                            &mut pending_linked,
                        );
                        skins.push(SkinData {
                            name: sname.clone(),
                            bones: Vec::new(),
                            ik: Vec::new(),
                            transform: Vec::new(),
                            path: Vec::new(),
                            attachments,
                            slot_lookup,
                        });
                    }
                }
                _ => {}
            }
        }

        // Second pass: resolve linked meshes against their parent meshes.
        for link in pending_linked {
            let parent_skin_idx = if link.parent_skin.is_empty() {
                default_skin_index
            } else {
                skin_index.get(&link.parent_skin).copied()
            };
            let parent_mesh = parent_skin_idx
                .and_then(|si| skins.get(si))
                .and_then(|skin| skin.find_attachment(link.slot_index, &link.parent_key))
                .and_then(|att| match att {
                    AttachmentData::Mesh(m) => Some(m.clone()),
                    _ => None,
                });
            if let Some(parent) = parent_mesh {
                if let Some(entry) = skins
                    .get_mut(link.skin_idx)
                    .and_then(|s| s.attachments.get_mut(link.attachment_idx))
                {
                    if let AttachmentData::Mesh(ref mut child) = entry.attachment {
                        child.region_uvs = parent.region_uvs.clone();
                        child.triangles = parent.triangles.clone();
                        child.vertices = parent.vertices.clone();
                        child.hull_length = parent.hull_length;
                        if link.inherit_timelines {
                            child.timeline_attachment_id = parent.timeline_attachment_id;
                        }
                        let reg = child.region_index.and_then(|ri| atlas.regions.get(ri));
                        child.uvs = compute_mesh_uvs(&child.region_uvs, reg, &atlas);
                    }
                }
            }
        }

        // 7. Events
        let mut events = Vec::new();
        let mut event_index = HashMap::new();
        if let Some(ev_map) = root.get("events").and_then(Value::as_object) {
            for (name, val) in ev_map {
                let obj = val.as_object();
                let idx = events.len();
                event_index.insert(name.clone(), idx);
                events.push(EventData {
                    name: name.clone(),
                    int_value: obj.map(|o| i32_field(o, "int", 0)).unwrap_or(0),
                    float_value: obj.map(|o| f32_field(o, "float", 0.0)).unwrap_or(0.0),
                    string_value: obj
                        .and_then(|o| o.get("string"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    audio_path: obj
                        .and_then(|o| o.get("audio"))
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned(),
                    volume: obj.map(|o| f32_field(o, "volume", 1.0)).unwrap_or(1.0),
                    balance: obj.map(|o| f32_field(o, "balance", 0.0)).unwrap_or(0.0),
                });
            }
        }

        // 8. Animations
        let mut animations = Vec::new();
        let mut animation_index = HashMap::new();
        if let Some(anims_map) = root.get("animations").and_then(Value::as_object) {
            for (anim_name, anim_val) in anims_map {
                let Some(aobj) = anim_val.as_object() else {
                    continue;
                };
                let timelines = parse_animation_timelines(
                    aobj,
                    version,
                    &bone_index,
                    &slot_index,
                    slots.len(),
                    &ik_index,
                    &transform_index,
                    &path_index,
                    &skins,
                    &skin_index,
                    &events,
                    &event_index,
                );
                let duration = timelines
                    .iter()
                    .map(Timeline::duration)
                    .fold(0.0f32, f32::max);
                let idx = animations.len();
                animation_index.insert(anim_name.clone(), idx);
                animations.push(AnimationData {
                    name: anim_name.clone(),
                    duration,
                    timelines,
                });
            }
        }

        Ok(Self {
            version,
            raw_version,
            nonessential,
            atlas,
            source_doc: doc,
            bones,
            bone_index,
            slots,
            slot_index,
            ik_constraints,
            ik_index,
            transform_constraints,
            transform_index,
            path_constraints,
            path_index,
            skins,
            skin_index,
            default_skin_index,
            events,
            event_index,
            animations,
            animation_index,
        })
    }

    /// Synchronize a single bone numeric property back into `source_doc["bones"]`.
    pub fn sync_bone_field_in_doc(&mut self, bone_idx: usize, field: &str, value: f32) {
        if let Some(arr) = self
            .source_doc
            .get_mut("bones")
            .and_then(Value::as_array_mut)
        {
            if let Some(obj) = arr.get_mut(bone_idx).and_then(Value::as_object_mut) {
                obj.insert(field.to_owned(), json!(value as f64));
            }
        }
    }

    /// Synchronize a slot's setup color back into `source_doc["slots"]`.
    pub fn sync_slot_color_in_doc(&mut self, slot_idx: usize, color: Rgba) {
        if let Some(arr) = self
            .source_doc
            .get_mut("slots")
            .and_then(Value::as_array_mut)
        {
            if let Some(obj) = arr.get_mut(slot_idx).and_then(Value::as_object_mut) {
                obj.insert("color".to_owned(), json!(color.to_hex()));
            }
        }
    }

    /// Synchronize a slot's setup attachment name back into `source_doc["slots"]`.
    pub fn sync_slot_attachment_in_doc(&mut self, slot_idx: usize, attachment: Option<&str>) {
        if let Some(arr) = self
            .source_doc
            .get_mut("slots")
            .and_then(Value::as_array_mut)
        {
            if let Some(obj) = arr.get_mut(slot_idx).and_then(Value::as_object_mut) {
                match attachment.filter(|s| !s.is_empty()) {
                    Some(name) => {
                        obj.insert("attachment".to_owned(), json!(name));
                    }
                    None => {
                        obj.remove("attachment");
                    }
                }
            }
        }
    }
}

// ── Parsing Helpers ───────────────────────────────────────────────────────────

fn f32_opt(obj: &Map<String, Value>, key: &str) -> Option<f32> {
    obj.get(key).and_then(Value::as_f64).map(|v| v as f32)
}

fn f32_field(obj: &Map<String, Value>, key: &str, default: f32) -> f32 {
    f32_opt(obj, key).unwrap_or(default)
}

fn i32_field(obj: &Map<String, Value>, key: &str, default: i32) -> i32 {
    obj.get(key)
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .unwrap_or(default)
}

fn bool_field(obj: &Map<String, Value>, key: &str, default: bool) -> bool {
    obj.get(key).and_then(Value::as_bool).unwrap_or(default)
}

fn parse_name_indices(val: Option<&Value>, lookup: &HashMap<String, usize>) -> Vec<usize> {
    val.and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().and_then(|n| lookup.get(n).copied()))
                .collect()
        })
        .unwrap_or_default()
}

fn parse_vertex_data(obj: &Map<String, Value>, expected_vc: Option<usize>) -> VertexData {
    let raw: Vec<f32> = obj
        .get("vertices")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .map(|v| v.as_f64().unwrap_or(0.0) as f32)
                .collect()
        })
        .unwrap_or_default();

    let world_len = expected_vc.map(|vc| vc * 2).unwrap_or(raw.len());
    if raw.len() == world_len {
        return VertexData {
            world_vertices_length: world_len,
            bones: Vec::new(),
            vertices: raw,
        };
    }

    let mut bones = Vec::new();
    let mut vertices = Vec::new();
    let mut i = 0usize;
    let mut vc_seen = 0usize;
    while i < raw.len() {
        let bone_count = raw[i].max(0.0) as usize;
        i += 1;
        bones.push(bone_count);
        for _ in 0..bone_count {
            if i + 3 >= raw.len() {
                break;
            }
            let bone_idx = raw[i].max(0.0) as usize;
            let vx = raw[i + 1];
            let vy = raw[i + 2];
            let weight = raw[i + 3];
            i += 4;
            bones.push(bone_idx);
            vertices.push(vx);
            vertices.push(vy);
            vertices.push(weight);
        }
        vc_seen += 1;
    }

    VertexData {
        world_vertices_length: expected_vc.map(|vc| vc * 2).unwrap_or(vc_seen * 2),
        bones,
        vertices,
    }
}

fn parse_sequence(
    obj: &Map<String, Value>,
    path: &str,
    atlas: &RuntimeAtlas,
    next_seq_id: &mut usize,
) -> Option<SequenceData> {
    let seq = obj.get("sequence")?.as_object()?;
    let count = i32_field(seq, "count", 0).max(0) as usize;
    let start = i32_field(seq, "start", 1);
    let digits = i32_field(seq, "digits", 0).max(0) as usize;
    let setup_index = i32_field(seq, "setup", 0);
    let mut region_indices = Vec::with_capacity(count);
    for i in 0..count {
        let num = start + i as i32;
        let frame_path = if digits > 0 {
            format!("{path}{num:0digits$}")
        } else {
            format!("{path}{num}")
        };
        let found = atlas
            .find_region(&frame_path)
            .and_then(|r| atlas.regions.iter().position(|x| std::ptr::eq(x, r)));
        region_indices.push(found);
    }
    let id = *next_seq_id;
    *next_seq_id += 1;
    Some(SequenceData {
        id,
        start,
        digits,
        setup_index,
        region_indices,
    })
}

fn find_region_idx(atlas: &RuntimeAtlas, name: &str) -> Option<usize> {
    let reg = atlas.find_region(name)?;
    atlas.regions.iter().position(|r| std::ptr::eq(r, reg))
}

#[allow(clippy::too_many_arguments)]
fn parse_skin_attachments(
    skin_idx: usize,
    attachments_obj: Option<&Map<String, Value>>,
    slot_index: &HashMap<String, usize>,
    atlas: &RuntimeAtlas,
    next_att_id: &mut usize,
    next_seq_id: &mut usize,
    pending_linked: &mut Vec<PendingLinkedMesh>,
) -> (Vec<SkinAttachment>, HashMap<usize, HashMap<String, usize>>) {
    let mut entries = Vec::new();
    let mut slot_lookup: HashMap<usize, HashMap<String, usize>> = HashMap::new();
    let Some(slots_map) = attachments_obj else {
        return (entries, slot_lookup);
    };

    for (slot_name, slot_atts_val) in slots_map {
        let Some(&si) = slot_index.get(slot_name) else {
            continue;
        };
        let Some(att_map) = slot_atts_val.as_object() else {
            continue;
        };
        for (att_key, att_val) in att_map {
            let Some(obj) = att_val.as_object() else {
                continue;
            };
            let actual_name = obj
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(att_key)
                .to_owned();
            let path = obj
                .get("path")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(&actual_name)
                .to_owned();
            let att_type = obj.get("type").and_then(Value::as_str).unwrap_or("region");
            let id = *next_att_id;
            *next_att_id += 1;

            let attachment = match att_type {
                "region" => {
                    let sequence = parse_sequence(obj, &path, atlas, next_seq_id);
                    let region_index = if let Some(ref seq) = sequence {
                        seq.region_indices
                            .get(seq.setup_index.max(0) as usize)
                            .copied()
                            .flatten()
                            .or_else(|| seq.region_indices.first().copied().flatten())
                    } else {
                        find_region_idx(atlas, &path)
                    };
                    let region = region_index.and_then(|ri| atlas.regions.get(ri));
                    let x = f32_field(obj, "x", 0.0);
                    let y = f32_field(obj, "y", 0.0);
                    let rotation = f32_field(obj, "rotation", 0.0);
                    let scale_x = f32_field(obj, "scaleX", 1.0);
                    let scale_y = f32_field(obj, "scaleY", 1.0);
                    let default_w = region.map(|r| r.original_width as f32).unwrap_or(32.0);
                    let default_h = region.map(|r| r.original_height as f32).unwrap_or(32.0);
                    let width = f32_field(obj, "width", default_w);
                    let height = f32_field(obj, "height", default_h);
                    let color = obj
                        .get("color")
                        .and_then(Value::as_str)
                        .map(Rgba::from_hex)
                        .unwrap_or(Rgba::WHITE);
                    let offset = compute_region_offsets(
                        x, y, rotation, scale_x, scale_y, width, height, region,
                    );
                    let uvs = compute_region_uvs(region);
                    AttachmentData::Region(RegionAttachmentData {
                        id,
                        name: actual_name,
                        path,
                        x,
                        y,
                        rotation,
                        scale_x,
                        scale_y,
                        width,
                        height,
                        color,
                        sequence,
                        region_index,
                        offset,
                        uvs,
                    })
                }
                "mesh" => {
                    let sequence = parse_sequence(obj, &path, atlas, next_seq_id);
                    let region_index = if let Some(ref seq) = sequence {
                        seq.region_indices
                            .get(seq.setup_index.max(0) as usize)
                            .copied()
                            .flatten()
                            .or_else(|| seq.region_indices.first().copied().flatten())
                    } else {
                        find_region_idx(atlas, &path)
                    };
                    let region = region_index.and_then(|ri| atlas.regions.get(ri));
                    let color = obj
                        .get("color")
                        .and_then(Value::as_str)
                        .map(Rgba::from_hex)
                        .unwrap_or(Rgba::WHITE);
                    let region_uvs: Vec<f32> = obj
                        .get("uvs")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect())
                        .unwrap_or_default();
                    let triangles: Vec<u16> = obj
                        .get("triangles")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().map(|v| v.as_u64().unwrap_or(0) as u16).collect())
                        .unwrap_or_default();
                    let expected_vc = Some(region_uvs.len() / 2);
                    let vertices = parse_vertex_data(obj, expected_vc);
                    let hull_length = i32_field(obj, "hull", 0).max(0) as usize * 2;
                    let uvs = compute_mesh_uvs(&region_uvs, region, atlas);
                    AttachmentData::Mesh(MeshAttachmentData {
                        id,
                        name: actual_name,
                        path,
                        color,
                        region_uvs,
                        uvs,
                        triangles,
                        vertices,
                        hull_length,
                        sequence,
                        region_index,
                        is_linked: false,
                        timeline_attachment_id: id,
                        width: f32_field(obj, "width", 0.0),
                        height: f32_field(obj, "height", 0.0),
                    })
                }
                "linkedmesh" => {
                    let sequence = parse_sequence(obj, &path, atlas, next_seq_id);
                    let region_index = if let Some(ref seq) = sequence {
                        seq.region_indices
                            .get(seq.setup_index.max(0) as usize)
                            .copied()
                            .flatten()
                            .or_else(|| seq.region_indices.first().copied().flatten())
                    } else {
                        find_region_idx(atlas, &path)
                    };
                    let color = obj
                        .get("color")
                        .and_then(Value::as_str)
                        .map(Rgba::from_hex)
                        .unwrap_or(Rgba::WHITE);
                    let parent_skin = obj
                        .get("skin")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let parent_key = obj
                        .get("parent")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let inherit_timelines = obj
                        .get("timelines")
                        .or_else(|| obj.get("deform"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    pending_linked.push(PendingLinkedMesh {
                        skin_idx,
                        attachment_idx: entries.len(),
                        slot_index: si,
                        parent_skin,
                        parent_key,
                        inherit_timelines,
                    });
                    AttachmentData::Mesh(MeshAttachmentData {
                        id,
                        name: actual_name,
                        path,
                        color,
                        region_uvs: Vec::new(),
                        uvs: Vec::new(),
                        triangles: Vec::new(),
                        vertices: VertexData {
                            world_vertices_length: 0,
                            bones: Vec::new(),
                            vertices: Vec::new(),
                        },
                        hull_length: 0,
                        sequence,
                        region_index,
                        is_linked: true,
                        timeline_attachment_id: id,
                        width: f32_field(obj, "width", 0.0),
                        height: f32_field(obj, "height", 0.0),
                    })
                }
                "boundingbox" => {
                    let vc = obj
                        .get("vertexCount")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize);
                    AttachmentData::BoundingBox(BoundingBoxAttachmentData {
                        id,
                        name: actual_name,
                        vertices: parse_vertex_data(obj, vc),
                    })
                }
                "path" => {
                    let vc = obj
                        .get("vertexCount")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize);
                    let lengths = obj
                        .get("lengths")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().map(|v| v.as_f64().unwrap_or(0.0) as f32).collect())
                        .unwrap_or_default();
                    AttachmentData::Path(PathAttachmentData {
                        id,
                        name: actual_name,
                        closed: bool_field(obj, "closed", false),
                        constant_speed: bool_field(obj, "constantSpeed", true),
                        vertices: parse_vertex_data(obj, vc),
                        lengths,
                    })
                }
                "point" => AttachmentData::Point(PointAttachmentData {
                    id,
                    name: actual_name,
                    x: f32_field(obj, "x", 0.0),
                    y: f32_field(obj, "y", 0.0),
                    rotation: f32_field(obj, "rotation", 0.0),
                }),
                "clipping" => {
                    let vc = obj
                        .get("vertexCount")
                        .and_then(Value::as_u64)
                        .map(|n| n as usize);
                    let end_slot = obj
                        .get("end")
                        .and_then(Value::as_str)
                        .and_then(|s| slot_index.get(s).copied());
                    AttachmentData::Clipping(ClippingAttachmentData {
                        id,
                        name: actual_name,
                        end_slot,
                        vertices: parse_vertex_data(obj, vc),
                    })
                }
                _ => continue,
            };

            let entry_idx = entries.len();
            slot_lookup
                .entry(si)
                .or_default()
                .insert(att_key.clone(), entry_idx);
            entries.push(SkinAttachment {
                slot_index: si,
                key: att_key.clone(),
                attachment,
            });
        }
    }

    (entries, slot_lookup)
}

fn parse_curve(obj: &Map<String, Value>, version: SpineRuntimeVersion, dims: usize) -> Curve {
    let Some(cval) = obj.get("curve") else {
        return Curve::Linear;
    };
    if let Some(s) = cval.as_str() {
        return if s.eq_ignore_ascii_case("stepped") {
            Curve::Stepped
        } else {
            Curve::Linear
        };
    }
    if let Some(arr) = cval.as_array() {
        if arr.len() >= 4 {
            match version {
                SpineRuntimeVersion::V38 => {
                    return Curve::Bezier38([
                        arr[0].as_f64().unwrap_or(0.0) as f32,
                        arr[1].as_f64().unwrap_or(0.0) as f32,
                        arr[2].as_f64().unwrap_or(1.0) as f32,
                        arr[3].as_f64().unwrap_or(1.0) as f32,
                    ]);
                }
                SpineRuntimeVersion::V41 => {
                    let mut handles = Vec::with_capacity(dims);
                    for d in 0..dims {
                        let base = if d * 4 + 3 < arr.len() { d * 4 } else { 0 };
                        handles.push([
                            arr[base].as_f64().unwrap_or(0.0) as f32,
                            arr[base + 1].as_f64().unwrap_or(0.0) as f32,
                            arr[base + 2].as_f64().unwrap_or(0.0) as f32,
                            arr[base + 3].as_f64().unwrap_or(0.0) as f32,
                        ]);
                    }
                    return Curve::Bezier41(handles);
                }
            }
        }
    }
    if let Some(cx1) = cval.as_f64() {
        // Spine 3.8 compact JSON bezier: curve: cx1, c2: cy1, c3: cx2, c4: cy2
        let cy1 = f32_field(obj, "c2", 0.0);
        let cx2 = f32_field(obj, "c3", 1.0);
        let cy2 = f32_field(obj, "c4", 1.0);
        return Curve::Bezier38([cx1 as f32, cy1, cx2, cy2]);
    }
    Curve::Linear
}

#[allow(clippy::too_many_arguments)]
fn parse_animation_timelines(
    aobj: &Map<String, Value>,
    version: SpineRuntimeVersion,
    bone_index: &HashMap<String, usize>,
    slot_index: &HashMap<String, usize>,
    slot_count: usize,
    ik_index: &HashMap<String, usize>,
    transform_index: &HashMap<String, usize>,
    path_index: &HashMap<String, usize>,
    skins: &[SkinData],
    skin_index: &HashMap<String, usize>,
    events: &[EventData],
    event_index: &HashMap<String, usize>,
) -> Vec<Timeline> {
    let mut timelines = Vec::new();

    // 1. Slot timelines
    if let Some(slots_map) = aobj.get("slots").and_then(Value::as_object) {
        for (sname, tl_val) in slots_map {
            let Some(&si) = slot_index.get(sname) else {
                continue;
            };
            let Some(tl_map) = tl_val.as_object() else {
                continue;
            };
            for (tl_name, frames_val) in tl_map {
                let Some(arr) = frames_val.as_array() else {
                    continue;
                };
                if arr.is_empty() {
                    continue;
                }
                match tl_name.as_str() {
                    "attachment" => {
                        let frames = arr
                            .iter()
                            .filter_map(|v| {
                                let o = v.as_object()?;
                                let t = f32_field(o, "time", 0.0);
                                let name = o
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .filter(|s| !s.is_empty())
                                    .map(str::to_owned);
                                Some((t, name))
                            })
                            .collect();
                        timelines.push(Timeline::Attachment {
                            slot_index: si,
                            frames,
                        });
                    }
                    "color" | "rgba" => {
                        let frames = arr
                            .iter()
                            .filter_map(|v| {
                                let o = v.as_object()?;
                                let c = o
                                    .get("color")
                                    .and_then(Value::as_str)
                                    .map(Rgba::from_hex)
                                    .unwrap_or(Rgba::WHITE);
                                Some(ColorFrame {
                                    time: f32_field(o, "time", 0.0),
                                    rgba: [c.r, c.g, c.b, c.a],
                                    curve: parse_curve(o, version, 4),
                                })
                            })
                            .collect();
                        timelines.push(Timeline::Rgba {
                            slot_index: si,
                            frames,
                        });
                    }
                    "rgb" => {
                        let frames = arr
                            .iter()
                            .filter_map(|v| {
                                let o = v.as_object()?;
                                let rgb = o
                                    .get("color")
                                    .and_then(Value::as_str)
                                    .map(parse_rgb_hex)
                                    .unwrap_or([1.0, 1.0, 1.0]);
                                Some(RgbFrame {
                                    time: f32_field(o, "time", 0.0),
                                    rgb,
                                    curve: parse_curve(o, version, 3),
                                })
                            })
                            .collect();
                        timelines.push(Timeline::Rgb {
                            slot_index: si,
                            frames,
                        });
                    }
                    "twoColor" | "rgba2" => {
                        let frames = arr
                            .iter()
                            .filter_map(|v| {
                                let o = v.as_object()?;
                                let l = o
                                    .get("light")
                                    .and_then(Value::as_str)
                                    .map(Rgba::from_hex)
                                    .unwrap_or(Rgba::WHITE);
                                let d = o
                                    .get("dark")
                                    .and_then(Value::as_str)
                                    .map(parse_rgb_hex)
                                    .unwrap_or([0.0, 0.0, 0.0]);
                                Some(TwoColorFrame {
                                    time: f32_field(o, "time", 0.0),
                                    light: [l.r, l.g, l.b, l.a],
                                    dark: d,
                                    curve: parse_curve(o, version, 7),
                                })
                            })
                            .collect();
                        timelines.push(Timeline::Rgba2 {
                            slot_index: si,
                            frames,
                        });
                    }
                    "rgb2" => {
                        let frames = arr
                            .iter()
                            .filter_map(|v| {
                                let o = v.as_object()?;
                                let l = o
                                    .get("light")
                                    .and_then(Value::as_str)
                                    .map(parse_rgb_hex)
                                    .unwrap_or([1.0, 1.0, 1.0]);
                                let d = o
                                    .get("dark")
                                    .and_then(Value::as_str)
                                    .map(parse_rgb_hex)
                                    .unwrap_or([0.0, 0.0, 0.0]);
                                Some(Rgb2Frame {
                                    time: f32_field(o, "time", 0.0),
                                    light: l,
                                    dark: d,
                                    curve: parse_curve(o, version, 6),
                                })
                            })
                            .collect();
                        timelines.push(Timeline::Rgb2 {
                            slot_index: si,
                            frames,
                        });
                    }
                    "alpha" => {
                        let frames = arr
                            .iter()
                            .filter_map(|v| {
                                let o = v.as_object()?;
                                Some(ScalarFrame {
                                    time: f32_field(o, "time", 0.0),
                                    value: f32_field(o, "value", 1.0),
                                    curve: parse_curve(o, version, 1),
                                })
                            })
                            .collect();
                        timelines.push(Timeline::Alpha {
                            slot_index: si,
                            frames,
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    // 2. Bone timelines
    if let Some(bones_map) = aobj.get("bones").and_then(Value::as_object) {
        for (bname, tl_val) in bones_map {
            let Some(&bi) = bone_index.get(bname) else {
                continue;
            };
            let Some(tl_map) = tl_val.as_object() else {
                continue;
            };
            for (tl_name, frames_val) in tl_map {
                let Some(arr) = frames_val.as_array() else {
                    continue;
                };
                if arr.is_empty() {
                    continue;
                }
                match tl_name.as_str() {
                    "rotate" => {
                        let frames = arr
                            .iter()
                            .filter_map(|v| {
                                let o = v.as_object()?;
                                let val = f32_opt(o, "value")
                                    .or_else(|| f32_opt(o, "angle"))
                                    .unwrap_or(0.0);
                                Some(ScalarFrame {
                                    time: f32_field(o, "time", 0.0),
                                    value: val,
                                    curve: parse_curve(o, version, 1),
                                })
                            })
                            .collect();
                        timelines.push(Timeline::Rotate {
                            bone_index: bi,
                            frames,
                        });
                    }
                    "translate" => {
                        let frames = parse_vec2_frames(arr, version, 0.0);
                        timelines.push(Timeline::Translate {
                            bone_index: bi,
                            frames,
                        });
                    }
                    "translatex" => {
                        let frames = parse_scalar_frames(arr, version, 0.0);
                        timelines.push(Timeline::TranslateX {
                            bone_index: bi,
                            frames,
                        });
                    }
                    "translatey" => {
                        let frames = parse_scalar_frames(arr, version, 0.0);
                        timelines.push(Timeline::TranslateY {
                            bone_index: bi,
                            frames,
                        });
                    }
                    "scale" => {
                        let frames = parse_vec2_frames(arr, version, 1.0);
                        timelines.push(Timeline::Scale {
                            bone_index: bi,
                            frames,
                        });
                    }
                    "scalex" => {
                        let frames = parse_scalar_frames(arr, version, 1.0);
                        timelines.push(Timeline::ScaleX {
                            bone_index: bi,
                            frames,
                        });
                    }
                    "scaley" => {
                        let frames = parse_scalar_frames(arr, version, 1.0);
                        timelines.push(Timeline::ScaleY {
                            bone_index: bi,
                            frames,
                        });
                    }
                    "shear" => {
                        let frames = parse_vec2_frames(arr, version, 0.0);
                        timelines.push(Timeline::Shear {
                            bone_index: bi,
                            frames,
                        });
                    }
                    "shearx" => {
                        let frames = parse_scalar_frames(arr, version, 0.0);
                        timelines.push(Timeline::ShearX {
                            bone_index: bi,
                            frames,
                        });
                    }
                    "sheary" => {
                        let frames = parse_scalar_frames(arr, version, 0.0);
                        timelines.push(Timeline::ShearY {
                            bone_index: bi,
                            frames,
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    // 3. IK timelines
    if let Some(ik_map) = aobj.get("ik").and_then(Value::as_object) {
        for (name, frames_val) in ik_map {
            let Some(&idx) = ik_index.get(name) else {
                continue;
            };
            let Some(arr) = frames_val.as_array() else {
                continue;
            };
            if arr.is_empty() {
                continue;
            }
            let frames = arr
                .iter()
                .filter_map(|v| {
                    let o = v.as_object()?;
                    Some(IkFrame {
                        time: f32_field(o, "time", 0.0),
                        mix: f32_field(o, "mix", 1.0),
                        softness: f32_field(o, "softness", 0.0),
                        bend_direction: if bool_field(o, "bendPositive", true) {
                            1
                        } else {
                            -1
                        },
                        compress: bool_field(o, "compress", false),
                        stretch: bool_field(o, "stretch", false),
                        curve: parse_curve(o, version, 2),
                    })
                })
                .collect();
            timelines.push(Timeline::Ik {
                ik_index: idx,
                frames,
            });
        }
    }

    // 4. Transform timelines
    if let Some(tc_map) = aobj.get("transform").and_then(Value::as_object) {
        for (name, frames_val) in tc_map {
            let Some(&idx) = transform_index.get(name) else {
                continue;
            };
            let Some(arr) = frames_val.as_array() else {
                continue;
            };
            if arr.is_empty() {
                continue;
            }
            let frames = arr
                .iter()
                .filter_map(|v| {
                    let o = v.as_object()?;
                    let mix_rotate = f32_opt(o, "mixRotate")
                        .or_else(|| f32_opt(o, "rotateMix"))
                        .unwrap_or(1.0);
                    let mix_x = f32_opt(o, "mixX")
                        .or_else(|| f32_opt(o, "translateMix"))
                        .unwrap_or(1.0);
                    let mix_y = f32_opt(o, "mixY").unwrap_or(mix_x);
                    let mix_scale_x = f32_opt(o, "mixScaleX")
                        .or_else(|| f32_opt(o, "scaleMix"))
                        .unwrap_or(1.0);
                    let mix_scale_y = f32_opt(o, "mixScaleY").unwrap_or(mix_scale_x);
                    let mix_shear_y = f32_opt(o, "mixShearY")
                        .or_else(|| f32_opt(o, "shearMix"))
                        .unwrap_or(1.0);
                    Some(TransformFrame {
                        time: f32_field(o, "time", 0.0),
                        mix_rotate,
                        mix_x,
                        mix_y,
                        mix_scale_x,
                        mix_scale_y,
                        mix_shear_y,
                        curve: parse_curve(o, version, 6),
                    })
                })
                .collect();
            timelines.push(Timeline::Transform {
                tc_index: idx,
                frames,
            });
        }
    }

    // 5. Path timelines
    if let Some(pc_map) = aobj.get("path").and_then(Value::as_object) {
        for (name, tl_val) in pc_map {
            let Some(&idx) = path_index.get(name) else {
                continue;
            };
            let Some(tl_map) = tl_val.as_object() else {
                continue;
            };
            for (tl_name, frames_val) in tl_map {
                let Some(arr) = frames_val.as_array() else {
                    continue;
                };
                if arr.is_empty() {
                    continue;
                }
                match tl_name.as_str() {
                    "position" => {
                        let frames = arr
                            .iter()
                            .filter_map(|v| {
                                let o = v.as_object()?;
                                let val = f32_opt(o, "value")
                                    .or_else(|| f32_opt(o, "position"))
                                    .unwrap_or(0.0);
                                Some(ScalarFrame {
                                    time: f32_field(o, "time", 0.0),
                                    value: val,
                                    curve: parse_curve(o, version, 1),
                                })
                            })
                            .collect();
                        timelines.push(Timeline::PathPosition {
                            pc_index: idx,
                            frames,
                        });
                    }
                    "spacing" => {
                        let frames = arr
                            .iter()
                            .filter_map(|v| {
                                let o = v.as_object()?;
                                let val = f32_opt(o, "value")
                                    .or_else(|| f32_opt(o, "spacing"))
                                    .unwrap_or(0.0);
                                Some(ScalarFrame {
                                    time: f32_field(o, "time", 0.0),
                                    value: val,
                                    curve: parse_curve(o, version, 1),
                                })
                            })
                            .collect();
                        timelines.push(Timeline::PathSpacing {
                            pc_index: idx,
                            frames,
                        });
                    }
                    "mix" => {
                        let frames = arr
                            .iter()
                            .filter_map(|v| {
                                let o = v.as_object()?;
                                let mix_rotate = f32_opt(o, "mixRotate")
                                    .or_else(|| f32_opt(o, "rotateMix"))
                                    .unwrap_or(1.0);
                                let mix_x = f32_opt(o, "mixX")
                                    .or_else(|| f32_opt(o, "translateMix"))
                                    .unwrap_or(1.0);
                                let mix_y = f32_opt(o, "mixY").unwrap_or(mix_x);
                                Some(PathMixFrame {
                                    time: f32_field(o, "time", 0.0),
                                    mix_rotate,
                                    mix_x,
                                    mix_y,
                                    curve: parse_curve(o, version, 3),
                                })
                            })
                            .collect();
                        timelines.push(Timeline::PathMix {
                            pc_index: idx,
                            frames,
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    // 6. Deform timelines (Spine 3.8: "deform", Spine 4.1: "attachments" -> skin -> slot -> att -> deform/sequence)
    if let Some(deform_map) = aobj.get("deform").and_then(Value::as_object) {
        for (sname, slots_val) in deform_map {
            let Some(&skin_idx) = skin_index.get(sname) else {
                continue;
            };
            let Some(slots_map) = slots_val.as_object() else {
                continue;
            };
            for (slot_name, atts_val) in slots_map {
                let Some(&si) = slot_index.get(slot_name) else {
                    continue;
                };
                let Some(atts_map) = atts_val.as_object() else {
                    continue;
                };
                for (att_key, frames_val) in atts_map {
                    let Some(arr) = frames_val.as_array() else {
                        continue;
                    };
                    if arr.is_empty() {
                        continue;
                    }
                    if let Some(att) = skins[skin_idx].find_attachment(si, att_key) {
                        if let Some(tl) = build_deform_timeline(si, att, arr, version) {
                            timelines.push(tl);
                        }
                    }
                }
            }
        }
    }

    if let Some(att_tls) = aobj.get("attachments").and_then(Value::as_object) {
        for (sname, slots_val) in att_tls {
            let Some(&skin_idx) = skin_index.get(sname) else {
                continue;
            };
            let Some(slots_map) = slots_val.as_object() else {
                continue;
            };
            for (slot_name, atts_val) in slots_map {
                let Some(&si) = slot_index.get(slot_name) else {
                    continue;
                };
                let Some(atts_map) = atts_val.as_object() else {
                    continue;
                };
                for (att_key, kind_val) in atts_map {
                    let Some(att) = skins[skin_idx].find_attachment(si, att_key) else {
                        continue;
                    };
                    let Some(kind_map) = kind_val.as_object() else {
                        continue;
                    };
                    if let Some(arr) = kind_map.get("deform").and_then(Value::as_array) {
                        if !arr.is_empty() {
                            if let Some(tl) = build_deform_timeline(si, att, arr, version) {
                                timelines.push(tl);
                            }
                        }
                    }
                    if let Some(arr) = kind_map.get("sequence").and_then(Value::as_array) {
                        if !arr.is_empty() {
                            let frames = arr
                                .iter()
                                .filter_map(|v| {
                                    let o = v.as_object()?;
                                    Some(SequenceFrame {
                                        time: f32_field(o, "time", 0.0),
                                        mode: o
                                            .get("mode")
                                            .and_then(Value::as_str)
                                            .map(SequenceMode::parse)
                                            .unwrap_or(SequenceMode::Hold),
                                        index: i32_field(o, "index", 0),
                                        delay: f32_field(o, "delay", 0.0),
                                    })
                                })
                                .collect();
                            timelines.push(Timeline::Sequence {
                                slot_index: si,
                                attachment_id: att.timeline_attachment_id(),
                                frames,
                            });
                        }
                    }
                }
            }
        }
    }

    // 7. DrawOrder timeline
    let draw_order_val = aobj.get("drawOrder").or_else(|| aobj.get("draworder"));
    if let Some(arr) = draw_order_val.and_then(Value::as_array) {
        if !arr.is_empty() {
            let mut frames = Vec::with_capacity(arr.len());
            for v in arr {
                let Some(o) = v.as_object() else {
                    continue;
                };
                let time = f32_field(o, "time", 0.0);
                let order = if let Some(offs) = o.get("offsets").and_then(Value::as_array) {
                    let mut draw_order = vec![usize::MAX; slot_count];
                    let mut unchanged = vec![0usize; slot_count];
                    let mut original_idx = 0usize;
                    let mut unchanged_idx = 0usize;
                    for ov in offs {
                        let Some(oo) = ov.as_object() else {
                            continue;
                        };
                        let Some(si) = oo
                            .get("slot")
                            .and_then(Value::as_str)
                            .and_then(|s| slot_index.get(s).copied())
                        else {
                            continue;
                        };
                        let offset = i32_field(oo, "offset", 0);
                        while original_idx < si {
                            unchanged[unchanged_idx] = original_idx;
                            unchanged_idx += 1;
                            original_idx += 1;
                        }
                        let dst = (original_idx as isize + offset as isize)
                            .clamp(0, slot_count.saturating_sub(1) as isize)
                            as usize;
                        draw_order[dst] = original_idx;
                        original_idx += 1;
                    }
                    while original_idx < slot_count {
                        unchanged[unchanged_idx] = original_idx;
                        unchanged_idx += 1;
                        original_idx += 1;
                    }
                    for i in (0..slot_count).rev() {
                        if draw_order[i] == usize::MAX && unchanged_idx > 0 {
                            unchanged_idx -= 1;
                            draw_order[i] = unchanged[unchanged_idx];
                        }
                    }
                    Some(draw_order)
                } else {
                    None
                };
                frames.push(DrawOrderFrame {
                    time,
                    draw_order: order,
                });
            }
            timelines.push(Timeline::DrawOrder { frames });
        }
    }

    // 8. Event timeline
    if let Some(arr) = aobj.get("events").and_then(Value::as_array) {
        if !arr.is_empty() {
            let mut frames = Vec::with_capacity(arr.len());
            for v in arr {
                let Some(o) = v.as_object() else {
                    continue;
                };
                let Some(&eidx) = o
                    .get("name")
                    .and_then(Value::as_str)
                    .and_then(|n| event_index.get(n))
                else {
                    continue;
                };
                let def = &events[eidx];
                frames.push(EventFrame {
                    time: f32_field(o, "time", 0.0),
                    event_index: eidx,
                    int_value: i32_field(o, "int", def.int_value),
                    float_value: f32_field(o, "float", def.float_value),
                    string_value: o
                        .get("string")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .unwrap_or_else(|| def.string_value.clone()),
                    volume: f32_field(o, "volume", def.volume),
                    balance: f32_field(o, "balance", def.balance),
                });
            }
            if !frames.is_empty() {
                timelines.push(Timeline::Event { frames });
            }
        }
    }

    timelines
}

fn build_deform_timeline(
    slot_index: usize,
    att: &AttachmentData,
    arr: &[Value],
    version: SpineRuntimeVersion,
) -> Option<Timeline> {
    let vd = att.vertex_data()?;
    let weighted = !vd.bones.is_empty();
    let vertex_count = vd.deform_length();
    if vertex_count == 0 {
        return None;
    }

    let mut frames = Vec::with_capacity(arr.len());
    for v in arr {
        let Some(o) = v.as_object() else {
            continue;
        };
        let time = f32_field(o, "time", 0.0);
        let curve = parse_curve(o, version, 1);
        let mut verts = if weighted {
            vec![0.0f32; vertex_count]
        } else {
            vd.vertices.clone()
        };
        if let Some(delta_arr) = o.get("vertices").and_then(Value::as_array) {
            let start = i32_field(o, "offset", 0).max(0) as usize;
            if weighted {
                for (i, dv) in delta_arr.iter().enumerate() {
                    if start + i < verts.len() {
                        verts[start + i] = dv.as_f64().unwrap_or(0.0) as f32;
                    }
                }
            } else {
                for (i, dv) in delta_arr.iter().enumerate() {
                    if start + i < verts.len() {
                        verts[start + i] += dv.as_f64().unwrap_or(0.0) as f32;
                    }
                }
            }
        }
        frames.push(DeformFrame {
            time,
            vertices: verts,
            curve,
        });
    }

    Some(Timeline::Deform {
        slot_index,
        attachment_id: att.timeline_attachment_id(),
        frames,
    })
}

fn parse_scalar_frames(
    arr: &[Value],
    version: SpineRuntimeVersion,
    default: f32,
) -> Vec<ScalarFrame> {
    arr.iter()
        .filter_map(|v| {
            let o = v.as_object()?;
            Some(ScalarFrame {
                time: f32_field(o, "time", 0.0),
                value: f32_field(o, "value", default),
                curve: parse_curve(o, version, 1),
            })
        })
        .collect()
}

fn parse_vec2_frames(arr: &[Value], version: SpineRuntimeVersion, default: f32) -> Vec<Vec2Frame> {
    arr.iter()
        .filter_map(|v| {
            let o = v.as_object()?;
            Some(Vec2Frame {
                time: f32_field(o, "time", 0.0),
                x: f32_field(o, "x", default),
                y: f32_field(o, "y", default),
                curve: parse_curve(o, version, 2),
            })
        })
        .collect()
}
