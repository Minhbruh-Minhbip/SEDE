//! Raw FFI bindings mirroring `spine_wrapper.h`.
//!
//! All types are opaque on the Rust side.  Only the C wrapper ever touches
//! the internal C++ memory layout.

#![allow(non_camel_case_types, dead_code, improper_ctypes)]

use std::os::raw::{c_char, c_float, c_int, c_uint, c_ushort};

// ── Opaque C++ object handles ─────────────────────────────────────────────────
#[repr(C)]
pub struct SpineAtlas {
    _priv: [u8; 0],
}
#[repr(C)]
pub struct SpineSkeletonData {
    _priv: [u8; 0],
}
#[repr(C)]
pub struct SpineSkeleton {
    _priv: [u8; 0],
}
#[repr(C)]
pub struct SpineAnimStateData {
    _priv: [u8; 0],
}
#[repr(C)]
pub struct SpineAnimState {
    _priv: [u8; 0],
}

// ── POD structs (must match the layout in spine_wrapper.h exactly) ────────────
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SpineColor {
    pub r: c_float,
    pub g: c_float,
    pub b: c_float,
    pub a: c_float,
}

#[repr(C)]
#[derive(Debug, Clone)]
pub struct SpineBoneInfo {
    pub name: *const c_char,
    pub x: c_float,
    pub y: c_float,
    pub rotation: c_float,
    pub scale_x: c_float,
    pub scale_y: c_float,
    pub shear_x: c_float,
    pub shear_y: c_float,
    pub length: c_float,
    pub parent_index: c_int,
    pub world_x: c_float,
    pub world_y: c_float,
    pub a: c_float,
    pub b: c_float,
    pub c: c_float,
    pub d: c_float,
    pub color: c_uint,
}

#[repr(C)]
#[derive(Debug, Clone)]
pub struct SpineSlotInfo {
    pub name: *const c_char,
    pub bone_name: *const c_char,
    pub attachment_name: *const c_char, // may be null
    pub color: SpineColor,
}

#[repr(C)]
#[derive(Debug, Clone)]
pub struct SpineSkinInfo {
    pub name: *const c_char,
}

#[repr(C)]
#[derive(Debug, Clone)]
pub struct SpineAnimInfo {
    pub name: *const c_char,
    pub duration: c_float,
}

