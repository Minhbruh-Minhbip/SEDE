// spine_wrapper.cpp – implements the extern "C" surface defined in spine_wrapper.h
// Bridges Rust FFI into the spine-cpp C++ runtime (Esoteric Software LLC).

#include "spine_wrapper.h"

#include <spine/Atlas.h>
#include <spine/AtlasAttachmentLoader.h>
#include <spine/SkeletonJson.h>
#include <spine/SkeletonBinary.h>
#include <spine/SkeletonData.h>
#include <spine/Skeleton.h>
#include <spine/Bone.h>
#include <spine/BoneData.h>
#include <spine/IkConstraintData.h>
#include <spine/Slot.h>
#include <spine/SlotData.h>
#include <spine/Skin.h>
#include <spine/Animation.h>
#include <spine/AnimationState.h>
#include <spine/AnimationStateData.h>
#include <spine/RegionAttachment.h>
#include <spine/MeshAttachment.h>
#include <spine/BlendMode.h>
#include <spine/TextureLoader.h>
#include <spine/Extension.h>

#include <cstdio>
#include <cstring>
#include <cmath>
#include <fstream>
#include <spine/spine.h>
#include <limits>
#include <unordered_map>
#include <vector>
#include <string>
#include <cstring>
#include <cstdio>
#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#endif

using namespace spine;

// Standalone builds do not have a Godot-specific getDefaultExtension()
// implementation. Provide the runtime's default allocator/file extension.
namespace spine {
SpineExtension *getDefaultExtension() {
    return new DefaultSpineExtension();
}
} // namespace spine

// ── SpineExtension implementation required by spine-cpp ──────────────────────
// spine-cpp calls SpineExtension::getInstance() during static init.
// We provide a minimal DefaultSpineExtension; it uses malloc/free.
namespace {
    // Ensure the default extension is registered once.
    struct ExtensionInit {
        ExtensionInit() {
            SpineExtension::setInstance(spine::getDefaultExtension());
        }
    };
    static ExtensionInit _ext_init;
} // namespace

// ── Null texture loader (no GPU – we pass raw pixel data to Rust) ─────────────
class RustTextureLoader : public TextureLoader {
public:
    void load(AtlasPage &page, const String &path) override {
        // Store the path string as the renderer object so Rust can load the PNG.
        char *p = new char[path.length() + 1];
        std::strcpy(p, path.buffer());
        page.setRendererObject(p);

        unsigned char header[24] = {};
        std::ifstream png(path.buffer(), std::ios::binary);
        const unsigned char signature[8] = {137, 80, 78, 71, 13, 10, 26, 10};
        if (png.read(reinterpret_cast<char *>(header), sizeof(header))
            && std::memcmp(header, signature, sizeof(signature)) == 0) {
            const auto read_dimension = [&header](int offset) -> unsigned long {
                return (static_cast<unsigned long>(header[offset]) << 24)
                    | (static_cast<unsigned long>(header[offset + 1]) << 16)
                    | (static_cast<unsigned long>(header[offset + 2]) << 8)
                    | static_cast<unsigned long>(header[offset + 3]);
            };
            const unsigned long width = read_dimension(16);
            const unsigned long height = read_dimension(20);
            if (width > 0 && height > 0
                && width <= static_cast<unsigned long>(std::numeric_limits<int>::max())
                && height <= static_cast<unsigned long>(std::numeric_limits<int>::max())) {
                page.width = static_cast<int>(width);
                page.height = static_cast<int>(height);
            }
        }
    }
    void unload(void *texture) override {
        delete[] static_cast<char *>(texture);
    }
};

// ── Opaque-type definitions ───────────────────────────────────────────────────
struct SpineAtlas {
    Atlas            *atlas;
    RustTextureLoader loader;
};
struct SpineSkeletonData {
    SkeletonData              *data;
    AtlasAttachmentLoader     *loader;
    SpineAtlas                *atlas_ref; // non-owning
};
struct SpineSkeleton {
    Skeleton          *skeleton;
    SpineSkeletonData *data_ref; // non-owning
    Skin              *custom_skin; // owned combined skin, if any
};
struct SpineAnimStateData {
    AnimationStateData *data;
};
struct SpineAnimState {
    AnimationState     *state;
};

// ═══════════════════════════════════════════════════════════════════════════════
// Atlas
// ═══════════════════════════════════════════════════════════════════════════════

SpineAtlas *spine_atlas_load(const char *atlas_path) {
    SpineAtlas *sa = new SpineAtlas();
    sa->atlas = new Atlas(atlas_path, &sa->loader);
    if (sa->atlas->getPages().size() == 0) {
        // Loading failed
        delete sa->atlas;
        delete sa;
        return nullptr;
    }
    return sa;
}

void spine_atlas_free(SpineAtlas *atlas) {
    if (!atlas) return;
    delete atlas->atlas;
    delete atlas;
}

int spine_atlas_get_page_count(SpineAtlas *atlas) {
    return atlas ? (int)atlas->atlas->getPages().size() : 0;
}

int spine_atlas_set_page_size(SpineAtlas *atlas, int page_index, int width, int height) {
    if (!atlas || page_index < 0 || page_index >= (int)atlas->atlas->getPages().size()
        || width <= 0 || height <= 0) return -1;
    AtlasPage *page = atlas->atlas->getPages()[page_index];
    page->width = width;
    page->height = height;
    return 0;
}

const char *spine_atlas_get_page_path(SpineAtlas *atlas, int page_index) {
    if (!atlas || page_index < 0 || page_index >= (int)atlas->atlas->getPages().size()) return nullptr;
    return static_cast<const char *>(atlas->atlas->getPages()[page_index]->getRendererObject());
}

// ═══════════════════════════════════════════════════════════════════════════════
// Skeleton data
// ═══════════════════════════════════════════════════════════════════════════════

SpineSkeletonData *spine_skeleton_data_load_json(SpineAtlas *atlas, const char *json_path) {
    if (!atlas || !json_path) return nullptr;
    auto *loader = new AtlasAttachmentLoader(atlas->atlas);
    SkeletonJson json(loader, true /*ownsLoader*/);
    SkeletonData *data = json.readSkeletonDataFile(json_path);
    if (!data) return nullptr;
    auto *sd = new SpineSkeletonData();
    sd->data      = data;
    sd->loader    = nullptr; // loader owned by SkeletonJson, now freed
    sd->atlas_ref = atlas;
    return sd;
}

SpineSkeletonData *spine_skeleton_data_load_binary(SpineAtlas *atlas, const char *skel_path) {
    if (!atlas || !skel_path) return nullptr;
    auto *loader = new AtlasAttachmentLoader(atlas->atlas);
    SkeletonBinary binary(loader, true);
    SkeletonData *data = binary.readSkeletonDataFile(skel_path);
    if (!data) return nullptr;
    auto *sd = new SpineSkeletonData();
    sd->data      = data;
    sd->loader    = nullptr;
    sd->atlas_ref = atlas;
    return sd;
}

void spine_skeleton_data_free(SpineSkeletonData *data) {
    if (!data) return;
    delete data->data;
    delete data;
}

// ═══════════════════════════════════════════════════════════════════════════════
// Skeleton instance
// ═══════════════════════════════════════════════════════════════════════════════

SpineSkeleton *spine_skeleton_create(SpineSkeletonData *data) {
    if (!data) return nullptr;
    auto *ss = new SpineSkeleton();
    ss->skeleton    = new Skeleton(data->data);
    ss->data_ref    = data;
    ss->custom_skin = nullptr;
    return ss;
}

void spine_skeleton_free(SpineSkeleton *sk) {
    if (!sk) return;
    if (sk->custom_skin) delete sk->custom_skin;
    delete sk->skeleton;
    delete sk;
}

void spine_skeleton_update_world_transform(SpineSkeleton *sk) {
    if (sk) sk->skeleton->updateWorldTransform();
}

void spine_skeleton_set_to_setup_pose(SpineSkeleton *sk) {
    if (sk) sk->skeleton->setToSetupPose();
}

int spine_skeleton_set_skins(SpineSkeleton *sk, const char **skin_names, int count) {
    if (!sk || !sk->skeleton) return -1;
    SkeletonData *data = sk->skeleton->getData();
    if (!data) return -1;

    if (sk->custom_skin) {
        delete sk->custom_skin;
        sk->custom_skin = nullptr;
    }

    if (count <= 0) {
        if (data->getDefaultSkin()) {
            sk->skeleton->setSkin(data->getDefaultSkin());
        } else {
            sk->skeleton->setSkin((Skin*)nullptr);
        }
    } else if (count == 1) {
        Skin *found = data->findSkin(skin_names[0]);
        if (found) {
            sk->skeleton->setSkin(found);
        } else if (data->getDefaultSkin()) {
            sk->skeleton->setSkin(data->getDefaultSkin());
        }
    } else {
        sk->custom_skin = new Skin("combined_skin");
        if (data->getDefaultSkin()) {
            sk->custom_skin->addSkin(data->getDefaultSkin());
        }
        for (int i = 0; i < count; i++) {
            Skin *s = data->findSkin(skin_names[i]);
            if (s && s != data->getDefaultSkin()) {
                sk->custom_skin->addSkin(s);
            }
        }
        sk->skeleton->setSkin(sk->custom_skin);
    }

    sk->skeleton->setSlotsToSetupPose();
    sk->skeleton->updateWorldTransform();
    return 0;
}

// ═══════════════════════════════════════════════════════════════════════════════
// Inspection
// ═══════════════════════════════════════════════════════════════════════════════

int spine_skeleton_get_bone_count(SpineSkeleton *sk) {
    return sk ? (int)sk->skeleton->getBones().size() : 0;
}
int spine_skeleton_get_slot_count(SpineSkeleton *sk) {
    return sk ? (int)sk->skeleton->getSlots().size() : 0;
}
int spine_skeleton_get_skin_count(SpineSkeletonData *data) {
    return data ? (int)data->data->getSkins().size() : 0;
}
int spine_skeleton_get_anim_count(SpineSkeletonData *data) {
    return data ? (int)data->data->getAnimations().size() : 0;
}

int spine_skeleton_get_bones(SpineSkeleton *sk, SpineBoneInfo *out, int max) {
    if (!sk) return 0;
    auto &bones = sk->skeleton->getBones();
    int n = (int)bones.size() < max ? (int)bones.size() : max;
    for (int i = 0; i < n; i++) {
        Bone *b = bones[i];
        out[i].name         = b->getData().getName().buffer();
        out[i].x            = b->getX();
        out[i].y            = b->getY();
        out[i].rotation     = b->getRotation();
        out[i].scaleX       = b->getScaleX();
        out[i].scaleY       = b->getScaleY();
        out[i].shearX       = b->getShearX();
        out[i].shearY       = b->getShearY();
        out[i].length       = b->getData().getLength();
        out[i].parent_index = b->getParent() ? b->getParent()->getData().getIndex() : -1;
        out[i].world_x      = b->getWorldX();
        out[i].world_y      = b->getWorldY();
        out[i].a            = b->getA();
        out[i].b            = b->getB();
        out[i].c            = b->getC();
        out[i].d            = b->getD();
        out[i].color        = b->getData().getColor();
    }
    return n;
}

int spine_skeleton_data_get_ik_bone_flags(SpineSkeletonData *data, int *out_flags, int max_bones) {
    if (!data || !data->data || !out_flags || max_bones <= 0) return 0;
    for (int i = 0; i < max_bones; i++) {
        out_flags[i] = 0;
    }
    auto &ik = data->data->getIkConstraints();
    for (size_t c = 0; c < ik.size(); c++) {
        auto &bones = ik[c]->getBones();
        for (size_t b = 0; b < bones.size(); b++) {
            int idx = bones[b]->getIndex();
            if (idx >= 0 && idx < max_bones) {
                out_flags[idx] = 1;
            }
        }
    }
    return 1;
}

static const char *resolve_attachment_placeholder_name(Skeleton *skeleton, Slot *slot, Attachment *att) {
    if (!skeleton || !slot || !att) return att ? att->getName().buffer() : nullptr;
    int slot_index = slot->getData().getIndex();
    auto find_in_skin = [&](Skin *skin) -> const char * {
        if (!skin) return nullptr;
        auto entries = skin->getAttachments();
        while (entries.hasNext()) {
            auto &entry = entries.next();
            if ((int)entry._slotIndex == slot_index && entry._attachment == att) {
                return entry._name.buffer();
            }
        }
        return nullptr;
    };
    if (const char *hit = find_in_skin(skeleton->getSkin())) {
        return hit;
    }
    if (skeleton->getData()) {
        if (const char *hit = find_in_skin(skeleton->getData()->getDefaultSkin())) {
            return hit;
        }
    }
    const String &setup_att = slot->getData().getAttachmentName();
    if (setup_att.length() > 0 && skeleton->getAttachment(slot_index, setup_att) == att) {
        return setup_att.buffer();
    }
    return att->getName().buffer();
}

int spine_skeleton_get_slots(SpineSkeleton *sk, SpineSlotInfo *out, int max) {
    if (!sk) return 0;
    auto &slots = sk->skeleton->getSlots();
    int n = (int)slots.size() < max ? (int)slots.size() : max;
    for (int i = 0; i < n; i++) {
        Slot *s = slots[i];
        out[i].name            = s->getData().getName().buffer();
        out[i].bone_name       = s->getData().getBoneData().getName().buffer();
        Attachment *att        = s->getAttachment();
        out[i].attachment_name = att ? resolve_attachment_placeholder_name(sk->skeleton, s, att) : nullptr;
        Color &c               = s->getColor();
        out[i].color = { c.r, c.g, c.b, c.a };
    }
    return n;
}

int spine_skeleton_get_skins(SpineSkeletonData *data, SpineSkinInfo *out, int max) {
    if (!data) return 0;
    auto &skins = data->data->getSkins();
    int n = (int)skins.size() < max ? (int)skins.size() : max;
    for (int i = 0; i < n; i++) {
        out[i].name = skins[i]->getName().buffer();
    }
    return n;
}

int spine_skeleton_get_anims(SpineSkeletonData *data, SpineAnimInfo *out, int max) {
    if (!data) return 0;
    auto &anims = data->data->getAnimations();
    int n = (int)anims.size() < max ? (int)anims.size() : max;
    for (int i = 0; i < n; i++) {
        out[i].name     = anims[i]->getName().buffer();
        out[i].duration = anims[i]->getDuration();
    }
    return n;
}

static const char *attachment_type_name(Attachment *att) {
    if (!att) return "unknown";
    if (att->getRTTI().isExactly(RegionAttachment::rtti)) return "region";
    if (att->getRTTI().isExactly(MeshAttachment::rtti)) {
        auto *mesh = static_cast<MeshAttachment *>(att);
        return mesh->getParentMesh() ? "linkedmesh" : "mesh";
    }
    if (att->getRTTI().isExactly(BoundingBoxAttachment::rtti)) return "boundingbox";
    if (att->getRTTI().isExactly(PathAttachment::rtti)) return "path";
    if (att->getRTTI().isExactly(PointAttachment::rtti)) return "point";
    if (att->getRTTI().isExactly(ClippingAttachment::rtti)) return "clipping";
    return "unknown";
}

int spine_skeleton_data_get_skin_attachment_count(SpineSkeletonData *data) {
    if (!data || !data->data) return 0;
    int total = 0;
    auto &skins = data->data->getSkins();
    for (int i = 0; i < (int)skins.size(); ++i) {
        auto entries = skins[i]->getAttachments();
        while (entries.hasNext()) {
            entries.next();
            ++total;
        }
    }
    return total;
}

int spine_skeleton_data_get_skin_attachments(SpineSkeletonData *data, SpineSkinAttachmentInfo *out, int max) {
    if (!data || !data->data || !out || max <= 0) return 0;
    int written = 0;
    auto &skins = data->data->getSkins();
    auto &slots = data->data->getSlots();
    for (int i = 0; i < (int)skins.size() && written < max; ++i) {
        Skin *skin = skins[i];
        auto entries = skin->getAttachments();
        while (entries.hasNext() && written < max) {
            auto &entry = entries.next();
            if (entry._slotIndex >= slots.size()) continue;
            out[written].skin_name = skin->getName().buffer();
            out[written].slot_name = slots[entry._slotIndex]->getName().buffer();
            out[written].attachment_name = entry._name.buffer();
            out[written].attachment_type = attachment_type_name(entry._attachment);
            ++written;
        }
    }
    return written;
}

// ═══════════════════════════════════════════════════════════════════════════════
// Bone mutations
// ═══════════════════════════════════════════════════════════════════════════════

static Bone *find_bone(SpineSkeleton *sk, const char *name) {
    if (!sk) return nullptr;
    return sk->skeleton->findBone(name);
}

static BoneData *find_bone_data(SpineSkeleton *sk, const char *name) {
    return sk ? sk->data_ref->data->findBone(name) : nullptr;
}

