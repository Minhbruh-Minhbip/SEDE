//! Pure Rust Spine animation & timeline evaluator (Spine 3.8 and Spine 4.1).

use crate::runtime::data::{
    AnimationData, Curve, SequenceMode, SkeletonDataInner, SpineRuntimeVersion, Timeline,
};
use crate::runtime::pose::SkeletonPose;
use anyhow::{anyhow, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixBlend {
    Setup,
    First,
}

#[derive(Debug, Clone)]
struct TrackEntry {
    anim_index: usize,
    track_time: f32,
    looping: bool,
}

/// Pure Rust animation playback state (single-track preview & scrubbing).
#[derive(Debug, Default)]
pub struct AnimStateInner {
    track0: Option<TrackEntry>,
}

impl AnimStateInner {
    pub fn new() -> Self {
        Self { track0: None }
    }

    pub fn set_animation(
        &mut self,
        data: &SkeletonDataInner,
        name: &str,
        looping: bool,
    ) -> Result<()> {
        let &anim_index = data
            .animation_index
            .get(name)
            .ok_or_else(|| anyhow!("Animation not found: {name}"))?;
        self.track0 = Some(TrackEntry {
            anim_index,
            track_time: 0.0,
            looping,
        });
        Ok(())
    }

    pub fn set_animation_at(
        &mut self,
        data: &SkeletonDataInner,
        pose: &mut SkeletonPose,
        name: &str,
        looping: bool,
        start_time: f32,
    ) -> Result<()> {
        let &anim_index = data
            .animation_index
            .get(name)
            .ok_or_else(|| anyhow!("Animation not found: {name}"))?;
        let t = start_time.max(0.0);
        self.track0 = Some(TrackEntry {
            anim_index,
            track_time: t,
            looping,
        });
        pose.set_to_setup_pose(data);
        self.apply(data, pose);
        pose.update_world_transform(data);
        Ok(())
    }

    pub fn set_time(
        &mut self,
        data: &SkeletonDataInner,
        pose: &mut SkeletonPose,
        name: &str,
        time: f32,
    ) -> Result<()> {
        let &anim_index = data
            .animation_index
            .get(name)
            .ok_or_else(|| anyhow!("Animation not found: {name}"))?;
        self.track0 = None;
        pose.set_to_setup_pose(data);
        let anim = &data.animations[anim_index];
        apply_animation(data, pose, anim, time.max(0.0), false, MixBlend::First);
        pose.update_world_transform(data);
        Ok(())
    }

    pub fn update(&mut self, delta: f32) {
        if let Some(ref mut tr) = self.track0 {
            tr.track_time += delta;
        }
    }

    pub fn apply(&self, data: &SkeletonDataInner, pose: &mut SkeletonPose) {
        let Some(ref tr) = self.track0 else {
            return;
        };
        let Some(anim) = data.animations.get(tr.anim_index) else {
            return;
        };
        let time = if tr.looping && anim.duration > 0.0 {
            tr.track_time.rem_euclid(anim.duration)
        } else {
            tr.track_time.max(0.0)
        };
        apply_animation(data, pose, anim, time, tr.looping, MixBlend::Setup);
    }
}

/// Apply an [`AnimationData`] at `time` directly onto `pose`.
pub fn apply_animation(
    data: &SkeletonDataInner,
    pose: &mut SkeletonPose,
    anim: &AnimationData,
    mut time: f32,
    looping: bool,
    blend: MixBlend,
) {
    if looping && anim.duration > 0.0 {
        time = time.rem_euclid(anim.duration);
    }
    let is_v38 = data.version == SpineRuntimeVersion::V38;

    for tl in &anim.timelines {
        match tl {
            Timeline::Attachment { slot_index, frames } => {
                apply_attachment_timeline(data, pose, *slot_index, frames, time, blend);
            }
            Timeline::Rgba { slot_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.slots[*slot_index].color = data.slots[*slot_index].color;
                    }
                    continue;
                }
                let idx = find_frame_index(frames, time, |f| f.time);
                let rgba = if idx + 1 >= frames.len() {
                    frames[idx].rgba
                } else {
                    let f0 = &frames[idx];
                    let f1 = &frames[idx + 1];
                    [
                        eval_curve(&f0.curve, 0, f0.time, f0.rgba[0], f1.time, f1.rgba[0], time),
                        eval_curve(&f0.curve, 1, f0.time, f0.rgba[1], f1.time, f1.rgba[1], time),
                        eval_curve(&f0.curve, 2, f0.time, f0.rgba[2], f1.time, f1.rgba[2], time),
                        eval_curve(&f0.curve, 3, f0.time, f0.rgba[3], f1.time, f1.rgba[3], time),
                    ]
                };
                let c = &mut pose.slots[*slot_index].color;
                c.r = rgba[0];
                c.g = rgba[1];
                c.b = rgba[2];
                c.a = rgba[3];
            }
            Timeline::Rgb { slot_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        let sd = data.slots[*slot_index].color;
                        let c = &mut pose.slots[*slot_index].color;
                        c.r = sd.r;
                        c.g = sd.g;
                        c.b = sd.b;
                    }
                    continue;
                }
                let idx = find_frame_index(frames, time, |f| f.time);
                let rgb = if idx + 1 >= frames.len() {
                    frames[idx].rgb
                } else {
                    let f0 = &frames[idx];
                    let f1 = &frames[idx + 1];
                    [
                        eval_curve(&f0.curve, 0, f0.time, f0.rgb[0], f1.time, f1.rgb[0], time),
                        eval_curve(&f0.curve, 1, f0.time, f0.rgb[1], f1.time, f1.rgb[1], time),
                        eval_curve(&f0.curve, 2, f0.time, f0.rgb[2], f1.time, f1.rgb[2], time),
                    ]
                };
                let c = &mut pose.slots[*slot_index].color;
                c.r = rgb[0];
                c.g = rgb[1];
                c.b = rgb[2];
            }
            Timeline::Rgba2 { slot_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.slots[*slot_index].color = data.slots[*slot_index].color;
                        pose.slots[*slot_index].dark_color = data.slots[*slot_index].dark_color;
                    }
                    continue;
                }
                let idx = find_frame_index(frames, time, |f| f.time);
                let (light, dark) = if idx + 1 >= frames.len() {
                    (frames[idx].light, frames[idx].dark)
                } else {
                    let f0 = &frames[idx];
                    let f1 = &frames[idx + 1];
                    (
                        [
                            eval_curve(
                                &f0.curve,
                                0,
                                f0.time,
                                f0.light[0],
                                f1.time,
                                f1.light[0],
                                time,
                            ),
                            eval_curve(
                                &f0.curve,
                                1,
                                f0.time,
                                f0.light[1],
                                f1.time,
                                f1.light[1],
                                time,
                            ),
                            eval_curve(
                                &f0.curve,
                                2,
                                f0.time,
                                f0.light[2],
                                f1.time,
                                f1.light[2],
                                time,
                            ),
                            eval_curve(
                                &f0.curve,
                                3,
                                f0.time,
                                f0.light[3],
                                f1.time,
                                f1.light[3],
                                time,
                            ),
                        ],
                        [
                            eval_curve(
                                &f0.curve, 4, f0.time, f0.dark[0], f1.time, f1.dark[0], time,
                            ),
                            eval_curve(
                                &f0.curve, 5, f0.time, f0.dark[1], f1.time, f1.dark[1], time,
                            ),
                            eval_curve(
                                &f0.curve, 6, f0.time, f0.dark[2], f1.time, f1.dark[2], time,
                            ),
                        ],
                    )
                };
                let slot = &mut pose.slots[*slot_index];
                slot.color.r = light[0];
                slot.color.g = light[1];
                slot.color.b = light[2];
                slot.color.a = light[3];
                slot.dark_color = Some(dark);
            }
            Timeline::Rgb2 { slot_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        let sd = data.slots[*slot_index].color;
                        let slot = &mut pose.slots[*slot_index];
                        slot.color.r = sd.r;
                        slot.color.g = sd.g;
                        slot.color.b = sd.b;
                        slot.dark_color = data.slots[*slot_index].dark_color;
                    }
                    continue;
                }
                let idx = find_frame_index(frames, time, |f| f.time);
                let (light, dark) = if idx + 1 >= frames.len() {
                    (frames[idx].light, frames[idx].dark)
                } else {
                    let f0 = &frames[idx];
                    let f1 = &frames[idx + 1];
                    (
                        [
                            eval_curve(
                                &f0.curve,
                                0,
                                f0.time,
                                f0.light[0],
                                f1.time,
                                f1.light[0],
                                time,
                            ),
                            eval_curve(
                                &f0.curve,
                                1,
                                f0.time,
                                f0.light[1],
                                f1.time,
                                f1.light[1],
                                time,
                            ),
                            eval_curve(
                                &f0.curve,
                                2,
                                f0.time,
                                f0.light[2],
                                f1.time,
                                f1.light[2],
                                time,
                            ),
                        ],
                        [
                            eval_curve(
                                &f0.curve, 3, f0.time, f0.dark[0], f1.time, f1.dark[0], time,
                            ),
                            eval_curve(
                                &f0.curve, 4, f0.time, f0.dark[1], f1.time, f1.dark[1], time,
                            ),
                            eval_curve(
                                &f0.curve, 5, f0.time, f0.dark[2], f1.time, f1.dark[2], time,
                            ),
                        ],
                    )
                };
                let slot = &mut pose.slots[*slot_index];
                slot.color.r = light[0];
                slot.color.g = light[1];
                slot.color.b = light[2];
                slot.dark_color = Some(dark);
            }
            Timeline::Alpha { slot_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.slots[*slot_index].color.a = data.slots[*slot_index].color.a;
                    }
                    continue;
                }
                pose.slots[*slot_index].color.a = eval_scalar_frames(frames, time);
            }
            Timeline::Rotate { bone_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.bones[*bone_index].rotation = data.bones[*bone_index].rotation;
                    }
                    continue;
                }
                let r = if is_v38 {
                    eval_rotate_38_frames(frames, time)
                } else {
                    eval_scalar_frames(frames, time)
                };
                pose.bones[*bone_index].rotation = data.bones[*bone_index].rotation + r;
            }
            Timeline::Translate { bone_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.bones[*bone_index].x = data.bones[*bone_index].x;
                        pose.bones[*bone_index].y = data.bones[*bone_index].y;
                    }
                    continue;
                }
                let (x, y) = eval_vec2_frames(frames, time);
                pose.bones[*bone_index].x = data.bones[*bone_index].x + x;
                pose.bones[*bone_index].y = data.bones[*bone_index].y + y;
            }
            Timeline::TranslateX { bone_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.bones[*bone_index].x = data.bones[*bone_index].x;
                    }
                    continue;
                }
                pose.bones[*bone_index].x =
                    data.bones[*bone_index].x + eval_scalar_frames(frames, time);
            }
            Timeline::TranslateY { bone_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.bones[*bone_index].y = data.bones[*bone_index].y;
                    }
                    continue;
                }
                pose.bones[*bone_index].y =
                    data.bones[*bone_index].y + eval_scalar_frames(frames, time);
            }
            Timeline::Scale { bone_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.bones[*bone_index].scale_x = data.bones[*bone_index].scale_x;
                        pose.bones[*bone_index].scale_y = data.bones[*bone_index].scale_y;
                    }
                    continue;
                }
                let (sx, sy) = eval_vec2_frames(frames, time);
                pose.bones[*bone_index].scale_x = data.bones[*bone_index].scale_x * sx;
                pose.bones[*bone_index].scale_y = data.bones[*bone_index].scale_y * sy;
            }
            Timeline::ScaleX { bone_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.bones[*bone_index].scale_x = data.bones[*bone_index].scale_x;
                    }
                    continue;
                }
                pose.bones[*bone_index].scale_x =
                    data.bones[*bone_index].scale_x * eval_scalar_frames(frames, time);
            }
            Timeline::ScaleY { bone_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.bones[*bone_index].scale_y = data.bones[*bone_index].scale_y;
                    }
                    continue;
                }
                pose.bones[*bone_index].scale_y =
                    data.bones[*bone_index].scale_y * eval_scalar_frames(frames, time);
            }
            Timeline::Shear { bone_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.bones[*bone_index].shear_x = data.bones[*bone_index].shear_x;
                        pose.bones[*bone_index].shear_y = data.bones[*bone_index].shear_y;
                    }
                    continue;
                }
                let (shx, shy) = eval_vec2_frames(frames, time);
                pose.bones[*bone_index].shear_x = data.bones[*bone_index].shear_x + shx;
                pose.bones[*bone_index].shear_y = data.bones[*bone_index].shear_y + shy;
            }
            Timeline::ShearX { bone_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.bones[*bone_index].shear_x = data.bones[*bone_index].shear_x;
                    }
                    continue;
                }
                pose.bones[*bone_index].shear_x =
                    data.bones[*bone_index].shear_x + eval_scalar_frames(frames, time);
            }
            Timeline::ShearY { bone_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.bones[*bone_index].shear_y = data.bones[*bone_index].shear_y;
                    }
                    continue;
                }
                pose.bones[*bone_index].shear_y =
                    data.bones[*bone_index].shear_y + eval_scalar_frames(frames, time);
            }
            Timeline::Ik { ik_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                let c = &mut pose.ik_constraints[*ik_index];
                let cd = &data.ik_constraints[*ik_index];
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        c.mix = cd.mix;
                        c.softness = cd.softness;
                        c.bend_direction = cd.bend_direction;
                        c.compress = cd.compress;
                        c.stretch = cd.stretch;
                    }
                    continue;
                }
                let idx = find_frame_index(frames, time, |f| f.time);
                let f0 = &frames[idx];
                if idx + 1 >= frames.len() {
                    c.mix = f0.mix;
                    c.softness = f0.softness;
                } else {
                    let f1 = &frames[idx + 1];
                    c.mix = eval_curve(&f0.curve, 0, f0.time, f0.mix, f1.time, f1.mix, time);
                    c.softness = eval_curve(
                        &f0.curve,
                        1,
                        f0.time,
                        f0.softness,
                        f1.time,
                        f1.softness,
                        time,
                    );
                }
                c.bend_direction = f0.bend_direction;
                c.compress = f0.compress;
                c.stretch = f0.stretch;
            }
            Timeline::Transform { tc_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                let c = &mut pose.transform_constraints[*tc_index];
                let cd = &data.transform_constraints[*tc_index];
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        c.mix_rotate = cd.mix_rotate;
                        c.mix_x = cd.mix_x;
                        c.mix_y = cd.mix_y;
                        c.mix_scale_x = cd.mix_scale_x;
                        c.mix_scale_y = cd.mix_scale_y;
                        c.mix_shear_y = cd.mix_shear_y;
                    }
                    continue;
                }
                let idx = find_frame_index(frames, time, |f| f.time);
                let f0 = &frames[idx];
                if idx + 1 >= frames.len() {
                    c.mix_rotate = f0.mix_rotate;
                    c.mix_x = f0.mix_x;
                    c.mix_y = f0.mix_y;
                    c.mix_scale_x = f0.mix_scale_x;
                    c.mix_scale_y = f0.mix_scale_y;
                    c.mix_shear_y = f0.mix_shear_y;
                } else {
                    let f1 = &frames[idx + 1];
                    c.mix_rotate = eval_curve(
                        &f0.curve,
                        0,
                        f0.time,
                        f0.mix_rotate,
                        f1.time,
                        f1.mix_rotate,
                        time,
                    );
                    c.mix_x = eval_curve(&f0.curve, 1, f0.time, f0.mix_x, f1.time, f1.mix_x, time);
                    c.mix_y = eval_curve(&f0.curve, 2, f0.time, f0.mix_y, f1.time, f1.mix_y, time);
                    c.mix_scale_x = eval_curve(
                        &f0.curve,
                        3,
                        f0.time,
                        f0.mix_scale_x,
                        f1.time,
                        f1.mix_scale_x,
                        time,
                    );
                    c.mix_scale_y = eval_curve(
                        &f0.curve,
                        4,
                        f0.time,
                        f0.mix_scale_y,
                        f1.time,
                        f1.mix_scale_y,
                        time,
                    );
                    c.mix_shear_y = eval_curve(
                        &f0.curve,
                        5,
                        f0.time,
                        f0.mix_shear_y,
                        f1.time,
                        f1.mix_shear_y,
                        time,
                    );
                }
            }
            Timeline::PathPosition { pc_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.path_constraints[*pc_index].position =
                            data.path_constraints[*pc_index].position;
                    }
                    continue;
                }
                pose.path_constraints[*pc_index].position = eval_scalar_frames(frames, time);
            }
            Timeline::PathSpacing { pc_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.path_constraints[*pc_index].spacing =
                            data.path_constraints[*pc_index].spacing;
                    }
                    continue;
                }
                pose.path_constraints[*pc_index].spacing = eval_scalar_frames(frames, time);
            }
            Timeline::PathMix { pc_index, frames } => {
                if frames.is_empty() {
                    continue;
                }
                let c = &mut pose.path_constraints[*pc_index];
                let cd = &data.path_constraints[*pc_index];
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        c.mix_rotate = cd.mix_rotate;
                        c.mix_x = cd.mix_x;
                        c.mix_y = cd.mix_y;
                    }
                    continue;
                }
                let idx = find_frame_index(frames, time, |f| f.time);
                let f0 = &frames[idx];
                if idx + 1 >= frames.len() {
                    c.mix_rotate = f0.mix_rotate;
                    c.mix_x = f0.mix_x;
                    c.mix_y = f0.mix_y;
                } else {
                    let f1 = &frames[idx + 1];
                    c.mix_rotate = eval_curve(
                        &f0.curve,
                        0,
                        f0.time,
                        f0.mix_rotate,
                        f1.time,
                        f1.mix_rotate,
                        time,
                    );
                    c.mix_x = eval_curve(&f0.curve, 1, f0.time, f0.mix_x, f1.time, f1.mix_x, time);
                    c.mix_y = eval_curve(&f0.curve, 2, f0.time, f0.mix_y, f1.time, f1.mix_y, time);
                }
            }
            Timeline::Deform {
                slot_index,
                attachment_id,
                frames,
            } => {
                if frames.is_empty() {
                    continue;
                }
                let Some(aref) = pose.slots[*slot_index].attachment else {
                    continue;
                };
                let Some(att) = SkeletonPose::resolve_attachment(data, aref) else {
                    continue;
                };
                if att.timeline_attachment_id() != *attachment_id {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.slots[*slot_index].deform.clear();
                    }
                    continue;
                }
                let idx = find_frame_index(frames, time, |f| f.time);
                let deform = &mut pose.slots[*slot_index].deform;
                if idx + 1 >= frames.len() {
                    let src = &frames[idx].vertices;
                    deform.resize(src.len(), 0.0);
                    deform.copy_from_slice(src);
                } else {
                    let f0 = &frames[idx];
                    let f1 = &frames[idx + 1];
                    let percent = eval_curve(&f0.curve, 0, f0.time, 0.0, f1.time, 1.0, time);
                    let n = f0.vertices.len().min(f1.vertices.len());
                    deform.resize(n, 0.0);
                    for i in 0..n {
                        let a = f0.vertices[i];
                        deform[i] = a + (f1.vertices[i] - a) * percent;
                    }
                }
            }
            Timeline::Sequence {
                slot_index,
                attachment_id,
                frames,
            } => {
                if frames.is_empty() {
                    continue;
                }
                let Some(aref) = pose.slots[*slot_index].attachment else {
                    continue;
                };
                let Some(att) = SkeletonPose::resolve_attachment(data, aref) else {
                    continue;
                };
                if att.timeline_attachment_id() != *attachment_id {
                    continue;
                }
                let Some(seq) = att.sequence() else {
                    continue;
                };
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.slots[*slot_index].sequence_index = -1;
                    }
                    continue;
                }
                let idx = find_frame_index(frames, time, |f| f.time);
                let frame = &frames[idx];
                let count = seq.region_indices.len() as i32;
                if count <= 0 {
                    continue;
                }
                let mut index = frame.index;
                if frame.mode != SequenceMode::Hold && frame.delay > 0.0 {
                    let elapsed = ((time - frame.time) / frame.delay) as i32;
                    index += elapsed;
                    index = match frame.mode {
                        SequenceMode::Hold => frame.index,
                        SequenceMode::Once => index.min(count - 1),
                        SequenceMode::Loop => index.rem_euclid(count),
                        SequenceMode::PingPong => {
                            let n = (count * 2 - 2).max(1);
                            let i = index.rem_euclid(n);
                            if i >= count {
                                n - i
                            } else {
                                i
                            }
                        }
                        SequenceMode::OnceReverse => (count - 1 - index).max(0),
                        SequenceMode::LoopReverse => (count - 1 - index).rem_euclid(count),
                        SequenceMode::PingPongReverse => {
                            let n = (count * 2 - 2).max(1);
                            let i = (index + count - 1).rem_euclid(n);
                            if i >= count {
                                n - i
                            } else {
                                i
                            }
                        }
                    };
                }
                pose.slots[*slot_index].sequence_index = index.clamp(0, count - 1);
            }
            Timeline::DrawOrder { frames } => {
                if frames.is_empty() {
                    continue;
                }
                if time < frames[0].time {
                    if blend == MixBlend::Setup {
                        pose.draw_order.clear();
                        pose.draw_order.extend(0..pose.slots.len());
                    }
                    continue;
                }
                let idx = find_frame_index(frames, time, |f| f.time);
                match frames[idx].draw_order {
                    Some(ref order) => {
                        pose.draw_order.clear();
                        pose.draw_order.extend_from_slice(order);
                    }
                    None => {
                        pose.draw_order.clear();
                        pose.draw_order.extend(0..pose.slots.len());
                    }
                }
            }
            Timeline::Event { .. } => {}
        }
    }
}