#[repr(C)]
#[derive(Debug, Clone)]
pub struct SpineSkinAttachmentInfo {
    pub skin_name: *const c_char,
    pub slot_name: *const c_char,
    pub attachment_name: *const c_char,
    pub attachment_type: *const c_char,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SpineVertex {
    pub x: c_float,
    pub y: c_float,
    pub u: c_float,
    pub v: c_float,
    pub color: c_uint,
}

#[repr(C)]
pub struct SpineRenderCmd {
    pub page_index: c_int,
    pub vertex_count: c_int,
    pub index_count: c_int,
    pub vertices: *mut SpineVertex,
    pub indices: *mut c_ushort,
    pub blend_mode: c_int,
    pub slot_name: *const c_char,
    pub attachment_name: *const c_char,
    pub is_mesh: c_int,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SpineAtlasRegionInfo {
    pub page_index: c_int,
    pub x: c_int,
    pub y: c_int,
    pub width: c_int,
    pub height: c_int,
    pub degrees: c_int,
    pub offset_x: c_float,
    pub offset_y: c_float,
    pub original_width: c_int,
    pub original_height: c_int,
    pub u: c_float,
    pub v: c_float,
    pub u2: c_float,
    pub v2: c_float,
}

// ── extern "C" symbols ────────────────────────────────────────────────────────
#[allow(improper_ctypes)]
extern "C" {
    // Atlas
    pub fn spine_atlas_load(atlas_path: *const c_char) -> *mut SpineAtlas;
    pub fn spine_atlas_free(atlas: *mut SpineAtlas);
    pub fn spine_atlas_get_page_count(atlas: *mut SpineAtlas) -> c_int;
    pub fn spine_atlas_get_page_path(atlas: *mut SpineAtlas, page_index: c_int) -> *const c_char;
    pub fn spine_atlas_set_page_size(
        atlas: *mut SpineAtlas,
        page_index: c_int,
        width: c_int,
        height: c_int,
    ) -> c_int;

    // Skeleton data
    pub fn spine_skeleton_data_load_json(
        atlas: *mut SpineAtlas,
        json_path: *const c_char,
    ) -> *mut SpineSkeletonData;
    pub fn spine_skeleton_data_load_binary(
        atlas: *mut SpineAtlas,
        skel_path: *const c_char,
    ) -> *mut SpineSkeletonData;
    pub fn spine_skeleton_data_free(data: *mut SpineSkeletonData);

    // Skeleton instance
    pub fn spine_skeleton_create(data: *mut SpineSkeletonData) -> *mut SpineSkeleton;
    pub fn spine_skeleton_free(sk: *mut SpineSkeleton);
    pub fn spine_skeleton_update_world_transform(sk: *mut SpineSkeleton);
    pub fn spine_skeleton_set_to_setup_pose(sk: *mut SpineSkeleton);
    pub fn spine_skeleton_set_skins(
        sk: *mut SpineSkeleton,
        skin_names: *const *const c_char,
        count: c_int,
    ) -> c_int;

    // Inspection counts
    pub fn spine_skeleton_get_bone_count(sk: *mut SpineSkeleton) -> c_int;
    pub fn spine_skeleton_get_slot_count(sk: *mut SpineSkeleton) -> c_int;
    pub fn spine_skeleton_get_skin_count(data: *mut SpineSkeletonData) -> c_int;
    pub fn spine_skeleton_get_anim_count(data: *mut SpineSkeletonData) -> c_int;

    // Inspection data
    pub fn spine_skeleton_get_bones(
        sk: *mut SpineSkeleton,
        out: *mut SpineBoneInfo,
        max: c_int,
    ) -> c_int;
    pub fn spine_skeleton_data_get_ik_bone_flags(
        data: *mut SpineSkeletonData,
        out_flags: *mut c_int,
        max_bones: c_int,
    ) -> c_int;
    pub fn spine_skeleton_get_slots(
        sk: *mut SpineSkeleton,
        out: *mut SpineSlotInfo,
        max: c_int,
    ) -> c_int;
    pub fn spine_skeleton_get_skins(
        data: *mut SpineSkeletonData,
        out: *mut SpineSkinInfo,
        max: c_int,
    ) -> c_int;
    pub fn spine_skeleton_get_anims(
        data: *mut SpineSkeletonData,
        out: *mut SpineAnimInfo,
        max: c_int,
    ) -> c_int;
    pub fn spine_skeleton_data_get_skin_attachment_count(data: *mut SpineSkeletonData) -> c_int;
    pub fn spine_skeleton_data_get_skin_attachments(
        data: *mut SpineSkeletonData,
        out: *mut SpineSkinAttachmentInfo,
        max: c_int,
    ) -> c_int;

    // Bone mutations
    pub fn spine_bone_set_x(sk: *mut SpineSkeleton, bone: *const c_char, v: c_float) -> c_int;
    pub fn spine_bone_set_y(sk: *mut SpineSkeleton, bone: *const c_char, v: c_float) -> c_int;
    pub fn spine_bone_set_rotation(
        sk: *mut SpineSkeleton,
        bone: *const c_char,
        v: c_float,
    ) -> c_int;
    pub fn spine_bone_set_scale_x(sk: *mut SpineSkeleton, bone: *const c_char, v: c_float)
        -> c_int;
    pub fn spine_bone_set_scale_y(sk: *mut SpineSkeleton, bone: *const c_char, v: c_float)
        -> c_int;
    pub fn spine_bone_set_pose_transform(
        sk: *mut SpineSkeleton,
        bone: *const c_char,
        x: c_float,
        y: c_float,
        rotation: c_float,
        scale_x: c_float,
        scale_y: c_float,
    ) -> c_int;
    pub fn spine_bone_set_shear_x(sk: *mut SpineSkeleton, bone: *const c_char, v: c_float)
        -> c_int;
    pub fn spine_bone_set_shear_y(sk: *mut SpineSkeleton, bone: *const c_char, v: c_float)
        -> c_int;
    pub fn spine_bone_set_length(
        data: *mut SpineSkeletonData,
        bone: *const c_char,
        v: c_float,
    ) -> c_int;

    // Slot mutations
    pub fn spine_slot_set_color(
        sk: *mut SpineSkeleton,
        slot: *const c_char,
        r: c_float,
        g: c_float,
        b: c_float,
        a: c_float,
    ) -> c_int;
    pub fn spine_slot_set_attachment(
        sk: *mut SpineSkeleton,
        slot: *const c_char,
        attachment_name: *const c_char,
    ) -> c_int;

    // Animation state
    pub fn spine_anim_state_data_create(data: *mut SpineSkeletonData) -> *mut SpineAnimStateData;
    pub fn spine_anim_state_data_free(d: *mut SpineAnimStateData);
    pub fn spine_anim_state_create(data: *mut SpineAnimStateData) -> *mut SpineAnimState;
    pub fn spine_anim_state_free(state: *mut SpineAnimState);
    pub fn spine_anim_state_set_animation(
        state: *mut SpineAnimState,
        anim_name: *const c_char,
        loop_: c_int,
    ) -> c_int;
    pub fn spine_anim_state_set_animation_at(
        state: *mut SpineAnimState,
        sk: *mut SpineSkeleton,
        anim_name: *const c_char,
        loop_: c_int,
        start_time: c_float,
    ) -> c_int;
    pub fn spine_anim_state_set_time(
        state: *mut SpineAnimState,
        sk: *mut SpineSkeleton,
        anim_name: *const c_char,
        time: c_float,
    ) -> c_int;
    pub fn spine_anim_state_update(state: *mut SpineAnimState, delta: c_float);
    pub fn spine_anim_state_apply(state: *mut SpineAnimState, sk: *mut SpineSkeleton);

    pub fn spine_skeleton_data_find_region(
        data: *mut SpineSkeletonData,
        region_name: *const c_char,
        out: *mut SpineAtlasRegionInfo,
    ) -> c_int;

    // Export
    pub fn spine_export_json(data: *mut SpineSkeletonData, out_path: *const c_char) -> c_int;
    pub fn spine_export_binary(data: *mut SpineSkeletonData, out_path: *const c_char) -> c_int;
    pub fn spine_export_binary_ex(
        data: *mut SpineSkeletonData,
        out_path: *const c_char,
        nonessential: c_int,
    ) -> c_int;

    // Renderer feed
    pub fn spine_skeleton_get_render_commands(
        sk: *mut SpineSkeleton,
        vbuf: *mut SpineVertex,
        vcap: c_int,
        ibuf: *mut c_ushort,
        icap: c_int,
        cbuf: *mut SpineRenderCmd,
        ccap: c_int,
    ) -> c_int;
}