int spine_bone_set_x(SpineSkeleton *sk, const char *bone, float v) {
    auto *b = find_bone(sk, bone);
    auto *data = find_bone_data(sk, bone);
    if (!b || !data) return -1;
    b->setX(v); data->setX(v); return 0;
}
int spine_bone_set_y(SpineSkeleton *sk, const char *bone, float v) {
    auto *b = find_bone(sk, bone);
    auto *data = find_bone_data(sk, bone);
    if (!b || !data) return -1;
    b->setY(v); data->setY(v); return 0;
}
int spine_bone_set_rotation(SpineSkeleton *sk, const char *bone, float v) {
    auto *b = find_bone(sk, bone);
    auto *data = find_bone_data(sk, bone);
    if (!b || !data) return -1;
    b->setRotation(v); data->setRotation(v); return 0;
}
int spine_bone_set_scale_x(SpineSkeleton *sk, const char *bone, float v) {
    auto *b = find_bone(sk, bone);
    auto *data = find_bone_data(sk, bone);
    if (!b || !data) return -1;
    b->setScaleX(v); data->setScaleX(v); return 0;
}
int spine_bone_set_scale_y(SpineSkeleton *sk, const char *bone, float v) {
    auto *b = find_bone(sk, bone);
    auto *data = find_bone_data(sk, bone);
    if (!b || !data) return -1;
    b->setScaleY(v); data->setScaleY(v); return 0;
}
int spine_bone_set_pose_transform(SpineSkeleton *sk, const char *bone,
                                  float x, float y, float rotation,
                                  float scale_x, float scale_y) {
    auto *b = find_bone(sk, bone);
    if (!b) return -1;
    b->setX(x);
    b->setY(y);
    b->setRotation(rotation);
    b->setScaleX(scale_x);
    b->setScaleY(scale_y);
    return 0;
}
int spine_bone_set_shear_x(SpineSkeleton *sk, const char *bone, float v) {
    auto *b = find_bone(sk, bone);
    auto *data = find_bone_data(sk, bone);
    if (!b || !data) return -1;
    b->setShearX(v); data->setShearX(v); return 0;
}
int spine_bone_set_shear_y(SpineSkeleton *sk, const char *bone, float v) {
    auto *b = find_bone(sk, bone);
    auto *data = find_bone_data(sk, bone);
    if (!b || !data) return -1;
    b->setShearY(v); data->setShearY(v); return 0;
}

int spine_bone_set_length(SpineSkeletonData *data, const char *bone_name, float v) {
    if (!data) return -1;
    BoneData *bd = data->data->findBone(bone_name);
    if (!bd) return -1;
    bd->setLength(v);
    return 0;
}

// ═══════════════════════════════════════════════════════════════════════════════
// Slot mutations
// ═══════════════════════════════════════════════════════════════════════════════

int spine_slot_set_color(SpineSkeleton *sk, const char *slot_name,
                         float r, float g, float b, float a) {
    if (!sk) return -1;
    Slot *s = sk->skeleton->findSlot(slot_name);
    SlotData *data = sk->data_ref->data->findSlot(slot_name);
    if (!s || !data) return -1;
    s->getColor().set(r, g, b, a);
    data->getColor().set(r, g, b, a);
    return 0;
}

int spine_slot_set_attachment(SpineSkeleton *sk, const char *slot_name,
                              const char *attachment_name) {
    if (!sk) return -1;
    Slot *s = sk->skeleton->findSlot(slot_name);
    SlotData *data = sk->data_ref->data->findSlot(slot_name);
    if (!s || !data) return -1;
    if (!attachment_name || attachment_name[0] == '\0') {
        s->setAttachment(nullptr);
        data->setAttachmentName(String(""));
    } else {
        int slot_index = s->getData().getIndex();
        Attachment *att = sk->skeleton->getAttachment(
            slot_index, attachment_name);
        if (!att) {
            bool found_in_any_skin = false;
            auto &skins = sk->data_ref->data->getSkins();
            for (size_t i = 0; i < skins.size(); ++i) {
                if (skins[i] && skins[i]->getAttachment(slot_index, attachment_name) != nullptr) {
                    found_in_any_skin = true;
                    break;
                }
            }
            if (!found_in_any_skin) return -1;
            s->setAttachment(nullptr);
            data->setAttachmentName(String(attachment_name));
            return 0;
        }
        s->setAttachment(att);
        data->setAttachmentName(String(attachment_name));
    }
    return 0;
}

// ═══════════════════════════════════════════════════════════════════════════════
// Animation state
// ═══════════════════════════════════════════════════════════════════════════════

SpineAnimStateData *spine_anim_state_data_create(SpineSkeletonData *data) {
    if (!data) return nullptr;
    auto *d = new SpineAnimStateData();
    d->data = new AnimationStateData(data->data);
    return d;
}
void spine_anim_state_data_free(SpineAnimStateData *d) {
    if (!d) return;
    delete d->data;
    delete d;
}

SpineAnimState *spine_anim_state_create(SpineAnimStateData *data) {
    if (!data) return nullptr;
    auto *s = new SpineAnimState();
    s->state = new AnimationState(data->data);
    return s;
}
void spine_anim_state_free(SpineAnimState *state) {
    if (!state) return;
    delete state->state;
    delete state;
}

int spine_anim_state_set_animation(SpineAnimState *state, const char *anim_name, int loop) {
    if (!state) return -1;
    TrackEntry *te = state->state->setAnimation(0, anim_name, loop != 0);
    return te ? 0 : -1;
}

int spine_anim_state_set_animation_at(SpineAnimState *state, SpineSkeleton *sk, const char *anim_name, int loop, float start_time) {
    if (!state || !sk || !anim_name || !anim_name[0]) return -1;
    Animation *anim = sk->skeleton->getData()->findAnimation(anim_name);
    if (!anim) return -1;
    state->state->clearTracks();
    sk->skeleton->setToSetupPose();
    TrackEntry *te = state->state->setAnimation(0, anim, loop != 0);
    if (!te) return -1;
    if (start_time < 0.0f) start_time = 0.0f;
    te->setTrackTime(start_time);
    te->setMixDuration(0.0f);
    state->state->update(0.0f);
    state->state->apply(*sk->skeleton);
    sk->skeleton->updateWorldTransform();
    return 0;
}

int spine_anim_state_set_time(SpineAnimState *state, SpineSkeleton *sk, const char *anim_name, float time) {
    if (!state || !sk || !anim_name || !anim_name[0]) return -1;
    Animation *anim = sk->skeleton->getData()->findAnimation(anim_name);
    if (!anim) return -1;
    if (time < 0.0f) time = 0.0f;
    state->state->clearTracks();
    sk->skeleton->setToSetupPose();
    anim->apply(*sk->skeleton, time, time, false, nullptr, 1.0f, MixBlend_First, MixDirection_In);
    sk->skeleton->updateWorldTransform();
    return 0;
}

void spine_anim_state_update(SpineAnimState *state, float delta) {
    if (state) state->state->update(delta);
}

void spine_anim_state_apply(SpineAnimState *state, SpineSkeleton *sk) {
    if (state && sk) state->state->apply(*sk->skeleton);
}

// ═══════════════════════════════════════════════════════════════════════════════
// Serialization helpers (JSON & Binary .skel)
// ═══════════════════════════════════════════════════════════════════════════════

static FILE *open_utf8_wb(const char *out_path) {
    if (!out_path || !out_path[0]) return nullptr;
#ifdef _WIN32
    int wlen = MultiByteToWideChar(CP_UTF8, 0, out_path, -1, nullptr, 0);
    if (wlen <= 0) return nullptr;
    std::wstring wpath(static_cast<size_t>(wlen), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, out_path, -1, &wpath[0], wlen);
    return _wfopen(wpath.c_str(), L"wb");
#else
    return std::fopen(out_path, "wb");
#endif
}

static void write_json_string(FILE *f, const char *s) {
    if (!s) {
        fputs("null", f);
        return;
    }
    fputc('"', f);
    for (const unsigned char *p = reinterpret_cast<const unsigned char *>(s); *p; ++p) {
        unsigned char c = *p;
        switch (c) {
            case '"':  fputs("\\\"", f); break;
            case '\\': fputs("\\\\", f); break;
            case '\b': fputs("\\b", f); break;
            case '\f': fputs("\\f", f); break;
            case '\n': fputs("\\n", f); break;
            case '\r': fputs("\\r", f); break;
            case '\t': fputs("\\t", f); break;
            default:
                if (c < 0x20) {
                    fprintf(f, "\\u%04x", static_cast<unsigned int>(c));
                } else {
                    fputc(static_cast<int>(c), f);
                }
                break;
        }
    }
    fputc('"', f);
}

static void write_json_float(FILE *f, float v) {
    if (!std::isfinite(v) || std::fabs(v) == 0.0f) {
        fputc('0', f);
        return;
    }
    char buf[64];
    std::snprintf(buf, sizeof(buf), "%.9g", static_cast<double>(v));
    if (std::strcmp(buf, "-0") == 0) {
        fputc('0', f);
    } else {
        fputs(buf, f);
    }
}

namespace spine {

namespace {

struct SkinSlotBucket {
    size_t slotIndex;
    std::vector<Skin::AttachmentMap::Entry> items;
};

std::vector<SkinSlotBucket> collectSkinSlots(Skin *skin) {
    std::vector<SkinSlotBucket> result;
    if (!skin) return result;
    std::unordered_map<size_t, size_t> indexBySlot;
    auto entries = skin->getAttachments();
    while (entries.hasNext()) {
        auto &entry = entries.next();
        if (!entry._attachment) continue;
        auto it = indexBySlot.find(entry._slotIndex);
        if (it == indexBySlot.end()) {
            size_t pos = result.size();
            indexBySlot.emplace(entry._slotIndex, pos);
            result.push_back({entry._slotIndex, {}});
            result[pos].items.push_back(entry);
        } else {
            result[it->second].items.push_back(entry);
        }
    }
    return result;
}

bool findParentMeshLocation(SkeletonData *data, MeshAttachment *parentMesh,
                            String &outSkinName, String &outParentKey) {
    if (!data || !parentMesh) return false;
    auto &skins = data->getSkins();
    for (size_t s = 0; s < skins.size(); ++s) {
        auto entries = skins[s]->getAttachments();
        while (entries.hasNext()) {
            auto &entry = entries.next();
            if (entry._attachment == parentMesh) {
                outSkinName = (skins[s] == data->getDefaultSkin())
                    ? String("")
                    : skins[s]->getName();
                outParentKey = entry._name;
                return true;
            }
        }
    }
    return false;
}

bool findAttachmentSkinAndKey(SkeletonData *data, VertexAttachment *va, int slotIndex,
                              Skin *&outSkin, String &outKey) {
    if (!data || !va) return false;
    auto &skins = data->getSkins();
    for (size_t s = 0; s < skins.size(); ++s) {
        auto entries = skins[s]->getAttachments();
        while (entries.hasNext()) {
            auto &entry = entries.next();
            if (static_cast<int>(entry._slotIndex) == slotIndex && entry._attachment == va) {
                outSkin = skins[s];
                outKey = entry._name;
                return true;
            }
        }
    }
    for (size_t s = 0; s < skins.size(); ++s) {
        auto entries = skins[s]->getAttachments();
        while (entries.hasNext()) {
            auto &entry = entries.next();
            if (static_cast<int>(entry._slotIndex) == slotIndex && entry._attachment) {
                auto &rtti = entry._attachment->getRTTI();
                if (rtti.instanceOf(VertexAttachment::rtti)) {
                    VertexAttachment *other = static_cast<VertexAttachment *>(entry._attachment);
                    if (other->getDeformAttachment() == va) {
                        outSkin = skins[s];
                        outKey = entry._name;
                        return true;
                    }
                }
            }
        }
    }
    return false;
}

std::vector<std::pair<int, int>> computeDrawOrderOffsets(size_t slotCount, Vector<int> &order) {
    std::vector<std::pair<int, int>> offsets;
    if (order.size() != slotCount || slotCount == 0) return offsets;
    std::vector<int> pos(slotCount, 0);
    for (size_t p = 0; p < slotCount; ++p) {
        int s = order[p];
        if (s >= 0 && static_cast<size_t>(s) < slotCount) {
            pos[static_cast<size_t>(s)] = static_cast<int>(p);
        }
    }
    std::vector<int> lisLen(slotCount, 1), lisPrev(slotCount, -1);
    int bestLen = 0, bestEnd = -1;
    for (size_t p = 0; p < slotCount; ++p) {
        for (size_t q = 0; q < p; ++q) {
            if (order[q] < order[p] && lisLen[q] + 1 > lisLen[p]) {
                lisLen[p] = lisLen[q] + 1;
                lisPrev[p] = static_cast<int>(q);
            }
        }
        if (lisLen[p] > bestLen) {
            bestLen = lisLen[p];
            bestEnd = static_cast<int>(p);
        }
    }
    std::vector<bool> unchanged(slotCount, false);
    for (int cur = bestEnd; cur != -1; cur = lisPrev[static_cast<size_t>(cur)]) {
        int s = order[static_cast<size_t>(cur)];
        if (s >= 0 && static_cast<size_t>(s) < slotCount) {
            unchanged[static_cast<size_t>(s)] = true;
        }
    }
    for (size_t s = 0; s < slotCount; ++s) {
        if (!unchanged[s]) {
            offsets.push_back({static_cast<int>(s), pos[s] - static_cast<int>(s)});
        }
    }
    return offsets;
}

String computeFallbackHash(const std::vector<uint8_t> *body, SkeletonData *data) {
    uint64_t h1 = 14695981039346656037ULL;
    uint64_t h2 = 0x9e3779b97f4a7c15ULL;
    uint32_t h3 = 0x811c9dc5u;
    auto mixByte = [&](uint8_t b) {
        h1 ^= b;
        h1 *= 1099511628211ULL;
        h2 = (h2 * 6364136223846793005ULL) ^ (static_cast<uint64_t>(b) + 0x9e3779b97f4a7c15ULL);
        h3 = (h3 ^ b) * 16777619u;
    };
    auto mixStr = [&](const String &s) {
        if (s.buffer()) {
            for (size_t i = 0; i < s.length(); ++i) mixByte(static_cast<uint8_t>(s.buffer()[i]));
        }
        mixByte(0xFF);
    };
    if (body && !body->empty()) {
        for (uint8_t b : *body) mixByte(b);
    } else if (data) {
        auto &bones = data->getBones();
        for (size_t i = 0; i < bones.size(); ++i) mixStr(bones[i]->getName());
        auto &slots = data->getSlots();
        for (size_t i = 0; i < slots.size(); ++i) mixStr(slots[i]->getName());
        auto &skins = data->getSkins();
        for (size_t i = 0; i < skins.size(); ++i) mixStr(skins[i]->getName());
        auto &anims = data->getAnimations();
        for (size_t i = 0; i < anims.size(); ++i) mixStr(anims[i]->getName());
    }
    uint8_t digest[20];
    for (int i = 0; i < 8; ++i) digest[i] = static_cast<uint8_t>((h1 >> (i * 8)) & 0xFF);
    for (int i = 0; i < 8; ++i) digest[8 + i] = static_cast<uint8_t>((h2 >> (i * 8)) & 0xFF);
    for (int i = 0; i < 4; ++i) digest[16 + i] = static_cast<uint8_t>((h3 >> (i * 8)) & 0xFF);

    static const char kB64[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    char out[28];
    int o = 0;
    for (int i = 0; i < 20; i += 3) {
        uint32_t v = static_cast<uint32_t>(digest[i]) << 16;
        if (i + 1 < 20) v |= static_cast<uint32_t>(digest[i + 1]) << 8;
        if (i + 2 < 20) v |= static_cast<uint32_t>(digest[i + 2]);
        out[o++] = kB64[(v >> 18) & 63];
        out[o++] = kB64[(v >> 12) & 63];
        if (i + 1 < 20) out[o++] = kB64[(v >> 6) & 63];
        if (i + 2 < 20) out[o++] = kB64[v & 63];
    }
    out[o] = '\0';
    return String(out);
}

String ensureExportHash(SkeletonData *data, const std::vector<uint8_t> *body) {
    if (data && !data->getHash().isEmpty()) return data->getHash();
    return computeFallbackHash(body, data);
}

String ensureExportVersion(SkeletonData *data) {
    if (data && !data->getVersion().isEmpty()) return data->getVersion();
    return String("3.8.75");
}

const char *transformModeName(TransformMode m) {
    switch (m) {
        case TransformMode_OnlyTranslation:        return "onlyTranslation";
        case TransformMode_NoRotationOrReflection: return "noRotationOrReflection";
        case TransformMode_NoScale:                return "noScale";
        case TransformMode_NoScaleOrReflection:    return "noScaleOrReflection";
        default:                                   return "normal";
    }
}

const char *blendModeName(BlendMode m) {
    switch (m) {
        case BlendMode_Additive: return "additive";
        case BlendMode_Multiply: return "multiply";
        case BlendMode_Screen:   return "screen";
        default:                 return "normal";
    }
}

const char *positionModeName(PositionMode m) {
    return (m == PositionMode_Fixed) ? "fixed" : "percent";
}

const char *spacingModeName(SpacingMode m) {
    switch (m) {
        case SpacingMode_Fixed:   return "fixed";
        case SpacingMode_Percent: return "percent";
        default:                  return "length";
    }
}

const char *rotateModeName(RotateMode m) {
    switch (m) {
        case RotateMode_Chain:      return "chain";
        case RotateMode_ChainScale: return "chainScale";
        default:                    return "tangent";
    }
}

void writeHexColorRgba(FILE *f, const Color &c) {
    auto cb = [](float v) -> unsigned int {
        if (v <= 0.0f) return 0;
        if (v >= 1.0f) return 255;
        return static_cast<unsigned int>(v * 255.0f + 0.5f);
    };
    fprintf(f, "\"%02x%02x%02x%02x\"", cb(c.r), cb(c.g), cb(c.b), cb(c.a));
}

void writeHexColorRgb(FILE *f, const Color &c) {
    auto cb = [](float v) -> unsigned int {
        if (v <= 0.0f) return 0;
        if (v >= 1.0f) return 255;
        return static_cast<unsigned int>(v * 255.0f + 0.5f);
    };
    fprintf(f, "\"%02x%02x%02x\"", cb(c.r), cb(c.g), cb(c.b));
}

void writeJsonVertices(FILE *f, VertexAttachment *va) {
    Vector<size_t> &bones = va->getBones();
    Vector<float> &verts = va->getVertices();
    size_t vertexCount = va->getWorldVerticesLength() >> 1;
    fputs("[", f);
    if (bones.size() == 0) {
        size_t len = vertexCount << 1;
        for (size_t i = 0; i < len; ++i) {
            if (i > 0) fputs(", ", f);
            write_json_float(f, i < verts.size() ? verts[i] : 0.0f);
        }
    } else {
        size_t b = 0, v = 0;
        bool first = true;
        for (size_t i = 0; i < vertexCount; ++i) {
            int boneCount = static_cast<int>(b < bones.size() ? bones[b++] : 0);
            if (!first) fputs(", ", f);
            first = false;
            fprintf(f, "%d", boneCount);
            for (int ii = 0; ii < boneCount; ++ii) {
                int boneIdx = static_cast<int>(b < bones.size() ? bones[b++] : 0);
                fprintf(f, ", %d, ", boneIdx);
                write_json_float(f, v < verts.size() ? verts[v++] : 0.0f);
                fputs(", ", f);
                write_json_float(f, v < verts.size() ? verts[v++] : 0.0f);
                fputs(", ", f);
                write_json_float(f, v < verts.size() ? verts[v++] : 0.0f);
            }
        }
    }
    fputs("]", f);
}

void writeJsonFloatVec(FILE *f, Vector<float> &arr, size_t count) {
    fputs("[", f);
    for (size_t i = 0; i < count; ++i) {
        if (i > 0) fputs(", ", f);
        write_json_float(f, i < arr.size() ? arr[i] : 0.0f);
    }
    fputs("]", f);
}

void writeJsonUShortVec(FILE *f, Vector<unsigned short> &arr) {
    fputs("[", f);
    for (size_t i = 0; i < arr.size(); ++i) {
        if (i > 0) fputs(", ", f);
        fprintf(f, "%u", static_cast<unsigned int>(arr[i]));
    }
    fputs("]", f);
}

} // namespace

class SpineBinaryWriter {
public:
    static bool writeSkeletonData(SkeletonData *data, const char *outPath, bool nonessential = true) {
        if (!data || !outPath || !outPath[0]) return false;
        SpineBinaryWriter writer(data);
        return writer.save(outPath, nonessential);
    }

