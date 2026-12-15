//! Pure Rust Spine skeletal pose evaluation, topological update cache,
//! and IK / Transform / Path constraint solvers.

use crate::runtime::data::{
    AttachmentData, PositionMode, Rgba, RotateMode, SkeletonDataInner, SpacingMode, TransformMode,
    VertexData,
};
use std::collections::HashMap;
use std::f32::consts::PI;

const RAD_TO_DEG: f32 = 180.0 / PI;
const DEG_TO_RAD: f32 = PI / 180.0;
const EPSILON: f32 = 1e-5;

#[derive(Debug, Clone)]
pub struct BoneState {
    pub x: f32,
    pub y: f32,
    pub rotation: f32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub shear_x: f32,
    pub shear_y: f32,
    pub ax: f32,
    pub ay: f32,
    pub arotation: f32,
    pub ascale_x: f32,
    pub ascale_y: f32,
    pub ashear_x: f32,
    pub ashear_y: f32,
    pub a: f32,
    pub b: f32,
    pub world_x: f32,
    pub c: f32,
    pub d: f32,
    pub world_y: f32,
    pub active: bool,
    pub sorted: bool,
}

impl BoneState {
    pub fn from_data(d: &crate::runtime::data::BoneData) -> Self {
        Self {
            x: d.x,
            y: d.y,
            rotation: d.rotation,
            scale_x: d.scale_x,
            scale_y: d.scale_y,
            shear_x: d.shear_x,
            shear_y: d.shear_y,
            ax: d.x,
            ay: d.y,
            arotation: d.rotation,
            ascale_x: d.scale_x,
            ascale_y: d.scale_y,
            ashear_x: d.shear_x,
            ashear_y: d.shear_y,
            a: 1.0,
            b: 0.0,
            world_x: 0.0,
            c: 0.0,
            d: 1.0,
            world_y: 0.0,
            active: !d.skin_required,
            sorted: false,
        }
    }

    pub fn set_to_setup_pose(&mut self, d: &crate::runtime::data::BoneData) {
        self.x = d.x;
        self.y = d.y;
        self.rotation = d.rotation;
        self.scale_x = d.scale_x;
        self.scale_y = d.scale_y;
        self.shear_x = d.shear_x;
        self.shear_y = d.shear_y;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_world_transform_with(
        &mut self,
        x: f32,
        y: f32,
        rotation: f32,
        scale_x: f32,
        scale_y: f32,
        shear_x: f32,
        shear_y: f32,
        parent: Option<(f32, f32, f32, f32, f32, f32)>,
        mode: TransformMode,
        skel_sx: f32,
        skel_sy: f32,
    ) {
        self.ax = x;
        self.ay = y;
        self.arotation = rotation;
        self.ascale_x = scale_x;
        self.ascale_y = scale_y;
        self.ashear_x = shear_x;
        self.ashear_y = shear_y;

        let Some((pa, pb, pwx, pc, pd, pwy)) = parent else {
            let rx = (rotation + shear_x) * DEG_TO_RAD;
            let ry = (rotation + 90.0 + shear_y) * DEG_TO_RAD;
            let sx = scale_x * skel_sx;
            let sy = scale_y * skel_sy;
            self.a = rx.cos() * sx;
            self.b = ry.cos() * sy;
            self.c = rx.sin() * sx;
            self.d = ry.sin() * sy;
            self.world_x = x * skel_sx;
            self.world_y = y * skel_sy;
            return;
        };

        self.world_x = x * pa + y * pb + pwx;
        self.world_y = x * pc + y * pd + pwy;

        match mode {
            TransformMode::Normal => {
                let rx = (rotation + shear_x) * DEG_TO_RAD;
                let ry = (rotation + 90.0 + shear_y) * DEG_TO_RAD;
                let la = rx.cos() * scale_x;
                let lb = ry.cos() * scale_y;
                let lc = rx.sin() * scale_x;
                let ld = ry.sin() * scale_y;
                self.a = pa * la + pb * lc;
                self.b = pa * lb + pb * ld;
                self.c = pc * la + pd * lc;
                self.d = pc * lb + pd * ld;
            }
            TransformMode::OnlyTranslation => {
                let rx = (rotation + shear_x) * DEG_TO_RAD;
                let ry = (rotation + 90.0 + shear_y) * DEG_TO_RAD;
                self.a = rx.cos() * scale_x * skel_sx;
                self.b = ry.cos() * scale_y * skel_sx;
                self.c = rx.sin() * scale_x * skel_sy;
                self.d = ry.sin() * scale_y * skel_sy;
            }
            TransformMode::NoRotationOrReflection => {
                let mut s = pa * pa + pc * pc;
                let prx;
                let (ea, eb, ec, ed);
                if s > 0.0001 {
                    s = (pa * pd - pb * pc).abs() / s;
                    let ppa = pa / skel_sx;
                    let ppc = pc / skel_sy;
                    ea = ppa;
                    ec = ppc;
                    eb = -ppc * s;
                    ed = ppa * s;
                    prx = ppc.atan2(ppa) * RAD_TO_DEG;
                } else {
                    ea = 0.0;
                    ec = 0.0;
                    eb = pb;
                    ed = pd;
                    prx = 90.0 - pd.atan2(pb) * RAD_TO_DEG;
                }
                let rx = (rotation - prx + shear_x) * DEG_TO_RAD;
                let ry = (rotation - prx + 90.0 + shear_y) * DEG_TO_RAD;
                let la = rx.cos() * scale_x;
                let lb = ry.cos() * scale_y;
                let lc = rx.sin() * scale_x;
                let ld = ry.sin() * scale_y;
                self.a = (ea * la + eb * lc) * skel_sx;
                self.b = (ea * lb + eb * ld) * skel_sx;
                self.c = (ec * la + ed * lc) * skel_sy;
                self.d = (ec * lb + ed * ld) * skel_sy;
            }
            TransformMode::NoScale | TransformMode::NoScaleOrReflection => {
                let rad = rotation * DEG_TO_RAD;
                let cos = rad.cos();
                let sin = rad.sin();
                let mut za = (pa * cos + pb * sin) / skel_sx;
                let mut zc = (pc * cos + pd * sin) / skel_sy;
                let mut s = (za * za + zc * zc).sqrt();
                if s > 0.00001 {
                    s = 1.0 / s;
                } else {
                    za = 1.0;
                    zc = 0.0;
                    s = 1.0;
                }
                za *= s;
                zc *= s;
                let r = PI * 0.5 + zc.atan2(za);
                let mut zb = r.cos();
                let mut zd = r.sin();
                let la = (shear_x * DEG_TO_RAD).cos() * scale_x;
                let lb = ((90.0 + shear_y) * DEG_TO_RAD).cos() * scale_y;
                let lc = (shear_x * DEG_TO_RAD).sin() * scale_x;
                let ld = ((90.0 + shear_y) * DEG_TO_RAD).sin() * scale_y;
                let flip = if mode == TransformMode::NoScaleOrReflection {
                    skel_sx * skel_sy < 0.0
                } else {
                    pa * pd - pb * pc < 0.0
                };
                if flip {
                    zb = -zb;
                    zd = -zd;
                }
                self.a = (za * la + zb * lc) * skel_sx;
                self.b = (za * lb + zb * ld) * skel_sx;
                self.c = (zc * la + zd * lc) * skel_sy;
                self.d = (zc * lb + zd * ld) * skel_sy;
            }
        }
    }

    pub fn update_applied_transform(&mut self, parent: Option<(f32, f32, f32, f32, f32, f32)>) {
        let Some((pa, pb, pwx, pc, pd, pwy)) = parent else {
            self.ax = self.world_x;
            self.ay = self.world_y;
            self.arotation = self.c.atan2(self.a) * RAD_TO_DEG;
            self.ascale_x = (self.a * self.a + self.c * self.c).sqrt();
            self.ascale_y = (self.b * self.b + self.d * self.d).sqrt();
            self.ashear_x = 0.0;
            self.ashear_y = (self.a * self.b + self.c * self.d)
                .atan2(self.a * self.d - self.b * self.c)
                * RAD_TO_DEG;
            return;
        };

        let det = pa * pd - pb * pc;
        if det.abs() <= 1e-12 {
            return;
        }
        let inv_det = 1.0 / det;
        let x = self.world_x - pwx;
        let y = self.world_y - pwy;
        self.ax = x * pd * inv_det - y * pb * inv_det;
        self.ay = y * pa * inv_det - x * pc * inv_det;
        let ra = inv_det * (pd * self.a - pb * self.c);
        let rb = inv_det * (pd * self.b - pb * self.d);
        let rc = inv_det * (pa * self.c - pc * self.a);
        let rd = inv_det * (pa * self.d - pc * self.b);
        self.ashear_x = 0.0;
        self.ascale_x = (ra * ra + rc * rc).sqrt();
        if self.ascale_x > 0.0001 {
            let rdet = ra * rd - rb * rc;
            self.ascale_y = rdet / self.ascale_x;
            self.ashear_y = (ra * rb + rc * rd).atan2(rdet) * RAD_TO_DEG;
            self.arotation = rc.atan2(ra) * RAD_TO_DEG;
        } else {
            self.ascale_x = 0.0;
            self.ascale_y = (rb * rb + rd * rd).sqrt();
            self.ashear_y = 0.0;
            self.arotation = 90.0 - rd.atan2(rb) * RAD_TO_DEG;
        }
    }

    pub fn mat(&self) -> (f32, f32, f32, f32, f32, f32) {
        (self.a, self.b, self.world_x, self.c, self.d, self.world_y)
    }
}

/// Reference to a specific attachment inside `SkeletonDataInner::skins[skin_idx].attachments[att_idx]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AttachmentRef {
    pub skin_idx: usize,
    pub att_idx: usize,
}

