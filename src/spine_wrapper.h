// spine_wrapper.h – extern "C" surface that Rust FFI calls into.
// This header is also the input to bindgen.
#pragma once

#ifdef __cplusplus
extern "C" {
#endif

#include <stdint.h>
#include <stddef.h>

// ── Opaque handle types ───────────────────────────────────────────────────────
typedef struct SpineAtlas        SpineAtlas;
typedef struct SpineSkeletonData SpineSkeletonData;
typedef struct SpineSkeleton     SpineSkeleton;
typedef struct SpineAnimState    SpineAnimState;
typedef struct SpineAnimStateData SpineAnimStateData;

// ── Color (RGBA, 0.0–1.0) ────────────────────────────────────────────────────
typedef struct {
    float r, g, b, a;
} SpineColor;

// ── Bone info ─────────────────────────────────────────────────────────────────
typedef struct {
    const char *name;
    float       x, y, rotation;
    float       scaleX, scaleY;
    float       shearX, shearY;
    float       length;
    int         parent_index;   // -1 if root
    float       world_x, world_y;
    float       a, b, c, d;
    uint32_t    color;          // RGBA8
} SpineBoneInfo;

// ── Slot info ─────────────────────────────────────────────────────────────────
typedef struct {
    const char *name;
    const char *bone_name;
    const char *attachment_name; // may be NULL
    SpineColor  color;
} SpineSlotInfo;

// ── Skin info ─────────────────────────────────────────────────────────────────
typedef struct {
    const char *name;
} SpineSkinInfo;

// ── Animation info ────────────────────────────────────────────────────────────
typedef struct {
    const char *name;
    float       duration;
} SpineAnimInfo;

// ── Skin attachment entry ─────────────────────────────────────────────────────
typedef struct {
    const char *skin_name;
    const char *slot_name;
    const char *attachment_name;
    const char *attachment_type;
} SpineSkinAttachmentInfo;

// ── Atlas loading ─────────────────────────────────────────────────────────────
// Load a .atlas file from disk.  Returns NULL on failure.
SpineAtlas *spine_atlas_load(const char *atlas_path);
void        spine_atlas_free(SpineAtlas *atlas);
int         spine_atlas_get_page_count(SpineAtlas *atlas);
const char *spine_atlas_get_page_path(SpineAtlas *atlas, int page_index);
int         spine_atlas_set_page_size(SpineAtlas *atlas, int page_index, int width, int height);

typedef struct {
    int   page_index;
    int   x, y, width, height;
    int   degrees;
    float offset_x, offset_y;
    int   original_width, original_height;
    float u, v, u2, v2;
} SpineAtlasRegionInfo;

int spine_skeleton_data_find_region(
    SpineSkeletonData *data,
    const char *region_name,
    SpineAtlasRegionInfo *out
);

// ── Skeleton data loading ─────────────────────────────────────────────────────
SpineSkeletonData *spine_skeleton_data_load_json  (SpineAtlas *atlas, const char *json_path);
SpineSkeletonData *spine_skeleton_data_load_binary(SpineAtlas *atlas, const char *skel_path);
void               spine_skeleton_data_free(SpineSkeletonData *data);

// ── Skeleton instance ─────────────────────────────────────────────────────────
SpineSkeleton *spine_skeleton_create(SpineSkeletonData *data);
void           spine_skeleton_free(SpineSkeleton *sk);
void           spine_skeleton_update_world_transform(SpineSkeleton *sk);
void           spine_skeleton_set_to_setup_pose(SpineSkeleton *sk);
int            spine_skeleton_set_skins(SpineSkeleton *sk, const char **skin_names, int count);

// ── Inspection ────────────────────────────────────────────────────────────────
int  spine_skeleton_get_bone_count(SpineSkeleton *sk);
int  spine_skeleton_get_slot_count(SpineSkeleton *sk);
int  spine_skeleton_get_skin_count(SpineSkeletonData *data);
int  spine_skeleton_get_anim_count(SpineSkeletonData *data);

// Fill caller-provided arrays.  Returns the number of elements written.
int  spine_skeleton_get_bones(SpineSkeleton *sk,     SpineBoneInfo *out, int max);
int  spine_skeleton_data_get_ik_bone_flags(SpineSkeletonData *data, int *out_flags, int max_bones);
int  spine_skeleton_get_slots(SpineSkeleton *sk,     SpineSlotInfo *out, int max);
int  spine_skeleton_get_skins(SpineSkeletonData *data, SpineSkinInfo *out, int max);
int  spine_skeleton_get_anims(SpineSkeletonData *data, SpineAnimInfo *out, int max);
int  spine_skeleton_data_get_skin_attachment_count(SpineSkeletonData *data);
int  spine_skeleton_data_get_skin_attachments(SpineSkeletonData *data, SpineSkinAttachmentInfo *out, int max);

// ── Bone mutations ────────────────────────────────────────────────────────────
// Returns 0 on success, -1 if bone not found.
int spine_bone_set_x       (SpineSkeleton *sk, const char *bone, float v);
int spine_bone_set_y       (SpineSkeleton *sk, const char *bone, float v);
int spine_bone_set_rotation(SpineSkeleton *sk, const char *bone, float v);
int spine_bone_set_scale_x (SpineSkeleton *sk, const char *bone, float v);
int spine_bone_set_scale_y (SpineSkeleton *sk, const char *bone, float v);
int spine_bone_set_pose_transform(SpineSkeleton *sk, const char *bone,
                                  float x, float y, float rotation,
                                  float scale_x, float scale_y);
int spine_bone_set_shear_x (SpineSkeleton *sk, const char *bone, float v);
int spine_bone_set_shear_y (SpineSkeleton *sk, const char *bone, float v);
int spine_bone_set_length  (SpineSkeletonData *data, const char *bone, float v);

// ── Slot mutations ────────────────────────────────────────────────────────────
int spine_slot_set_color(SpineSkeleton *sk, const char *slot,
                         float r, float g, float b, float a);
int spine_slot_set_attachment(SpineSkeleton *sk, const char *slot,
                              const char *attachment_name);

// ── Animation state ───────────────────────────────────────────────────────────
SpineAnimStateData *spine_anim_state_data_create(SpineSkeletonData *data);
void                spine_anim_state_data_free(SpineAnimStateData *d);
SpineAnimState     *spine_anim_state_create(SpineAnimStateData *data);
void                spine_anim_state_free(SpineAnimState *state);

// Set the current animation on track 0.  Returns 0 on success.
int  spine_anim_state_set_animation(SpineAnimState *state, const char *anim_name, int loop);
int  spine_anim_state_set_animation_at(SpineAnimState *state, SpineSkeleton *sk, const char *anim_name, int loop, float start_time);
int  spine_anim_state_set_time(SpineAnimState *state, SpineSkeleton *sk, const char *anim_name, float time);
void spine_anim_state_update(SpineAnimState *state, float delta);
void spine_anim_state_apply(SpineAnimState *state, SpineSkeleton *sk);

// ── Export ────────────────────────────────────────────────────────────────────
// Write skeleton back to JSON.  Returns 0 on success.
int spine_export_json  (SpineSkeletonData *data, const char *out_path);
// Write skeleton back to binary .skel.  Returns 0 on success.
int spine_export_binary(SpineSkeletonData *data, const char *out_path);
int spine_export_binary_ex(SpineSkeletonData *data, const char *out_path, int nonessential);

// ── Mesh / vertex query (for renderer) ────────────────────────────────────────
// Returns the number of render commands generated into out_verts/out_indices.
// Each "command" is a quad or mesh strip. Caller allocates the buffers.
typedef struct {
    float    x, y;         // world position
    float    u, v;         // texture UV
    uint32_t color;        // packed RGBA8
} SpineVertex;

typedef struct {
    int           page_index;  // which atlas page
    int           vertex_count;
    int           index_count;
    SpineVertex  *vertices;    // points into caller buffer
    uint16_t     *indices;     // points into caller buffer
    int           blend_mode;  // 0=Normal,1=Additive,2=Multiply,3=Screen
    const char   *slot_name;
    const char   *attachment_name;
    int           is_mesh;
} SpineRenderCmd;

// Returns the number of render commands, or -1 on error.
// Caller must provide large-enough vertex/index buffers.
int spine_skeleton_get_render_commands(
    SpineSkeleton   *sk,
    SpineVertex     *vertex_buf,   int vertex_buf_cap,
    uint16_t        *index_buf,    int index_buf_cap,
    SpineRenderCmd  *cmd_buf,      int cmd_buf_cap
);

#ifdef __cplusplus
} // extern "C"
#endif