    static bool writeSkeletonDataJson(SkeletonData *sd, const char *outPath) {
        return JsonImpl::writeSkeletonData(sd, outPath);
    }

private:
    static void writeJsonCurve(FILE *f, CurveTimeline *ct, size_t frameIndex) {
        float type = ct->getCurveType(frameIndex);
        if (type == CurveTimeline::STEPPED) {
            fputs(", \"curve\": \"stepped\"", f);
        } else if (type == CurveTimeline::BEZIER) {
            size_t h = frameIndex * 4;
            float cx1 = (h + 3 < ct->_bezierHandles.size()) ? ct->_bezierHandles[h] : 0.0f;
            float cy1 = (h + 3 < ct->_bezierHandles.size()) ? ct->_bezierHandles[h + 1] : 0.0f;
            float cx2 = (h + 3 < ct->_bezierHandles.size()) ? ct->_bezierHandles[h + 2] : 1.0f;
            float cy2 = (h + 3 < ct->_bezierHandles.size()) ? ct->_bezierHandles[h + 3] : 1.0f;
            fputs(", \"curve\": ", f); write_json_float(f, cx1);
            fputs(", \"c2\": ", f); write_json_float(f, cy1);
            fputs(", \"c3\": ", f); write_json_float(f, cx2);
            fputs(", \"c4\": ", f); write_json_float(f, cy2);
        }
    }

    struct JsonImpl {
        static bool writeSkeletonData(SkeletonData *sd, const char *outPath) {
            if (!sd || !outPath || !outPath[0]) return false;
            FILE *f = open_utf8_wb(outPath);
            if (!f) return false;
            JsonImpl writer(sd, f);
            bool ok = writer.writeAll();
            std::fclose(f);
            return ok;
        }

        SkeletonData *_data;
        FILE *_f;

        JsonImpl(SkeletonData *data, FILE *f) : _data(data), _f(f) {}

        static bool isWhite(const Color &c) {
            auto cb = [](float v) -> unsigned int {
                if (v <= 0.0f) return 0;
                if (v >= 1.0f) return 255;
                return static_cast<unsigned int>(v * 255.0f + 0.5f);
            };
            return cb(c.r) == 255 && cb(c.g) == 255 && cb(c.b) == 255 && cb(c.a) == 255;
        }

        void writeAttachment(const String &keyName, Attachment *att) {
        fputs("{", _f);
        bool firstField = true;
        auto sep = [&]() {
            if (!firstField) fputs(", ", _f);
            firstField = false;
        };

        String actualName = att->getName();
        if (actualName != keyName) {
            sep(); fputs("\"name\": ", _f); write_json_string(_f, actualName.buffer());
        }

        if (att->getRTTI().isExactly(RegionAttachment::rtti)) {
            RegionAttachment *r = static_cast<RegionAttachment *>(att);
            if (r->getPath() != actualName) {
                sep(); fputs("\"path\": ", _f); write_json_string(_f, r->getPath().buffer());
            }
            if (r->getX() != 0.0f) { sep(); fputs("\"x\": ", _f); write_json_float(_f, r->getX()); }
            if (r->getY() != 0.0f) { sep(); fputs("\"y\": ", _f); write_json_float(_f, r->getY()); }
            if (r->getScaleX() != 1.0f) { sep(); fputs("\"scaleX\": ", _f); write_json_float(_f, r->getScaleX()); }
            if (r->getScaleY() != 1.0f) { sep(); fputs("\"scaleY\": ", _f); write_json_float(_f, r->getScaleY()); }
            if (r->getRotation() != 0.0f) { sep(); fputs("\"rotation\": ", _f); write_json_float(_f, r->getRotation()); }
            sep(); fputs("\"width\": ", _f); write_json_float(_f, r->getWidth());
            sep(); fputs("\"height\": ", _f); write_json_float(_f, r->getHeight());
            if (!isWhite(r->getColor())) {
                sep(); fputs("\"color\": ", _f); writeHexColorRgba(_f, r->getColor());
            }
        } else if (att->getRTTI().isExactly(BoundingBoxAttachment::rtti)) {
            BoundingBoxAttachment *box = static_cast<BoundingBoxAttachment *>(att);
            sep(); fputs("\"type\": \"boundingbox\"", _f);
            sep(); fprintf(_f, "\"vertexCount\": %zu", box->getWorldVerticesLength() >> 1);
            sep(); fputs("\"vertices\": ", _f); writeJsonVertices(_f, box);
        } else if (att->getRTTI().isExactly(MeshAttachment::rtti)) {
            MeshAttachment *mesh = static_cast<MeshAttachment *>(att);
            if (mesh->getParentMesh() != nullptr) {
                sep(); fputs("\"type\": \"linkedmesh\"", _f);
                if (mesh->getPath() != actualName) {
                    sep(); fputs("\"path\": ", _f); write_json_string(_f, mesh->getPath().buffer());
                }
                if (!isWhite(mesh->getColor())) {
                    sep(); fputs("\"color\": ", _f); writeHexColorRgba(_f, mesh->getColor());
                }
                String skinName, parentKey;
                findParentMeshLocation(_data, mesh->getParentMesh(), skinName, parentKey);
                if (!skinName.isEmpty()) {
                    sep(); fputs("\"skin\": ", _f); write_json_string(_f, skinName.buffer());
                }
                sep(); fputs("\"parent\": ", _f); write_json_string(_f, parentKey.buffer());
                if (mesh->getDeformAttachment() != static_cast<VertexAttachment *>(mesh->getParentMesh())) {
                    sep(); fputs("\"deform\": false", _f);
                }
                sep(); fputs("\"width\": ", _f); write_json_float(_f, mesh->getWidth());
                sep(); fputs("\"height\": ", _f); write_json_float(_f, mesh->getHeight());
            } else {
                sep(); fputs("\"type\": \"mesh\"", _f);
                if (mesh->getPath() != actualName) {
                    sep(); fputs("\"path\": ", _f); write_json_string(_f, mesh->getPath().buffer());
                }
                if (!isWhite(mesh->getColor())) {
                    sep(); fputs("\"color\": ", _f); writeHexColorRgba(_f, mesh->getColor());
                }
                size_t vc = mesh->getWorldVerticesLength() >> 1;
                sep(); fputs("\"uvs\": ", _f); writeJsonFloatVec(_f, mesh->getRegionUVs(), vc << 1);
                sep(); fputs("\"triangles\": ", _f); writeJsonUShortVec(_f, mesh->getTriangles());
                sep(); fputs("\"vertices\": ", _f); writeJsonVertices(_f, mesh);
                sep(); fprintf(_f, "\"hull\": %d", mesh->getHullLength() >> 1);
                if (mesh->getEdges().size() > 0) {
                    sep(); fputs("\"edges\": ", _f); writeJsonUShortVec(_f, mesh->getEdges());
                }
                sep(); fputs("\"width\": ", _f); write_json_float(_f, mesh->getWidth());
                sep(); fputs("\"height\": ", _f); write_json_float(_f, mesh->getHeight());
            }
        } else if (att->getRTTI().isExactly(PathAttachment::rtti)) {
            PathAttachment *p = static_cast<PathAttachment *>(att);
            sep(); fputs("\"type\": \"path\"", _f);
            if (p->isClosed()) { sep(); fputs("\"closed\": true", _f); }
            if (!p->isConstantSpeed()) { sep(); fputs("\"constantSpeed\": false", _f); }
            size_t vc = p->getWorldVerticesLength() >> 1;
            sep(); fprintf(_f, "\"vertexCount\": %zu", vc);
            sep(); fputs("\"vertices\": ", _f); writeJsonVertices(_f, p);
            sep(); fputs("\"lengths\": ", _f); writeJsonFloatVec(_f, p->getLengths(), vc / 3);
        } else if (att->getRTTI().isExactly(PointAttachment::rtti)) {
            PointAttachment *pt = static_cast<PointAttachment *>(att);
            sep(); fputs("\"type\": \"point\"", _f);
            if (pt->getX() != 0.0f) { sep(); fputs("\"x\": ", _f); write_json_float(_f, pt->getX()); }
            if (pt->getY() != 0.0f) { sep(); fputs("\"y\": ", _f); write_json_float(_f, pt->getY()); }
            if (pt->getRotation() != 0.0f) { sep(); fputs("\"rotation\": ", _f); write_json_float(_f, pt->getRotation()); }
        } else if (att->getRTTI().isExactly(ClippingAttachment::rtti)) {
            ClippingAttachment *clip = static_cast<ClippingAttachment *>(att);
            sep(); fputs("\"type\": \"clipping\"", _f);
            if (clip->getEndSlot()) {
                sep(); fputs("\"end\": ", _f); write_json_string(_f, clip->getEndSlot()->getName().buffer());
            }
            sep(); fprintf(_f, "\"vertexCount\": %zu", clip->getWorldVerticesLength() >> 1);
            sep(); fputs("\"vertices\": ", _f); writeJsonVertices(_f, clip);
        }
        fputs("}", _f);
    }