#[derive(Debug, Clone)]
pub struct SlotState {
    pub color: Rgba,
    pub dark_color: Option<[f32; 3]>,
    pub attachment: Option<AttachmentRef>,
    pub sequence_index: i32,
    pub deform: Vec<f32>,
}

impl SlotState {
    pub fn from_data(d: &crate::runtime::data::SlotData) -> Self {
        Self {
            color: d.color,
            dark_color: d.dark_color,
            attachment: None,
            sequence_index: -1,
            deform: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct IkConstraintState {
    pub mix: f32,
    pub softness: f32,
    pub bend_direction: i32,
    pub compress: bool,
    pub stretch: bool,
    pub uniform: bool,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct TransformConstraintState {
    pub mix_rotate: f32,
    pub mix_x: f32,
    pub mix_y: f32,
    pub mix_scale_x: f32,
    pub mix_scale_y: f32,
    pub mix_shear_y: f32,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct PathConstraintState {
    pub position: f32,
    pub spacing: f32,
    pub mix_rotate: f32,
    pub mix_x: f32,
    pub mix_y: f32,
    pub active: bool,
}

#[derive(Debug, Clone, Copy)]
enum UpdateItem {
    Bone(usize),
    Ik(usize),
    Transform(usize),
    Path(usize),
}

/// Runtime pose state for a single skeleton instance.
pub struct SkeletonPose {
    pub bones: Vec<BoneState>,
    pub slots: Vec<SlotState>,
    pub draw_order: Vec<usize>,
    pub ik_constraints: Vec<IkConstraintState>,
    pub transform_constraints: Vec<TransformConstraintState>,
    pub path_constraints: Vec<PathConstraintState>,
    pub active_skins: Vec<usize>,
    /// Flattened O(1) attachment lookup per slot across `default_skin` + `active_skins`
    /// (last-added active skin wins). Rebuilt only when active skins change.
    effective_attachments: Vec<HashMap<String, AttachmentRef>>,
    pub color: Rgba,
    pub scale_x: f32,
    pub scale_y: f32,
    pub x: f32,
    pub y: f32,
    update_cache: Vec<UpdateItem>,
}

impl SkeletonPose {
    pub fn new(data: &SkeletonDataInner) -> Self {
        let bones: Vec<BoneState> = data.bones.iter().map(BoneState::from_data).collect();
        let slots: Vec<SlotState> = data.slots.iter().map(SlotState::from_data).collect();
        let draw_order: Vec<usize> = (0..slots.len()).collect();
        let ik_constraints = data
            .ik_constraints
            .iter()
            .map(|c| IkConstraintState {
                mix: c.mix,
                softness: c.softness,
                bend_direction: c.bend_direction,
                compress: c.compress,
                stretch: c.stretch,
                uniform: c.uniform,
                active: !c.skin_required,
            })
            .collect();
        let transform_constraints = data
            .transform_constraints
            .iter()
            .map(|c| TransformConstraintState {
                mix_rotate: c.mix_rotate,
                mix_x: c.mix_x,
                mix_y: c.mix_y,
                mix_scale_x: c.mix_scale_x,
                mix_scale_y: c.mix_scale_y,
                mix_shear_y: c.mix_shear_y,
                active: !c.skin_required,
            })
            .collect();
        let path_constraints = data
            .path_constraints
            .iter()
            .map(|c| PathConstraintState {
                position: c.position,
                spacing: c.spacing,
                mix_rotate: c.mix_rotate,
                mix_x: c.mix_x,
                mix_y: c.mix_y,
                active: !c.skin_required,
            })
            .collect();

        let slot_count = slots.len();
        let mut pose = Self {
            bones,
            slots,
            draw_order,
            ik_constraints,
            transform_constraints,
            path_constraints,
            active_skins: Vec::new(),
            effective_attachments: vec![HashMap::new(); slot_count],
            color: Rgba::WHITE,
            scale_x: 1.0,
            scale_y: 1.0,
            x: 0.0,
            y: 0.0,
            update_cache: Vec::new(),
        };
        pose.rebuild_effective_attachments(data);
        pose.update_cache(data);
        pose.set_slots_to_setup_pose(data);
        pose.update_world_transform(data);
        pose
    }

    /// Rebuild the per-slot O(1) attachment lookup table for the active skin combination.
    fn rebuild_effective_attachments(&mut self, data: &SkeletonDataInner) {
        if self.effective_attachments.len() != data.slots.len() {
            self.effective_attachments
                .resize_with(data.slots.len(), HashMap::new);
        }
        for slot_map in &mut self.effective_attachments {
            slot_map.clear();
        }
        if let Some(def_idx) = data.default_skin_index {
            if !self.active_skins.contains(&def_idx) {
                if let Some(skin) = data.skins.get(def_idx) {
                    for (att_idx, entry) in skin.attachments.iter().enumerate() {
                        if let Some(slot_map) = self.effective_attachments.get_mut(entry.slot_index)
                        {
                            slot_map.insert(
                                entry.key.clone(),
                                AttachmentRef {
                                    skin_idx: def_idx,
                                    att_idx,
                                },
                            );
                        }
                    }
                }
            }
        }
        for &skin_idx in &self.active_skins {
            if let Some(skin) = data.skins.get(skin_idx) {
                for (att_idx, entry) in skin.attachments.iter().enumerate() {
                    if let Some(slot_map) = self.effective_attachments.get_mut(entry.slot_index) {
                        slot_map.insert(entry.key.clone(), AttachmentRef { skin_idx, att_idx });
                    }
                }
            }
        }
    }

    pub fn set_to_setup_pose(&mut self, data: &SkeletonDataInner) {
        self.set_bones_to_setup_pose(data);
        self.set_slots_to_setup_pose(data);
    }

    pub fn set_bones_to_setup_pose(&mut self, data: &SkeletonDataInner) {
        for (b, bd) in self.bones.iter_mut().zip(&data.bones) {
            b.set_to_setup_pose(bd);
        }
        for (c, cd) in self.ik_constraints.iter_mut().zip(&data.ik_constraints) {
            c.mix = cd.mix;
            c.softness = cd.softness;
            c.bend_direction = cd.bend_direction;
            c.compress = cd.compress;
            c.stretch = cd.stretch;
            c.uniform = cd.uniform;
        }
        for (c, cd) in self
            .transform_constraints
            .iter_mut()
            .zip(&data.transform_constraints)
        {
            c.mix_rotate = cd.mix_rotate;
            c.mix_x = cd.mix_x;
            c.mix_y = cd.mix_y;
            c.mix_scale_x = cd.mix_scale_x;
            c.mix_scale_y = cd.mix_scale_y;
            c.mix_shear_y = cd.mix_shear_y;
        }
        for (c, cd) in self.path_constraints.iter_mut().zip(&data.path_constraints) {
            c.position = cd.position;
            c.spacing = cd.spacing;
            c.mix_rotate = cd.mix_rotate;
            c.mix_x = cd.mix_x;
            c.mix_y = cd.mix_y;
        }
    }

    pub fn set_slots_to_setup_pose(&mut self, data: &SkeletonDataInner) {
        self.draw_order.clear();
        self.draw_order.extend(0..self.slots.len());
        for (idx, sd) in data.slots.iter().enumerate() {
            let att = sd
                .attachment_name
                .as_deref()
                .and_then(|name| self.get_attachment(data, idx, name));
            let slot = &mut self.slots[idx];
            slot.color = sd.color;
            slot.dark_color = sd.dark_color;
            slot.attachment = att;
            slot.sequence_index = -1;
            slot.deform.clear();
        }
    }

    /// Resolve an attachment placeholder key in O(1) using the cached effective skin map.
    pub fn get_attachment(
        &self,
        _data: &SkeletonDataInner,
        slot_index: usize,
        key: &str,
    ) -> Option<AttachmentRef> {
        self.effective_attachments
            .get(slot_index)
            .and_then(|slot_map| slot_map.get(key).copied())
    }

    pub fn resolve_attachment(
        data: &SkeletonDataInner,
        aref: AttachmentRef,
    ) -> Option<&AttachmentData> {
        data.skins
            .get(aref.skin_idx)
            .and_then(|s| s.attachments.get(aref.att_idx))
            .map(|e| &e.attachment)
    }

    /// Resolve the placeholder key name for a currently attached attachment in O(1).
    pub fn resolve_placeholder_name<'a>(
        &self,
        data: &'a SkeletonDataInner,
        _slot_index: usize,
        aref: AttachmentRef,
    ) -> &'a str {
        data.skins
            .get(aref.skin_idx)
            .and_then(|s| s.attachments.get(aref.att_idx))
            .map(|e| e.key.as_str())
            .unwrap_or("")
    }

    /// Set active skins (matching `spine_skeleton_set_skins` semantics).
    pub fn set_skins(&mut self, data: &SkeletonDataInner, skin_names: &[&str]) {
        self.active_skins.clear();
        if skin_names.is_empty() {
            if let Some(def) = data.default_skin_index {
                self.active_skins.push(def);
            }
        } else if skin_names.len() == 1 {
            if let Some(&idx) = data.skin_index.get(skin_names[0]) {
                self.active_skins.push(idx);
            } else if let Some(def) = data.default_skin_index {
                self.active_skins.push(def);
            }
        } else {
            if let Some(def) = data.default_skin_index {
                self.active_skins.push(def);
            }
            for &name in skin_names {
                if let Some(&idx) = data.skin_index.get(name) {
                    if !self.active_skins.contains(&idx) {
                        self.active_skins.push(idx);
                    }
                }
            }
        }
        self.rebuild_effective_attachments(data);
        self.update_cache(data);
        self.set_slots_to_setup_pose(data);
        self.update_world_transform(data);
    }

    /// Rebuild topological update cache (bones interleaved with IK/Transform/Path constraints).
    pub fn update_cache(&mut self, data: &SkeletonDataInner) {
        self.update_cache.clear();
        for (i, b) in self.bones.iter_mut().enumerate() {
            b.sorted = data.bones[i].skin_required;
            b.active = !b.sorted;
        }
        for &si in &self.active_skins {
            if let Some(skin) = data.skins.get(si) {
                for &bi in &skin.bones {
                    let mut cur = Some(bi);
                    while let Some(idx) = cur {
                        self.bones[idx].sorted = false;
                        self.bones[idx].active = true;
                        cur = data.bones[idx].parent;
                    }
                }
            }
        }

        // Build children adjacency for `sort_reset`.
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); data.bones.len()];
        for b in &data.bones {
            if let Some(p) = b.parent {
                children[p].push(b.index);
            }
        }

        // Gather all constraints sorted by `order` ascending (IK, Transform, Path).
        #[derive(Clone, Copy)]
        enum CRef {
            Ik(usize, i32),
            Transform(usize, i32),
            Path(usize, i32),
        }
        impl CRef {
            fn order(self) -> i32 {
                match self {
                    Self::Ik(_, o) | Self::Transform(_, o) | Self::Path(_, o) => o,
                }
            }
        }
        let mut ordered: Vec<CRef> = Vec::with_capacity(
            data.ik_constraints.len()
                + data.transform_constraints.len()
                + data.path_constraints.len(),
        );
        for (i, c) in data.ik_constraints.iter().enumerate() {
            ordered.push(CRef::Ik(i, c.order));
        }
        for (i, c) in data.transform_constraints.iter().enumerate() {
            ordered.push(CRef::Transform(i, c.order));
        }
        for (i, c) in data.path_constraints.iter().enumerate() {
            ordered.push(CRef::Path(i, c.order));
        }
        ordered.sort_by_key(|c| c.order());

        // Determine active skin constraints in O(active_skins + constraints) via flat flags.
        for (i, c) in data.ik_constraints.iter().enumerate() {
            self.ik_constraints[i].active = !c.skin_required;
        }
        for (i, c) in data.transform_constraints.iter().enumerate() {
            self.transform_constraints[i].active = !c.skin_required;
        }
        for (i, c) in data.path_constraints.iter().enumerate() {
            self.path_constraints[i].active = !c.skin_required;
        }
        for &si in &self.active_skins {
            if let Some(skin) = data.skins.get(si) {
                for &idx in &skin.ik {
                    if let Some(c) = self.ik_constraints.get_mut(idx) {
                        c.active = true;
                    }
                }
                for &idx in &skin.transform {
                    if let Some(c) = self.transform_constraints.get_mut(idx) {
                        c.active = true;
                    }
                }
                for &idx in &skin.path {
                    if let Some(c) = self.path_constraints.get_mut(idx) {
                        c.active = true;
                    }
                }
            }
        }

        for item in ordered {
            match item {
                CRef::Ik(idx, _) => {
                    let cd = &data.ik_constraints[idx];
                    let active = self.ik_constraints[idx].active
                        && self.bones[cd.target].active
                        && cd.bones.iter().all(|&b| self.bones[b].active);
                    self.ik_constraints[idx].active = active;
                    if !active || cd.bones.is_empty() {
                        continue;
                    }
                    self.sort_bone(data, cd.target);
                    let parent = cd.bones[0];
                    self.sort_bone(data, parent);
                    if cd.bones.len() > 1 {
                        self.sort_bone(data, cd.bones[cd.bones.len() - 1]);
                    }
                    self.update_cache.push(UpdateItem::Ik(idx));
                    self.sort_reset(&children, parent);
                    self.bones[cd.bones[cd.bones.len() - 1]].sorted = true;
                }
                CRef::Transform(idx, _) => {
                    let cd = &data.transform_constraints[idx];
                    let active = self.transform_constraints[idx].active
                        && self.bones[cd.target].active
                        && cd.bones.iter().all(|&b| self.bones[b].active);
                    self.transform_constraints[idx].active = active;
                    if !active || cd.bones.is_empty() {
                        continue;
                    }
                    self.sort_bone(data, cd.target);
                    if cd.local {
                        for &b in &cd.bones {
                            if let Some(p) = data.bones[b].parent {
                                self.sort_bone(data, p);
                            }
                            if !self.bones[b].sorted {
                                self.update_cache.push(UpdateItem::Bone(b));
                                self.bones[b].sorted = true;
                            }
                        }
                    } else {
                        for &b in &cd.bones {
                            self.sort_bone(data, b);
                        }
                    }
                    self.update_cache.push(UpdateItem::Transform(idx));
                    for &b in &cd.bones {
                        self.sort_reset(&children, b);
                    }
                    for &b in &cd.bones {
                        self.bones[b].sorted = true;
                    }
                }
                CRef::Path(idx, _) => {
                    let cd = &data.path_constraints[idx];
                    let slot_bone = data.slots[cd.target].bone_index;
                    let active = self.path_constraints[idx].active
                        && self.bones[slot_bone].active
                        && cd.bones.iter().all(|&b| self.bones[b].active);
                    self.path_constraints[idx].active = active;
                    if !active || cd.bones.is_empty() {
                        continue;
                    }
                    self.sort_bone(data, slot_bone);
                    // Sort bones referenced by path attachments in this slot.
                    for skin in &data.skins {
                        for entry in &skin.attachments {
                            if entry.slot_index == cd.target {
                                if let AttachmentData::Path(ref p) = entry.attachment {
                                    self.sort_path_attachment_bones(data, &p.vertices);
                                }
                            }
                        }
                    }
                    for &b in &cd.bones {
                        self.sort_bone(data, b);
                    }
                    self.update_cache.push(UpdateItem::Path(idx));
                    for &b in &cd.bones {
                        self.sort_reset(&children, b);
                    }
                    for &b in &cd.bones {
                        self.bones[b].sorted = true;
                    }
                }
            }
        }

        for i in 0..data.bones.len() {
            self.sort_bone(data, i);
        }
    }

    fn sort_bone(&mut self, data: &SkeletonDataInner, bone_idx: usize) {
        if self.bones[bone_idx].sorted {
            return;
        }
        if let Some(p) = data.bones[bone_idx].parent {
            self.sort_bone(data, p);
        }
        self.bones[bone_idx].sorted = true;
        self.update_cache.push(UpdateItem::Bone(bone_idx));
    }

    fn sort_reset(&mut self, children: &[Vec<usize>], bone_idx: usize) {
        for &c in &children[bone_idx] {
            if self.bones[c].active {
                if self.bones[c].sorted {
                    self.sort_reset(children, c);
                }
                self.bones[c].sorted = false;
            }
        }
    }

    fn sort_path_attachment_bones(&mut self, data: &SkeletonDataInner, vd: &VertexData) {
        let mut i = 0usize;
        while i < vd.bones.len() {
            let count = vd.bones[i];
            i += 1;
            for _ in 0..count {
                if i < vd.bones.len() {
                    let bi = vd.bones[i];
                    if bi < self.bones.len() {
                        self.sort_bone(data, bi);
                    }
                }
                i += 1;
            }
        }
    }

    /// Evaluate the entire skeleton world transform hierarchy and all active constraints.
    pub fn update_world_transform(&mut self, data: &SkeletonDataInner) {
        for i in 0..self.bones.len() {
            let b = &mut self.bones[i];
            b.ax = b.x;
            b.ay = b.y;
            b.arotation = b.rotation;
            b.ascale_x = b.scale_x;
            b.ascale_y = b.scale_y;
            b.ashear_x = b.shear_x;
            b.ashear_y = b.shear_y;
        }

        for idx in 0..self.update_cache.len() {
            match self.update_cache[idx] {
                UpdateItem::Bone(idx) => self.update_bone_world(data, idx),
                UpdateItem::Ik(idx) => self.apply_ik_constraint(data, idx),
                UpdateItem::Transform(idx) => self.apply_transform_constraint(data, idx),
                UpdateItem::Path(idx) => self.apply_path_constraint(data, idx),
            }
        }
    }

    fn update_bone_world(&mut self, data: &SkeletonDataInner, idx: usize) {
        let bd = &data.bones[idx];
        let parent_mat = bd.parent.map(|p| self.bones[p].mat());
        let b = &self.bones[idx];
        let (x, y, rot, sx, sy, shx, shy) = (
            b.x, b.y, b.rotation, b.scale_x, b.scale_y, b.shear_x, b.shear_y,
        );
        self.bones[idx].update_world_transform_with(
            x,
            y,
            rot,
            sx,
            sy,
            shx,
            shy,
            parent_mat,
            bd.transform_mode,
            self.scale_x,
            self.scale_y,
        );
    }

    // ── IK Constraint Solver ──────────────────────────────────────────────────

    fn apply_ik_constraint(&mut self, data: &SkeletonDataInner, idx: usize) {
        let st = &self.ik_constraints[idx];
        if !st.active || st.mix == 0.0 {
            return;
        }
        let cd = &data.ik_constraints[idx];
        let mix = st.mix;
        let softness = st.softness;
        let bend_dir = st.bend_direction;
        let compress = st.compress;
        let stretch = st.stretch;
        let uniform = st.uniform;
        let tx = self.bones[cd.target].world_x;
        let ty = self.bones[cd.target].world_y;

        match cd.bones.len() {
            1 => {
                self.apply_ik_1(data, cd.bones[0], tx, ty, compress, stretch, uniform, mix);
            }
            2 => {
                self.apply_ik_2(
                    data,
                    cd.bones[0],
                    cd.bones[1],
                    tx,
                    ty,
                    bend_dir,
                    stretch,
                    uniform,
                    softness,
                    mix,
                );
            }
            _ => {}
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_ik_1(
        &mut self,
        data: &SkeletonDataInner,
        bone_idx: usize,
        target_x: f32,
        target_y: f32,
        compress: bool,
        stretch: bool,
        uniform: bool,
        alpha: f32,
    ) {
        let bd = &data.bones[bone_idx];
        let parent_mat = bd.parent.map(|p| self.bones[p].mat());
        let (pa, pb, pwx, pc, pd, pwy) = parent_mat.unwrap_or((1.0, 0.0, 0.0, 0.0, 1.0, 0.0));
        let bone = &self.bones[bone_idx];
        let mut rotation_ik = -bone.ashear_x - bone.arotation;
        let (tx, ty) = match bd.transform_mode {
            TransformMode::OnlyTranslation => (
                (target_x - bone.world_x) * self.scale_x.signum(),
                (target_y - bone.world_y) * self.scale_y.signum(),
            ),
            TransformMode::NoRotationOrReflection => {
                let s = (pa * pd - pb * pc).abs() / (pa * pa + pc * pc).max(1e-12);
                let sa = pa / self.scale_x;
                let sc = pc / self.scale_y;
                let sb = -sc * s;
                let sd = sa * s;
                let det = sa * sd - sb * sc;
                if det.abs() <= 1e-12 {
                    (0.0, 0.0)
                } else {
                    let dx = (target_x - pwx) / self.scale_x;
                    let dy = (target_y - pwy) / self.scale_y;
                    (
                        (dx * sd - dy * sb) / det - bone.ax,
                        (dy * sa - dx * sc) / det - bone.ay,
                    )
                }
            }
            _ => {
                let det = pa * pd - pb * pc;
                if det.abs() <= 1e-12 {
                    (0.0, 0.0)
                } else {
                    let dx = target_x - pwx;
                    let dy = target_y - pwy;
                    (
                        (dx * pd - dy * pb) / det - bone.ax,
                        (dy * pa - dx * pc) / det - bone.ay,
                    )
                }
            }
        };

        rotation_ik += ty.atan2(tx) * RAD_TO_DEG;
        if bone.ascale_x < 0.0 {
            rotation_ik += 180.0;
        }
        rotation_ik = wrap_angle_deg(rotation_ik);

        let mut sx = bone.ascale_x;
        let mut sy = bone.ascale_y;
        if compress || stretch {
            let b_len = bd.length * sx;
            if b_len > EPSILON {
                let (wx, wy) = (target_x - bone.world_x, target_y - bone.world_y);
                let dd = wx * wx + wy * wy;
                let parent_sx = (bone.a * bone.a + bone.c * bone.c).sqrt();
                let reach = bd.length * parent_sx;
                if reach > EPSILON {
                    let dist = dd.sqrt();
                    if (compress && dist < reach) || (stretch && dist > reach) {
                        let s = (dist / reach - 1.0) * alpha + 1.0;
                        sx *= s;
                        if uniform {
                            sy *= s;
                        }
                    }
                }
            }
        }

        let ax = bone.ax;
        let ay = bone.ay;
        let arot = bone.arotation + rotation_ik * alpha;
        let ashx = bone.ashear_x;
        let ashy = bone.ashear_y;
        self.bones[bone_idx].update_world_transform_with(
            ax,
            ay,
            arot,
            sx,
            sy,
            ashx,
            ashy,
            parent_mat,
            bd.transform_mode,
            self.scale_x,
            self.scale_y,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_ik_2(
        &mut self,
        data: &SkeletonDataInner,
        parent_idx: usize,
        child_idx: usize,
        target_x: f32,
        target_y: f32,
        bend_dir: i32,
        stretch: bool,
        uniform: bool,
        softness: f32,
        alpha: f32,
    ) {
        let p_data = &data.bones[parent_idx];
        let c_data = &data.bones[child_idx];
        let p_bone = self.bones[parent_idx].clone();
        let c_bone = self.bones[child_idx].clone();

        let px = p_bone.ax;
        let py = p_bone.ay;
        let mut psx = p_bone.ascale_x;
        let mut psy = p_bone.ascale_y;
        let mut csx = c_bone.ascale_x;
        let os1;
        let mut s2;
        if psx < 0.0 {
            psx = -psx;
            os1 = 180.0;
            s2 = -1;
        } else {
            os1 = 0.0;
            s2 = 1;
        }
        if psy < 0.0 {
            psy = -psy;
            s2 = -s2;
        }
        let os2;
        if csx < 0.0 {
            csx = -csx;
            os2 = 180.0;
        } else {
            os2 = 0.0;
        }

        let cx = c_bone.ax;
        let cy;
        let cwx;
        let cwy;
        let a = p_bone.a;
        let b = p_bone.b;
        let c = p_bone.c;
        let d = p_bone.d;
        let u = (psx - psy).abs() <= 0.0001;
        if !u || stretch {
            cy = 0.0;
            cwx = a * cx + p_bone.world_x;
            cwy = c * cx + p_bone.world_y;
        } else {
            cy = c_bone.ay;
            cwx = a * cx + b * cy + p_bone.world_x;
            cwy = c * cx + d * cy + p_bone.world_y;
        }

        let pp_mat = p_data.parent.map(|pp| self.bones[pp].mat());
        let (pa, pb, pwx, pc, pd, pwy) = pp_mat.unwrap_or((1.0, 0.0, 0.0, 0.0, 1.0, 0.0));
        let det = pa * pd - pb * pc;
        let (tx, ty, dx, dy);
        if det.abs() <= 1e-12 {
            tx = 0.0;
            ty = 0.0;
            dx = 0.0;
            dy = 0.0;
        } else {
            let id = 1.0 / det;
            let x = target_x - pwx;
            let y = target_y - pwy;
            tx = (x * pd - y * pb) * id - px;
            ty = (y * pa - x * pc) * id - py;
            let x2 = cwx - pwx;
            let y2 = cwy - pwy;
            dx = (x2 * pd - y2 * pb) * id - px;
            dy = (y2 * pa - x2 * pc) * id - py;
        }

        let l1 = (dx * dx + dy * dy).sqrt();
        let mut l2 = c_data.length * csx;
        let mut a1;
        let mut a2;

        if l1 < 0.0001 {
            self.apply_ik_1(
                data, parent_idx, target_x, target_y, false, stretch, false, alpha,
            );
            let p_new = self.bones[parent_idx].mat();
            self.bones[child_idx].update_world_transform_with(
                cx,
                cy,
                0.0,
                c_bone.ascale_x,
                c_bone.ascale_y,
                c_bone.ashear_x,
                c_bone.ashear_y,
                Some(p_new),
                c_data.transform_mode,
                self.scale_x,
                self.scale_y,
            );
            return;
        }

        let mut tx = tx;
        let mut ty = ty;
        let mut softness = softness;
        if softness != 0.0 {
            softness *= psx * (csx + 1.0) * 0.5;
            let td = (tx * tx + ty * ty).sqrt();
            let sd = td - l1 - l2 * psx + softness;
            if sd > 0.0 {
                let mut p = (sd / (softness * 2.0)).min(1.0) - 1.0;
                p = (sd - softness * (1.0 - p * p)) / td.max(1e-6);
                tx -= p * tx;
                ty -= p * ty;
            }
        }

        let mut solved_non_uniform = false;
        if u {
            l2 *= psx;
            let mut cos = (tx * tx + ty * ty - l1 * l1 - l2 * l2) / (2.0 * l1 * l2).max(1e-12);
            if cos < -1.0 {
                cos = -1.0;
                a2 = PI * bend_dir as f32;
            } else if cos > 1.0 {
                cos = 1.0;
                a2 = 0.0;
                if stretch {
                    let s = ((tx * tx + ty * ty).sqrt() / (l1 + l2).max(1e-6) - 1.0) * alpha + 1.0;
                    psx *= s;
                    if uniform {
                        psy *= s;
                    }
                }
            } else {
                a2 = cos.acos() * bend_dir as f32;
            }
            a1 = ty.atan2(tx) - (l2 * a2.sin()).atan2(l1 + l2 * cos);
            solved_non_uniform = true;
        } else {
            a1 = 0.0;
            a2 = 0.0;
        }

        if !solved_non_uniform {
            let ea = psx * l2;
            let eb = psy * l2;
            let aa = ea * ea;
            let bb = eb * eb;
            let dd = tx * tx + ty * ty;
            let ta = ty.atan2(tx);
            let mut c0 = bb * l1 * l1 + aa * dd - aa * bb;
            let c1 = -2.0 * bb * l1;
            let c2 = bb - aa;
            let disc = c1 * c1 - 4.0 * c2 * c0;
            let mut found = false;
            if disc >= 0.0 && c2.abs() > 1e-12 {
                let mut q = disc.sqrt();
                if c1 < 0.0 {
                    q = -q;
                }
                q = -(c1 + q) * 0.5;
                let r0 = q / c2;
                let r1 = if q.abs() > 1e-12 { c0 / q } else { r0 };
                let r = if r0.abs() < r1.abs() { r0 } else { r1 };
                if r * r <= dd {
                    let y = (dd - r * r).max(0.0).sqrt() * bend_dir as f32;
                    a1 = ta - y.atan2(r);
                    a2 = (y / psy).atan2((r - l1) / psx);
                    found = true;
                }
            }
            if !found {
                let mut min_angle = PI;
                let mut min_x = l1 - ea;
                let mut min_dist = min_x * min_x;
                let mut min_y = 0.0;
                let mut max_angle = 0.0;
                let mut max_x = l1 + ea;
                let mut max_dist = max_x * max_x;
                let mut max_y = 0.0;
                c0 = -ea * l1 / (aa - bb);
                if (-1.0..=1.0).contains(&c0) {
                    let angle = c0.acos();
                    let x = ea * angle.cos() + l1;
                    let y = eb * angle.sin();
                    let d2 = x * x + y * y;
                    if d2 < min_dist {
                        min_angle = angle;
                        min_dist = d2;
                        min_x = x;
                        min_y = y;
                    }
                    if d2 > max_dist {
                        max_angle = angle;
                        max_dist = d2;
                        max_x = x;
                        max_y = y;
                    }
                }
                if dd <= (min_dist + max_dist) * 0.5 {
                    a1 = ta - (min_y * bend_dir as f32).atan2(min_x);
                    a2 = min_angle * bend_dir as f32;
                } else {
                    a1 = ta - (max_y * bend_dir as f32).atan2(max_x);
                    a2 = max_angle * bend_dir as f32;
                }
            }
        }

        let os = cy.atan2(cx) * s2 as f32;
        let mut r1 = (a1 - os) * RAD_TO_DEG + os1 - p_bone.arotation;
        r1 = wrap_angle_deg(r1);
        let final_p_rot = p_bone.arotation + r1 * alpha;
        let final_psx = if p_bone.ascale_x < 0.0 { -psx } else { psx };
        let final_psy = if p_bone.ascale_y < 0.0 { -psy } else { psy };
        self.bones[parent_idx].update_world_transform_with(
            px,
            py,
            final_p_rot,
            final_psx,
            final_psy,
            0.0,
            0.0,
            pp_mat,
            p_data.transform_mode,
            self.scale_x,
            self.scale_y,
        );

        let mut r2 =
            ((a2 + os) * RAD_TO_DEG - c_bone.ashear_x) * s2 as f32 + os2 - c_bone.arotation;
        r2 = wrap_angle_deg(r2);
        let final_c_rot = c_bone.arotation + r2 * alpha;
        let p_new_mat = self.bones[parent_idx].mat();
        self.bones[child_idx].update_world_transform_with(
            cx,
            cy,
            final_c_rot,
            c_bone.ascale_x,
            c_bone.ascale_y,
            c_bone.ashear_x,
            c_bone.ashear_y,
            Some(p_new_mat),
            c_data.transform_mode,
            self.scale_x,
            self.scale_y,
        );
    }

    // ── Transform Constraint Solver ───────────────────────────────────────────

    fn apply_transform_constraint(&mut self, data: &SkeletonDataInner, idx: usize) {
        let st = self.transform_constraints[idx].clone();
        if !st.active {
            return;
        }
        if st.mix_rotate == 0.0
            && st.mix_x == 0.0
            && st.mix_y == 0.0
            && st.mix_scale_x == 0.0
            && st.mix_scale_y == 0.0
            && st.mix_shear_y == 0.0
        {
            return;
        }
        let cd = &data.transform_constraints[idx];
        match (cd.local, cd.relative) {
            (false, false) => self.apply_tc_absolute_world(data, cd, &st),
            (false, true) => self.apply_tc_relative_world(data, cd, &st),
            (true, false) => self.apply_tc_absolute_local(data, cd, &st),
            (true, true) => self.apply_tc_relative_local(data, cd, &st),
        }
    }

    fn apply_tc_absolute_world(
        &mut self,
        data: &SkeletonDataInner,
        cd: &crate::runtime::data::TransformConstraintData,
        st: &TransformConstraintState,
    ) {
        let target = self.bones[cd.target].clone();
        let (ta, tb, tc, td) = (target.a, target.b, target.c, target.d);
        let deg_rad_reflect = if ta * td - tb * tc > 0.0 {
            DEG_TO_RAD
        } else {
            -DEG_TO_RAD
        };
        let offset_rotation = cd.offset_rotation * deg_rad_reflect;
        let offset_shear_y = cd.offset_shear_y * deg_rad_reflect;

        for &bi in &cd.bones {
            let bone = &mut self.bones[bi];
            if st.mix_rotate != 0.0 {
                let (a, b, c, d) = (bone.a, bone.b, bone.c, bone.d);
                let mut r = tc.atan2(ta) - c.atan2(a) + offset_rotation;
                if r > PI {
                    r -= PI * 2.0;
                } else if r < -PI {
                    r += PI * 2.0;
                }
                r *= st.mix_rotate;
                let cos = r.cos();
                let sin = r.sin();
                bone.a = cos * a - sin * c;
                bone.b = cos * b - sin * d;
                bone.c = sin * a + cos * c;
                bone.d = sin * b + cos * d;
            }
            if st.mix_x != 0.0 || st.mix_y != 0.0 {
                let tx = cd.offset_x * ta + cd.offset_y * tb + target.world_x;
                let ty = cd.offset_x * tc + cd.offset_y * td + target.world_y;
                bone.world_x += (tx - bone.world_x) * st.mix_x;
                bone.world_y += (ty - bone.world_y) * st.mix_y;
            }
            if st.mix_scale_x != 0.0 {
                let s = (bone.a * bone.a + bone.c * bone.c).sqrt();
                if s > EPSILON {
                    let ts = (ta * ta + tc * tc).sqrt();
                    let factor = (s + (ts - s + cd.offset_scale_x) * st.mix_scale_x) / s;
                    bone.a *= factor;
                    bone.c *= factor;
                }
            }
            if st.mix_scale_y != 0.0 {
                let s = (bone.b * bone.b + bone.d * bone.d).sqrt();
                if s > EPSILON {
                    let ts = (tb * tb + td * td).sqrt();
                    let factor = (s + (ts - s + cd.offset_scale_y) * st.mix_scale_y) / s;
                    bone.b *= factor;
                    bone.d *= factor;
                }
            }
            if st.mix_shear_y > 0.0 {
                let (b, d) = (bone.b, bone.d);
                let by = d.atan2(b);
                let mut r = td.atan2(tb) - tc.atan2(ta) - (by - bone.c.atan2(bone.a));
                if r > PI {
                    r -= PI * 2.0;
                } else if r < -PI {
                    r += PI * 2.0;
                }
                let r_final = by + (r + offset_shear_y) * st.mix_shear_y;
                let s = (b * b + d * d).sqrt();
                bone.b = r_final.cos() * s;
                bone.d = r_final.sin() * s;
            }
            let pmat = data.bones[bi].parent.map(|p| self.bones[p].mat());
            self.bones[bi].update_applied_transform(pmat);
        }
    }

    fn apply_tc_relative_world(
        &mut self,
        data: &SkeletonDataInner,
        cd: &crate::runtime::data::TransformConstraintData,
        st: &TransformConstraintState,
    ) {
        let target = self.bones[cd.target].clone();
        let (ta, tb, tc, td) = (target.a, target.b, target.c, target.d);
        let deg_rad_reflect = if ta * td - tb * tc > 0.0 {
            DEG_TO_RAD
        } else {
            -DEG_TO_RAD
        };
        let offset_rotation = cd.offset_rotation * deg_rad_reflect;
        let offset_shear_y = cd.offset_shear_y * deg_rad_reflect;

        for &bi in &cd.bones {
            let bone = &mut self.bones[bi];
            if st.mix_rotate != 0.0 {
                let (a, b, c, d) = (bone.a, bone.b, bone.c, bone.d);
                let mut r = tc.atan2(ta) + offset_rotation;
                if r > PI {
                    r -= PI * 2.0;
                } else if r < -PI {
                    r += PI * 2.0;
                }
                r *= st.mix_rotate;
                let cos = r.cos();
                let sin = r.sin();
                bone.a = cos * a - sin * c;
                bone.b = cos * b - sin * d;
                bone.c = sin * a + cos * c;
                bone.d = sin * b + cos * d;
            }
            if st.mix_x != 0.0 || st.mix_y != 0.0 {
                let tx = cd.offset_x * ta + cd.offset_y * tb + target.world_x;
                let ty = cd.offset_x * tc + cd.offset_y * td + target.world_y;
                bone.world_x += tx * st.mix_x;
                bone.world_y += ty * st.mix_y;
            }
            if st.mix_scale_x != 0.0 {
                let s =
                    ((ta * ta + tc * tc).sqrt() - 1.0 + cd.offset_scale_x) * st.mix_scale_x + 1.0;
                bone.a *= s;
                bone.c *= s;
            }
            if st.mix_scale_y != 0.0 {
                let s =
                    ((tb * tb + td * td).sqrt() - 1.0 + cd.offset_scale_y) * st.mix_scale_y + 1.0;
                bone.b *= s;
                bone.d *= s;
            }
            if st.mix_shear_y > 0.0 {
                let mut r = td.atan2(tb) - tc.atan2(ta);
                if r > PI {
                    r -= PI * 2.0;
                } else if r < -PI {
                    r += PI * 2.0;
                }
                let (b, d) = (bone.b, bone.d);
                let r_final = d.atan2(b) + (r - PI * 0.5 + offset_shear_y) * st.mix_shear_y;
                let s = (b * b + d * d).sqrt();
                bone.b = r_final.cos() * s;
                bone.d = r_final.sin() * s;
            }
            let pmat = data.bones[bi].parent.map(|p| self.bones[p].mat());
            self.bones[bi].update_applied_transform(pmat);
        }
    }

    fn apply_tc_absolute_local(
        &mut self,
        data: &SkeletonDataInner,
        cd: &crate::runtime::data::TransformConstraintData,
        st: &TransformConstraintState,
    ) {
        let target = self.bones[cd.target].clone();
        for &bi in &cd.bones {
            let bd = &data.bones[bi];
            let pmat = bd.parent.map(|p| self.bones[p].mat());
            let b = &self.bones[bi];
            let mut rot = b.arotation;
            if st.mix_rotate != 0.0 {
                let r = wrap_angle_deg(target.arotation - rot + cd.offset_rotation);
                rot += r * st.mix_rotate;
            }
            let x = b.ax + (target.ax - b.ax + cd.offset_x) * st.mix_x;
            let y = b.ay + (target.ay - b.ay + cd.offset_y) * st.mix_y;
            let sx = if st.mix_scale_x != 0.0 && b.ascale_x != 0.0 {
                b.ascale_x + (target.ascale_x - b.ascale_x + cd.offset_scale_x) * st.mix_scale_x
            } else {
                b.ascale_x
            };
            let sy = if st.mix_scale_y != 0.0 && b.ascale_y != 0.0 {
                b.ascale_y + (target.ascale_y - b.ascale_y + cd.offset_scale_y) * st.mix_scale_y
            } else {
                b.ascale_y
            };
            let shy =
                b.ashear_y + (target.ashear_y - b.ashear_y + cd.offset_shear_y) * st.mix_shear_y;
            let shx = b.ashear_x;
            self.bones[bi].update_world_transform_with(
                x,
                y,
                rot,
                sx,
                sy,
                shx,
                shy,
                pmat,
                bd.transform_mode,
                self.scale_x,
                self.scale_y,
            );
        }
    }

    fn apply_tc_relative_local(
        &mut self,
        data: &SkeletonDataInner,
        cd: &crate::runtime::data::TransformConstraintData,
        st: &TransformConstraintState,
    ) {
        let target = self.bones[cd.target].clone();
        for &bi in &cd.bones {
            let bd = &data.bones[bi];
            let pmat = bd.parent.map(|p| self.bones[p].mat());
            let b = &self.bones[bi];
            let rot = b.arotation + (target.arotation + cd.offset_rotation) * st.mix_rotate;
            let x = b.ax + (target.ax + cd.offset_x) * st.mix_x;
            let y = b.ay + (target.ay + cd.offset_y) * st.mix_y;
            let sx =
                b.ascale_x * (((target.ascale_x - 1.0 + cd.offset_scale_x) * st.mix_scale_x) + 1.0);
            let sy =
                b.ascale_y * (((target.ascale_y - 1.0 + cd.offset_scale_y) * st.mix_scale_y) + 1.0);
            let shy = b.ashear_y + (target.ashear_y + cd.offset_shear_y) * st.mix_shear_y;
            let shx = b.ashear_x;
            self.bones[bi].update_world_transform_with(
                x,
                y,
                rot,
                sx,
                sy,
                shx,
                shy,
                pmat,
                bd.transform_mode,
                self.scale_x,
                self.scale_y,
            );
        }
    }

    // ── Path Constraint Solver ────────────────────────────────────────────────

    fn apply_path_constraint(&mut self, data: &SkeletonDataInner, idx: usize) {
        let st = self.path_constraints[idx].clone();
        if !st.active || (st.mix_rotate == 0.0 && st.mix_x == 0.0 && st.mix_y == 0.0) {
            return;
        }
        let cd = &data.path_constraints[idx];
        let Some(aref) = self.slots[cd.target].attachment else {
            return;
        };
        let Some(AttachmentData::Path(path_att)) = Self::resolve_attachment(data, aref) else {
            return;
        };

        let bone_count = cd.bones.len();
        if bone_count == 0 {
            return;
        }
        let tangents = cd.rotate_mode == RotateMode::Tangent;
        let scale_mode = cd.rotate_mode == RotateMode::ChainScale;
        let spaces_count = if tangents { bone_count } else { bone_count + 1 };
        let mut spaces = vec![0.0f32; spaces_count];
        let mut lengths = if scale_mode
            || cd.spacing_mode == SpacingMode::Length
            || cd.spacing_mode == SpacingMode::Proportional
        {
            vec![0.0f32; bone_count]
        } else {
            Vec::new()
        };

        let spacing = st.spacing;
        match cd.spacing_mode {
            SpacingMode::Percent => {
                if scale_mode {
                    for (i, &bi) in cd.bones.iter().enumerate() {
                        let b = &self.bones[bi];
                        let blen = data.bones[bi].length;
                        let x = blen * b.a;
                        let y = blen * b.c;
                        lengths[i] = (x * x + y * y).sqrt();
                    }
                }
                for s in spaces.iter_mut().skip(1) {
                    *s = spacing;
                }
            }
            SpacingMode::Proportional => {
                let mut sum = 0.0f32;
                let mut i = 0usize;
                while i < spaces_count - 1 {
                    let bi = cd.bones[i];
                    let b = &self.bones[bi];
                    let blen = data.bones[bi].length;
                    let x = blen * b.a;
                    let y = blen * b.c;
                    let len = (x * x + y * y).sqrt();
                    lengths[i] = len;
                    sum += len;
                    i += 1;
                }
                if sum > EPSILON {
                    for i in 0..spaces_count - 1 {
                        spaces[i + 1] = lengths[i] / sum * spacing;
                    }
                }
            }
            SpacingMode::Length => {
                let mut i = 0usize;
                while i < spaces_count - 1 {
                    let bi = cd.bones[i];
                    let b = &self.bones[bi];
                    let blen = data.bones[bi].length;
                    let x = blen * b.a;
                    let y = blen * b.c;
                    let len = (x * x + y * y).sqrt();
                    lengths[i] = len;
                    spaces[i + 1] = len + spacing;
                    i += 1;
                }
            }
            SpacingMode::Fixed => {
                if scale_mode {
                    for (i, &bi) in cd.bones.iter().enumerate() {
                        let b = &self.bones[bi];
                        let blen = data.bones[bi].length;
                        let x = blen * b.a;
                        let y = blen * b.c;
                        lengths[i] = (x * x + y * y).sqrt();
                    }
                }
                for s in spaces.iter_mut().skip(1) {
                    *s = spacing;
                }
            }
        }

        let positions = self.compute_world_positions(
            data,
            cd.target,
            path_att,
            &mut spaces,
            st.position,
            cd.position_mode,
            cd.spacing_mode,
            tangents,
        );
        if positions.is_empty() {
            return;
        }

        let mut bone_x = positions[0];
        let mut bone_y = positions[1];
        let mut offset_rotation = cd.offset_rotation;
        let tip;
        if offset_rotation == 0.0 {
            tip = cd.rotate_mode == RotateMode::Chain;
        } else {
            tip = false;
            let pa = &self.bones[data.slots[cd.target].bone_index];
            offset_rotation *= if pa.a * pa.d - pa.b * pa.c > 0.0 {
                DEG_TO_RAD
            } else {
                -DEG_TO_RAD
            };
        }

        let mut p = 3usize;
        for i in 0..bone_count {
            let bi = cd.bones[i];
            let bone = &mut self.bones[bi];
            bone.world_x += (bone_x - bone.world_x) * st.mix_x;
            bone.world_y += (bone_y - bone.world_y) * st.mix_y;
            let x = positions[p];
            let y = positions[p + 1];
            let dx = x - bone_x;
            let dy = y - bone_y;
            if scale_mode {
                let len = lengths[i];
                if len >= EPSILON {
                    let s = ((dx * dx + dy * dy).sqrt() / len - 1.0) * st.mix_rotate + 1.0;
                    bone.a *= s;
                    bone.c *= s;
                }
            }
            bone_x = x;
            bone_y = y;
            if st.mix_rotate > 0.0 {
                let (a, b, c, d) = (bone.a, bone.b, bone.c, bone.d);
                let mut r = if tangents {
                    positions[p - 1]
                } else if spaces[i + 1] == 0.0 {
                    positions[p + 2]
                } else {
                    dy.atan2(dx)
                };
                r -= c.atan2(a);
                if tip {
                    let cos = r.cos();
                    let sin = r.sin();
                    let len = data.bones[bi].length;
                    bone_x += (len * (cos * a - sin * c) - dx) * st.mix_rotate;
                    bone_y += (len * (sin * a + cos * c) - dy) * st.mix_rotate;
                } else {
                    r += offset_rotation;
                }
                if r > PI {
                    r -= PI * 2.0;
                } else if r < -PI {
                    r += PI * 2.0;
                }
                r *= st.mix_rotate;
                let cos = r.cos();
                let sin = r.sin();
                bone.a = cos * a - sin * c;
                bone.b = cos * b - sin * d;
                bone.c = sin * a + cos * c;
                bone.d = sin * b + cos * d;
            }
            let pmat = data.bones[bi].parent.map(|pp| self.bones[pp].mat());
            self.bones[bi].update_applied_transform(pmat);
            p += 3;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn compute_world_positions(
        &self,
        data: &SkeletonDataInner,
        slot_index: usize,
        path: &crate::runtime::data::PathAttachmentData,
        spaces: &mut [f32],
        mut position: f32,
        position_mode: PositionMode,
        spacing_mode: SpacingMode,
        tangents: bool,
    ) -> Vec<f32> {
        let spaces_count = spaces.len();
        let mut out = vec![0.0f32; spaces_count * 3 + 2];
        let closed = path.closed;
        let mut vertices_length = path.vertices.world_vertices_length;
        if vertices_length < 6 {
            return Vec::new();
        }
        let curve_count = vertices_length / 6;
        if curve_count == 0 {
            return Vec::new();
        }

        let percent_pos = position_mode == PositionMode::Percent;
        let percent_spacing =
            spacing_mode == SpacingMode::Percent || spacing_mode == SpacingMode::Proportional;

        if !path.constant_speed {
            let total_len = path.lengths.last().copied().unwrap_or(1.0).max(EPSILON);
            if percent_pos {
                position *= total_len;
            }
            if percent_spacing {
                for s in spaces.iter_mut().skip(1) {
                    *s *= total_len;
                }
            }
            let mut world = vec![0.0f32; 8];
            let mut prev_curve = -1isize;
            let mut o = 0usize;
            for (i, &sp) in spaces.iter().enumerate() {
                position += sp;
                let mut p = position;
                if closed {
                    p %= total_len;
                    if p < 0.0 {
                        p += total_len;
                    }
                } else if p < 0.0 {
                    if prev_curve != -2 {
                        prev_curve = -2;
                        self.compute_vertex_slice(
                            data,
                            slot_index,
                            &path.vertices,
                            2,
                            4,
                            &mut world,
                        );
                    }
                    add_before_position(p, &world, 0, &mut out, o);
                    o += 3;
                    continue;
                } else if p > total_len {
                    if prev_curve != -3 {
                        prev_curve = -3;
                        self.compute_vertex_slice(
                            data,
                            slot_index,
                            &path.vertices,
                            vertices_length - 6,
                            4,
                            &mut world,
                        );
                    }
                    add_after_position(p - total_len, &world, 0, &mut out, o);
                    o += 3;
                    continue;
                }

                let mut curve = 0usize;
                while curve < path.lengths.len() && p > path.lengths[curve] {
                    curve += 1;
                }
                if curve >= path.lengths.len() {
                    curve = path.lengths.len().saturating_sub(1);
                }
                let prev_len = if curve == 0 {
                    0.0
                } else {
                    path.lengths[curve - 1]
                };
                let cur_len = (path.lengths[curve] - prev_len).max(EPSILON);
                let t = (p - prev_len) / cur_len;

                if curve as isize != prev_curve {
                    prev_curve = curve as isize;
                    if closed && curve == curve_count - 1 {
                        self.compute_vertex_slice(
                            data,
                            slot_index,
                            &path.vertices,
                            vertices_length - 4,
                            4,
                            &mut world[0..4],
                        );
                        self.compute_vertex_slice(
                            data,
                            slot_index,
                            &path.vertices,
                            0,
                            4,
                            &mut world[4..8],
                        );
                    } else {
                        self.compute_vertex_slice(
                            data,
                            slot_index,
                            &path.vertices,
                            curve * 6 + 2,
                            8,
                            &mut world,
                        );
                    }
                }
                add_curve_position(
                    t,
                    world[0],
                    world[1],
                    world[2],
                    world[3],
                    world[4],
                    world[5],
                    world[6],
                    world[7],
                    &mut out,
                    o,
                    tangents || (i > 0 && sp == 0.0),
                );
                o += 3;
            }
            return out;
        }

        // Constant speed path evaluation.
        let world = if closed {
            vertices_length += 2;
            let mut w = vec![0.0f32; vertices_length];
            self.compute_vertex_slice(
                data,
                slot_index,
                &path.vertices,
                2,
                vertices_length - 4,
                &mut w[0..vertices_length - 4],
            );
            self.compute_vertex_slice(
                data,
                slot_index,
                &path.vertices,
                0,
                2,
                &mut w[vertices_length - 4..vertices_length - 2],
            );
            w[vertices_length - 2] = w[0];
            w[vertices_length - 1] = w[1];
            w
        } else {
            let mut w = vec![0.0f32; vertices_length - 4];
            self.compute_vertex_slice(
                data,
                slot_index,
                &path.vertices,
                2,
                vertices_length - 4,
                &mut w,
            );
            w
        };

        let n_curves = if closed {
            curve_count
        } else {
            curve_count.saturating_sub(1)
        };
        if n_curves == 0 || world.len() < 8 {
            return Vec::new();
        }

        let mut curves = vec![0.0f32; n_curves];
        let mut path_length = 0.0f32;
        let mut x1 = world[0];
        let mut y1 = world[1];
        for (i, curve_slot) in curves.iter_mut().enumerate().take(n_curves) {
            let w = i * 6 + 2;
            if w + 5 >= world.len() {
                break;
            }
            let cx1 = world[w];
            let cy1 = world[w + 1];
            let cx2 = world[w + 2];
            let cy2 = world[w + 3];
            let x2 = world[w + 4];
            let y2 = world[w + 5];
            let tmpx = (x1 - cx1 * 2.0 + cx2) * 0.1875;
            let tmpy = (y1 - cy1 * 2.0 + cy2) * 0.1875;
            let dddfx = ((cx1 - cx2) * 3.0 - x1 + x2) * 0.09375;
            let dddfy = ((cy1 - cy2) * 3.0 - y1 + y2) * 0.09375;
            let mut ddfx = tmpx * 2.0 + dddfx;
            let mut ddfy = tmpy * 2.0 + dddfy;
            let mut dfx = (cx1 - x1) * 0.75 + tmpx + dddfx * 0.16666667;
            let mut dfy = (cy1 - y1) * 0.75 + tmpy + dddfy * 0.16666667;
            path_length += (dfx * dfx + dfy * dfy).sqrt();
            dfx += ddfx;
            dfy += ddfy;
            ddfx += dddfx;
            ddfy += dddfy;
            path_length += (dfx * dfx + dfy * dfy).sqrt();
            dfx += ddfx;
            dfy += ddfy;
            path_length += (dfx * dfx + dfy * dfy).sqrt();
            dfx += ddfx + dddfx;
            dfy += ddfy + dddfy;
            path_length += (dfx * dfx + dfy * dfy).sqrt();
            *curve_slot = path_length;
            x1 = x2;
            y1 = y2;
        }

        if percent_pos {
            position *= path_length;
        }
        if percent_spacing {
            for s in spaces.iter_mut().skip(1) {
                *s *= path_length;
            }
        }

        let mut segments = [0.0f32; 10];
        let mut curve_idx = 0usize;
        let mut prev_curve = -1isize;
        let mut curve_len = 0.0f32;
        let mut o = 0usize;

        for (i, &sp) in spaces.iter().enumerate() {
            position += sp;
            let mut p = position;
            if closed {
                if path_length > EPSILON {
                    p %= path_length;
                    if p < 0.0 {
                        p += path_length;
                    }
                } else {
                    p = 0.0;
                }
                curve_idx = 0;
            } else if p < 0.0 {
                add_before_position(p, &world, 0, &mut out, o);
                o += 3;
                continue;
            } else if p > path_length {
                add_after_position(p - path_length, &world, world.len() - 4, &mut out, o);
                o += 3;
                continue;
            }

            while curve_idx + 1 < n_curves && p > curves[curve_idx] {
                curve_idx += 1;
            }
            if curve_idx > 0 {
                p -= curves[curve_idx - 1];
            }

            let w = curve_idx * 6;
            if curve_idx as isize != prev_curve {
                prev_curve = curve_idx as isize;
                let (x1, y1, cx1, cy1, cx2, cy2, x2, y2) = (
                    world[w],
                    world[w + 1],
                    world[w + 2],
                    world[w + 3],
                    world[w + 4],
                    world[w + 5],
                    world[w + 6],
                    world[w + 7],
                );
                let tmpx = (x1 - cx1 * 2.0 + cx2) * 0.03;
                let tmpy = (y1 - cy1 * 2.0 + cy2) * 0.03;
                let dddfx = ((cx1 - cx2) * 3.0 - x1 + x2) * 0.006;
                let dddfy = ((cy1 - cy2) * 3.0 - y1 + y2) * 0.006;
                let mut ddfx = tmpx * 2.0 + dddfx;
                let mut ddfy = tmpy * 2.0 + dddfy;
                let mut dfx = (cx1 - x1) * 0.3 + tmpx + dddfx * 0.16666667;
                let mut dfy = (cy1 - y1) * 0.3 + tmpy + dddfy * 0.16666667;
                curve_len = (dfx * dfx + dfy * dfy).sqrt();
                segments[0] = curve_len;
                for seg_slot in segments.iter_mut().take(8).skip(1) {
                    dfx += ddfx;
                    dfy += ddfy;
                    ddfx += dddfx;
                    ddfy += dddfy;
                    curve_len += (dfx * dfx + dfy * dfy).sqrt();
                    *seg_slot = curve_len;
                }
                dfx += ddfx;
                dfy += ddfy;
                curve_len += (dfx * dfx + dfy * dfy).sqrt();
                segments[8] = curve_len;
                dfx += ddfx + dddfx;
                dfy += ddfy + dddfy;
                curve_len += (dfx * dfx + dfy * dfy).sqrt();
                segments[9] = curve_len;
            }

            let target_len = if curves[curve_idx] > EPSILON {
                let seg_total = if curve_idx == 0 {
                    curves[0]
                } else {
                    curves[curve_idx] - curves[curve_idx - 1]
                };
                p * (curve_len / seg_total.max(EPSILON))
            } else {
                0.0
            };

            let mut seg = 0usize;
            while seg < 9 && target_len > segments[seg] {
                seg += 1;
            }
            let t = if seg == 0 {
                target_len / segments[0].max(EPSILON) * 0.1
            } else {
                let prev = segments[seg - 1];
                (seg as f32 + (target_len - prev) / (segments[seg] - prev).max(EPSILON)) * 0.1
            };

            add_curve_position(
                t,
                world[w],
                world[w + 1],
                world[w + 2],
                world[w + 3],
                world[w + 4],
                world[w + 5],
                world[w + 6],
                world[w + 7],
                &mut out,
                o,
                tangents || (i > 0 && sp == 0.0),
            );
            o += 3;
        }
        out
    }

    /// Compute world-space vertex positions for any [`VertexData`] (Mesh, Path, Clipping, BoundingBox).
    pub fn compute_vertex_slice(
        &self,
        data: &SkeletonDataInner,
        slot_index: usize,
        vd: &VertexData,
        start: usize,
        count: usize,
        out: &mut [f32],
    ) {
        let slot = &self.slots[slot_index];
        let deform = &slot.deform;
        if vd.bones.is_empty() {
            let src = if !deform.is_empty() {
                deform.as_slice()
            } else {
                vd.vertices.as_slice()
            };
            let bone = &self.bones[data.slots[slot_index].bone_index];
            let (x, y, a, b, c, d) = (bone.world_x, bone.world_y, bone.a, bone.b, bone.c, bone.d);
            let pairs = count / 2;
            for i in 0..pairs {
                let si = start + i * 2;
                let oi = i * 2;
                if si + 1 >= src.len() || oi + 1 >= out.len() {
                    break;
                }
                let vx = src[si];
                let vy = src[si + 1];
                out[oi] = vx * a + vy * b + x;
                out[oi + 1] = vx * c + vy * d + y;
            }
            return;
        }

        // Weighted vertex skinning.
        let mut v = 0usize;
        let mut skip = 0usize;
        let mut i = 0usize;
        while i < start {
            if v >= vd.bones.len() {
                return;
            }
            let n = vd.bones[v];
            v += n + 1;
            skip += n;
            i += 2;
        }

        let mut b_idx = skip * 3;
        let mut f_idx = skip * 2;
        let has_deform = !deform.is_empty();
        let pairs = count / 2;

        for p in 0..pairs {
            if v >= vd.bones.len() || p * 2 + 1 >= out.len() {
                break;
            }
            let n = vd.bones[v];
            v += 1;
            let mut wx = 0.0f32;
            let mut wy = 0.0f32;
            for _ in 0..n {
                if v >= vd.bones.len() || b_idx + 2 >= vd.vertices.len() {
                    break;
                }
                let bi = vd.bones[v];
                v += 1;
                let mut vx = vd.vertices[b_idx];
                let mut vy = vd.vertices[b_idx + 1];
                let weight = vd.vertices[b_idx + 2];
                b_idx += 3;
                if has_deform && f_idx + 1 < deform.len() {
                    vx += deform[f_idx];
                    vy += deform[f_idx + 1];
                }
                f_idx += 2;
                if let Some(bone) = self.bones.get(bi) {
                    wx += (vx * bone.a + vy * bone.b + bone.world_x) * weight;
                    wy += (vx * bone.c + vy * bone.d + bone.world_y) * weight;
                }
            }
            out[p * 2] = wx;
            out[p * 2 + 1] = wy;
        }
    }
}

fn wrap_angle_deg(mut deg: f32) -> f32 {
    while deg > 180.0 {
        deg -= 360.0;
    }
    while deg < -180.0 {
        deg += 360.0;
    }
    deg
}

fn add_before_position(p: f32, temp: &[f32], i: usize, out: &mut [f32], o: usize) {
    let x1 = temp[i];
    let y1 = temp[i + 1];
    let dx = temp[i + 2] - x1;
    let dy = temp[i + 3] - y1;
    let r = dy.atan2(dx);
    out[o] = x1 + p * r.cos();
    out[o + 1] = y1 + p * r.sin();
    out[o + 2] = r;
}

fn add_after_position(p: f32, temp: &[f32], i: usize, out: &mut [f32], o: usize) {
    let x1 = temp[i + 2];
    let y1 = temp[i + 3];
    let dx = x1 - temp[i];
    let dy = y1 - temp[i + 1];
    let r = dy.atan2(dx);
    out[o] = x1 + p * r.cos();
    out[o + 1] = y1 + p * r.sin();
    out[o + 2] = r;
}

#[allow(clippy::too_many_arguments)]
fn add_curve_position(
    p: f32,
    x1: f32,
    y1: f32,
    cx1: f32,
    cy1: f32,
    cx2: f32,
    cy2: f32,
    x2: f32,
    y2: f32,
    out: &mut [f32],
    o: usize,
    tangents: bool,
) {
    let p = if p == 0.0 || p.is_nan() {
        out[o] = x1;
        out[o + 1] = y1;
        out[o + 2] = (cy1 - y1).atan2(cx1 - x1);
        return;
    } else {
        p
    };
    let tt = p * p;
    let ttt = tt * p;
    let u = 1.0 - p;
    let uu = u * u;
    let uuu = uu * u;
    let ut = u * p;
    let ut3 = ut * 3.0;
    let uut3 = u * ut3;
    let utt3 = ut3 * p;
    let x = x1 * uuu + cx1 * uut3 + cx2 * utt3 + x2 * ttt;
    let y = y1 * uuu + cy1 * uut3 + cy2 * utt3 + y2 * ttt;
    out[o] = x;
    out[o + 1] = y;
    if tangents {
        if p < 0.001 {
            out[o + 2] = (cy1 - y1).atan2(cx1 - x1);
        } else {
            out[o + 2] = (y - (y1 * uu + cy1 * ut * 2.0 + cy2 * tt))
                .atan2(x - (x1 * uu + cx1 * ut * 2.0 + cx2 * tt));
        }
    }
}