fn apply_attachment_timeline(
    data: &SkeletonDataInner,
    pose: &mut SkeletonPose,
    slot_index: usize,
    frames: &[(f32, Option<String>)],
    time: f32,
    blend: MixBlend,
) {
    if frames.is_empty() {
        return;
    }
    if time < frames[0].0 {
        if blend == MixBlend::Setup {
            let setup_att = data.slots[slot_index]
                .attachment_name
                .as_deref()
                .and_then(|name| pose.get_attachment(data, slot_index, name));
            let slot = &mut pose.slots[slot_index];
            if slot.attachment != setup_att {
                slot.attachment = setup_att;
                slot.sequence_index = -1;
                slot.deform.clear();
            }
        }
        return;
    }
    let idx = find_frame_index(frames, time, |f| f.0);
    let next_att = frames[idx]
        .1
        .as_deref()
        .and_then(|name| pose.get_attachment(data, slot_index, name));
    let slot = &mut pose.slots[slot_index];
    if slot.attachment != next_att {
        slot.attachment = next_att;
        slot.sequence_index = -1;
        slot.deform.clear();
    }
}

fn find_frame_index<T, F>(frames: &[T], time: f32, time_of: F) -> usize
where
    F: Fn(&T) -> f32,
{
    let mut lo = 0usize;
    let mut hi = frames.len();
    while lo + 1 < hi {
        let mid = lo + (hi - lo) / 2;
        if time_of(&frames[mid]) <= time {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

fn eval_scalar_frames(frames: &[crate::runtime::data::ScalarFrame], time: f32) -> f32 {
    let idx = find_frame_index(frames, time, |f| f.time);
    if idx + 1 >= frames.len() {
        return frames[idx].value;
    }
    let f0 = &frames[idx];
    let f1 = &frames[idx + 1];
    eval_curve(&f0.curve, 0, f0.time, f0.value, f1.time, f1.value, time)
}

fn eval_rotate_38_frames(frames: &[crate::runtime::data::ScalarFrame], time: f32) -> f32 {
    let idx = find_frame_index(frames, time, |f| f.time);
    if idx + 1 >= frames.len() {
        return frames[idx].value;
    }
    let f0 = &frames[idx];
    let f1 = &frames[idx + 1];
    let mut diff = f1.value - f0.value;
    diff -= ((16384.499999999996 - (diff as f64 / 360.0)) as i32 - 16384) as f32 * 360.0;
    // Actually standard shortest-arc wrap into (-180, 180]:
    while diff > 180.0 {
        diff -= 360.0;
    }
    while diff < -180.0 {
        diff += 360.0;
    }
    let percent = eval_curve_percent(&f0.curve, f0.time, f1.time, time);
    f0.value + diff * percent
}

fn eval_vec2_frames(frames: &[crate::runtime::data::Vec2Frame], time: f32) -> (f32, f32) {
    let idx = find_frame_index(frames, time, |f| f.time);
    if idx + 1 >= frames.len() {
        return (frames[idx].x, frames[idx].y);
    }
    let f0 = &frames[idx];
    let f1 = &frames[idx + 1];
    (
        eval_curve(&f0.curve, 0, f0.time, f0.x, f1.time, f1.x, time),
        eval_curve(&f0.curve, 1, f0.time, f0.y, f1.time, f1.y, time),
    )
}

fn eval_curve_percent(curve: &Curve, t1: f32, t2: f32, time: f32) -> f32 {
    let dt = t2 - t1;
    if dt.abs() <= 1e-7 {
        return 0.0;
    }
    let p = ((time - t1) / dt).clamp(0.0, 1.0);
    match curve {
        Curve::Stepped => 0.0,
        Curve::Linear => p,
        Curve::Bezier38([cx1, cy1, cx2, cy2]) => eval_bezier_38(*cx1, *cy1, *cx2, *cy2, p),
        Curve::Bezier41(_) => p,
    }
}

fn eval_curve(curve: &Curve, dim: usize, t1: f32, v1: f32, t2: f32, v2: f32, time: f32) -> f32 {
    match curve {
        Curve::Stepped => v1,
        Curve::Linear => {
            let dt = t2 - t1;
            if dt.abs() <= 1e-7 {
                v1
            } else {
                v1 + (v2 - v1) * ((time - t1) / dt)
            }
        }
        Curve::Bezier38([cx1, cy1, cx2, cy2]) => {
            let dt = t2 - t1;
            if dt.abs() <= 1e-7 {
                return v1;
            }
            let p = ((time - t1) / dt).clamp(0.0, 1.0);
            let y = eval_bezier_38(*cx1, *cy1, *cx2, *cy2, p);
            v1 + (v2 - v1) * y
        }
        Curve::Bezier41(handles) => {
            let h = handles.get(dim).or_else(|| handles.first());
            let Some(&[cx1, cy1, cx2, cy2]) = h else {
                let dt = t2 - t1;
                return if dt.abs() <= 1e-7 {
                    v1
                } else {
                    v1 + (v2 - v1) * ((time - t1) / dt)
                };
            };
            eval_bezier_41(t1, v1, cx1, cy1, cx2, cy2, t2, v2, time)
        }
    }
}

/// Evaluate a normalized Spine 3.8 cubic Bezier from `(0,0)` to `(1,1)` using
/// 19-segment forward differencing.
fn eval_bezier_38(cx1: f32, cy1: f32, cx2: f32, cy2: f32, percent: f32) -> f32 {
    const SUBDIV: usize = 19;
    const S1: f32 = 1.0 / SUBDIV as f32;
    const S2: f32 = S1 * S1;
    const S3: f32 = S2 * S1;
    const PRE1: f32 = 3.0 * S1;
    const PRE2: f32 = 3.0 * S2;
    const PRE4: f32 = 6.0 * S2;
    const PRE5: f32 = 6.0 * S3;

    let tmp1x = -cx1 * 2.0 + cx2;
    let tmp1y = -cy1 * 2.0 + cy2;
    let tmp2x = (cx1 - cx2) * 3.0 + 1.0;
    let tmp2y = (cy1 - cy2) * 3.0 + 1.0;

    let mut dfx = cx1 * PRE1 + tmp1x * PRE2 + tmp2x * S3;
    let mut dfy = cy1 * PRE1 + tmp1y * PRE2 + tmp2y * S3;
    let mut ddfx = tmp1x * PRE4 + tmp2x * PRE5;
    let mut ddfy = tmp1y * PRE4 + tmp2y * PRE5;
    let dddfx = tmp2x * PRE5;
    let dddfy = tmp2y * PRE5;

    let mut x = dfx;
    let mut y = dfy;
    let mut prev_x = 0.0f32;
    let mut prev_y = 0.0f32;

    for _ in 0..SUBDIV - 1 {
        if x >= percent {
            let denom = x - prev_x;
            return if denom.abs() <= 1e-7 {
                y
            } else {
                prev_y + (y - prev_y) * ((percent - prev_x) / denom)
            };
        }
        prev_x = x;
        prev_y = y;
        dfx += ddfx;
        dfy += ddfy;
        ddfx += dddfx;
        ddfy += dddfy;
        x += dfx;
        y += dfy;
    }

    let denom = 1.0 - prev_x;
    if denom.abs() <= 1e-7 {
        1.0
    } else {
        prev_y + (1.0 - prev_y) * ((percent - prev_x) / denom)
    }
}

/// Evaluate a world-space Spine 4.1 cubic Bezier `(t1, v1) -> (t2, v2)` using
/// 10-segment Newton forward differencing.
#[allow(clippy::too_many_arguments)]
fn eval_bezier_41(
    t1: f32,
    v1: f32,
    cx1: f32,
    cy1: f32,
    cx2: f32,
    cy2: f32,
    t2: f32,
    v2: f32,
    time: f32,
) -> f32 {
    let tmpx = (t1 - cx1 * 2.0 + cx2) * 0.03;
    let tmpy = (v1 - cy1 * 2.0 + cy2) * 0.03;
    let dddx = ((cx1 - cx2) * 3.0 - t1 + t2) * 0.006;
    let dddy = ((cy1 - cy2) * 3.0 - v1 + v2) * 0.006;
    let mut ddx = tmpx * 2.0 + dddx;
    let mut ddy = tmpy * 2.0 + dddy;
    let mut dx = (cx1 - t1) * 0.3 + tmpx + dddx * 0.16666667;
    let mut dy = (cy1 - v1) * 0.3 + tmpy + dddy * 0.16666667;

    let mut x = t1 + dx;
    let mut y = v1 + dy;
    let mut prev_x = t1;
    let mut prev_y = v1;

    for _ in 0..9 {
        if x >= time {
            let denom = x - prev_x;
            return if denom.abs() <= 1e-7 {
                y
            } else {
                prev_y + (y - prev_y) * ((time - prev_x) / denom)
            };
        }
        prev_x = x;
        prev_y = y;
        dx += ddx;
        dy += ddy;
        ddx += dddx;
        ddy += dddy;
        x += dx;
        y += dy;
    }

    let denom = t2 - prev_x;
    if denom.abs() <= 1e-7 {
        v2
    } else {
        prev_y + (v2 - prev_y) * ((time - prev_x) / denom)
    }
}