    void writeAnimation(Animation *anim) {
        auto &slots = _data->getSlots();
        auto &bones = _data->getBones();
        auto &iks = _data->getIkConstraints();
        auto &tcs = _data->getTransformConstraints();
        auto &pcs = _data->getPathConstraints();
        auto &timelines = anim->getTimelines();

        std::unordered_map<int, std::vector<Timeline *>> slotTimelines;
        std::vector<int> slotOrder;
        std::unordered_map<int, std::vector<Timeline *>> boneTimelines;
        std::vector<int> boneOrder;
        std::vector<IkConstraintTimeline *> ikTimelines;
        std::vector<TransformConstraintTimeline *> transformTimelines;
        std::unordered_map<int, std::vector<Timeline *>> pathTimelines;
        std::vector<int> pathOrder;

        struct DeformEntry {
            Skin *skin;
            int slotIdx;
            String key;
            DeformTimeline *timeline;
        };
        std::vector<DeformEntry> deformEntries;
        DrawOrderTimeline *drawOrderTimeline = nullptr;
        EventTimeline *eventTimeline = nullptr;

        for (size_t i = 0; i < timelines.size(); ++i) {
            Timeline *t = timelines[i];
            const RTTI &rtti = t->getRTTI();
            if (rtti.isExactly(AttachmentTimeline::rtti)) {
                int s = static_cast<int>(static_cast<AttachmentTimeline *>(t)->getSlotIndex());
                if (slotTimelines.find(s) == slotTimelines.end()) slotOrder.push_back(s);
                slotTimelines[s].push_back(t);
            } else if (rtti.isExactly(ColorTimeline::rtti)) {
                int s = static_cast<ColorTimeline *>(t)->getSlotIndex();
                if (slotTimelines.find(s) == slotTimelines.end()) slotOrder.push_back(s);
                slotTimelines[s].push_back(t);
            } else if (rtti.isExactly(TwoColorTimeline::rtti)) {
                int s = static_cast<TwoColorTimeline *>(t)->_slotIndex;
                if (slotTimelines.find(s) == slotTimelines.end()) slotOrder.push_back(s);
                slotTimelines[s].push_back(t);
            } else if (rtti.isExactly(RotateTimeline::rtti)) {
                int b = static_cast<RotateTimeline *>(t)->getBoneIndex();
                if (boneTimelines.find(b) == boneTimelines.end()) boneOrder.push_back(b);
                boneTimelines[b].push_back(t);
            } else if (rtti.isExactly(TranslateTimeline::rtti)
                    || rtti.isExactly(ScaleTimeline::rtti)
                    || rtti.isExactly(ShearTimeline::rtti)) {
                int b = static_cast<TranslateTimeline *>(t)->_boneIndex;
                if (boneTimelines.find(b) == boneTimelines.end()) boneOrder.push_back(b);
                boneTimelines[b].push_back(t);
            } else if (rtti.isExactly(IkConstraintTimeline::rtti)) {
                ikTimelines.push_back(static_cast<IkConstraintTimeline *>(t));
            } else if (rtti.isExactly(TransformConstraintTimeline::rtti)) {
                transformTimelines.push_back(static_cast<TransformConstraintTimeline *>(t));
            } else if (rtti.isExactly(PathConstraintPositionTimeline::rtti)
                    || rtti.isExactly(PathConstraintSpacingTimeline::rtti)) {
                int pc = static_cast<PathConstraintPositionTimeline *>(t)->_pathConstraintIndex;
                if (pathTimelines.find(pc) == pathTimelines.end()) pathOrder.push_back(pc);
                pathTimelines[pc].push_back(t);
            } else if (rtti.isExactly(PathConstraintMixTimeline::rtti)) {
                int pc = static_cast<PathConstraintMixTimeline *>(t)->_pathConstraintIndex;
                if (pathTimelines.find(pc) == pathTimelines.end()) pathOrder.push_back(pc);
                pathTimelines[pc].push_back(t);
            } else if (rtti.isExactly(DeformTimeline::rtti)) {
                DeformTimeline *dt = static_cast<DeformTimeline *>(t);
                Skin *sk = nullptr;
                String key;
                if (dt->getAttachment() && findAttachmentSkinAndKey(_data, dt->getAttachment(), dt->getSlotIndex(), sk, key)) {
                    deformEntries.push_back({sk, dt->getSlotIndex(), key, dt});
                }
            } else if (rtti.isExactly(DrawOrderTimeline::rtti)) {
                drawOrderTimeline = static_cast<DrawOrderTimeline *>(t);
            } else if (rtti.isExactly(EventTimeline::rtti)) {
                eventTimeline = static_cast<EventTimeline *>(t);
            }
        }

        fputs("{\n", _f);
        bool firstSec = true;
        auto secSep = [&]() {
            if (!firstSec) fputs(",\n", _f);
            firstSec = false;
        };

        if (!slotOrder.empty()) {
            secSep();
            fputs("      \"slots\": {\n", _f);
            for (size_t si = 0; si < slotOrder.size(); ++si) {
                int slotIdx = slotOrder[si];
                fputs("        ", _f);
                write_json_string(_f, slots[static_cast<size_t>(slotIdx)]->getName().buffer());
                fputs(": {\n", _f);
                auto &list = slotTimelines[slotIdx];
                for (size_t ti = 0; ti < list.size(); ++ti) {
                    Timeline *t = list[ti];
                    const RTTI &rtti = t->getRTTI();
                    if (rtti.isExactly(AttachmentTimeline::rtti)) {
                        AttachmentTimeline *at = static_cast<AttachmentTimeline *>(t);
                        fputs("          \"attachment\": [", _f);
                        size_t fc = at->getFrameCount();
                        auto &frames = at->getFrames();
                        auto &names = at->getAttachmentNames();
                        for (size_t fi = 0; fi < fc; ++fi) {
                            if (fi > 0) fputs(", ", _f);
                            fputs("{ \"time\": ", _f); write_json_float(_f, frames[fi]);
                            fputs(", \"name\": ", _f);
                            if (names[fi].isEmpty()) fputs("null", _f);
                            else write_json_string(_f, names[fi].buffer());
                            fputs(" }", _f);
                        }
                        fputs("]", _f);
                    } else if (rtti.isExactly(ColorTimeline::rtti)) {
                        ColorTimeline *ct = static_cast<ColorTimeline *>(t);
                        fputs("          \"color\": [", _f);
                        size_t fc = ct->getFrameCount();
                        auto &frames = ct->getFrames();
                        for (size_t fi = 0; fi < fc; ++fi) {
                            if (fi > 0) fputs(", ", _f);
                            size_t base = fi * ColorTimeline::ENTRIES;
                            Color c(frames[base + 1], frames[base + 2], frames[base + 3], frames[base + 4]);
                            fputs("{ \"time\": ", _f); write_json_float(_f, frames[base]);
                            fputs(", \"color\": ", _f); writeHexColorRgba(_f, c);
                            if (fi + 1 < fc) writeJsonCurve(_f, ct, fi);
                            fputs(" }", _f);
                        }
                        fputs("]", _f);
                    } else if (rtti.isExactly(TwoColorTimeline::rtti)) {
                        TwoColorTimeline *tct = static_cast<TwoColorTimeline *>(t);
                        fputs("          \"twoColor\": [", _f);
                        size_t fc = tct->getFrameCount();
                        auto &frames = tct->_frames;
                        for (size_t fi = 0; fi < fc; ++fi) {
                            if (fi > 0) fputs(", ", _f);
                            size_t base = fi * TwoColorTimeline::ENTRIES;
                            Color c(frames[base + 1], frames[base + 2], frames[base + 3], frames[base + 4]);
                            Color dc(frames[base + 5], frames[base + 6], frames[base + 7], 1.0f);
                            fputs("{ \"time\": ", _f); write_json_float(_f, frames[base]);
                            fputs(", \"light\": ", _f); writeHexColorRgba(_f, c);
                            fputs(", \"dark\": ", _f); writeHexColorRgb(_f, dc);
                            if (fi + 1 < fc) writeJsonCurve(_f, tct, fi);
                            fputs(" }", _f);
                        }
                        fputs("]", _f);
                    }
                    fputs(ti + 1 < list.size() ? ",\n" : "\n", _f);
                }
                fputs(si + 1 < slotOrder.size() ? "        },\n" : "        }\n", _f);
            }
            fputs("      }", _f);
        }

        if (!boneOrder.empty()) {
            secSep();
            fputs("      \"bones\": {\n", _f);
            for (size_t bi = 0; bi < boneOrder.size(); ++bi) {
                int boneIdx = boneOrder[bi];
                fputs("        ", _f);
                write_json_string(_f, bones[static_cast<size_t>(boneIdx)]->getName().buffer());
                fputs(": {\n", _f);
                auto &list = boneTimelines[boneIdx];
                for (size_t ti = 0; ti < list.size(); ++ti) {
                    Timeline *t = list[ti];
                    const RTTI &rtti = t->getRTTI();
                    if (rtti.isExactly(RotateTimeline::rtti)) {
                        RotateTimeline *rt = static_cast<RotateTimeline *>(t);
                        fputs("          \"rotate\": [", _f);
                        size_t fc = rt->getFrameCount();
                        auto &frames = rt->getFrames();
                        for (size_t fi = 0; fi < fc; ++fi) {
                            if (fi > 0) fputs(", ", _f);
                            fputs("{ \"time\": ", _f); write_json_float(_f, frames[fi * RotateTimeline::ENTRIES]);
                            fputs(", \"angle\": ", _f); write_json_float(_f, frames[fi * RotateTimeline::ENTRIES + 1]);
                            if (fi + 1 < fc) writeJsonCurve(_f, rt, fi);
                            fputs(" }", _f);
                        }
                        fputs("]", _f);
                    } else {
                        TranslateTimeline *tt = static_cast<TranslateTimeline *>(t);
                        const char *kind = "translate";
                        if (rtti.isExactly(ScaleTimeline::rtti)) kind = "scale";
                        else if (rtti.isExactly(ShearTimeline::rtti)) kind = "shear";
                        fprintf(_f, "          \"%s\": [", kind);
                        size_t fc = tt->getFrameCount();
                        auto &frames = tt->_frames;
                        for (size_t fi = 0; fi < fc; ++fi) {
                            if (fi > 0) fputs(", ", _f);
                            size_t base = fi * TranslateTimeline::ENTRIES;
                            fputs("{ \"time\": ", _f); write_json_float(_f, frames[base]);
                            fputs(", \"x\": ", _f); write_json_float(_f, frames[base + 1]);
                            fputs(", \"y\": ", _f); write_json_float(_f, frames[base + 2]);
                            if (fi + 1 < fc) writeJsonCurve(_f, tt, fi);
                            fputs(" }", _f);
                        }
                        fputs("]", _f);
                    }
                    fputs(ti + 1 < list.size() ? ",\n" : "\n", _f);
                }
                fputs(bi + 1 < boneOrder.size() ? "        },\n" : "        }\n", _f);
            }
            fputs("      }", _f);
        }

        if (!ikTimelines.empty()) {
            secSep();
            fputs("      \"ik\": {\n", _f);
            for (size_t ii = 0; ii < ikTimelines.size(); ++ii) {
                IkConstraintTimeline *ikt = ikTimelines[ii];
                fputs("        ", _f);
                write_json_string(_f, iks[static_cast<size_t>(ikt->_ikConstraintIndex)]->getName().buffer());
                fputs(": [", _f);
                size_t fc = ikt->getFrameCount();
                auto &frames = ikt->_frames;
                for (size_t fi = 0; fi < fc; ++fi) {
                    if (fi > 0) fputs(", ", _f);
                    size_t base = fi * IkConstraintTimeline::ENTRIES;
                    fputs("{ \"time\": ", _f); write_json_float(_f, frames[base]);
                    fputs(", \"mix\": ", _f); write_json_float(_f, frames[base + 1]);
                    fputs(", \"softness\": ", _f); write_json_float(_f, frames[base + 2]);
                    fprintf(_f, ", \"bendPositive\": %s, \"compress\": %s, \"stretch\": %s",
                            frames[base + 3] >= 0.0f ? "true" : "false",
                            frames[base + 4] != 0.0f ? "true" : "false",
                            frames[base + 5] != 0.0f ? "true" : "false");
                    if (fi + 1 < fc) writeJsonCurve(_f, ikt, fi);
                    fputs(" }", _f);
                }
                fputs(ii + 1 < ikTimelines.size() ? "],\n" : "]\n", _f);
            }
            fputs("      }", _f);
        }

        if (!transformTimelines.empty()) {
            secSep();
            fputs("      \"transform\": {\n", _f);
            for (size_t ti = 0; ti < transformTimelines.size(); ++ti) {
                TransformConstraintTimeline *tct = transformTimelines[ti];
                fputs("        ", _f);
                write_json_string(_f, tcs[static_cast<size_t>(tct->_transformConstraintIndex)]->getName().buffer());
                fputs(": [", _f);
                size_t fc = tct->getFrameCount();
                auto &frames = tct->_frames;
                for (size_t fi = 0; fi < fc; ++fi) {
                    if (fi > 0) fputs(", ", _f);
                    size_t base = fi * TransformConstraintTimeline::ENTRIES;
                    fputs("{ \"time\": ", _f); write_json_float(_f, frames[base]);
                    fputs(", \"rotateMix\": ", _f); write_json_float(_f, frames[base + 1]);
                    fputs(", \"translateMix\": ", _f); write_json_float(_f, frames[base + 2]);
                    fputs(", \"scaleMix\": ", _f); write_json_float(_f, frames[base + 3]);
                    fputs(", \"shearMix\": ", _f); write_json_float(_f, frames[base + 4]);
                    if (fi + 1 < fc) writeJsonCurve(_f, tct, fi);
                    fputs(" }", _f);
                }
                fputs(ti + 1 < transformTimelines.size() ? "],\n" : "]\n", _f);
            }
            fputs("      }", _f);
        }

        if (!pathOrder.empty()) {
            secSep();
            fputs("      \"path\": {\n", _f);
            for (size_t pi = 0; pi < pathOrder.size(); ++pi) {
                int pcIdx = pathOrder[pi];
                fputs("        ", _f);
                write_json_string(_f, pcs[static_cast<size_t>(pcIdx)]->getName().buffer());
                fputs(": {\n", _f);
                auto &list = pathTimelines[pcIdx];
                for (size_t ti = 0; ti < list.size(); ++ti) {
                    Timeline *t = list[ti];
                    const RTTI &rtti = t->getRTTI();
                    if (rtti.isExactly(PathConstraintMixTimeline::rtti)) {
                        PathConstraintMixTimeline *pmt = static_cast<PathConstraintMixTimeline *>(t);
                        fputs("          \"mix\": [", _f);
                        size_t fc = pmt->getFrameCount();
                        auto &frames = pmt->_frames;
                        for (size_t fi = 0; fi < fc; ++fi) {
                            if (fi > 0) fputs(", ", _f);
                            size_t base = fi * PathConstraintMixTimeline::ENTRIES;
                            fputs("{ \"time\": ", _f); write_json_float(_f, frames[base]);
                            fputs(", \"rotateMix\": ", _f); write_json_float(_f, frames[base + 1]);
                            fputs(", \"translateMix\": ", _f); write_json_float(_f, frames[base + 2]);
                            if (fi + 1 < fc) writeJsonCurve(_f, pmt, fi);
                            fputs(" }", _f);
                        }
                        fputs("]", _f);
                    } else {
                        PathConstraintPositionTimeline *pt = static_cast<PathConstraintPositionTimeline *>(t);
                        const char *kind = rtti.isExactly(PathConstraintSpacingTimeline::rtti) ? "spacing" : "position";
                        fprintf(_f, "          \"%s\": [", kind);
                        size_t fc = pt->getFrameCount();
                        auto &frames = pt->_frames;
                        for (size_t fi = 0; fi < fc; ++fi) {
                            if (fi > 0) fputs(", ", _f);
                            size_t base = fi * PathConstraintPositionTimeline::ENTRIES;
                            fputs("{ \"time\": ", _f); write_json_float(_f, frames[base]);
                            fprintf(_f, ", \"%s\": ", kind); write_json_float(_f, frames[base + 1]);
                            if (fi + 1 < fc) writeJsonCurve(_f, pt, fi);
                            fputs(" }", _f);
                        }
                        fputs("]", _f);
                    }
                    fputs(ti + 1 < list.size() ? ",\n" : "\n", _f);
                }
                fputs(pi + 1 < pathOrder.size() ? "        },\n" : "        }\n", _f);
            }
            fputs("      }", _f);
        }

        if (!deformEntries.empty()) {
            secSep();
            std::unordered_map<Skin *, std::unordered_map<int, std::vector<DeformEntry>>> tree;
            std::vector<Skin *> skinOrder;
            for (const auto &de : deformEntries) {
                if (tree.find(de.skin) == tree.end()) skinOrder.push_back(de.skin);
                tree[de.skin][de.slotIdx].push_back(de);
            }
            fputs("      \"deform\": {\n", _f);
            for (size_t si = 0; si < skinOrder.size(); ++si) {
                Skin *sk = skinOrder[si];
                fputs("        ", _f);
                write_json_string(_f, sk->getName().buffer());
                fputs(": {\n", _f);
                auto &slotMap = tree[sk];
                size_t sCounter = 0;
                for (const auto &slotKv : slotMap) {
                    fputs("          ", _f);
                    write_json_string(_f, slots[static_cast<size_t>(slotKv.first)]->getName().buffer());
                    fputs(": {\n", _f);
                    const auto &atts = slotKv.second;
                    for (size_t ai = 0; ai < atts.size(); ++ai) {
                        const auto &de = atts[ai];
                        fputs("            ", _f);
                        write_json_string(_f, de.key.buffer());
                        fputs(": [", _f);
                        DeformTimeline *dt = de.timeline;
                        VertexAttachment *va = dt->getAttachment();
                        bool weighted = va->getBones().size() > 0;
                        Vector<float> &baseVerts = va->getVertices();
                        size_t deformLength = weighted ? (baseVerts.size() / 3 * 2) : baseVerts.size();
                        size_t fc = dt->getFrameCount();
                        auto &frames = dt->getFrames();
                        auto &frameVertices = dt->getVertices();
                        for (size_t fi = 0; fi < fc; ++fi) {
                            if (fi > 0) fputs(", ", _f);
                            fputs("{ \"time\": ", _f); write_json_float(_f, frames[fi]);
                            Vector<float> &fv = frameVertices[fi];
                            std::vector<float> diff(deformLength, 0.0f);
                            for (size_t v = 0; v < deformLength && v < fv.size(); ++v) {
                                diff[v] = weighted ? fv[v] : (fv[v] - (v < baseVerts.size() ? baseVerts[v] : 0.0f));
                            }
                            size_t start = deformLength, endExcl = 0;
                            for (size_t v = 0; v < deformLength; ++v) {
                                if (diff[v] != 0.0f) {
                                    if (start == deformLength) start = v;
                                    endExcl = v + 1;
                                }
                            }
                            if (start < deformLength) {
                                if (start > 0) fprintf(_f, ", \"offset\": %zu", start);
                                fputs(", \"vertices\": [", _f);
                                for (size_t v = start; v < endExcl; ++v) {
                                    if (v > start) fputs(", ", _f);
                                    write_json_float(_f, diff[v]);
                                }
                                fputs("]", _f);
                            }
                            if (fi + 1 < fc) writeJsonCurve(_f, dt, fi);
                            fputs(" }", _f);
                        }
                        fputs(ai + 1 < atts.size() ? "],\n" : "]\n", _f);
                    }
                    ++sCounter;
                    fputs(sCounter < slotMap.size() ? "          },\n" : "          }\n", _f);
                }
                fputs(si + 1 < skinOrder.size() ? "        },\n" : "        }\n", _f);
            }
            fputs("      }", _f);
        }

        if (drawOrderTimeline && drawOrderTimeline->getFrameCount() > 0) {
            secSep();
            fputs("      \"drawOrder\": [", _f);
            size_t fc = drawOrderTimeline->getFrameCount();
            auto &frames = drawOrderTimeline->getFrames();
            auto &orders = drawOrderTimeline->getDrawOrders();
            for (size_t fi = 0; fi < fc; ++fi) {
                if (fi > 0) fputs(", ", _f);
                fputs("{ \"time\": ", _f); write_json_float(_f, frames[fi]);
                auto offsets = computeDrawOrderOffsets(slots.size(), orders[fi]);
                if (!offsets.empty()) {
                    fputs(", \"offsets\": [", _f);
                    for (size_t oi = 0; oi < offsets.size(); ++oi) {
                        if (oi > 0) fputs(", ", _f);
                        fputs("{ \"slot\": ", _f);
                        write_json_string(_f, slots[static_cast<size_t>(offsets[oi].first)]->getName().buffer());
                        fprintf(_f, ", \"offset\": %d }", offsets[oi].second);
                    }
                    fputs("]", _f);
                }
                fputs(" }", _f);
            }
            fputs("]", _f);
        }

        if (eventTimeline && eventTimeline->getFrameCount() > 0) {
            secSep();
            fputs("      \"events\": [", _f);
            auto &events = eventTimeline->getEvents();
            for (size_t fi = 0; fi < events.size(); ++fi) {
                Event *ev = events[fi];
                if (fi > 0) fputs(", ", _f);
                fputs("{ \"time\": ", _f); write_json_float(_f, ev->getTime());
                fputs(", \"name\": ", _f); write_json_string(_f, ev->getData().getName().buffer());
                fprintf(_f, ", \"int\": %d, \"float\": ", ev->getIntValue());
                write_json_float(_f, ev->getFloatValue());
                if (!ev->getStringValue().isEmpty()) {
                    fputs(", \"string\": ", _f); write_json_string(_f, ev->getStringValue().buffer());
                }
                if (!ev->getData().getAudioPath().isEmpty()) {
                    fputs(", \"volume\": ", _f); write_json_float(_f, ev->getVolume());
                    fputs(", \"balance\": ", _f); write_json_float(_f, ev->getBalance());
                }
                fputs(" }", _f);
            }
            fputs("]", _f);
        }

        fputs("\n    }", _f);
    }

