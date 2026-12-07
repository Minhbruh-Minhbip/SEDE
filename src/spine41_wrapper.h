// spine41_wrapper.h – extern "C" surface for the Spine 4.1 C++ runtime (spine-4.1-godot).
#pragma once

#include "spine_wrapper.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct Spine41Atlas        Spine41Atlas;
typedef struct Spine41SkeletonData Spine41SkeletonData;
typedef struct Spine41Skeleton     Spine41Skeleton;
typedef struct Spine41AnimState    Spine41AnimState;
typedef struct Spine41AnimStateData Spine41AnimStateData;

const char *spine41_last_error(void);
void        spine41_free_string(char *ptr);

// ── Atlas ─────────────────────────────────────────────────────────────────────
Spine41Atlas *spine41_atlas_load(const char *atlas_path);
void          spine41_atlas_free(Spine41Atlas *atlas);
int           spine41_atlas_get_page_count(Spine41Atlas *atlas);
const char   *spine41_atlas_get_page_path(Spine41Atlas *atlas, int page_index);
int           spine41_atlas_set_page_size(Spine41Atlas *atlas, int page_index, int width, int height);

// ── Skeleton data ─────────────────────────────────────────────────────────────
Spine41SkeletonData *spine41_skeleton_data_load_binary(Spine41Atlas *atlas, const char *skel_path);
Spine41SkeletonData *spine41_skeleton_data_load_binary_bytes(Spine41Atlas *atlas, const unsigned char *bytes, int length);
// Internal-only JSON loader for in-memory editor state reload (NOT public .json import).
Spine41SkeletonData *spine41_skeleton_data_load_internal_json(Spine41Atlas *atlas, const char *json_text);
void                 spine41_skeleton_data_free(Spine41SkeletonData *data);
const char          *spine41_skeleton_data_version(Spine41SkeletonData *data);
int                  spine41_skeleton_data_is_nonessential(Spine41SkeletonData *data);

// ── Skeleton instance ─────────────────────────────────────────────────────────
Spine41Skeleton *spine41_skeleton_create(Spine41SkeletonData *data);
void             spine41_skeleton_free(Spine41Skeleton *sk);
void             spine41_skeleton_update_world_transform(Spine41Skeleton *sk);
void             spine41_skeleton_set_to_setup_pose(Spine41Skeleton *sk);
int              spine41_skeleton_set_skins(Spine41Skeleton *sk, const char **skin_names, int count);

// ── Inspection ────────────────────────────────────────────────────────────────
int spine41_skeleton_get_bone_count(Spine41Skeleton *sk);
int spine41_skeleton_get_slot_count(Spine41Skeleton *sk);
int spine41_skeleton_get_skin_count(Spine41SkeletonData *data);
int spine41_skeleton_get_anim_count(Spine41SkeletonData *data);

int spine41_skeleton_get_bones(Spine41Skeleton *sk, SpineBoneInfo *out, int max);
int spine41_skeleton_data_get_ik_bone_flags(Spine41SkeletonData *data, int *out_flags, int max_bones);
int spine41_skeleton_get_slots(Spine41Skeleton *sk, SpineSlotInfo *out, int max);
int spine41_skeleton_get_skins(Spine41SkeletonData *data, SpineSkinInfo *out, int max);
int spine41_skeleton_get_anims(Spine41SkeletonData *data, SpineAnimInfo *out, int max);
int spine41_skeleton_data_get_skin_attachment_count(Spine41SkeletonData *data);
int spine41_skeleton_data_get_skin_attachments(Spine41SkeletonData *data, SpineSkinAttachmentInfo *out, int max);
int spine41_skeleton_data_find_region(
    Spine41SkeletonData *data,
    const char *region_name,
    SpineAtlasRegionInfo *out
);

// ── Bone / Slot mutations ─────────────────────────────────────────────────────
int spine41_bone_set_x(Spine41Skeleton *sk, const char *bone, float v);
int spine41_bone_set_y(Spine41Skeleton *sk, const char *bone, float v);
int spine41_bone_set_rotation(Spine41Skeleton *sk, const char *bone, float v);
int spine41_bone_set_scale_x(Spine41Skeleton *sk, const char *bone, float v);
int spine41_bone_set_scale_y(Spine41Skeleton *sk, const char *bone, float v);
int spine41_bone_set_pose_transform(
    Spine41Skeleton *sk, const char *bone,
    float x, float y, float rotation,
    float scale_x, float scale_y
);
int spine41_bone_set_shear_x(Spine41Skeleton *sk, const char *bone, float v);
int spine41_bone_set_shear_y(Spine41Skeleton *sk, const char *bone, float v);
int spine41_bone_set_length(Spine41SkeletonData *data, const char *bone, float v);

int spine41_slot_set_color(Spine41Skeleton *sk, const char *slot, float r, float g, float b, float a);
int spine41_slot_set_attachment(Spine41Skeleton *sk, const char *slot, const char *attachment_name);

// ── Animation state ───────────────────────────────────────────────────────────
Spine41AnimStateData *spine41_anim_state_data_create(Spine41SkeletonData *data);
void                  spine41_anim_state_data_free(Spine41AnimStateData *d);
Spine41AnimState     *spine41_anim_state_create(Spine41AnimStateData *data);
void                  spine41_anim_state_free(Spine41AnimState *state);

int  spine41_anim_state_set_animation(Spine41AnimState *state, const char *anim_name, int loop);
int  spine41_anim_state_set_animation_at(Spine41AnimState *state, Spine41Skeleton *sk, const char *anim_name, int loop, float start_time);
int  spine41_anim_state_set_time(Spine41AnimState *state, Spine41Skeleton *sk, const char *anim_name, float time);
void spine41_anim_state_update(Spine41AnimState *state, float delta);
void spine41_anim_state_apply(Spine41AnimState *state, Spine41Skeleton *sk);

// ── Binary export & internal JSON reconstruction ──────────────────────────────
int   spine41_export_binary_ex(
    Spine41SkeletonData *data,
    const char *out_path,
    int nonessential,
    const char *version_override
);
char *spine41_export_internal_json(Spine41SkeletonData *data, size_t *out_len);

// ── Render commands ───────────────────────────────────────────────────────────
int spine41_skeleton_get_render_commands(
    Spine41Skeleton *sk,
    SpineVertex     *vertex_buf, int vertex_buf_cap,
    uint16_t        *index_buf,  int index_buf_cap,
    SpineRenderCmd  *cmd_buf,    int cmd_buf_cap
);

#ifdef __cplusplus
}
#endif