    bool writeAll() {
        fputs("{\n", _f);

        // skeleton block
        String hash = ensureExportHash(_data, nullptr);
        String ver = ensureExportVersion(_data);
        float fps = _data->getFps() > 0.0f ? _data->getFps() : 30.0f;
        fputs("  \"skeleton\": {\n", _f);
        fputs("    \"hash\": ", _f); write_json_string(_f, hash.buffer()); fputs(",\n", _f);
        fputs("    \"spine\": ", _f); write_json_string(_f, ver.buffer()); fputs(",\n", _f);
        fputs("    \"x\": ", _f); write_json_float(_f, _data->getX()); fputs(",\n", _f);
        fputs("    \"y\": ", _f); write_json_float(_f, _data->getY()); fputs(",\n", _f);
        fputs("    \"width\": ", _f); write_json_float(_f, _data->getWidth()); fputs(",\n", _f);
        fputs("    \"height\": ", _f); write_json_float(_f, _data->getHeight()); fputs(",\n", _f);
        fputs("    \"fps\": ", _f); write_json_float(_f, fps); fputs(",\n", _f);
        fputs("    \"images\": ", _f);
        write_json_string(_f, _data->getImagesPath().buffer() ? _data->getImagesPath().buffer() : "");
        fputs(",\n", _f);
        fputs("    \"audio\": ", _f);
        write_json_string(_f, _data->getAudioPath().buffer() ? _data->getAudioPath().buffer() : "");
        fputs("\n  },\n", _f);

        // bones
        fputs("  \"bones\": [\n", _f);
        auto &bones = _data->getBones();
        for (size_t i = 0; i < bones.size(); ++i) {
            BoneData *b = bones[i];
            fputs("    { \"name\": ", _f);
            write_json_string(_f, b->getName().buffer());
            if (b->getParent()) {
                fputs(", \"parent\": ", _f);
                write_json_string(_f, b->getParent()->getName().buffer());
            }
            if (b->getLength() != 0.0f) { fputs(", \"length\": ", _f); write_json_float(_f, b->getLength()); }
            if (b->getX() != 0.0f) { fputs(", \"x\": ", _f); write_json_float(_f, b->getX()); }
            if (b->getY() != 0.0f) { fputs(", \"y\": ", _f); write_json_float(_f, b->getY()); }
            if (b->getRotation() != 0.0f) { fputs(", \"rotation\": ", _f); write_json_float(_f, b->getRotation()); }
            if (b->getScaleX() != 1.0f) { fputs(", \"scaleX\": ", _f); write_json_float(_f, b->getScaleX()); }
            if (b->getScaleY() != 1.0f) { fputs(", \"scaleY\": ", _f); write_json_float(_f, b->getScaleY()); }
            if (b->getShearX() != 0.0f) { fputs(", \"shearX\": ", _f); write_json_float(_f, b->getShearX()); }
            if (b->getShearY() != 0.0f) { fputs(", \"shearY\": ", _f); write_json_float(_f, b->getShearY()); }
            if (b->getTransformMode() != TransformMode_Normal) {
                fprintf(_f, ", \"transform\": \"%s\"", transformModeName(b->getTransformMode()));
            }
            if (b->isSkinRequired()) fputs(", \"skin\": true", _f);
            if (b->getColor() != 0x9b9b9bffu) {
                fprintf(_f, ", \"color\": \"%08x\"", b->getColor());
            }
            fputs(i + 1 < bones.size() ? " },\n" : " }\n", _f);
        }
        fputs("  ],\n", _f);

        // slots
        fputs("  \"slots\": [\n", _f);
        auto &slots = _data->getSlots();
        for (size_t i = 0; i < slots.size(); ++i) {
            SlotData *s = slots[i];
            fputs("    { \"name\": ", _f);
            write_json_string(_f, s->getName().buffer());
            fputs(", \"bone\": ", _f);
            write_json_string(_f, s->getBoneData().getName().buffer());
            if (!isWhite(s->getColor())) {
                fputs(", \"color\": ", _f); writeHexColorRgba(_f, s->getColor());
            }
            if (s->hasDarkColor()) {
                fputs(", \"dark\": ", _f); writeHexColorRgb(_f, s->getDarkColor());
            }
            if (!s->getAttachmentName().isEmpty()) {
                fputs(", \"attachment\": ", _f); write_json_string(_f, s->getAttachmentName().buffer());
            }
            if (s->getBlendMode() != BlendMode_Normal) {
                fprintf(_f, ", \"blend\": \"%s\"", blendModeName(s->getBlendMode()));
            }
            fputs(i + 1 < slots.size() ? " },\n" : " }\n", _f);
        }
        fputs("  ]", _f);

        // ik constraints
        auto &iks = _data->getIkConstraints();
        if (iks.size() > 0) {
            fputs(",\n  \"ik\": [\n", _f);
            for (size_t i = 0; i < iks.size(); ++i) {
                IkConstraintData *ik = iks[i];
                fputs("    { \"name\": ", _f); write_json_string(_f, ik->getName().buffer());
                fprintf(_f, ", \"order\": %zu", ik->getOrder());
                if (ik->isSkinRequired()) fputs(", \"skin\": true", _f);
                fputs(", \"bones\": [", _f);
                auto &ikBones = ik->getBones();
                for (size_t bi = 0; bi < ikBones.size(); ++bi) {
                    if (bi > 0) fputs(", ", _f);
                    write_json_string(_f, ikBones[bi]->getName().buffer());
                }
                fputs("]", _f);
                if (ik->getTarget()) {
                    fputs(", \"target\": ", _f); write_json_string(_f, ik->getTarget()->getName().buffer());
                }
                if (ik->getMix() != 1.0f) { fputs(", \"mix\": ", _f); write_json_float(_f, ik->getMix()); }
                if (ik->getSoftness() != 0.0f) { fputs(", \"softness\": ", _f); write_json_float(_f, ik->getSoftness()); }
                if (ik->getBendDirection() < 0) fputs(", \"bendPositive\": false", _f);
                if (ik->getCompress()) fputs(", \"compress\": true", _f);
                if (ik->getStretch()) fputs(", \"stretch\": true", _f);
                if (ik->getUniform()) fputs(", \"uniform\": true", _f);
                fputs(i + 1 < iks.size() ? " },\n" : " }\n", _f);
            }
            fputs("  ]", _f);
        }

        // transform constraints
        auto &tcs = _data->getTransformConstraints();
        if (tcs.size() > 0) {
            fputs(",\n  \"transform\": [\n", _f);
            for (size_t i = 0; i < tcs.size(); ++i) {
                TransformConstraintData *tc = tcs[i];
                fputs("    { \"name\": ", _f); write_json_string(_f, tc->getName().buffer());
                fprintf(_f, ", \"order\": %zu", tc->getOrder());
                if (tc->isSkinRequired()) fputs(", \"skin\": true", _f);
                fputs(", \"bones\": [", _f);
                auto &tcBones = tc->getBones();
                for (size_t bi = 0; bi < tcBones.size(); ++bi) {
                    if (bi > 0) fputs(", ", _f);
                    write_json_string(_f, tcBones[bi]->getName().buffer());
                }
                fputs("]", _f);
                if (tc->getTarget()) {
                    fputs(", \"target\": ", _f); write_json_string(_f, tc->getTarget()->getName().buffer());
                }
                if (tc->isLocal()) fputs(", \"local\": true", _f);
                if (tc->isRelative()) fputs(", \"relative\": true", _f);
                if (tc->getOffsetRotation() != 0.0f) { fputs(", \"rotation\": ", _f); write_json_float(_f, tc->getOffsetRotation()); }
                if (tc->getOffsetX() != 0.0f) { fputs(", \"x\": ", _f); write_json_float(_f, tc->getOffsetX()); }
                if (tc->getOffsetY() != 0.0f) { fputs(", \"y\": ", _f); write_json_float(_f, tc->getOffsetY()); }
                if (tc->getOffsetScaleX() != 0.0f) { fputs(", \"scaleX\": ", _f); write_json_float(_f, tc->getOffsetScaleX()); }
                if (tc->getOffsetScaleY() != 0.0f) { fputs(", \"scaleY\": ", _f); write_json_float(_f, tc->getOffsetScaleY()); }
                if (tc->getOffsetShearY() != 0.0f) { fputs(", \"shearY\": ", _f); write_json_float(_f, tc->getOffsetShearY()); }
                if (tc->getRotateMix() != 1.0f) { fputs(", \"rotateMix\": ", _f); write_json_float(_f, tc->getRotateMix()); }
                if (tc->getTranslateMix() != 1.0f) { fputs(", \"translateMix\": ", _f); write_json_float(_f, tc->getTranslateMix()); }
                if (tc->getScaleMix() != 1.0f) { fputs(", \"scaleMix\": ", _f); write_json_float(_f, tc->getScaleMix()); }
                if (tc->getShearMix() != 1.0f) { fputs(", \"shearMix\": ", _f); write_json_float(_f, tc->getShearMix()); }
                fputs(i + 1 < tcs.size() ? " },\n" : " }\n", _f);
            }
            fputs("  ]", _f);
        }

        // path constraints
        auto &pcs = _data->getPathConstraints();
        if (pcs.size() > 0) {
            fputs(",\n  \"path\": [\n", _f);
            for (size_t i = 0; i < pcs.size(); ++i) {
                PathConstraintData *pc = pcs[i];
                fputs("    { \"name\": ", _f); write_json_string(_f, pc->getName().buffer());
                fprintf(_f, ", \"order\": %zu", pc->getOrder());
                if (pc->isSkinRequired()) fputs(", \"skin\": true", _f);
                fputs(", \"bones\": [", _f);
                auto &pcBones = pc->getBones();
                for (size_t bi = 0; bi < pcBones.size(); ++bi) {
                    if (bi > 0) fputs(", ", _f);
                    write_json_string(_f, pcBones[bi]->getName().buffer());
                }
                fputs("]", _f);
                if (pc->getTarget()) {
                    fputs(", \"target\": ", _f); write_json_string(_f, pc->getTarget()->getName().buffer());
                }
                if (pc->getPositionMode() != PositionMode_Percent) {
                    fprintf(_f, ", \"positionMode\": \"%s\"", positionModeName(pc->getPositionMode()));
                }
                if (pc->getSpacingMode() != SpacingMode_Length) {
                    fprintf(_f, ", \"spacingMode\": \"%s\"", spacingModeName(pc->getSpacingMode()));
                }
                if (pc->getRotateMode() != RotateMode_Tangent) {
                    fprintf(_f, ", \"rotateMode\": \"%s\"", rotateModeName(pc->getRotateMode()));
                }
                if (pc->getOffsetRotation() != 0.0f) { fputs(", \"rotation\": ", _f); write_json_float(_f, pc->getOffsetRotation()); }
                if (pc->getPosition() != 0.0f) { fputs(", \"position\": ", _f); write_json_float(_f, pc->getPosition()); }
                if (pc->getSpacing() != 0.0f) { fputs(", \"spacing\": ", _f); write_json_float(_f, pc->getSpacing()); }
                if (pc->getRotateMix() != 1.0f) { fputs(", \"rotateMix\": ", _f); write_json_float(_f, pc->getRotateMix()); }
                if (pc->getTranslateMix() != 1.0f) { fputs(", \"translateMix\": ", _f); write_json_float(_f, pc->getTranslateMix()); }
                fputs(i + 1 < pcs.size() ? " },\n" : " }\n", _f);
            }
            fputs("  ]", _f);
        }

        // skins
        auto &skins = _data->getSkins();
        if (skins.size() > 0) {
            fputs(",\n  \"skins\": [\n", _f);
            for (size_t i = 0; i < skins.size(); ++i) {
                Skin *skin = skins[i];
                fputs("    {\n      \"name\": ", _f);
                write_json_string(_f, skin->getName().buffer());
                auto &sb = skin->getBones();
                if (sb.size() > 0) {
                    fputs(",\n      \"bones\": [", _f);
                    for (size_t bi = 0; bi < sb.size(); ++bi) {
                        if (bi > 0) fputs(", ", _f);
                        write_json_string(_f, sb[bi]->getName().buffer());
                    }
                    fputs("]", _f);
                }
                std::vector<ConstraintData *> ikList, tcList, pcList;
                auto &sc = skin->getConstraints();
                for (size_t ci = 0; ci < sc.size(); ++ci) {
                    ConstraintData *c = sc[ci];
                    bool matched = false;
                    for (size_t k = 0; k < iks.size() && !matched; ++k) if (iks[k] == c) { ikList.push_back(c); matched = true; }
                    for (size_t k = 0; k < tcs.size() && !matched; ++k) if (tcs[k] == c) { tcList.push_back(c); matched = true; }
                    for (size_t k = 0; k < pcs.size() && !matched; ++k) if (pcs[k] == c) { pcList.push_back(c); matched = true; }
                }
                auto writeConList = [&](const char *key, const std::vector<ConstraintData *> &vec) {
                    if (vec.empty()) return;
                    fprintf(_f, ",\n      \"%s\": [", key);
                    for (size_t ci = 0; ci < vec.size(); ++ci) {
                        if (ci > 0) fputs(", ", _f);
                        write_json_string(_f, vec[ci]->getName().buffer());
                    }
                    fputs("]", _f);
                };
                writeConList("ik", ikList);
                writeConList("transform", tcList);
                writeConList("path", pcList);

                fputs(",\n      \"attachments\": {", _f);
                auto buckets = collectSkinSlots(skin);
                if (!buckets.empty()) {
                    fputs("\n", _f);
                    for (size_t bIdx = 0; bIdx < buckets.size(); ++bIdx) {
                        const auto &bucket = buckets[bIdx];
                        fputs("        ", _f);
                        write_json_string(_f, slots[bucket.slotIndex]->getName().buffer());
                        fputs(": {\n", _f);
                        for (size_t ai = 0; ai < bucket.items.size(); ++ai) {
                            const auto &entry = bucket.items[ai];
                            fputs("          ", _f);
                            write_json_string(_f, entry._name.buffer());
                            fputs(": ", _f);
                            writeAttachment(entry._name, entry._attachment);
                            fputs(ai + 1 < bucket.items.size() ? ",\n" : "\n", _f);
                        }
                        fputs(bIdx + 1 < buckets.size() ? "        },\n" : "        }\n", _f);
                    }
                    fputs("      ", _f);
                }
                fputs("}\n", _f);
                fputs(i + 1 < skins.size() ? "    },\n" : "    }\n", _f);
            }
            fputs("  ]", _f);
        }

        // events
        auto &events = _data->getEvents();
        if (events.size() > 0) {
            fputs(",\n  \"events\": {\n", _f);
            for (size_t i = 0; i < events.size(); ++i) {
                EventData *ed = events[i];
                fputs("    ", _f); write_json_string(_f, ed->getName().buffer());
                fputs(": {", _f);
                bool first = true;
                auto sep = [&]() { if (!first) fputs(", ", _f); first = false; };
                if (ed->getIntValue() != 0) { sep(); fprintf(_f, "\"int\": %d", ed->getIntValue()); }
                if (ed->getFloatValue() != 0.0f) { sep(); fputs("\"float\": ", _f); write_json_float(_f, ed->getFloatValue()); }
                if (!ed->getStringValue().isEmpty()) { sep(); fputs("\"string\": ", _f); write_json_string(_f, ed->getStringValue().buffer()); }
                if (!ed->getAudioPath().isEmpty()) {
                    sep(); fputs("\"audio\": ", _f); write_json_string(_f, ed->getAudioPath().buffer());
                    if (ed->getVolume() != 1.0f) { sep(); fputs("\"volume\": ", _f); write_json_float(_f, ed->getVolume()); }
                    if (ed->getBalance() != 0.0f) { sep(); fputs("\"balance\": ", _f); write_json_float(_f, ed->getBalance()); }
                }
                fputs(i + 1 < events.size() ? " },\n" : " }\n", _f);
            }
            fputs("  }", _f);
        }

        // animations
        fputs(",\n  \"animations\": {\n", _f);
        auto &anims = _data->getAnimations();
        for (size_t i = 0; i < anims.size(); ++i) {
            fputs("    ", _f);
            write_json_string(_f, anims[i]->getName().buffer());
            fputs(": ", _f);
            writeAnimation(anims[i]);
            fputs(i + 1 < anims.size() ? ",\n" : "\n", _f);
        }
        fputs("  }\n}\n", _f);
        return true;
    }
    };

    SkeletonData *_data;
    std::vector<uint8_t> _hdr;
    std::vector<uint8_t> _stringsBuf;
    std::vector<uint8_t> _body;
    std::vector<String> _strings;
    std::unordered_map<std::string, int> _stringMap;

    explicit SpineBinaryWriter(SkeletonData *data) : _data(data) {}

    static void writeByte(std::vector<uint8_t> &buf, uint8_t v) {
        buf.push_back(v);
    }

    static void writeSByte(std::vector<uint8_t> &buf, int8_t v) {
        writeByte(buf, static_cast<uint8_t>(v));
    }

    static void writeBoolean(std::vector<uint8_t> &buf, bool v) {
        writeByte(buf, v ? 1 : 0);
    }

    static void writeShort(std::vector<uint8_t> &buf, uint16_t v) {
        writeByte(buf, static_cast<uint8_t>((v >> 8) & 0xFF));
        writeByte(buf, static_cast<uint8_t>(v & 0xFF));
    }

    static void writeInt(std::vector<uint8_t> &buf, uint32_t v) {
        writeByte(buf, static_cast<uint8_t>((v >> 24) & 0xFF));
        writeByte(buf, static_cast<uint8_t>((v >> 16) & 0xFF));
        writeByte(buf, static_cast<uint8_t>((v >> 8) & 0xFF));
        writeByte(buf, static_cast<uint8_t>(v & 0xFF));
    }

    static void writeFloat(std::vector<uint8_t> &buf, float v) {
        uint32_t bits = 0;
        std::memcpy(&bits, &v, sizeof(float));
        writeInt(buf, bits);
    }

    static uint8_t clampByte(float v) {
        if (v <= 0.0f) return 0;
        if (v >= 1.0f) return 255;
        return static_cast<uint8_t>(v * 255.0f + 0.5f);
    }

    static void writeColor(std::vector<uint8_t> &buf, Color &c) {
        writeByte(buf, clampByte(c.r));
        writeByte(buf, clampByte(c.g));
        writeByte(buf, clampByte(c.b));
        writeByte(buf, clampByte(c.a));
    }

    static void writeVarint(std::vector<uint8_t> &buf, int32_t value, bool optimizePositive) {
        uint32_t sign = (value < 0) ? 0xFFFFFFFFu : 0u;
        uint32_t v = optimizePositive
            ? static_cast<uint32_t>(value)
            : ((static_cast<uint32_t>(value) << 1) ^ sign);
        while (true) {
            uint8_t b = static_cast<uint8_t>(v & 0x7Fu);
            v >>= 7;
            if (v == 0) {
                buf.push_back(b);
                break;
            }
            buf.push_back(static_cast<uint8_t>(b | 0x80u));
        }
    }

    static void writeString(std::vector<uint8_t> &buf, const String &s, bool nullIfEmpty) {
        if (nullIfEmpty && s.isEmpty()) {
            writeVarint(buf, 0, true);
            return;
        }
        size_t len = s.length();
        writeVarint(buf, static_cast<int32_t>(len + 1), true);
        if (len > 0 && s.buffer()) {
            const uint8_t *p = reinterpret_cast<const uint8_t *>(s.buffer());
            buf.insert(buf.end(), p, p + len);
        }
    }

    int internString(const String &s) {
        if (s.isEmpty() || !s.buffer()) return 0;
        std::string key(s.buffer(), s.length());
        auto it = _stringMap.find(key);
        if (it != _stringMap.end()) return it->second;
        int idx = static_cast<int>(_strings.size()) + 1;
        _strings.push_back(s);
        _stringMap.emplace(std::move(key), idx);
        return idx;
    }

    void writeStringRef(std::vector<uint8_t> &buf, const String &s) {
        writeVarint(buf, internString(s), true);
    }

    static void writeFloatArray(std::vector<uint8_t> &buf, Vector<float> &arr, size_t count) {
        for (size_t i = 0; i < count; ++i) {
            writeFloat(buf, i < arr.size() ? arr[i] : 0.0f);
        }
    }

    static void writeShortArray(std::vector<uint8_t> &buf, Vector<unsigned short> &arr) {
        writeVarint(buf, static_cast<int32_t>(arr.size()), true);
        for (size_t i = 0; i < arr.size(); ++i) {
            writeShort(buf, arr[i]);
        }
    }

    void writeVertices(VertexAttachment *va) {
        Vector<size_t> &bones = va->getBones();
        Vector<float> &verts = va->getVertices();
        size_t vertexCount = va->getWorldVerticesLength() >> 1;
        if (bones.size() == 0) {
            writeBoolean(_body, false);
            writeFloatArray(_body, verts, vertexCount << 1);
            return;
        }
        writeBoolean(_body, true);
        size_t b = 0, v = 0;
        for (size_t i = 0; i < vertexCount; ++i) {
            int boneCount = static_cast<int>(b < bones.size() ? bones[b++] : 0);
            writeVarint(_body, boneCount, true);
            for (int ii = 0; ii < boneCount; ++ii) {
                int boneIdx = static_cast<int>(b < bones.size() ? bones[b++] : 0);
                writeVarint(_body, boneIdx, true);
                writeFloat(_body, v < verts.size() ? verts[v++] : 0.0f);
                writeFloat(_body, v < verts.size() ? verts[v++] : 0.0f);
                writeFloat(_body, v < verts.size() ? verts[v++] : 0.0f);
            }
        }
    }

    int findIkIndex(IkConstraintData *c) {
        auto &list = _data->getIkConstraints();
        for (size_t i = 0; i < list.size(); ++i) if (list[i] == c) return static_cast<int>(i);
        return -1;
    }

    int findTransformIndex(TransformConstraintData *c) {
        auto &list = _data->getTransformConstraints();
        for (size_t i = 0; i < list.size(); ++i) if (list[i] == c) return static_cast<int>(i);
        return -1;
    }

    int findPathIndex(PathConstraintData *c) {
        auto &list = _data->getPathConstraints();
        for (size_t i = 0; i < list.size(); ++i) if (list[i] == c) return static_cast<int>(i);
        return -1;
    }

    int findSkinIndex(Skin *s) {
        auto &list = _data->getSkins();
        for (size_t i = 0; i < list.size(); ++i) if (list[i] == s) return static_cast<int>(i);
        return -1;
    }

    int findEventIndex(const EventData *e) {
        auto &list = _data->getEvents();
        for (size_t i = 0; i < list.size(); ++i) if (list[i] == e) return static_cast<int>(i);
        return -1;
    }

    void writeAttachment(const String &keyName, Attachment *att, bool nonessential) {
        String actualName = att->getName();
        writeStringRef(_body, actualName == keyName ? String("") : actualName);

        if (att->getRTTI().isExactly(RegionAttachment::rtti)) {
            RegionAttachment *r = static_cast<RegionAttachment *>(att);
            writeByte(_body, static_cast<uint8_t>(AttachmentType_Region));
            writeStringRef(_body, r->getPath() == actualName ? String("") : r->getPath());
            writeFloat(_body, r->getRotation());
            writeFloat(_body, r->getX());
            writeFloat(_body, r->getY());
            writeFloat(_body, r->getScaleX());
            writeFloat(_body, r->getScaleY());
            writeFloat(_body, r->getWidth());
            writeFloat(_body, r->getHeight());
            writeColor(_body, r->getColor());
        } else if (att->getRTTI().isExactly(BoundingBoxAttachment::rtti)) {
            BoundingBoxAttachment *box = static_cast<BoundingBoxAttachment *>(att);
            writeByte(_body, static_cast<uint8_t>(AttachmentType_Boundingbox));
            writeVarint(_body, static_cast<int32_t>(box->getWorldVerticesLength() >> 1), true);
            writeVertices(box);
            if (nonessential) writeInt(_body, 0xFFFFFFFFu);
        } else if (att->getRTTI().isExactly(MeshAttachment::rtti)) {
            MeshAttachment *mesh = static_cast<MeshAttachment *>(att);
            if (mesh->getParentMesh() != nullptr) {
                writeByte(_body, static_cast<uint8_t>(AttachmentType_Linkedmesh));
                writeStringRef(_body, mesh->getPath() == actualName ? String("") : mesh->getPath());
                writeColor(_body, mesh->getColor());
                String skinName;
                String parentKey;
                findParentMeshLocation(_data, mesh->getParentMesh(), skinName, parentKey);
                writeStringRef(_body, skinName);
                writeStringRef(_body, parentKey);
                writeBoolean(_body, mesh->getDeformAttachment() == static_cast<VertexAttachment *>(mesh->getParentMesh()));
                if (nonessential) {
                    float mw = mesh->getWidth();
                    float mh = mesh->getHeight();
                    if (mw <= 0.0f) mw = mesh->getRegionOriginalWidth() > 0.0f ? mesh->getRegionOriginalWidth() : mesh->getRegionWidth();
                    if (mh <= 0.0f) mh = mesh->getRegionOriginalHeight() > 0.0f ? mesh->getRegionOriginalHeight() : mesh->getRegionHeight();
                    if (mw <= 0.0f && mesh->getParentMesh()) mw = mesh->getParentMesh()->getWidth();
                    if (mh <= 0.0f && mesh->getParentMesh()) mh = mesh->getParentMesh()->getHeight();
                    writeFloat(_body, mw);
                    writeFloat(_body, mh);
                }
            } else {
                writeByte(_body, static_cast<uint8_t>(AttachmentType_Mesh));
                writeStringRef(_body, mesh->getPath() == actualName ? String("") : mesh->getPath());
                writeColor(_body, mesh->getColor());
                size_t vertexCount = mesh->getWorldVerticesLength() >> 1;
                writeVarint(_body, static_cast<int32_t>(vertexCount), true);
                writeFloatArray(_body, mesh->getRegionUVs(), vertexCount << 1);
                writeShortArray(_body, mesh->getTriangles());
                writeVertices(mesh);
                writeVarint(_body, mesh->getHullLength() >> 1, true);
                if (nonessential) {
                    auto &edges = mesh->getEdges();
                    if (edges.size() > 0) {
                        writeShortArray(_body, edges);
                    } else {
                        size_t hullVerts = static_cast<size_t>(mesh->getHullLength() >> 1);
                        if (hullVerts >= 2 && hullVerts <= vertexCount) {
                            Vector<unsigned short> synthEdges;
                            synthEdges.ensureCapacity(hullVerts * 2);
                            unsigned short last = static_cast<unsigned short>((hullVerts - 1) * 2);
                            synthEdges.add(0);
                            synthEdges.add(last);
                            for (size_t hi = 0; hi + 1 < hullVerts; ++hi) {
                                synthEdges.add(static_cast<unsigned short>(hi * 2));
                                synthEdges.add(static_cast<unsigned short>((hi + 1) * 2));
                            }
                            writeShortArray(_body, synthEdges);
                        } else {
                            writeVarint(_body, 0, true);
                        }
                    }
                    float mw = mesh->getWidth();
                    float mh = mesh->getHeight();
                    if (mw <= 0.0f) mw = mesh->getRegionOriginalWidth() > 0.0f ? mesh->getRegionOriginalWidth() : mesh->getRegionWidth();
                    if (mh <= 0.0f) mh = mesh->getRegionOriginalHeight() > 0.0f ? mesh->getRegionOriginalHeight() : mesh->getRegionHeight();
                    writeFloat(_body, mw);
                    writeFloat(_body, mh);
                }
            }
        } else if (att->getRTTI().isExactly(PathAttachment::rtti)) {
            PathAttachment *p = static_cast<PathAttachment *>(att);
            writeByte(_body, static_cast<uint8_t>(AttachmentType_Path));
            writeBoolean(_body, p->isClosed());
            writeBoolean(_body, p->isConstantSpeed());
            size_t vertexCount = p->getWorldVerticesLength() >> 1;
            writeVarint(_body, static_cast<int32_t>(vertexCount), true);
            writeVertices(p);
            Vector<float> &lengths = p->getLengths();
            size_t lengthsCount = vertexCount / 3;
            for (size_t i = 0; i < lengthsCount; ++i) {
                writeFloat(_body, i < lengths.size() ? lengths[i] : 0.0f);
            }
            if (nonessential) writeInt(_body, 0xFFFFFFFFu);
        } else if (att->getRTTI().isExactly(PointAttachment::rtti)) {
            PointAttachment *pt = static_cast<PointAttachment *>(att);
            writeByte(_body, static_cast<uint8_t>(AttachmentType_Point));
            writeFloat(_body, pt->getRotation());
            writeFloat(_body, pt->getX());
            writeFloat(_body, pt->getY());
            if (nonessential) writeInt(_body, 0xFFFFFFFFu);
        } else if (att->getRTTI().isExactly(ClippingAttachment::rtti)) {
            ClippingAttachment *clip = static_cast<ClippingAttachment *>(att);
            writeByte(_body, static_cast<uint8_t>(AttachmentType_Clipping));
            int endIdx = clip->getEndSlot() ? clip->getEndSlot()->getIndex() : 0;
            writeVarint(_body, endIdx, true);
            writeVarint(_body, static_cast<int32_t>(clip->getWorldVerticesLength() >> 1), true);
            writeVertices(clip);
            if (nonessential) writeInt(_body, 0xFFFFFFFFu);
        }
    }

    void writeSkinSlots(const std::vector<SkinSlotBucket> &buckets, bool nonessential) {
        writeVarint(_body, static_cast<int32_t>(buckets.size()), true);
        for (const auto &bucket : buckets) {
            writeVarint(_body, static_cast<int32_t>(bucket.slotIndex), true);
            writeVarint(_body, static_cast<int32_t>(bucket.items.size()), true);
            for (const auto &entry : bucket.items) {
                writeStringRef(_body, entry._name);
                writeAttachment(entry._name, entry._attachment, nonessential);
            }
        }
    }

    void writeCurve(CurveTimeline *ct, size_t frameIndex) {
        float type = ct->getCurveType(frameIndex);
        if (type == CurveTimeline::STEPPED) {
            writeByte(_body, static_cast<uint8_t>(SkeletonBinary::CURVE_STEPPED));
        } else if (type == CurveTimeline::BEZIER) {
            size_t h = frameIndex * 4;
            float cx1 = (h + 3 < ct->_bezierHandles.size()) ? ct->_bezierHandles[h] : 0.0f;
            float cy1 = (h + 3 < ct->_bezierHandles.size()) ? ct->_bezierHandles[h + 1] : 0.0f;
            float cx2 = (h + 3 < ct->_bezierHandles.size()) ? ct->_bezierHandles[h + 2] : 1.0f;
            float cy2 = (h + 3 < ct->_bezierHandles.size()) ? ct->_bezierHandles[h + 3] : 1.0f;
            if (!std::isfinite(cx1) || !std::isfinite(cy1) || !std::isfinite(cx2) || !std::isfinite(cy2)) {
                writeByte(_body, static_cast<uint8_t>(SkeletonBinary::CURVE_LINEAR));
                return;
            }
            if (cx1 < 0.0f) cx1 = 0.0f;
            if (cx1 > 1.0f) cx1 = 1.0f;
            if (cx2 < 0.0f) cx2 = 0.0f;
            if (cx2 > 1.0f) cx2 = 1.0f;
            writeByte(_body, static_cast<uint8_t>(SkeletonBinary::CURVE_BEZIER));
            writeFloat(_body, cx1);
            writeFloat(_body, cy1);
            writeFloat(_body, cx2);
            writeFloat(_body, cy2);
        } else {
            writeByte(_body, static_cast<uint8_t>(SkeletonBinary::CURVE_LINEAR));
        }
    }

    void writeAnimation(Animation *anim, const std::unordered_map<Skin *, int> &skinIndexMap) {
        writeString(_body, anim->getName(), false);
        auto &timelines = anim->getTimelines();

        std::unordered_map<int, std::vector<Timeline *>> slotTimelines;
        std::vector<int> slotOrder;
        std::unordered_map<int, std::vector<Timeline *>> boneTimelines;
        std::vector<int> boneOrder;
        std::vector<IkConstraintTimeline *> ikTimelines;
        std::vector<TransformConstraintTimeline *> transformTimelines;
        std::unordered_map<int, std::vector<Timeline *>> pathTimelines;
        std::vector<int> pathOrder;

        struct DeformEntry {
            int skinIdx;
            int slotIdx;
            String key;
            DeformTimeline *timeline;
        };
        std::vector<DeformEntry> deformEntries;
        DrawOrderTimeline *drawOrderTimeline = nullptr;
        EventTimeline *eventTimeline = nullptr;

        for (size_t i = 0; i < timelines.size(); ++i) {
            Timeline *t = timelines[i];
            const RTTI &rtti = t->getRTTI();
            if (rtti.isExactly(AttachmentTimeline::rtti)) {
                auto *at = static_cast<AttachmentTimeline *>(t);
                if (at->getFrameCount() == 0) continue;
                int slotIdx = static_cast<int>(at->getSlotIndex());
                if (slotTimelines.find(slotIdx) == slotTimelines.end()) slotOrder.push_back(slotIdx);
                slotTimelines[slotIdx].push_back(t);
            } else if (rtti.isExactly(ColorTimeline::rtti)) {
                auto *ct = static_cast<ColorTimeline *>(t);
                if (ct->getFrameCount() == 0) continue;
                int slotIdx = ct->getSlotIndex();
                if (slotTimelines.find(slotIdx) == slotTimelines.end()) slotOrder.push_back(slotIdx);
                slotTimelines[slotIdx].push_back(t);
            } else if (rtti.isExactly(TwoColorTimeline::rtti)) {
                auto *tct = static_cast<TwoColorTimeline *>(t);
                if (tct->getFrameCount() == 0) continue;
                int slotIdx = tct->_slotIndex;
                if (slotTimelines.find(slotIdx) == slotTimelines.end()) slotOrder.push_back(slotIdx);
                slotTimelines[slotIdx].push_back(t);
            } else if (rtti.isExactly(RotateTimeline::rtti)) {
                auto *rt = static_cast<RotateTimeline *>(t);
                if (rt->getFrameCount() == 0) continue;
                int boneIdx = rt->getBoneIndex();
                if (boneTimelines.find(boneIdx) == boneTimelines.end()) boneOrder.push_back(boneIdx);
                boneTimelines[boneIdx].push_back(t);
            } else if (rtti.isExactly(TranslateTimeline::rtti)
                    || rtti.isExactly(ScaleTimeline::rtti)
                    || rtti.isExactly(ShearTimeline::rtti)) {
                auto *tt = static_cast<TranslateTimeline *>(t);
                if (tt->getFrameCount() == 0) continue;
                int boneIdx = tt->_boneIndex;
                if (boneTimelines.find(boneIdx) == boneTimelines.end()) boneOrder.push_back(boneIdx);
                boneTimelines[boneIdx].push_back(t);
            } else if (rtti.isExactly(IkConstraintTimeline::rtti)) {
                auto *ikt = static_cast<IkConstraintTimeline *>(t);
                if (ikt->getFrameCount() == 0) continue;
                ikTimelines.push_back(ikt);
            } else if (rtti.isExactly(TransformConstraintTimeline::rtti)) {
                auto *tct = static_cast<TransformConstraintTimeline *>(t);
                if (tct->getFrameCount() == 0) continue;
                transformTimelines.push_back(tct);
            } else if (rtti.isExactly(PathConstraintPositionTimeline::rtti)
                    || rtti.isExactly(PathConstraintSpacingTimeline::rtti)) {
                auto *pt = static_cast<PathConstraintPositionTimeline *>(t);
                if (pt->getFrameCount() == 0) continue;
                int pcIdx = pt->_pathConstraintIndex;
                if (pathTimelines.find(pcIdx) == pathTimelines.end()) pathOrder.push_back(pcIdx);
                pathTimelines[pcIdx].push_back(t);
            } else if (rtti.isExactly(PathConstraintMixTimeline::rtti)) {
                auto *pmt = static_cast<PathConstraintMixTimeline *>(t);
                if (pmt->getFrameCount() == 0) continue;
                int pcIdx = pmt->_pathConstraintIndex;
                if (pathTimelines.find(pcIdx) == pathTimelines.end()) pathOrder.push_back(pcIdx);
                pathTimelines[pcIdx].push_back(t);
            } else if (rtti.isExactly(DeformTimeline::rtti)) {
                DeformTimeline *dt = static_cast<DeformTimeline *>(t);
                if (dt->getFrameCount() == 0) continue;
                Skin *sk = nullptr;
                String key;
                if (dt->getAttachment() && findAttachmentSkinAndKey(_data, dt->getAttachment(), dt->getSlotIndex(), sk, key)) {
                    auto it = skinIndexMap.find(sk);
                    if (it != skinIndexMap.end()) {
                        deformEntries.push_back({it->second, dt->getSlotIndex(), key, dt});
                    }
                }
            } else if (rtti.isExactly(DrawOrderTimeline::rtti)) {
                drawOrderTimeline = static_cast<DrawOrderTimeline *>(t);
            } else if (rtti.isExactly(EventTimeline::rtti)) {
                eventTimeline = static_cast<EventTimeline *>(t);
            }
        }

        // Slot timelines
        writeVarint(_body, static_cast<int32_t>(slotOrder.size()), true);
        for (int slotIdx : slotOrder) {
            writeVarint(_body, slotIdx, true);
            auto &list = slotTimelines[slotIdx];
            writeVarint(_body, static_cast<int32_t>(list.size()), true);
            for (Timeline *t : list) {
                const RTTI &rtti = t->getRTTI();
                if (rtti.isExactly(AttachmentTimeline::rtti)) {
                    AttachmentTimeline *at = static_cast<AttachmentTimeline *>(t);
                    size_t fc = at->getFrameCount();
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::SLOT_ATTACHMENT));
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    auto &frames = at->getFrames();
                    auto &names = at->getAttachmentNames();
                    for (size_t fi = 0; fi < fc; ++fi) {
                        writeFloat(_body, frames[fi]);
                        writeStringRef(_body, names[fi]);
                    }
                } else if (rtti.isExactly(ColorTimeline::rtti)) {
                    ColorTimeline *ct = static_cast<ColorTimeline *>(t);
                    size_t fc = ct->getFrameCount();
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::SLOT_COLOR));
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    auto &frames = ct->getFrames();
                    for (size_t fi = 0; fi < fc; ++fi) {
                        size_t base = fi * ColorTimeline::ENTRIES;
                        writeFloat(_body, frames[base]);
                        writeByte(_body, clampByte(frames[base + 1]));
                        writeByte(_body, clampByte(frames[base + 2]));
                        writeByte(_body, clampByte(frames[base + 3]));
                        writeByte(_body, clampByte(frames[base + 4]));
                        if (fi + 1 < fc) writeCurve(ct, fi);
                    }
                } else if (rtti.isExactly(TwoColorTimeline::rtti)) {
                    TwoColorTimeline *tct = static_cast<TwoColorTimeline *>(t);
                    size_t fc = tct->getFrameCount();
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::SLOT_TWO_COLOR));
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    auto &frames = tct->_frames;
                    for (size_t fi = 0; fi < fc; ++fi) {
                        size_t base = fi * TwoColorTimeline::ENTRIES;
                        writeFloat(_body, frames[base]);
                        writeByte(_body, clampByte(frames[base + 1]));
                        writeByte(_body, clampByte(frames[base + 2]));
                        writeByte(_body, clampByte(frames[base + 3]));
                        writeByte(_body, clampByte(frames[base + 4]));
                        writeByte(_body, 0);
                        writeByte(_body, clampByte(frames[base + 5]));
                        writeByte(_body, clampByte(frames[base + 6]));
                        writeByte(_body, clampByte(frames[base + 7]));
                        if (fi + 1 < fc) writeCurve(tct, fi);
                    }
                }
            }
        }

        // Bone timelines
        writeVarint(_body, static_cast<int32_t>(boneOrder.size()), true);
        for (int boneIdx : boneOrder) {
            writeVarint(_body, boneIdx, true);
            auto &list = boneTimelines[boneIdx];
            writeVarint(_body, static_cast<int32_t>(list.size()), true);
            for (Timeline *t : list) {
                const RTTI &rtti = t->getRTTI();
                if (rtti.isExactly(RotateTimeline::rtti)) {
                    RotateTimeline *rt = static_cast<RotateTimeline *>(t);
                    size_t fc = rt->getFrameCount();
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::BONE_ROTATE));
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    auto &frames = rt->getFrames();
                    for (size_t fi = 0; fi < fc; ++fi) {
                        writeFloat(_body, frames[fi * RotateTimeline::ENTRIES]);
                        writeFloat(_body, frames[fi * RotateTimeline::ENTRIES + 1]);
                        if (fi + 1 < fc) writeCurve(rt, fi);
                    }
                } else {
                    TranslateTimeline *tt = static_cast<TranslateTimeline *>(t);
                    uint8_t type = static_cast<uint8_t>(SkeletonBinary::BONE_TRANSLATE);
                    if (rtti.isExactly(ScaleTimeline::rtti)) type = static_cast<uint8_t>(SkeletonBinary::BONE_SCALE);
                    else if (rtti.isExactly(ShearTimeline::rtti)) type = static_cast<uint8_t>(SkeletonBinary::BONE_SHEAR);
                    size_t fc = tt->getFrameCount();
                    writeByte(_body, type);
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    auto &frames = tt->_frames;
                    for (size_t fi = 0; fi < fc; ++fi) {
                        size_t base = fi * TranslateTimeline::ENTRIES;
                        writeFloat(_body, frames[base]);
                        writeFloat(_body, frames[base + 1]);
                        writeFloat(_body, frames[base + 2]);
                        if (fi + 1 < fc) writeCurve(tt, fi);
                    }
                }
            }
        }

        // IK timelines
        writeVarint(_body, static_cast<int32_t>(ikTimelines.size()), true);
        for (IkConstraintTimeline *ikt : ikTimelines) {
            writeVarint(_body, ikt->_ikConstraintIndex, true);
            size_t fc = ikt->getFrameCount();
            writeVarint(_body, static_cast<int32_t>(fc), true);
            auto &frames = ikt->_frames;
            for (size_t fi = 0; fi < fc; ++fi) {
                size_t base = fi * IkConstraintTimeline::ENTRIES;
                writeFloat(_body, frames[base]);
                writeFloat(_body, frames[base + 1]);
                writeFloat(_body, frames[base + 2]);
                writeSByte(_body, static_cast<int8_t>(frames[base + 3] >= 0.0f ? 1 : -1));
                writeBoolean(_body, frames[base + 4] != 0.0f);
                writeBoolean(_body, frames[base + 5] != 0.0f);
                if (fi + 1 < fc) writeCurve(ikt, fi);
            }
        }

        // Transform timelines
        writeVarint(_body, static_cast<int32_t>(transformTimelines.size()), true);
        for (TransformConstraintTimeline *tct : transformTimelines) {
            writeVarint(_body, tct->_transformConstraintIndex, true);
            size_t fc = tct->getFrameCount();
            writeVarint(_body, static_cast<int32_t>(fc), true);
            auto &frames = tct->_frames;
            for (size_t fi = 0; fi < fc; ++fi) {
                size_t base = fi * TransformConstraintTimeline::ENTRIES;
                writeFloat(_body, frames[base]);
                writeFloat(_body, frames[base + 1]);
                writeFloat(_body, frames[base + 2]);
                writeFloat(_body, frames[base + 3]);
                writeFloat(_body, frames[base + 4]);
                if (fi + 1 < fc) writeCurve(tct, fi);
            }
        }

        // Path timelines
        writeVarint(_body, static_cast<int32_t>(pathOrder.size()), true);
        for (int pcIdx : pathOrder) {
            writeVarint(_body, pcIdx, true);
            auto &list = pathTimelines[pcIdx];
            writeVarint(_body, static_cast<int32_t>(list.size()), true);
            for (Timeline *t : list) {
                const RTTI &rtti = t->getRTTI();
                if (rtti.isExactly(PathConstraintMixTimeline::rtti)) {
                    PathConstraintMixTimeline *pmt = static_cast<PathConstraintMixTimeline *>(t);
                    size_t fc = pmt->getFrameCount();
                    writeSByte(_body, static_cast<int8_t>(SkeletonBinary::PATH_MIX));
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    auto &frames = pmt->_frames;
                    for (size_t fi = 0; fi < fc; ++fi) {
                        size_t base = fi * PathConstraintMixTimeline::ENTRIES;
                        writeFloat(_body, frames[base]);
                        writeFloat(_body, frames[base + 1]);
                        writeFloat(_body, frames[base + 2]);
                        if (fi + 1 < fc) writeCurve(pmt, fi);
                    }
                } else {
                    PathConstraintPositionTimeline *pt = static_cast<PathConstraintPositionTimeline *>(t);
                    int8_t type = rtti.isExactly(PathConstraintSpacingTimeline::rtti)
                        ? static_cast<int8_t>(SkeletonBinary::PATH_SPACING)
                        : static_cast<int8_t>(SkeletonBinary::PATH_POSITION);
                    size_t fc = pt->getFrameCount();
                    writeSByte(_body, type);
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    auto &frames = pt->_frames;
                    for (size_t fi = 0; fi < fc; ++fi) {
                        size_t base = fi * PathConstraintPositionTimeline::ENTRIES;
                        writeFloat(_body, frames[base]);
                        writeFloat(_body, frames[base + 1]);
                        if (fi + 1 < fc) writeCurve(pt, fi);
                    }
                }
            }
        }

        // Deform timelines grouped by skin -> slot -> attachment
        std::unordered_map<int, std::unordered_map<int, std::vector<DeformEntry>>> deformTree;
        std::vector<int> deformSkins;
        for (const auto &de : deformEntries) {
            if (deformTree.find(de.skinIdx) == deformTree.end()) deformSkins.push_back(de.skinIdx);
            deformTree[de.skinIdx][de.slotIdx].push_back(de);
        }
        writeVarint(_body, static_cast<int32_t>(deformSkins.size()), true);
        for (int skinIdx : deformSkins) {
            writeVarint(_body, skinIdx, true);
            auto &slotMap = deformTree[skinIdx];
            writeVarint(_body, static_cast<int32_t>(slotMap.size()), true);
            for (const auto &slotKv : slotMap) {
                writeVarint(_body, slotKv.first, true);
                const auto &atts = slotKv.second;
                writeVarint(_body, static_cast<int32_t>(atts.size()), true);
                for (const auto &de : atts) {
                    writeStringRef(_body, de.key);
                    DeformTimeline *dt = de.timeline;
                    VertexAttachment *va = dt->getAttachment();
                    bool weighted = va->getBones().size() > 0;
                    Vector<float> &baseVerts = va->getVertices();
                    size_t deformLength = weighted ? (baseVerts.size() / 3 * 2) : baseVerts.size();
                    size_t fc = dt->getFrameCount();
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    auto &frames = dt->getFrames();
                    auto &frameVertices = dt->getVertices();
                    for (size_t fi = 0; fi < fc; ++fi) {
                        writeFloat(_body, frames[fi]);
                        Vector<float> &fv = frameVertices[fi];
                        std::vector<float> diff(deformLength, 0.0f);
                        for (size_t v = 0; v < deformLength && v < fv.size(); ++v) {
                            diff[v] = weighted ? fv[v] : (fv[v] - (v < baseVerts.size() ? baseVerts[v] : 0.0f));
                        }
                        size_t start = deformLength;
                        size_t endExcl = 0;
                        for (size_t v = 0; v < deformLength; ++v) {
                            if (diff[v] != 0.0f) {
                                if (start == deformLength) start = v;
                                endExcl = v + 1;
                            }
                        }
                        if (start == deformLength) {
                            writeVarint(_body, 0, true);
                        } else {
                            writeVarint(_body, static_cast<int32_t>(endExcl - start), true);
                            writeVarint(_body, static_cast<int32_t>(start), true);
                            for (size_t v = start; v < endExcl; ++v) writeFloat(_body, diff[v]);
                        }
                        if (fi + 1 < fc) writeCurve(dt, fi);
                    }
                }
            }
        }

        // DrawOrder timeline
        if (!drawOrderTimeline || drawOrderTimeline->getFrameCount() == 0) {
            writeVarint(_body, 0, true);
        } else {
            size_t slotCount = _data->getSlots().size();
            size_t fc = drawOrderTimeline->getFrameCount();
            writeVarint(_body, static_cast<int32_t>(fc), true);
            auto &frames = drawOrderTimeline->getFrames();
            auto &orders = drawOrderTimeline->getDrawOrders();
            for (size_t fi = 0; fi < fc; ++fi) {
                writeFloat(_body, frames[fi]);
                auto offsets = computeDrawOrderOffsets(slotCount, orders[fi]);
                writeVarint(_body, static_cast<int32_t>(offsets.size()), true);
                for (const auto &kv : offsets) {
                    writeVarint(_body, kv.first, true);
                    writeVarint(_body, kv.second, true);
                }
            }
        }

        // Event timeline
        if (!eventTimeline || eventTimeline->getFrameCount() == 0) {
            writeVarint(_body, 0, true);
        } else {
            auto &events = eventTimeline->getEvents();
            writeVarint(_body, static_cast<int32_t>(events.size()), true);
            for (size_t fi = 0; fi < events.size(); ++fi) {
                Event *ev = events[fi];
                writeFloat(_body, ev->getTime());
                int evIdx = findEventIndex(&ev->getData());
                writeVarint(_body, evIdx >= 0 ? evIdx : 0, true);
                writeVarint(_body, ev->getIntValue(), false);
                writeFloat(_body, ev->getFloatValue());
                bool customStr = ev->getStringValue() != ev->getData().getStringValue();
                writeBoolean(_body, customStr);
                if (customStr) writeString(_body, ev->getStringValue(), false);
                if (!ev->getData().getAudioPath().isEmpty()) {
                    writeFloat(_body, ev->getVolume());
                    writeFloat(_body, ev->getBalance());
                }
            }
        }
    }

    bool save(const char *outPath, bool nonessential = true) {

        Skin *defaultSkin = _data->getDefaultSkin();
        auto defaultBuckets = collectSkinSlots(defaultSkin);
        std::vector<Skin *> otherSkins;
        auto &allSkins = _data->getSkins();
        for (size_t i = 0; i < allSkins.size(); ++i) {
            if (allSkins[i] != defaultSkin) otherSkins.push_back(allSkins[i]);
        }
        std::unordered_map<Skin *, int> skinIndexMap;
        int binSkinIdx = 0;
        if (defaultSkin && !defaultBuckets.empty()) {
            skinIndexMap[defaultSkin] = binSkinIdx++;
        }
        for (Skin *s : otherSkins) {
            skinIndexMap[s] = binSkinIdx++;
        }

        // Bones
        auto &bones = _data->getBones();
        writeVarint(_body, static_cast<int32_t>(bones.size()), true);
        for (size_t i = 0; i < bones.size(); ++i) {
            BoneData *b = bones[i];
            writeString(_body, b->getName(), false);
            if (i > 0) writeVarint(_body, b->getParent() ? b->getParent()->getIndex() : 0, true);
            writeFloat(_body, b->getRotation());
            writeFloat(_body, b->getX());
            writeFloat(_body, b->getY());
            writeFloat(_body, b->getScaleX());
            writeFloat(_body, b->getScaleY());
            writeFloat(_body, b->getShearX());
            writeFloat(_body, b->getShearY());
            writeFloat(_body, b->getLength());
            writeVarint(_body, static_cast<int32_t>(b->getTransformMode()), true);
            writeBoolean(_body, b->isSkinRequired());
            if (nonessential) writeInt(_body, b->getColor());
        }

        // Slots
        auto &slots = _data->getSlots();
        writeVarint(_body, static_cast<int32_t>(slots.size()), true);
        for (size_t i = 0; i < slots.size(); ++i) {
            SlotData *s = slots[i];
            writeString(_body, s->getName(), false);
            writeVarint(_body, s->getBoneData().getIndex(), true);
            writeColor(_body, s->getColor());
            if (s->hasDarkColor()) {
                Color &dc = s->getDarkColor();
                writeByte(_body, clampByte(dc.r));
                writeByte(_body, clampByte(dc.g));
                writeByte(_body, clampByte(dc.b));
                writeByte(_body, 0x00);
            } else {
                writeByte(_body, 0xFF);
                writeByte(_body, 0xFF);
                writeByte(_body, 0xFF);
                writeByte(_body, 0xFF);
            }
            writeStringRef(_body, s->getAttachmentName());
            writeVarint(_body, static_cast<int32_t>(s->getBlendMode()), true);
        }

        // IK constraints
        auto &iks = _data->getIkConstraints();
        writeVarint(_body, static_cast<int32_t>(iks.size()), true);
        for (size_t i = 0; i < iks.size(); ++i) {
            IkConstraintData *ik = iks[i];
            writeString(_body, ik->getName(), false);
            writeVarint(_body, static_cast<int32_t>(ik->getOrder()), true);
            writeBoolean(_body, ik->isSkinRequired());
            auto &ikBones = ik->getBones();
            writeVarint(_body, static_cast<int32_t>(ikBones.size()), true);
            for (size_t bi = 0; bi < ikBones.size(); ++bi) writeVarint(_body, ikBones[bi]->getIndex(), true);
            writeVarint(_body, ik->getTarget() ? ik->getTarget()->getIndex() : 0, true);
            writeFloat(_body, ik->getMix());
            writeFloat(_body, ik->getSoftness());
            writeSByte(_body, static_cast<int8_t>(ik->getBendDirection()));
            writeBoolean(_body, ik->getCompress());
            writeBoolean(_body, ik->getStretch());
            writeBoolean(_body, ik->getUniform());
        }

        // Transform constraints
        auto &tcs = _data->getTransformConstraints();
        writeVarint(_body, static_cast<int32_t>(tcs.size()), true);
        for (size_t i = 0; i < tcs.size(); ++i) {
            TransformConstraintData *tc = tcs[i];
            writeString(_body, tc->getName(), false);
            writeVarint(_body, static_cast<int32_t>(tc->getOrder()), true);
            writeBoolean(_body, tc->isSkinRequired());
            auto &tcBones = tc->getBones();
            writeVarint(_body, static_cast<int32_t>(tcBones.size()), true);
            for (size_t bi = 0; bi < tcBones.size(); ++bi) writeVarint(_body, tcBones[bi]->getIndex(), true);
            writeVarint(_body, tc->getTarget() ? tc->getTarget()->getIndex() : 0, true);
            writeBoolean(_body, tc->isLocal());
            writeBoolean(_body, tc->isRelative());
            writeFloat(_body, tc->getOffsetRotation());
            writeFloat(_body, tc->getOffsetX());
            writeFloat(_body, tc->getOffsetY());
            writeFloat(_body, tc->getOffsetScaleX());
            writeFloat(_body, tc->getOffsetScaleY());
            writeFloat(_body, tc->getOffsetShearY());
            writeFloat(_body, tc->getRotateMix());
            writeFloat(_body, tc->getTranslateMix());
            writeFloat(_body, tc->getScaleMix());
            writeFloat(_body, tc->getShearMix());
        }

        // Path constraints
        auto &pcs = _data->getPathConstraints();
        writeVarint(_body, static_cast<int32_t>(pcs.size()), true);
        for (size_t i = 0; i < pcs.size(); ++i) {
            PathConstraintData *pc = pcs[i];
            writeString(_body, pc->getName(), false);
            writeVarint(_body, static_cast<int32_t>(pc->getOrder()), true);
            writeBoolean(_body, pc->isSkinRequired());
            auto &pcBones = pc->getBones();
            writeVarint(_body, static_cast<int32_t>(pcBones.size()), true);
            for (size_t bi = 0; bi < pcBones.size(); ++bi) writeVarint(_body, pcBones[bi]->getIndex(), true);
            writeVarint(_body, pc->getTarget() ? pc->getTarget()->getIndex() : 0, true);
            writeVarint(_body, static_cast<int32_t>(pc->getPositionMode()), true);
            writeVarint(_body, static_cast<int32_t>(pc->getSpacingMode()), true);
            writeVarint(_body, static_cast<int32_t>(pc->getRotateMode()), true);
            writeFloat(_body, pc->getOffsetRotation());
            writeFloat(_body, pc->getPosition());
            writeFloat(_body, pc->getSpacing());
            writeFloat(_body, pc->getRotateMix());
            writeFloat(_body, pc->getTranslateMix());
        }

        // Default skin
        if (defaultSkin && !defaultBuckets.empty()) {
            writeSkinSlots(defaultBuckets, nonessential);
        } else {
            writeVarint(_body, 0, true);
        }

        // Other skins
        writeVarint(_body, static_cast<int32_t>(otherSkins.size()), true);
        for (Skin *skin : otherSkins) {
            writeStringRef(_body, skin->getName());
            auto &sb = skin->getBones();
            writeVarint(_body, static_cast<int32_t>(sb.size()), true);
            for (size_t bi = 0; bi < sb.size(); ++bi) writeVarint(_body, sb[bi]->getIndex(), true);

            std::vector<int> ikIdx, trIdx, paIdx;
            auto &sc = skin->getConstraints();
            for (size_t ci = 0; ci < sc.size(); ++ci) {
                int idx = findIkIndex(static_cast<IkConstraintData *>(sc[ci]));
                if (idx >= 0) { ikIdx.push_back(idx); continue; }
                idx = findTransformIndex(static_cast<TransformConstraintData *>(sc[ci]));
                if (idx >= 0) { trIdx.push_back(idx); continue; }
                idx = findPathIndex(static_cast<PathConstraintData *>(sc[ci]));
                if (idx >= 0) { paIdx.push_back(idx); }
            }
            writeVarint(_body, static_cast<int32_t>(ikIdx.size()), true);
            for (int v : ikIdx) writeVarint(_body, v, true);
            writeVarint(_body, static_cast<int32_t>(trIdx.size()), true);
            for (int v : trIdx) writeVarint(_body, v, true);
            writeVarint(_body, static_cast<int32_t>(paIdx.size()), true);
            for (int v : paIdx) writeVarint(_body, v, true);
            writeSkinSlots(collectSkinSlots(skin), nonessential);
        }

        // Events
        auto &events = _data->getEvents();
        writeVarint(_body, static_cast<int32_t>(events.size()), true);
        for (size_t i = 0; i < events.size(); ++i) {
            EventData *ed = events[i];
            writeStringRef(_body, ed->getName());
            writeVarint(_body, ed->getIntValue(), false);
            writeFloat(_body, ed->getFloatValue());
            writeString(_body, ed->getStringValue(), false);
            writeString(_body, ed->getAudioPath(), true);
            if (!ed->getAudioPath().isEmpty()) {
                writeFloat(_body, ed->getVolume());
                writeFloat(_body, ed->getBalance());
            }
        }

        // Animations
        auto &anims = _data->getAnimations();
        writeVarint(_body, static_cast<int32_t>(anims.size()), true);
        for (size_t i = 0; i < anims.size(); ++i) {
            writeAnimation(anims[i], skinIndexMap);
        }

        // Header (built after body so missing hash can be derived deterministically)
        writeString(_hdr, ensureExportHash(_data, &_body), false);
        writeString(_hdr, ensureExportVersion(_data), false);
        writeFloat(_hdr, _data->getX());
        writeFloat(_hdr, _data->getY());
        writeFloat(_hdr, _data->getWidth());
        writeFloat(_hdr, _data->getHeight());
        writeBoolean(_hdr, nonessential);
        if (nonessential) {
            writeFloat(_hdr, _data->getFps() > 0.0f ? _data->getFps() : 30.0f);
            writeString(_hdr, _data->getImagesPath(), false);
            writeString(_hdr, _data->getAudioPath(), false);
        }

        // Finalize strings table
        writeVarint(_stringsBuf, static_cast<int32_t>(_strings.size()), true);
        for (const auto &s : _strings) {
            writeString(_stringsBuf, s, false);
        }

        FILE *f = open_utf8_wb(outPath);
        if (!f) return false;
        bool ok = true;
        if (!_hdr.empty() && std::fwrite(_hdr.data(), 1, _hdr.size(), f) != _hdr.size()) ok = false;
        if (ok && !_stringsBuf.empty() && std::fwrite(_stringsBuf.data(), 1, _stringsBuf.size(), f) != _stringsBuf.size()) ok = false;
        if (ok && !_body.empty() && std::fwrite(_body.data(), 1, _body.size(), f) != _body.size()) ok = false;
        std::fclose(f);
        return ok;
    }
};

} // namespace spine

int spine_export_json(SpineSkeletonData *d, const char *out_path) {
    if (!d || !d->data || !out_path) return -1;
    return SpineBinaryWriter::writeSkeletonDataJson(d->data, out_path) ? 0 : -1;
}

int spine_export_binary(SpineSkeletonData *data, const char *out_path) {
    return spine_export_binary_ex(data, out_path, 1);
}

int spine_export_binary_ex(SpineSkeletonData *data, const char *out_path, int nonessential) {
    if (!data || !data->data || !out_path) return -1;
    return SpineBinaryWriter::writeSkeletonData(data->data, out_path, nonessential != 0) ? 0 : -1;
}

// ═══════════════════════════════════════════════════════════════════════════════
// Render commands (software rasterizer feed)
// ═══════════════════════════════════════════════════════════════════════════════

static uint32_t pack_color(float r, float g, float b, float a) {
    auto clamp = [](float v) -> uint8_t {
        if (v < 0) return 0;
        if (v > 1) return 255;
        return (uint8_t)(v * 255.0f + 0.5f);
    };
    return ((uint32_t)clamp(r))
         | ((uint32_t)clamp(g) << 8)
         | ((uint32_t)clamp(b) << 16)
         | ((uint32_t)clamp(a) << 24);
}

static AtlasRegion *find_atlas_region_with_fallback(Atlas *atlas, const char *region_name) {
    if (!atlas || !region_name) return nullptr;
    AtlasRegion *region = atlas->findRegion(region_name);
    if (!region) {
        std::string stripped(region_name);
        if (stripped.size() > 4) {
            std::string tail = stripped.substr(stripped.size() - 4);
            for (char &ch : tail) {
                if (ch >= 'A' && ch <= 'Z') ch = (char)(ch + 32);
            }
            if (tail == ".png") {
                stripped.resize(stripped.size() - 4);
                region = atlas->findRegion(stripped.c_str());
            }
        }
    }
    return region;
}

static int page_index_for_region(Atlas *atlas, AtlasRegion *region) {
    if (!atlas || !region) return -1;
    auto &pages = atlas->getPages();
    for (int i = 0; i < (int)pages.size(); ++i) {
        if (pages[i] == region->page) return i;
    }
    return -1;
}

static int find_page_index(SpineSkeleton *sk, void *renderer_obj, const String &path) {
    if (!sk || !sk->data_ref || !sk->data_ref->atlas_ref) return -1;
    Atlas *atlas = sk->data_ref->atlas_ref->atlas;
    if (renderer_obj) {
        int idx = page_index_for_region(atlas, static_cast<AtlasRegion *>(renderer_obj));
        if (idx >= 0) return idx;
    }
    AtlasRegion *region = find_atlas_region_with_fallback(atlas, path.buffer());
    return page_index_for_region(atlas, region);
}

int spine_skeleton_data_find_region(
    SpineSkeletonData *data,
    const char *region_name,
    SpineAtlasRegionInfo *out
) {
    if (!data || !data->atlas_ref || !data->atlas_ref->atlas || !region_name || !out) return -1;
    Atlas *atlas = data->atlas_ref->atlas;
    AtlasRegion *region = find_atlas_region_with_fallback(atlas, region_name);
    if (!region) return -1;
    int page_idx = page_index_for_region(atlas, region);
    out->page_index = page_idx;
    out->x = region->x;
    out->y = region->y;
    out->width = region->width;
    out->height = region->height;
    out->degrees = region->degrees;
    out->offset_x = region->offsetX;
    out->offset_y = region->offsetY;
    out->original_width = region->originalWidth;
    out->original_height = region->originalHeight;
    out->u = region->u;
    out->v = region->v;
    out->u2 = region->u2;
    out->v2 = region->v2;
    return 0;
}

int spine_skeleton_get_render_commands(
        SpineSkeleton  *sk,
        SpineVertex    *vbuf,  int vcap,
        uint16_t       *ibuf,  int icap,
        SpineRenderCmd *cbuf,  int ccap)
{
    if (!sk) return -1;

    int vcur = 0, icur = 0, ccur = 0;
    auto &slots = sk->skeleton->getDrawOrder();

    for (int si = 0; si < (int)slots.size(); si++) {
        Slot *slot = slots[si];
        Attachment *att = slot->getAttachment();
        if (!att) continue;

        if (att->getRTTI().isExactly(RegionAttachment::rtti)) {
            auto *ra = static_cast<RegionAttachment *>(att);

            if (vcur + 4 > vcap || icur + 6 > icap || ccur + 1 > ccap)
                break; // buffer full

            float verts[8];
            ra->computeWorldVertices(slot->getBone(), verts, 0, 2);

            float *uvs = ra->getUVs().buffer();
            uint32_t col = pack_color(
                slot->getColor().r * ra->getColor().r,
                slot->getColor().g * ra->getColor().g,
                slot->getColor().b * ra->getColor().b,
                slot->getColor().a * ra->getColor().a);

            for (int k = 0; k < 4; k++) {
                vbuf[vcur + k] = { verts[k*2], verts[k*2+1],
                                   uvs[k*2],   uvs[k*2+1], col };
            }

            uint16_t base = (uint16_t)vcur;
            ibuf[icur+0] = base+0; ibuf[icur+1] = base+1; ibuf[icur+2] = base+2;
            ibuf[icur+3] = base+2; ibuf[icur+4] = base+3; ibuf[icur+5] = base+0;

            const char *slot_att_name = resolve_attachment_placeholder_name(sk->skeleton, slot, att);
            cbuf[ccur] = {
                find_page_index(sk, ra->getRendererObject(), ra->getPath()),
                4, 6,
                vbuf + vcur,
                ibuf + icur,
                (int)slot->getData().getBlendMode(),
                slot->getData().getName().buffer(),
                slot_att_name,
                0
            };
            vcur += 4; icur += 6; ccur++;

        } else if (att->getRTTI().isExactly(MeshAttachment::rtti)) {
            auto *ma = static_cast<MeshAttachment *>(att);
            int   wvc = (int)ma->getWorldVerticesLength() / 2;
            int   wic = (int)ma->getTriangles().size();

            if (vcur + wvc > vcap || icur + wic > icap || ccur + 1 > ccap)
                break;

            Vector<float> wv;
            wv.setSize(wvc * 2, 0.0f);
            ma->computeWorldVertices(*slot, 0, wvc * 2, wv.buffer(), 0, 2);

            float *uvs = ma->getUVs().buffer();
            uint32_t col = pack_color(
                slot->getColor().r * ma->getColor().r,
                slot->getColor().g * ma->getColor().g,
                slot->getColor().b * ma->getColor().b,
                slot->getColor().a * ma->getColor().a);

            for (int k = 0; k < wvc; k++) {
                vbuf[vcur + k] = { wv[k*2], wv[k*2+1],
                                   uvs[k*2], uvs[k*2+1], col };
            }

            auto &tri = ma->getTriangles();
            for (int k = 0; k < wic; k++)
                ibuf[icur + k] = (uint16_t)(vcur + tri[k]);

            const char *slot_att_name = resolve_attachment_placeholder_name(sk->skeleton, slot, att);
            cbuf[ccur] = {
                find_page_index(sk, ma->getRendererObject(), ma->getPath()), wvc, wic,
                vbuf + vcur,
                ibuf + icur,
                (int)slot->getData().getBlendMode(),
                slot->getData().getName().buffer(),
                slot_att_name,
                1
            };
            vcur += wvc; icur += wic; ccur++;
        }
        // Other attachment types (bounding box, clipping, etc.) are skipped.
    }
    return ccur;
}

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <shobjidl.h>
#include <string>
#include <vector>

static std::wstring utf8_to_wide(const char *s) {
    if (!s || !*s) return L"";
    int n = MultiByteToWideChar(CP_UTF8, 0, s, -1, nullptr, 0);
    if (n <= 1) return L"";
    std::wstring w(n - 1, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s, -1, &w[0], n);
    return w;
}

static bool wide_to_utf8_buf(const wchar_t *w, std::string &out) {
    if (!w || !*w) return false;
    int n = WideCharToMultiByte(CP_UTF8, 0, w, -1, nullptr, 0, nullptr, nullptr);
    if (n <= 1) return false;
    std::string s(n - 1, '\0');
    WideCharToMultiByte(CP_UTF8, 0, w, -1, &s[0], n, nullptr, nullptr);
    if (!out.empty()) out.push_back('\n');
    out.append(s);
    return true;
}

extern "C" int spine_win_file_dialog(
    int mode,
    const char *default_name,
    const char *filter_desc,
    const char *filter_spec,
    char *out_buf,
    int out_cap
) {
    if (!out_buf || out_cap <= 0) return -1;
    out_buf[0] = '\0';

    HRESULT hrCo = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    bool need_uninit = SUCCEEDED(hrCo);

    std::wstring wname = utf8_to_wide(default_name);
    std::wstring wdesc = utf8_to_wide(filter_desc);
    std::wstring wspec = utf8_to_wide(filter_spec);
    if (wdesc.empty()) wdesc = L"Files";

    std::string joined;
    int rc = 0;

    if (mode == 3) {
        IFileSaveDialog *pfd = nullptr;
        if (SUCCEEDED(CoCreateInstance(CLSID_FileSaveDialog, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&pfd)))) {
            if (!wname.empty()) pfd->SetFileName(wname.c_str());
            if (!wspec.empty()) {
                COMDLG_FILTERSPEC specs[2] = { { wdesc.c_str(), wspec.c_str() }, { L"All Files", L"*.*" } };
                pfd->SetFileTypes(2, specs);
                pfd->SetFileTypeIndex(1);
            }
            if (SUCCEEDED(pfd->Show(nullptr))) {
                IShellItem *psi = nullptr;
                if (SUCCEEDED(pfd->GetResult(&psi))) {
                    PWSTR psz = nullptr;
                    if (SUCCEEDED(psi->GetDisplayName(SIGDN_FILESYSPATH, &psz)) && psz) {
                        wide_to_utf8_buf(psz, joined);
                        CoTaskMemFree(psz);
                        rc = 1;
                    }
                    psi->Release();
                }
            }
            pfd->Release();
        } else {
            rc = -1;
        }
    } else {
        IFileOpenDialog *pfd = nullptr;
        if (SUCCEEDED(CoCreateInstance(CLSID_FileOpenDialog, nullptr, CLSCTX_ALL, IID_PPV_ARGS(&pfd)))) {
            DWORD opts = 0;
            pfd->GetOptions(&opts);
            opts |= FOS_FORCEFILESYSTEM;
            if (mode == 1) opts |= FOS_PICKFOLDERS;
            else if (mode == 2) opts |= FOS_ALLOWMULTISELECT;
            pfd->SetOptions(opts);
            if (mode != 1 && !wspec.empty()) {
                COMDLG_FILTERSPEC specs[2] = { { wdesc.c_str(), wspec.c_str() }, { L"All Files", L"*.*" } };
                pfd->SetFileTypes(2, specs);
                pfd->SetFileTypeIndex(1);
            }
            if (SUCCEEDED(pfd->Show(nullptr))) {
                if (mode == 2) {
                    IShellItemArray *psia = nullptr;
                    if (SUCCEEDED(pfd->GetResults(&psia))) {
                        DWORD count = 0;
                        psia->GetCount(&count);
                        for (DWORD i = 0; i < count; ++i) {
                            IShellItem *psi = nullptr;
                            if (SUCCEEDED(psia->GetItemAt(i, &psi))) {
                                PWSTR psz = nullptr;
                                if (SUCCEEDED(psi->GetDisplayName(SIGDN_FILESYSPATH, &psz)) && psz) {
                                    wide_to_utf8_buf(psz, joined);
                                    CoTaskMemFree(psz);
                                }
                                psi->Release();
                            }
                        }
                        psia->Release();
                        if (!joined.empty()) rc = 1;
                    }
                } else {
                    IShellItem *psi = nullptr;
                    if (SUCCEEDED(pfd->GetResult(&psi))) {
                        PWSTR psz = nullptr;
                        if (SUCCEEDED(psi->GetDisplayName(SIGDN_FILESYSPATH, &psz)) && psz) {
                            wide_to_utf8_buf(psz, joined);
                            CoTaskMemFree(psz);
                            rc = 1;
                        }
                        psi->Release();
                    }
                }
            }
            pfd->Release();
        } else {
            rc = -1;
        }
    }

    if (need_uninit) CoUninitialize();
    if (rc == 1) {
        if ((int)joined.size() >= out_cap) return -1;
        std::memcpy(out_buf, joined.data(), joined.size());
        out_buf[joined.size()] = '\0';
    }
    return rc;
}
#endif
