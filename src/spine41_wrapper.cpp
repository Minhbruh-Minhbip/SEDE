// spine41_wrapper.cpp – Complete native Spine 4.1 C++ runtime wrapper,
// lossless Binary (.skel) writer, internal JSON serializer, and renderer feed
// built directly on top of spine-4.1-godot (namespace spine41).

#include "spine41_wrapper.h"

#include <spine/spine.h>
#include <spine/SequenceTimeline.h>

#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <limits>
#include <string>
#include <unordered_map>
#include <vector>

#ifdef _WIN32
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#endif

namespace spine41 {
SpineExtension *getDefaultExtension() {
    return new DefaultSpineExtension();
}
} // namespace spine41

using namespace spine41;

namespace {

struct ExtensionInit41 {
    ExtensionInit41() {
        SpineExtension::setInstance(spine41::getDefaultExtension());
    }
};
static ExtensionInit41 _ext_init_41;

thread_local std::string g_last_error_41;

FILE *open_utf8_file(const char *path, const char *mode) {
    if (!path || !path[0] || !mode) return nullptr;
#ifdef _WIN32
    int wlen = MultiByteToWideChar(CP_UTF8, 0, path, -1, nullptr, 0);
    if (wlen <= 0) return nullptr;
    std::wstring wpath(static_cast<size_t>(wlen), L'\0');
    MultiByteToWideChar(CP_UTF8, 0, path, -1, &wpath[0], wlen);
    std::wstring wmode;
    for (const char *p = mode; *p; ++p) wmode.push_back(static_cast<wchar_t>(*p));
    return _wfopen(wpath.c_str(), wmode.c_str());
#else
    return std::fopen(path, mode);
#endif
}

bool read_file_bytes(const char *path, std::vector<unsigned char> &out) {
    FILE *f = open_utf8_file(path, "rb");
    if (!f) return false;
    if (std::fseek(f, 0, SEEK_END) != 0) {
        std::fclose(f);
        return false;
    }
    long sz = std::ftell(f);
    if (sz < 0) {
        std::fclose(f);
        return false;
    }
    std::rewind(f);
    out.resize(static_cast<size_t>(sz));
    if (sz > 0 && std::fread(out.data(), 1, static_cast<size_t>(sz), f) != static_cast<size_t>(sz)) {
        std::fclose(f);
        out.clear();
        return false;
    }
    std::fclose(f);
    return true;
}

class RustTextureLoader41 : public TextureLoader {
public:
    void load(AtlasPage &page, const String &path) override {
        char *p = new char[path.length() + 1];
        std::strcpy(p, path.buffer());
        page.setRendererObject(p);
        page.texturePath = path;

        if (page.width <= 0 || page.height <= 0) {
            FILE *f = open_utf8_file(path.buffer(), "rb");
            if (f) {
                unsigned char header[24] = {};
                const unsigned char sig[8] = {137, 80, 78, 71, 13, 10, 26, 10};
                if (std::fread(header, 1, sizeof(header), f) == sizeof(header)
                    && std::memcmp(header, sig, sizeof(sig)) == 0) {
                    auto read_dim = [&header](int off) -> unsigned long {
                        return (static_cast<unsigned long>(header[off]) << 24)
                             | (static_cast<unsigned long>(header[off + 1]) << 16)
                             | (static_cast<unsigned long>(header[off + 2]) << 8)
                             | static_cast<unsigned long>(header[off + 3]);
                    };
                    unsigned long w = read_dim(16);
                    unsigned long h = read_dim(20);
                    if (w > 0 && h > 0
                        && w <= static_cast<unsigned long>(std::numeric_limits<int>::max())
                        && h <= static_cast<unsigned long>(std::numeric_limits<int>::max())) {
                        page.width = static_cast<int>(w);
                        page.height = static_cast<int>(h);
                    }
                }
                std::fclose(f);
            }
        }
    }

    void unload(void *texture) override {
        delete[] static_cast<char *>(texture);
    }
};

uint8_t clamp_byte(float v) {
    if (v <= 0.0f) return 0;
    if (v >= 1.0f) return 255;
    return static_cast<uint8_t>(v * 255.0f + 0.5f);
}

uint32_t pack_rgba_abgr(float r, float g, float b, float a) {
    return (static_cast<uint32_t>(clamp_byte(r)))
         | (static_cast<uint32_t>(clamp_byte(g)) << 8)
         | (static_cast<uint32_t>(clamp_byte(b)) << 16)
         | (static_cast<uint32_t>(clamp_byte(a)) << 24);
}

uint32_t pack_bone_rgba(const Color &c) {
    if (c.r == 0.0f && c.g == 0.0f && c.b == 0.0f && c.a == 0.0f) return 0;
    return (static_cast<uint32_t>(clamp_byte(c.r)) << 24)
         | (static_cast<uint32_t>(clamp_byte(c.g)) << 16)
         | (static_cast<uint32_t>(clamp_byte(c.b)) << 8)
         | (static_cast<uint32_t>(clamp_byte(c.a)));
}

AtlasRegion *find_atlas_region_fallback(Atlas *atlas, const char *region_name) {
    if (!atlas || !region_name) return nullptr;
    AtlasRegion *region = atlas->findRegion(region_name);
    if (!region) {
        std::string stripped(region_name);
        if (stripped.size() > 4) {
            std::string tail = stripped.substr(stripped.size() - 4);
            for (char &ch : tail) {
                if (ch >= 'A' && ch <= 'Z') ch = static_cast<char>(ch + 32);
            }
            if (tail == ".png") {
                stripped.resize(stripped.size() - 4);
                region = atlas->findRegion(stripped.c_str());
            }
        }
    }
    return region;
}

int page_index_for_region(Atlas *atlas, TextureRegion *region) {
    if (!atlas || !region) return -1;
    AtlasRegion *ar = static_cast<AtlasRegion *>(region);
    auto &pages = atlas->getPages();
    for (int i = 0; i < static_cast<int>(pages.size()); ++i) {
        if (pages[i] == ar->page) return i;
    }
    return -1;
}

const char *resolve_attachment_placeholder_name(Skeleton *skeleton, Slot *slot, Attachment *att) {
    if (!skeleton || !slot || !att) return att ? att->getName().buffer() : nullptr;
    int slot_index = slot->getData().getIndex();
    auto find_in_skin = [&](Skin *skin) -> const char * {
        if (!skin) return nullptr;
        auto entries = skin->getAttachments();
        while (entries.hasNext()) {
            auto &entry = entries.next();
            if (static_cast<int>(entry._slotIndex) == slot_index && entry._attachment == att) {
                return entry._name.buffer();
            }
        }
        return nullptr;
    };
    if (const char *hit = find_in_skin(skeleton->getSkin())) return hit;
    if (skeleton->getData()) {
        if (const char *hit = find_in_skin(skeleton->getData()->getDefaultSkin())) return hit;
    }
    const String &setup_att = slot->getData().getAttachmentName();
    if (setup_att.length() > 0 && skeleton->getAttachment(slot_index, setup_att) == att) {
        return setup_att.buffer();
    }
    return att->getName().buffer();
}

const char *attachment_type_name(Attachment *att) {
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

} // namespace

// ── Opaque handle structs ─────────────────────────────────────────────────────
struct Spine41Atlas {
    Atlas              *atlas = nullptr;
    RustTextureLoader41 loader;
};

struct Spine41SkeletonData {
    SkeletonData  *data = nullptr;
    Spine41Atlas  *atlas_ref = nullptr; // non-owning
};

struct Spine41Skeleton {
    Skeleton            *skeleton = nullptr;
    Spine41SkeletonData *data_ref = nullptr; // non-owning
    Skin                *custom_skin = nullptr;
};

struct Spine41AnimStateData {
    AnimationStateData *data = nullptr;
};

struct Spine41AnimState {
    AnimationState *state = nullptr;
};

// ═══════════════════════════════════════════════════════════════════════════════
// Spine41BinaryWriter (Binary .skel writer + internal JSON serializer)
// ═══════════════════════════════════════════════════════════════════════════════

namespace spine41 {

namespace {

struct SkinSlotBucket41 {
    size_t slotIndex;
    std::vector<Skin::AttachmentMap::Entry> items;
};

std::vector<SkinSlotBucket41> collectSkinSlots41(Skin *skin) {
    std::vector<SkinSlotBucket41> result;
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

bool findParentMeshLocation41(SkeletonData *data, MeshAttachment *parentMesh,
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

bool findAttachmentSkinAndKey41(SkeletonData *data, Attachment *att, int slotIndex,
                                Skin *&outSkin, String &outKey) {
    if (!data || !att) return false;
    auto &skins = data->getSkins();
    for (size_t s = 0; s < skins.size(); ++s) {
        auto entries = skins[s]->getAttachments();
        while (entries.hasNext()) {
            auto &entry = entries.next();
            if (static_cast<int>(entry._slotIndex) == slotIndex && entry._attachment == att) {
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
                if (entry._attachment->getRTTI().instanceOf(VertexAttachment::rtti)) {
                    VertexAttachment *other = static_cast<VertexAttachment *>(entry._attachment);
                    if (other->getTimelineAttachment() == att) {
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

std::vector<std::pair<int, int>> computeDrawOrderOffsets41(size_t slotCount, Vector<int> &order) {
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

void computeFallbackRawHash8(const std::vector<uint8_t> &body, unsigned char out[8]) {
    uint64_t h = 14695981039346656037ULL;
    for (uint8_t b : body) {
        h ^= b;
        h *= 1099511628211ULL;
    }
    for (int i = 0; i < 8; ++i) {
        out[i] = static_cast<unsigned char>((h >> ((7 - i) * 8)) & 0xFFu);
    }
}

const char *transformModeName41(TransformMode m) {
    switch (m) {
        case TransformMode_OnlyTranslation:        return "onlyTranslation";
        case TransformMode_NoRotationOrReflection: return "noRotationOrReflection";
        case TransformMode_NoScale:                return "noScale";
        case TransformMode_NoScaleOrReflection:    return "noScaleOrReflection";
        default:                                   return "normal";
    }
}

const char *blendModeName41(BlendMode m) {
    switch (m) {
        case BlendMode_Additive: return "additive";
        case BlendMode_Multiply: return "multiply";
        case BlendMode_Screen:   return "screen";
        default:                 return "normal";
    }
}

const char *positionModeName41(PositionMode m) {
    return (m == PositionMode_Fixed) ? "fixed" : "percent";
}

const char *spacingModeName41(SpacingMode m) {
    switch (m) {
        case SpacingMode_Fixed:        return "fixed";
        case SpacingMode_Percent:      return "percent";
        case SpacingMode_Proportional: return "proportional";
        default:                       return "length";
    }
}

const char *rotateModeName41(RotateMode m) {
    switch (m) {
        case RotateMode_Chain:      return "chain";
        case RotateMode_ChainScale: return "chainScale";
        default:                    return "tangent";
    }
}

const char *sequenceModeName41(SequenceMode m) {
    switch (m) {
        case SequenceMode::once:            return "once";
        case SequenceMode::loop:            return "loop";
        case SequenceMode::pingpong:        return "pingpong";
        case SequenceMode::onceReverse:     return "onceReverse";
        case SequenceMode::loopReverse:     return "loopReverse";
        case SequenceMode::pingpongReverse: return "pingpongReverse";
        default:                            return "hold";
    }
}

bool isColorZero(const Color &c) {
    return c.r == 0.0f && c.g == 0.0f && c.b == 0.0f && c.a == 0.0f;
}

bool isColorWhite(const Color &c) {
    return clamp_byte(c.r) == 255 && clamp_byte(c.g) == 255
        && clamp_byte(c.b) == 255 && clamp_byte(c.a) == 255;
}

void appendJsonStr(std::string &out, const char *s) {
    if (!s) {
        out.append("null");
        return;
    }
    out.push_back('"');
    for (const unsigned char *p = reinterpret_cast<const unsigned char *>(s); *p; ++p) {
        unsigned char c = *p;
        switch (c) {
            case '"':  out.append("\\\""); break;
            case '\\': out.append("\\\\"); break;
            case '\b': out.append("\\b"); break;
            case '\f': out.append("\\f"); break;
            case '\n': out.append("\\n"); break;
            case '\r': out.append("\\r"); break;
            case '\t': out.append("\\t"); break;
            default:
                if (c < 0x20) {
                    char buf[8];
                    std::snprintf(buf, sizeof(buf), "\\u%04x", static_cast<unsigned int>(c));
                    out.append(buf);
                } else {
                    out.push_back(static_cast<char>(c));
                }
                break;
        }
    }
    out.push_back('"');
}

void appendJsonFloat(std::string &out, float v) {
    if (!std::isfinite(v) || std::fabs(v) == 0.0f) {
        out.push_back('0');
        return;
    }
    char buf[64];
    std::snprintf(buf, sizeof(buf), "%.9g", static_cast<double>(v));
    if (std::strcmp(buf, "-0") == 0) {
        out.push_back('0');
    } else {
        out.append(buf);
    }
}

void appendJsonInt(std::string &out, long long v) {
    char buf[32];
    std::snprintf(buf, sizeof(buf), "%lld", v);
    out.append(buf);
}

void appendJsonHexRgba(std::string &out, const Color &c) {
    char buf[16];
    std::snprintf(buf, sizeof(buf), "\"%02x%02x%02x%02x\"",
        static_cast<unsigned int>(clamp_byte(c.r)),
        static_cast<unsigned int>(clamp_byte(c.g)),
        static_cast<unsigned int>(clamp_byte(c.b)),
        static_cast<unsigned int>(clamp_byte(c.a)));
    out.append(buf);
}

void appendJsonHexRgba4(std::string &out, float r, float g, float b, float a) {
    char buf[16];
    std::snprintf(buf, sizeof(buf), "\"%02x%02x%02x%02x\"",
        static_cast<unsigned int>(clamp_byte(r)),
        static_cast<unsigned int>(clamp_byte(g)),
        static_cast<unsigned int>(clamp_byte(b)),
        static_cast<unsigned int>(clamp_byte(a)));
    out.append(buf);
}

void appendJsonHexRgb3(std::string &out, float r, float g, float b) {
    char buf[16];
    std::snprintf(buf, sizeof(buf), "\"%02x%02x%02x\"",
        static_cast<unsigned int>(clamp_byte(r)),
        static_cast<unsigned int>(clamp_byte(g)),
        static_cast<unsigned int>(clamp_byte(b)));
    out.append(buf);
}

void appendJsonVertices(std::string &out, VertexAttachment *va) {
    Vector<size_t> &bones = va->getBones();
    Vector<float> &verts = va->getVertices();
    size_t vertexCount = va->getWorldVerticesLength() >> 1;
    out.push_back('[');
    if (bones.size() == 0) {
        size_t len = vertexCount << 1;
        for (size_t i = 0; i < len; ++i) {
            if (i > 0) out.push_back(',');
            appendJsonFloat(out, i < verts.size() ? verts[i] : 0.0f);
        }
    } else {
        size_t b = 0, v = 0;
        bool first = true;
        for (size_t i = 0; i < vertexCount; ++i) {
            int boneCount = static_cast<int>(b < bones.size() ? bones[b++] : 0);
            if (!first) out.push_back(',');
            first = false;
            appendJsonInt(out, boneCount);
            for (int ii = 0; ii < boneCount; ++ii) {
                int boneIdx = static_cast<int>(b < bones.size() ? bones[b++] : 0);
                out.push_back(',');
                appendJsonInt(out, boneIdx);
                out.push_back(',');
                appendJsonFloat(out, v < verts.size() ? verts[v++] : 0.0f);
                out.push_back(',');
                appendJsonFloat(out, v < verts.size() ? verts[v++] : 0.0f);
                out.push_back(',');
                appendJsonFloat(out, v < verts.size() ? verts[v++] : 0.0f);
            }
        }
    }
    out.push_back(']');
}

void appendJsonSequence(std::string &out, Sequence *seq) {
    if (!seq) return;
    out.append(",\"sequence\":{\"count\":");
    appendJsonInt(out, static_cast<long long>(seq->getRegions().size()));
    out.append(",\"start\":");
    appendJsonInt(out, seq->getStart());
    out.append(",\"digits\":");
    appendJsonInt(out, seq->getDigits());
    out.append(",\"setupIndex\":");
    appendJsonInt(out, seq->getSetupIndex());
    out.push_back('}');
}

void appendJsonCurve41(std::string &out, CurveTimeline *ct, size_t frameIndex, size_t dims) {
    int kind = ct->getCurveKind(frameIndex);
    if (kind == 1) {
        out.append(",\"curve\":\"stepped\"");
    } else if (kind == 2) {
        out.append(",\"curve\":[");
        for (size_t d = 0; d < dims; ++d) {
            float cx1 = 0.0f, cy1 = 0.0f, cx2 = 0.0f, cy2 = 0.0f;
            ct->getBezierHandle(frameIndex, d, cx1, cy1, cx2, cy2);
            if (d > 0) out.push_back(',');
            appendJsonFloat(out, cx1); out.push_back(',');
            appendJsonFloat(out, cy1); out.push_back(',');
            appendJsonFloat(out, cx2); out.push_back(',');
            appendJsonFloat(out, cy2);
        }
        out.push_back(']');
    }
}

} // namespace

class Spine41BinaryWriter {
public:
    static bool writeSkeletonData(
        SkeletonData *data,
        const char *outPath,
        bool nonessential,
        const char *versionOverride
    ) {
        if (!data || !outPath || !outPath[0]) return false;
        std::vector<uint8_t> bytes;
        Spine41BinaryWriter writer(data);
        if (!writer.serialize(bytes, nonessential, versionOverride)) return false;
        FILE *f = open_utf8_file(outPath, "wb");
        if (!f) {
            g_last_error_41 = std::string("Unable to open output path for writing: ") + outPath;
            return false;
        }
        bool ok = bytes.empty() || std::fwrite(bytes.data(), 1, bytes.size(), f) == bytes.size();
        std::fclose(f);
        if (!ok) g_last_error_41 = "Failed to write all Spine 4.1 binary bytes.";
        return ok;
    }

    static bool writeInternalJson(SkeletonData *data, std::string &out) {
        if (!data) return false;
        out.clear();
        out.reserve(32768);
        return writeInternalJsonImpl(data, out);
    }

private:
    SkeletonData *_data;
    std::vector<uint8_t> _hdr;
    std::vector<uint8_t> _stringsBuf;
    std::vector<uint8_t> _body;
    std::vector<String> _strings;
    std::unordered_map<std::string, int> _stringMap;

    explicit Spine41BinaryWriter(SkeletonData *data) : _data(data) {}

    static void writeByte(std::vector<uint8_t> &buf, uint8_t v) { buf.push_back(v); }
    static void writeSByte(std::vector<uint8_t> &buf, int8_t v) { writeByte(buf, static_cast<uint8_t>(v)); }
    static void writeBoolean(std::vector<uint8_t> &buf, bool v) { writeByte(buf, v ? 1 : 0); }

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

    static void writeColor(std::vector<uint8_t> &buf, const Color &c) {
        writeByte(buf, clamp_byte(c.r));
        writeByte(buf, clamp_byte(c.g));
        writeByte(buf, clamp_byte(c.b));
        writeByte(buf, clamp_byte(c.a));
    }

    static void writeColorOrDefault(std::vector<uint8_t> &buf, const Color &c, uint32_t defaultRgba) {
        if (isColorZero(c)) {
            writeInt(buf, defaultRgba);
        } else {
            writeColor(buf, c);
        }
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

    void writeSequence(Sequence *seq) {
        if (!seq) {
            writeBoolean(_body, false);
            return;
        }
        writeBoolean(_body, true);
        writeVarint(_body, static_cast<int32_t>(seq->getRegions().size()), true);
        writeVarint(_body, seq->getStart(), true);
        writeVarint(_body, seq->getDigits(), true);
        writeVarint(_body, seq->getSetupIndex(), true);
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

    void writeCurve(CurveTimeline *ct, size_t frameIndex, size_t dims) {
        int kind = ct->getCurveKind(frameIndex);
        if (kind == CurveTimeline::STEPPED) {
            writeSByte(_body, static_cast<int8_t>(SkeletonBinary::CURVE_STEPPED));
        } else if (kind == CurveTimeline::BEZIER) {
            writeSByte(_body, static_cast<int8_t>(SkeletonBinary::CURVE_BEZIER));
            for (size_t d = 0; d < dims; ++d) {
                float cx1 = 0.0f, cy1 = 0.0f, cx2 = 0.0f, cy2 = 0.0f;
                ct->getBezierHandle(frameIndex, d, cx1, cy1, cx2, cy2);
                writeFloat(_body, cx1);
                writeFloat(_body, cy1);
                writeFloat(_body, cx2);
                writeFloat(_body, cy2);
            }
        } else {
            writeSByte(_body, static_cast<int8_t>(SkeletonBinary::CURVE_LINEAR));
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
            writeSequence(r->getSequence());
        } else if (att->getRTTI().isExactly(BoundingBoxAttachment::rtti)) {
            BoundingBoxAttachment *box = static_cast<BoundingBoxAttachment *>(att);
            writeByte(_body, static_cast<uint8_t>(AttachmentType_Boundingbox));
            writeVarint(_body, static_cast<int32_t>(box->getWorldVerticesLength() >> 1), true);
            writeVertices(box);
            if (nonessential) writeColorOrDefault(_body, box->getColor(), 0x60F000FFu);
        } else if (att->getRTTI().isExactly(MeshAttachment::rtti)) {
            MeshAttachment *mesh = static_cast<MeshAttachment *>(att);
            if (mesh->getParentMesh() != nullptr) {
                writeByte(_body, static_cast<uint8_t>(AttachmentType_Linkedmesh));
                writeStringRef(_body, mesh->getPath() == actualName ? String("") : mesh->getPath());
                writeColor(_body, mesh->getColor());
                String skinName;
                String parentKey;
                findParentMeshLocation41(_data, mesh->getParentMesh(), skinName, parentKey);
                writeStringRef(_body, skinName);
                writeStringRef(_body, parentKey);
                writeBoolean(_body, mesh->getTimelineAttachment() == static_cast<Attachment *>(mesh->getParentMesh()));
                writeSequence(mesh->getSequence());
                if (nonessential) {
                    writeFloat(_body, mesh->getWidth());
                    writeFloat(_body, mesh->getHeight());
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
                writeSequence(mesh->getSequence());
                if (nonessential) {
                    writeShortArray(_body, mesh->getEdges());
                    writeFloat(_body, mesh->getWidth());
                    writeFloat(_body, mesh->getHeight());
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
            if (nonessential) writeColorOrDefault(_body, p->getColor(), 0xFF7F00FFu);
        } else if (att->getRTTI().isExactly(PointAttachment::rtti)) {
            PointAttachment *pt = static_cast<PointAttachment *>(att);
            writeByte(_body, static_cast<uint8_t>(AttachmentType_Point));
            writeFloat(_body, pt->getRotation());
            writeFloat(_body, pt->getX());
            writeFloat(_body, pt->getY());
            if (nonessential) writeColorOrDefault(_body, pt->getColor(), 0xF1F100FFu);
        } else if (att->getRTTI().isExactly(ClippingAttachment::rtti)) {
            ClippingAttachment *clip = static_cast<ClippingAttachment *>(att);
            writeByte(_body, static_cast<uint8_t>(AttachmentType_Clipping));
            int endIdx = clip->getEndSlot() ? clip->getEndSlot()->getIndex() : 0;
            writeVarint(_body, endIdx, true);
            writeVarint(_body, static_cast<int32_t>(clip->getWorldVerticesLength() >> 1), true);
            writeVertices(clip);
            if (nonessential) writeColorOrDefault(_body, clip->getColor(), 0xCE3A3AFFu);
        }
    }

    void writeSkinSlots(const std::vector<SkinSlotBucket41> &buckets, bool nonessential) {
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

    void writeTimeline1(CurveTimeline1 *t) {
        size_t fc = t->getFrameCount();
        writeVarint(_body, static_cast<int32_t>(fc), true);
        writeVarint(_body, static_cast<int32_t>(t->countBezierCurves(1)), true);
        if (fc == 0) return;
        auto &frames = t->getFrames();
        writeFloat(_body, frames[0]);
        writeFloat(_body, frames[1]);
        for (size_t fi = 0; fi + 1 < fc; ++fi) {
            size_t next = (fi + 1) * 2;
            writeFloat(_body, frames[next]);
            writeFloat(_body, frames[next + 1]);
            writeCurve(t, fi, 1);
        }
    }

    void writeTimeline2(CurveTimeline2 *t) {
        size_t fc = t->getFrameCount();
        writeVarint(_body, static_cast<int32_t>(fc), true);
        writeVarint(_body, static_cast<int32_t>(t->countBezierCurves(2)), true);
        if (fc == 0) return;
        auto &frames = t->getFrames();
        writeFloat(_body, frames[0]);
        writeFloat(_body, frames[1]);
        writeFloat(_body, frames[2]);
        for (size_t fi = 0; fi + 1 < fc; ++fi) {
            size_t next = (fi + 1) * 3;
            writeFloat(_body, frames[next]);
            writeFloat(_body, frames[next + 1]);
            writeFloat(_body, frames[next + 2]);
            writeCurve(t, fi, 2);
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

        struct AttTimelineEntry {
            int skinIdx;
            int slotIdx;
            String key;
            bool isSequence;
            Timeline *timeline;
        };
        std::vector<AttTimelineEntry> attEntries;
        DrawOrderTimeline *drawOrderTimeline = nullptr;
        EventTimeline *eventTimeline = nullptr;

        auto pushSlot = [&](int idx, Timeline *t) {
            if (slotTimelines.find(idx) == slotTimelines.end()) slotOrder.push_back(idx);
            slotTimelines[idx].push_back(t);
        };
        auto pushBone = [&](int idx, Timeline *t) {
            if (boneTimelines.find(idx) == boneTimelines.end()) boneOrder.push_back(idx);
            boneTimelines[idx].push_back(t);
        };
        auto pushPath = [&](int idx, Timeline *t) {
            if (pathTimelines.find(idx) == pathTimelines.end()) pathOrder.push_back(idx);
            pathTimelines[idx].push_back(t);
        };

        for (size_t i = 0; i < timelines.size(); ++i) {
            Timeline *t = timelines[i];
            if (!t || t->getFrameCount() == 0) continue;
            const RTTI &rtti = t->getRTTI();

            if (rtti.isExactly(AttachmentTimeline::rtti)) {
                pushSlot(static_cast<AttachmentTimeline *>(t)->getSlotIndex(), t);
            } else if (rtti.isExactly(RGBATimeline::rtti)) {
                pushSlot(static_cast<RGBATimeline *>(t)->getSlotIndex(), t);
            } else if (rtti.isExactly(RGBTimeline::rtti)) {
                pushSlot(static_cast<RGBTimeline *>(t)->getSlotIndex(), t);
            } else if (rtti.isExactly(RGBA2Timeline::rtti)) {
                pushSlot(static_cast<RGBA2Timeline *>(t)->getSlotIndex(), t);
            } else if (rtti.isExactly(RGB2Timeline::rtti)) {
                pushSlot(static_cast<RGB2Timeline *>(t)->getSlotIndex(), t);
            } else if (rtti.isExactly(AlphaTimeline::rtti)) {
                pushSlot(static_cast<AlphaTimeline *>(t)->getSlotIndex(), t);
            } else if (rtti.isExactly(RotateTimeline::rtti)) {
                pushBone(static_cast<RotateTimeline *>(t)->getBoneIndex(), t);
            } else if (rtti.isExactly(TranslateTimeline::rtti)) {
                pushBone(static_cast<TranslateTimeline *>(t)->getBoneIndex(), t);
            } else if (rtti.isExactly(TranslateXTimeline::rtti)) {
                pushBone(static_cast<TranslateXTimeline *>(t)->getBoneIndex(), t);
            } else if (rtti.isExactly(TranslateYTimeline::rtti)) {
                pushBone(static_cast<TranslateYTimeline *>(t)->getBoneIndex(), t);
            } else if (rtti.isExactly(ScaleTimeline::rtti)) {
                pushBone(static_cast<ScaleTimeline *>(t)->getBoneIndex(), t);
            } else if (rtti.isExactly(ScaleXTimeline::rtti)) {
                pushBone(static_cast<ScaleXTimeline *>(t)->getBoneIndex(), t);
            } else if (rtti.isExactly(ScaleYTimeline::rtti)) {
                pushBone(static_cast<ScaleYTimeline *>(t)->getBoneIndex(), t);
            } else if (rtti.isExactly(ShearTimeline::rtti)) {
                pushBone(static_cast<ShearTimeline *>(t)->getBoneIndex(), t);
            } else if (rtti.isExactly(ShearXTimeline::rtti)) {
                pushBone(static_cast<ShearXTimeline *>(t)->getBoneIndex(), t);
            } else if (rtti.isExactly(ShearYTimeline::rtti)) {
                pushBone(static_cast<ShearYTimeline *>(t)->getBoneIndex(), t);
            } else if (rtti.isExactly(IkConstraintTimeline::rtti)) {
                ikTimelines.push_back(static_cast<IkConstraintTimeline *>(t));
            } else if (rtti.isExactly(TransformConstraintTimeline::rtti)) {
                transformTimelines.push_back(static_cast<TransformConstraintTimeline *>(t));
            } else if (rtti.isExactly(PathConstraintPositionTimeline::rtti)) {
                pushPath(static_cast<PathConstraintPositionTimeline *>(t)->getPathConstraintIndex(), t);
            } else if (rtti.isExactly(PathConstraintSpacingTimeline::rtti)) {
                pushPath(static_cast<PathConstraintSpacingTimeline *>(t)->getPathConstraintIndex(), t);
            } else if (rtti.isExactly(PathConstraintMixTimeline::rtti)) {
                pushPath(static_cast<PathConstraintMixTimeline *>(t)->getPathConstraintIndex(), t);
            } else if (rtti.isExactly(DeformTimeline::rtti)) {
                DeformTimeline *dt = static_cast<DeformTimeline *>(t);
                Skin *sk = nullptr;
                String key;
                if (dt->getAttachment() && findAttachmentSkinAndKey41(_data, dt->getAttachment(), dt->getSlotIndex(), sk, key)) {
                    auto it = skinIndexMap.find(sk);
                    if (it != skinIndexMap.end()) {
                        attEntries.push_back({it->second, dt->getSlotIndex(), key, false, dt});
                    }
                }
            } else if (rtti.isExactly(SequenceTimeline::rtti)) {
                SequenceTimeline *st = static_cast<SequenceTimeline *>(t);
                Skin *sk = nullptr;
                String key;
                if (st->getAttachment() && findAttachmentSkinAndKey41(_data, st->getAttachment(), st->getSlotIndex(), sk, key)) {
                    auto it = skinIndexMap.find(sk);
                    if (it != skinIndexMap.end()) {
                        attEntries.push_back({it->second, st->getSlotIndex(), key, true, st});
                    }
                }
            } else if (rtti.isExactly(DrawOrderTimeline::rtti)) {
                drawOrderTimeline = static_cast<DrawOrderTimeline *>(t);
            } else if (rtti.isExactly(EventTimeline::rtti)) {
                eventTimeline = static_cast<EventTimeline *>(t);
            }
        }

        // Spine 4.1 writes total timeline count before sections
        int totalTimelines = 0;
        for (int idx : slotOrder) totalTimelines += static_cast<int>(slotTimelines[idx].size());
        for (int idx : boneOrder) totalTimelines += static_cast<int>(boneTimelines[idx].size());
        totalTimelines += static_cast<int>(ikTimelines.size());
        totalTimelines += static_cast<int>(transformTimelines.size());
        for (int idx : pathOrder) totalTimelines += static_cast<int>(pathTimelines[idx].size());
        totalTimelines += static_cast<int>(attEntries.size());
        if (drawOrderTimeline) totalTimelines += 1;
        if (eventTimeline) totalTimelines += 1;
        writeVarint(_body, totalTimelines, true);

        // 1. Slot timelines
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
                } else if (rtti.isExactly(RGBATimeline::rtti)) {
                    RGBATimeline *ct = static_cast<RGBATimeline *>(t);
                    size_t fc = ct->getFrameCount();
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::SLOT_RGBA));
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    writeVarint(_body, static_cast<int32_t>(ct->countBezierCurves(4)), true);
                    auto &frames = ct->getFrames();
                    writeFloat(_body, frames[0]);
                    writeByte(_body, clamp_byte(frames[1]));
                    writeByte(_body, clamp_byte(frames[2]));
                    writeByte(_body, clamp_byte(frames[3]));
                    writeByte(_body, clamp_byte(frames[4]));
                    for (size_t fi = 0; fi + 1 < fc; ++fi) {
                        size_t next = (fi + 1) * 5;
                        writeFloat(_body, frames[next]);
                        writeByte(_body, clamp_byte(frames[next + 1]));
                        writeByte(_body, clamp_byte(frames[next + 2]));
                        writeByte(_body, clamp_byte(frames[next + 3]));
                        writeByte(_body, clamp_byte(frames[next + 4]));
                        writeCurve(ct, fi, 4);
                    }
                } else if (rtti.isExactly(RGBTimeline::rtti)) {
                    RGBTimeline *ct = static_cast<RGBTimeline *>(t);
                    size_t fc = ct->getFrameCount();
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::SLOT_RGB));
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    writeVarint(_body, static_cast<int32_t>(ct->countBezierCurves(3)), true);
                    auto &frames = ct->getFrames();
                    writeFloat(_body, frames[0]);
                    writeByte(_body, clamp_byte(frames[1]));
                    writeByte(_body, clamp_byte(frames[2]));
                    writeByte(_body, clamp_byte(frames[3]));
                    for (size_t fi = 0; fi + 1 < fc; ++fi) {
                        size_t next = (fi + 1) * 4;
                        writeFloat(_body, frames[next]);
                        writeByte(_body, clamp_byte(frames[next + 1]));
                        writeByte(_body, clamp_byte(frames[next + 2]));
                        writeByte(_body, clamp_byte(frames[next + 3]));
                        writeCurve(ct, fi, 3);
                    }
                } else if (rtti.isExactly(RGBA2Timeline::rtti)) {
                    RGBA2Timeline *ct = static_cast<RGBA2Timeline *>(t);
                    size_t fc = ct->getFrameCount();
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::SLOT_RGBA2));
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    writeVarint(_body, static_cast<int32_t>(ct->countBezierCurves(7)), true);
                    auto &frames = ct->getFrames();
                    writeFloat(_body, frames[0]);
                    for (size_t k = 1; k <= 7; ++k) writeByte(_body, clamp_byte(frames[k]));
                    for (size_t fi = 0; fi + 1 < fc; ++fi) {
                        size_t next = (fi + 1) * 8;
                        writeFloat(_body, frames[next]);
                        for (size_t k = 1; k <= 7; ++k) writeByte(_body, clamp_byte(frames[next + k]));
                        writeCurve(ct, fi, 7);
                    }
                } else if (rtti.isExactly(RGB2Timeline::rtti)) {
                    RGB2Timeline *ct = static_cast<RGB2Timeline *>(t);
                    size_t fc = ct->getFrameCount();
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::SLOT_RGB2));
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    writeVarint(_body, static_cast<int32_t>(ct->countBezierCurves(6)), true);
                    auto &frames = ct->getFrames();
                    writeFloat(_body, frames[0]);
                    for (size_t k = 1; k <= 6; ++k) writeByte(_body, clamp_byte(frames[k]));
                    for (size_t fi = 0; fi + 1 < fc; ++fi) {
                        size_t next = (fi + 1) * 7;
                        writeFloat(_body, frames[next]);
                        for (size_t k = 1; k <= 6; ++k) writeByte(_body, clamp_byte(frames[next + k]));
                        writeCurve(ct, fi, 6);
                    }
                } else if (rtti.isExactly(AlphaTimeline::rtti)) {
                    AlphaTimeline *ct = static_cast<AlphaTimeline *>(t);
                    size_t fc = ct->getFrameCount();
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::SLOT_ALPHA));
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    writeVarint(_body, static_cast<int32_t>(ct->countBezierCurves(1)), true);
                    auto &frames = ct->getFrames();
                    writeFloat(_body, frames[0]);
                    writeByte(_body, clamp_byte(frames[1]));
                    for (size_t fi = 0; fi + 1 < fc; ++fi) {
                        size_t next = (fi + 1) * 2;
                        writeFloat(_body, frames[next]);
                        writeByte(_body, clamp_byte(frames[next + 1]));
                        writeCurve(ct, fi, 1);
                    }
                }
            }
        }

        // 2. Bone timelines
        writeVarint(_body, static_cast<int32_t>(boneOrder.size()), true);
        for (int boneIdx : boneOrder) {
            writeVarint(_body, boneIdx, true);
            auto &list = boneTimelines[boneIdx];
            writeVarint(_body, static_cast<int32_t>(list.size()), true);
            for (Timeline *t : list) {
                const RTTI &rtti = t->getRTTI();
                if (rtti.isExactly(RotateTimeline::rtti)) {
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::BONE_ROTATE));
                    writeTimeline1(static_cast<CurveTimeline1 *>(t));
                } else if (rtti.isExactly(TranslateTimeline::rtti)) {
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::BONE_TRANSLATE));
                    writeTimeline2(static_cast<CurveTimeline2 *>(t));
                } else if (rtti.isExactly(TranslateXTimeline::rtti)) {
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::BONE_TRANSLATEX));
                    writeTimeline1(static_cast<CurveTimeline1 *>(t));
                } else if (rtti.isExactly(TranslateYTimeline::rtti)) {
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::BONE_TRANSLATEY));
                    writeTimeline1(static_cast<CurveTimeline1 *>(t));
                } else if (rtti.isExactly(ScaleTimeline::rtti)) {
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::BONE_SCALE));
                    writeTimeline2(static_cast<CurveTimeline2 *>(t));
                } else if (rtti.isExactly(ScaleXTimeline::rtti)) {
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::BONE_SCALEX));
                    writeTimeline1(static_cast<CurveTimeline1 *>(t));
                } else if (rtti.isExactly(ScaleYTimeline::rtti)) {
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::BONE_SCALEY));
                    writeTimeline1(static_cast<CurveTimeline1 *>(t));
                } else if (rtti.isExactly(ShearTimeline::rtti)) {
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::BONE_SHEAR));
                    writeTimeline2(static_cast<CurveTimeline2 *>(t));
                } else if (rtti.isExactly(ShearXTimeline::rtti)) {
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::BONE_SHEARX));
                    writeTimeline1(static_cast<CurveTimeline1 *>(t));
                } else if (rtti.isExactly(ShearYTimeline::rtti)) {
                    writeByte(_body, static_cast<uint8_t>(SkeletonBinary::BONE_SHEARY));
                    writeTimeline1(static_cast<CurveTimeline1 *>(t));
                }
            }
        }

        // 3. IK constraint timelines
        writeVarint(_body, static_cast<int32_t>(ikTimelines.size()), true);
        for (IkConstraintTimeline *ikt : ikTimelines) {
            writeVarint(_body, ikt->getIkConstraintIndex(), true);
            size_t fc = ikt->getFrameCount();
            writeVarint(_body, static_cast<int32_t>(fc), true);
            writeVarint(_body, static_cast<int32_t>(ikt->countBezierCurves(2)), true);
            auto &frames = ikt->getFrames();
            writeFloat(_body, frames[0]);
            writeFloat(_body, frames[1]);
            writeFloat(_body, frames[2]);
            for (size_t fi = 0; fi < fc; ++fi) {
                size_t base = fi * 6;
                writeSByte(_body, static_cast<int8_t>(frames[base + 3] >= 0.0f ? 1 : -1));
                writeBoolean(_body, frames[base + 4] != 0.0f);
                writeBoolean(_body, frames[base + 5] != 0.0f);
                if (fi + 1 < fc) {
                    size_t next = (fi + 1) * 6;
                    writeFloat(_body, frames[next]);
                    writeFloat(_body, frames[next + 1]);
                    writeFloat(_body, frames[next + 2]);
                    writeCurve(ikt, fi, 2);
                }
            }
        }

        // 4. Transform constraint timelines
        writeVarint(_body, static_cast<int32_t>(transformTimelines.size()), true);
        for (TransformConstraintTimeline *tct : transformTimelines) {
            writeVarint(_body, tct->getTransformConstraintIndex(), true);
            size_t fc = tct->getFrameCount();
            writeVarint(_body, static_cast<int32_t>(fc), true);
            writeVarint(_body, static_cast<int32_t>(tct->countBezierCurves(6)), true);
            auto &frames = tct->getFrames();
            for (size_t k = 0; k < 7; ++k) writeFloat(_body, frames[k]);
            for (size_t fi = 0; fi + 1 < fc; ++fi) {
                size_t next = (fi + 1) * 7;
                for (size_t k = 0; k < 7; ++k) writeFloat(_body, frames[next + k]);
                writeCurve(tct, fi, 6);
            }
        }

        // 5. Path constraint timelines
        writeVarint(_body, static_cast<int32_t>(pathOrder.size()), true);
        for (int pcIdx : pathOrder) {
            writeVarint(_body, pcIdx, true);
            auto &list = pathTimelines[pcIdx];
            writeVarint(_body, static_cast<int32_t>(list.size()), true);
            for (Timeline *t : list) {
                const RTTI &rtti = t->getRTTI();
                if (rtti.isExactly(PathConstraintPositionTimeline::rtti)) {
                    writeSByte(_body, static_cast<int8_t>(SkeletonBinary::PATH_POSITION));
                    writeTimeline1(static_cast<CurveTimeline1 *>(t));
                } else if (rtti.isExactly(PathConstraintSpacingTimeline::rtti)) {
                    writeSByte(_body, static_cast<int8_t>(SkeletonBinary::PATH_SPACING));
                    writeTimeline1(static_cast<CurveTimeline1 *>(t));
                } else if (rtti.isExactly(PathConstraintMixTimeline::rtti)) {
                    PathConstraintMixTimeline *pmt = static_cast<PathConstraintMixTimeline *>(t);
                    size_t fc = pmt->getFrameCount();
                    writeSByte(_body, static_cast<int8_t>(SkeletonBinary::PATH_MIX));
                    writeVarint(_body, static_cast<int32_t>(fc), true);
                    writeVarint(_body, static_cast<int32_t>(pmt->countBezierCurves(3)), true);
                    auto &frames = pmt->getFrames();
                    writeFloat(_body, frames[0]);
                    writeFloat(_body, frames[1]);
                    writeFloat(_body, frames[2]);
                    writeFloat(_body, frames[3]);
                    for (size_t fi = 0; fi + 1 < fc; ++fi) {
                        size_t next = (fi + 1) * 4;
                        writeFloat(_body, frames[next]);
                        writeFloat(_body, frames[next + 1]);
                        writeFloat(_body, frames[next + 2]);
                        writeFloat(_body, frames[next + 3]);
                        writeCurve(pmt, fi, 3);
                    }
                }
            }
        }

        // 6. Attachment timelines (deform & sequence) grouped by skin -> slot -> list
        std::unordered_map<int, std::vector<int>> skinSlotOrder;
        std::unordered_map<int, std::unordered_map<int, std::vector<AttTimelineEntry>>> attTree;
        std::vector<int> attSkins;
        for (const auto &ae : attEntries) {
            if (attTree.find(ae.skinIdx) == attTree.end()) attSkins.push_back(ae.skinIdx);
            if (attTree[ae.skinIdx].find(ae.slotIdx) == attTree[ae.skinIdx].end()) {
                skinSlotOrder[ae.skinIdx].push_back(ae.slotIdx);
            }
            attTree[ae.skinIdx][ae.slotIdx].push_back(ae);
        }
        writeVarint(_body, static_cast<int32_t>(attSkins.size()), true);
        for (int skinIdx : attSkins) {
            writeVarint(_body, skinIdx, true);
            auto &sOrder = skinSlotOrder[skinIdx];
            writeVarint(_body, static_cast<int32_t>(sOrder.size()), true);
            for (int slotIdx : sOrder) {
                writeVarint(_body, slotIdx, true);
                const auto &items = attTree[skinIdx][slotIdx];
                writeVarint(_body, static_cast<int32_t>(items.size()), true);
                for (const auto &ae : items) {
                    writeStringRef(_body, ae.key);
                    if (!ae.isSequence) {
                        DeformTimeline *dt = static_cast<DeformTimeline *>(ae.timeline);
                        VertexAttachment *va = dt->getAttachment();
                        bool weighted = va->getBones().size() > 0;
                        Vector<float> &baseVerts = va->getVertices();
                        size_t deformLength = weighted ? (baseVerts.size() / 3 * 2) : baseVerts.size();
                        size_t fc = dt->getFrameCount();
                        writeByte(_body, static_cast<uint8_t>(SkeletonBinary::ATTACHMENT_DEFORM));
                        writeVarint(_body, static_cast<int32_t>(fc), true);
                        writeVarint(_body, static_cast<int32_t>(dt->countBezierCurves(1)), true);
                        auto &frames = dt->getFrames();
                        auto &frameVertices = dt->getVertices();
                        writeFloat(_body, frames[0]);
                        for (size_t fi = 0; fi < fc; ++fi) {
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
                            if (fi + 1 < fc) {
                                writeFloat(_body, frames[fi + 1]);
                                writeCurve(dt, fi, 1);
                            }
                        }
                    } else {
                        SequenceTimeline *st = static_cast<SequenceTimeline *>(ae.timeline);
                        size_t fc = st->getFrameCount();
                        writeByte(_body, static_cast<uint8_t>(SkeletonBinary::ATTACHMENT_SEQUENCE));
                        writeVarint(_body, static_cast<int32_t>(fc), true);
                        auto &frames = st->getFrames();
                        for (size_t fi = 0; fi < fc; ++fi) {
                            size_t base = fi * 3;
                            writeFloat(_body, frames[base]);
                            writeInt(_body, static_cast<uint32_t>(static_cast<int32_t>(frames[base + 1])));
                            writeFloat(_body, frames[base + 2]);
                        }
                    }
                }
            }
        }

        // 7. Draw order timeline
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
                auto offsets = computeDrawOrderOffsets41(slotCount, orders[fi]);
                writeVarint(_body, static_cast<int32_t>(offsets.size()), true);
                for (const auto &kv : offsets) {
                    writeVarint(_body, kv.first, true);
                    writeVarint(_body, kv.second, true);
                }
            }
        }

        // 8. Event timeline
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

    bool serialize(std::vector<uint8_t> &outBytes, bool nonessential, const char *versionOverride) {
        Skin *defaultSkin = _data->getDefaultSkin();
        auto defaultBuckets = collectSkinSlots41(defaultSkin);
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
            if (nonessential) writeColorOrDefault(_body, b->getColor(), 0x9B9B9BFFu);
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
                writeByte(_body, clamp_byte(dc.r));
                writeByte(_body, clamp_byte(dc.g));
                writeByte(_body, clamp_byte(dc.b));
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
            writeFloat(_body, tc->getMixRotate());
            writeFloat(_body, tc->getMixX());
            writeFloat(_body, tc->getMixY());
            writeFloat(_body, tc->getMixScaleX());
            writeFloat(_body, tc->getMixScaleY());
            writeFloat(_body, tc->getMixShearY());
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
            writeFloat(_body, pc->getMixRotate());
            writeFloat(_body, pc->getMixX());
            writeFloat(_body, pc->getMixY());
        }

        // Default skin
        if (defaultSkin && !defaultBuckets.empty()) {
            writeSkinSlots(defaultBuckets, nonessential);
        } else {
            writeVarint(_body, 0, true);
        }

        // Named skins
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
            writeSkinSlots(collectSkinSlots41(skin), nonessential);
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

        // Header: 8 raw hash bytes + version string + bounds + nonessential
        unsigned char rawHash[8] = {0};
        if (_data->hasRawHash()) {
            std::memcpy(rawHash, _data->getRawHash(), 8);
        } else {
            computeFallbackRawHash8(_body, rawHash);
        }
        _hdr.insert(_hdr.end(), rawHash, rawHash + 8);

        String verStr = (versionOverride && versionOverride[0])
            ? String(versionOverride)
            : (_data->getVersion().isEmpty() ? String("4.1.24") : _data->getVersion());
        writeString(_hdr, verStr, false);
        writeFloat(_hdr, _data->getX());
        writeFloat(_hdr, _data->getY());
        writeFloat(_hdr, _data->getWidth());
        writeFloat(_hdr, _data->getHeight());
        writeBoolean(_hdr, nonessential);
        if (nonessential) {
            writeFloat(_hdr, _data->getFps() > 0.0f ? _data->getFps() : 30.0f);
            writeString(_hdr, _data->getImagesPath(), true);
            writeString(_hdr, _data->getAudioPath(), true);
        }

        // Strings table
        writeVarint(_stringsBuf, static_cast<int32_t>(_strings.size()), true);
        for (const auto &s : _strings) {
            writeString(_stringsBuf, s, false);
        }

        outBytes.clear();
        outBytes.reserve(_hdr.size() + _stringsBuf.size() + _body.size());
        outBytes.insert(outBytes.end(), _hdr.begin(), _hdr.end());
        outBytes.insert(outBytes.end(), _stringsBuf.begin(), _stringsBuf.end());
        outBytes.insert(outBytes.end(), _body.begin(), _body.end());
        return true;
    }

    // ── Internal JSON Serializer (for in-memory editor reconstruction) ────────
    static bool writeInternalJsonImpl(SkeletonData *sd, std::string &out) {
        out.append("{\"skeleton\":{");
        bool firstField = true;
        auto sep = [&]() { if (!firstField) out.push_back(','); firstField = false; };
        if (!sd->getHash().isEmpty()) {
            sep(); out.append("\"hash\":"); appendJsonStr(out, sd->getHash().buffer());
        }
        if (sd->hasRawHash()) {
            char hex[17];
            const unsigned char *h = sd->getRawHash();
            for (int i = 0; i < 8; ++i) std::snprintf(hex + i * 2, 3, "%02x", h[i]);
            hex[16] = '\0';
            sep(); out.append("\"_rawHashHex\":"); appendJsonStr(out, hex);
        }
        sep(); out.append("\"_nonessential\":"); out.append(sd->isNonessential() ? "true" : "false");
        sep(); out.append("\"spine\":");
        appendJsonStr(out, sd->getVersion().isEmpty() ? "4.1.24" : sd->getVersion().buffer());
        sep(); out.append("\"x\":"); appendJsonFloat(out, sd->getX());
        sep(); out.append("\"y\":"); appendJsonFloat(out, sd->getY());
        sep(); out.append("\"width\":"); appendJsonFloat(out, sd->getWidth());
        sep(); out.append("\"height\":"); appendJsonFloat(out, sd->getHeight());
        if (sd->getFps() > 0.0f) {
            sep(); out.append("\"fps\":"); appendJsonFloat(out, sd->getFps());
        }
        if (!sd->getImagesPath().isEmpty()) {
            sep(); out.append("\"images\":"); appendJsonStr(out, sd->getImagesPath().buffer());
        }
        if (!sd->getAudioPath().isEmpty()) {
            sep(); out.append("\"audio\":"); appendJsonStr(out, sd->getAudioPath().buffer());
        }
        out.push_back('}');

        // Bones
        out.append(",\"bones\":[");
        auto &bones = sd->getBones();
        for (size_t i = 0; i < bones.size(); ++i) {
            if (i > 0) out.push_back(',');
            BoneData *b = bones[i];
            out.append("{\"name\":"); appendJsonStr(out, b->getName().buffer());
            if (b->getParent()) {
                out.append(",\"parent\":"); appendJsonStr(out, b->getParent()->getName().buffer());
            }
            if (b->getLength() != 0.0f) {
                out.append(",\"length\":"); appendJsonFloat(out, b->getLength());
            }
            if (b->getTransformMode() != TransformMode_Normal) {
                out.append(",\"transform\":"); appendJsonStr(out, transformModeName41(b->getTransformMode()));
            }
            if (b->isSkinRequired()) out.append(",\"skin\":true");
            if (b->getX() != 0.0f) { out.append(",\"x\":"); appendJsonFloat(out, b->getX()); }
            if (b->getY() != 0.0f) { out.append(",\"y\":"); appendJsonFloat(out, b->getY()); }
            if (b->getRotation() != 0.0f) { out.append(",\"rotation\":"); appendJsonFloat(out, b->getRotation()); }
            if (b->getScaleX() != 1.0f) { out.append(",\"scaleX\":"); appendJsonFloat(out, b->getScaleX()); }
            if (b->getScaleY() != 1.0f) { out.append(",\"scaleY\":"); appendJsonFloat(out, b->getScaleY()); }
            if (b->getShearX() != 0.0f) { out.append(",\"shearX\":"); appendJsonFloat(out, b->getShearX()); }
            if (b->getShearY() != 0.0f) { out.append(",\"shearY\":"); appendJsonFloat(out, b->getShearY()); }
            if (!isColorZero(b->getColor())) {
                out.append(",\"color\":"); appendJsonHexRgba(out, b->getColor());
            }
            out.push_back('}');
        }
        out.push_back(']');

        // Slots
        auto &slots = sd->getSlots();
        if (slots.size() > 0) {
            out.append(",\"slots\":[");
            for (size_t i = 0; i < slots.size(); ++i) {
                if (i > 0) out.push_back(',');
                SlotData *s = slots[i];
                out.append("{\"name\":"); appendJsonStr(out, s->getName().buffer());
                out.append(",\"bone\":"); appendJsonStr(out, s->getBoneData().getName().buffer());
                if (!isColorWhite(s->getColor())) {
                    out.append(",\"color\":"); appendJsonHexRgba(out, s->getColor());
                }
                if (s->hasDarkColor()) {
                    Color &dc = s->getDarkColor();
                    out.append(",\"dark\":"); appendJsonHexRgb3(out, dc.r, dc.g, dc.b);
                }
                if (!s->getAttachmentName().isEmpty()) {
                    out.append(",\"attachment\":"); appendJsonStr(out, s->getAttachmentName().buffer());
                }
                if (s->getBlendMode() != BlendMode_Normal) {
                    out.append(",\"blend\":"); appendJsonStr(out, blendModeName41(s->getBlendMode()));
                }
                out.push_back('}');
            }
            out.push_back(']');
        }

        // IK constraints
        auto &iks = sd->getIkConstraints();
        if (iks.size() > 0) {
            out.append(",\"ik\":[");
            for (size_t i = 0; i < iks.size(); ++i) {
                if (i > 0) out.push_back(',');
                IkConstraintData *ik = iks[i];
                out.append("{\"name\":"); appendJsonStr(out, ik->getName().buffer());
                if (ik->getOrder() != 0) { out.append(",\"order\":"); appendJsonInt(out, ik->getOrder()); }
                if (ik->isSkinRequired()) out.append(",\"skin\":true");
                out.append(",\"bones\":[");
                auto &ib = ik->getBones();
                for (size_t bi = 0; bi < ib.size(); ++bi) {
                    if (bi > 0) out.push_back(',');
                    appendJsonStr(out, ib[bi]->getName().buffer());
                }
                out.append("],\"target\":"); appendJsonStr(out, ik->getTarget() ? ik->getTarget()->getName().buffer() : "");
                if (ik->getMix() != 1.0f) { out.append(",\"mix\":"); appendJsonFloat(out, ik->getMix()); }
                if (ik->getSoftness() != 0.0f) { out.append(",\"softness\":"); appendJsonFloat(out, ik->getSoftness()); }
                if (ik->getBendDirection() < 0) out.append(",\"bendPositive\":false");
                if (ik->getCompress()) out.append(",\"compress\":true");
                if (ik->getStretch()) out.append(",\"stretch\":true");
                if (ik->getUniform()) out.append(",\"uniform\":true");
                out.push_back('}');
            }
            out.push_back(']');
        }

        // Transform constraints
        auto &tcs = sd->getTransformConstraints();
        if (tcs.size() > 0) {
            out.append(",\"transform\":[");
            for (size_t i = 0; i < tcs.size(); ++i) {
                if (i > 0) out.push_back(',');
                TransformConstraintData *tc = tcs[i];
                out.append("{\"name\":"); appendJsonStr(out, tc->getName().buffer());
                if (tc->getOrder() != 0) { out.append(",\"order\":"); appendJsonInt(out, tc->getOrder()); }
                if (tc->isSkinRequired()) out.append(",\"skin\":true");
                out.append(",\"bones\":[");
                auto &tb = tc->getBones();
                for (size_t bi = 0; bi < tb.size(); ++bi) {
                    if (bi > 0) out.push_back(',');
                    appendJsonStr(out, tb[bi]->getName().buffer());
                }
                out.append("],\"target\":"); appendJsonStr(out, tc->getTarget() ? tc->getTarget()->getName().buffer() : "");
                if (tc->isLocal()) out.append(",\"local\":true");
                if (tc->isRelative()) out.append(",\"relative\":true");
                if (tc->getOffsetRotation() != 0.0f) { out.append(",\"rotation\":"); appendJsonFloat(out, tc->getOffsetRotation()); }
                if (tc->getOffsetX() != 0.0f) { out.append(",\"x\":"); appendJsonFloat(out, tc->getOffsetX()); }
                if (tc->getOffsetY() != 0.0f) { out.append(",\"y\":"); appendJsonFloat(out, tc->getOffsetY()); }
                if (tc->getOffsetScaleX() != 0.0f) { out.append(",\"scaleX\":"); appendJsonFloat(out, tc->getOffsetScaleX()); }
                if (tc->getOffsetScaleY() != 0.0f) { out.append(",\"scaleY\":"); appendJsonFloat(out, tc->getOffsetScaleY()); }
                if (tc->getOffsetShearY() != 0.0f) { out.append(",\"shearY\":"); appendJsonFloat(out, tc->getOffsetShearY()); }
                out.append(",\"mixRotate\":"); appendJsonFloat(out, tc->getMixRotate());
                out.append(",\"mixX\":"); appendJsonFloat(out, tc->getMixX());
                out.append(",\"mixY\":"); appendJsonFloat(out, tc->getMixY());
                out.append(",\"mixScaleX\":"); appendJsonFloat(out, tc->getMixScaleX());
                out.append(",\"mixScaleY\":"); appendJsonFloat(out, tc->getMixScaleY());
                out.append(",\"mixShearY\":"); appendJsonFloat(out, tc->getMixShearY());
                out.push_back('}');
            }
            out.push_back(']');
        }

        // Path constraints
        auto &pcs = sd->getPathConstraints();
        if (pcs.size() > 0) {
            out.append(",\"path\":[");
            for (size_t i = 0; i < pcs.size(); ++i) {
                if (i > 0) out.push_back(',');
                PathConstraintData *pc = pcs[i];
                out.append("{\"name\":"); appendJsonStr(out, pc->getName().buffer());
                if (pc->getOrder() != 0) { out.append(",\"order\":"); appendJsonInt(out, pc->getOrder()); }
                if (pc->isSkinRequired()) out.append(",\"skin\":true");
                out.append(",\"bones\":[");
                auto &pb = pc->getBones();
                for (size_t bi = 0; bi < pb.size(); ++bi) {
                    if (bi > 0) out.push_back(',');
                    appendJsonStr(out, pb[bi]->getName().buffer());
                }
                out.append("],\"target\":"); appendJsonStr(out, pc->getTarget() ? pc->getTarget()->getName().buffer() : "");
                out.append(",\"positionMode\":"); appendJsonStr(out, positionModeName41(pc->getPositionMode()));
                out.append(",\"spacingMode\":"); appendJsonStr(out, spacingModeName41(pc->getSpacingMode()));
                out.append(",\"rotateMode\":"); appendJsonStr(out, rotateModeName41(pc->getRotateMode()));
                if (pc->getOffsetRotation() != 0.0f) { out.append(",\"rotation\":"); appendJsonFloat(out, pc->getOffsetRotation()); }
                if (pc->getPosition() != 0.0f) { out.append(",\"position\":"); appendJsonFloat(out, pc->getPosition()); }
                if (pc->getSpacing() != 0.0f) { out.append(",\"spacing\":"); appendJsonFloat(out, pc->getSpacing()); }
                out.append(",\"mixRotate\":"); appendJsonFloat(out, pc->getMixRotate());
                out.append(",\"mixX\":"); appendJsonFloat(out, pc->getMixX());
                out.append(",\"mixY\":"); appendJsonFloat(out, pc->getMixY());
                out.push_back('}');
            }
            out.push_back(']');
        }

        // Skins (Spine 4.1 array format)
        auto &skins = sd->getSkins();
        if (skins.size() > 0) {
            out.append(",\"skins\":[");
            for (size_t si = 0; si < skins.size(); ++si) {
                if (si > 0) out.push_back(',');
                Skin *skin = skins[si];
                out.append("{\"name\":"); appendJsonStr(out, skin->getName().buffer());

                auto &sb = skin->getBones();
                if (sb.size() > 0) {
                    out.append(",\"bones\":[");
                    for (size_t bi = 0; bi < sb.size(); ++bi) {
                        if (bi > 0) out.push_back(',');
                        appendJsonStr(out, sb[bi]->getName().buffer());
                    }
                    out.push_back(']');
                }

                std::vector<const char *> sik, str, spa;
                auto &sc = skin->getConstraints();
                for (size_t ci = 0; ci < sc.size(); ++ci) {
                    bool matched = false;
                    for (size_t k = 0; k < iks.size(); ++k) {
                        if (iks[k] == sc[ci]) { sik.push_back(iks[k]->getName().buffer()); matched = true; break; }
                    }
                    if (matched) continue;
                    for (size_t k = 0; k < tcs.size(); ++k) {
                        if (tcs[k] == sc[ci]) { str.push_back(tcs[k]->getName().buffer()); matched = true; break; }
                    }
                    if (matched) continue;
                    for (size_t k = 0; k < pcs.size(); ++k) {
                        if (pcs[k] == sc[ci]) { spa.push_back(pcs[k]->getName().buffer()); break; }
                    }
                }
                auto writeStrArr = [&](const char *field, const std::vector<const char *> &arr) {
                    if (arr.empty()) return;
                    out.push_back(','); appendJsonStr(out, field); out.append(":[");
                    for (size_t k = 0; k < arr.size(); ++k) {
                        if (k > 0) out.push_back(',');
                        appendJsonStr(out, arr[k]);
                    }
                    out.push_back(']');
                };
                writeStrArr("ik", sik);
                writeStrArr("transform", str);
                writeStrArr("path", spa);

                auto buckets = collectSkinSlots41(skin);
                if (!buckets.empty()) {
                    out.append(",\"attachments\":{");
                    for (size_t bi = 0; bi < buckets.size(); ++bi) {
                        if (bi > 0) out.push_back(',');
                        const auto &bucket = buckets[bi];
                        const char *slotName = bucket.slotIndex < slots.size()
                            ? slots[bucket.slotIndex]->getName().buffer() : "";
                        appendJsonStr(out, slotName);
                        out.append(":{");
                        for (size_t ai = 0; ai < bucket.items.size(); ++ai) {
                            if (ai > 0) out.push_back(',');
                            const auto &entry = bucket.items[ai];
                            appendJsonStr(out, entry._name.buffer());
                            out.append(":{");
                            Attachment *att = entry._attachment;
                            bool firstAtt = true;
                            auto asep = [&]() { if (!firstAtt) out.push_back(','); firstAtt = false; };
                            if (att->getName() != entry._name) {
                                asep(); out.append("\"name\":"); appendJsonStr(out, att->getName().buffer());
                            }
                            if (att->getRTTI().isExactly(RegionAttachment::rtti)) {
                                RegionAttachment *r = static_cast<RegionAttachment *>(att);
                                if (!r->getPath().isEmpty() && r->getPath() != att->getName()) {
                                    asep(); out.append("\"path\":"); appendJsonStr(out, r->getPath().buffer());
                                }
                                if (r->getX() != 0.0f) { asep(); out.append("\"x\":"); appendJsonFloat(out, r->getX()); }
                                if (r->getY() != 0.0f) { asep(); out.append("\"y\":"); appendJsonFloat(out, r->getY()); }
                                if (r->getScaleX() != 1.0f) { asep(); out.append("\"scaleX\":"); appendJsonFloat(out, r->getScaleX()); }
                                if (r->getScaleY() != 1.0f) { asep(); out.append("\"scaleY\":"); appendJsonFloat(out, r->getScaleY()); }
                                if (r->getRotation() != 0.0f) { asep(); out.append("\"rotation\":"); appendJsonFloat(out, r->getRotation()); }
                                asep(); out.append("\"width\":"); appendJsonFloat(out, r->getWidth());
                                asep(); out.append("\"height\":"); appendJsonFloat(out, r->getHeight());
                                if (!isColorWhite(r->getColor())) {
                                    asep(); out.append("\"color\":"); appendJsonHexRgba(out, r->getColor());
                                }
                                appendJsonSequence(out, r->getSequence());
                            } else if (att->getRTTI().isExactly(MeshAttachment::rtti)) {
                                MeshAttachment *m = static_cast<MeshAttachment *>(att);
                                if (m->getParentMesh() != nullptr) {
                                    asep(); out.append("\"type\":\"linkedmesh\"");
                                    if (!m->getPath().isEmpty() && m->getPath() != att->getName()) {
                                        asep(); out.append("\"path\":"); appendJsonStr(out, m->getPath().buffer());
                                    }
                                    String pSkin, pKey;
                                    findParentMeshLocation41(sd, m->getParentMesh(), pSkin, pKey);
                                    if (!pSkin.isEmpty()) {
                                        asep(); out.append("\"skin\":"); appendJsonStr(out, pSkin.buffer());
                                    }
                                    asep(); out.append("\"parent\":"); appendJsonStr(out, pKey.buffer());
                                    bool inheritTl = (m->getTimelineAttachment() == static_cast<Attachment *>(m->getParentMesh()));
                                    if (!inheritTl) { asep(); out.append("\"timelines\":false"); }
                                    if (!isColorWhite(m->getColor())) {
                                        asep(); out.append("\"color\":"); appendJsonHexRgba(out, m->getColor());
                                    }
                                    float mw = m->getWidth();
                                    float mh = m->getHeight();
                                    if ((mw <= 0.0f || mh <= 0.0f) && m->getRegion()) {
                                        TextureRegion *reg = m->getRegion();
                                        if (mw <= 0.0f) mw = static_cast<float>(reg->originalWidth > 0 ? reg->originalWidth : reg->width);
                                        if (mh <= 0.0f) mh = static_cast<float>(reg->originalHeight > 0 ? reg->originalHeight : reg->height);
                                    }
                                    if (mw > 0.0f) { asep(); out.append("\"width\":"); appendJsonFloat(out, mw); }
                                    if (mh > 0.0f) { asep(); out.append("\"height\":"); appendJsonFloat(out, mh); }
                                    appendJsonSequence(out, m->getSequence());
                                } else {
                                    asep(); out.append("\"type\":\"mesh\"");
                                    if (!m->getPath().isEmpty() && m->getPath() != att->getName()) {
                                        asep(); out.append("\"path\":"); appendJsonStr(out, m->getPath().buffer());
                                    }
                                    if (!isColorWhite(m->getColor())) {
                                        asep(); out.append("\"color\":"); appendJsonHexRgba(out, m->getColor());
                                    }
                                    asep(); out.append("\"uvs\":[");
                                    auto &uvs = m->getRegionUVs();
                                    for (size_t k = 0; k < uvs.size(); ++k) {
                                        if (k > 0) out.push_back(',');
                                        appendJsonFloat(out, uvs[k]);
                                    }
                                    out.append("],\"triangles\":[");
                                    auto &tris = m->getTriangles();
                                    for (size_t k = 0; k < tris.size(); ++k) {
                                        if (k > 0) out.push_back(',');
                                        appendJsonInt(out, tris[k]);
                                    }
                                    out.append("],\"vertices\":");
                                    appendJsonVertices(out, m);
                                    out.append(",\"hull\":");
                                    appendJsonInt(out, m->getHullLength() >> 1);
                                    auto &edges = m->getEdges();
                                    if (edges.size() > 0) {
                                        out.append(",\"edges\":[");
                                        for (size_t k = 0; k < edges.size(); ++k) {
                                            if (k > 0) out.push_back(',');
                                            appendJsonInt(out, edges[k]);
                                        }
                                        out.push_back(']');
                                    }
                                    float mw = m->getWidth();
                                    float mh = m->getHeight();
                                    if ((mw <= 0.0f || mh <= 0.0f) && m->getRegion()) {
                                        TextureRegion *reg = m->getRegion();
                                        if (mw <= 0.0f) mw = static_cast<float>(reg->originalWidth > 0 ? reg->originalWidth : reg->width);
                                        if (mh <= 0.0f) mh = static_cast<float>(reg->originalHeight > 0 ? reg->originalHeight : reg->height);
                                    }
                                    if (mw > 0.0f) { out.append(",\"width\":"); appendJsonFloat(out, mw); }
                                    if (mh > 0.0f) { out.append(",\"height\":"); appendJsonFloat(out, mh); }
                                    appendJsonSequence(out, m->getSequence());
                                }
                            } else if (att->getRTTI().isExactly(BoundingBoxAttachment::rtti)) {
                                BoundingBoxAttachment *box = static_cast<BoundingBoxAttachment *>(att);
                                asep(); out.append("\"type\":\"boundingbox\"");
                                asep(); out.append("\"vertexCount\":"); appendJsonInt(out, static_cast<long long>(box->getWorldVerticesLength() >> 1));
                                asep(); out.append("\"vertices\":"); appendJsonVertices(out, box);
                                if (!isColorZero(box->getColor())) {
                                    asep(); out.append("\"color\":"); appendJsonHexRgba(out, box->getColor());
                                }
                            } else if (att->getRTTI().isExactly(PathAttachment::rtti)) {
                                PathAttachment *p = static_cast<PathAttachment *>(att);
                                asep(); out.append("\"type\":\"path\"");
                                if (p->isClosed()) { asep(); out.append("\"closed\":true"); }
                                if (!p->isConstantSpeed()) { asep(); out.append("\"constantSpeed\":false"); }
                                asep(); out.append("\"vertexCount\":"); appendJsonInt(out, static_cast<long long>(p->getWorldVerticesLength() >> 1));
                                asep(); out.append("\"vertices\":"); appendJsonVertices(out, p);
                                asep(); out.append("\"lengths\":[");
                                auto &lens = p->getLengths();
                                for (size_t k = 0; k < lens.size(); ++k) {
                                    if (k > 0) out.push_back(',');
                                    appendJsonFloat(out, lens[k]);
                                }
                                out.push_back(']');
                                if (!isColorZero(p->getColor())) {
                                    asep(); out.append("\"color\":"); appendJsonHexRgba(out, p->getColor());
                                }
                            } else if (att->getRTTI().isExactly(PointAttachment::rtti)) {
                                PointAttachment *pt = static_cast<PointAttachment *>(att);
                                asep(); out.append("\"type\":\"point\"");
                                if (pt->getX() != 0.0f) { asep(); out.append("\"x\":"); appendJsonFloat(out, pt->getX()); }
                                if (pt->getY() != 0.0f) { asep(); out.append("\"y\":"); appendJsonFloat(out, pt->getY()); }
                                if (pt->getRotation() != 0.0f) { asep(); out.append("\"rotation\":"); appendJsonFloat(out, pt->getRotation()); }
                                if (!isColorZero(pt->getColor())) {
                                    asep(); out.append("\"color\":"); appendJsonHexRgba(out, pt->getColor());
                                }
                            } else if (att->getRTTI().isExactly(ClippingAttachment::rtti)) {
                                ClippingAttachment *cl = static_cast<ClippingAttachment *>(att);
                                asep(); out.append("\"type\":\"clipping\"");
                                if (cl->getEndSlot()) {
                                    asep(); out.append("\"end\":"); appendJsonStr(out, cl->getEndSlot()->getName().buffer());
                                }
                                asep(); out.append("\"vertexCount\":"); appendJsonInt(out, static_cast<long long>(cl->getWorldVerticesLength() >> 1));
                                asep(); out.append("\"vertices\":"); appendJsonVertices(out, cl);
                                if (!isColorZero(cl->getColor())) {
                                    asep(); out.append("\"color\":"); appendJsonHexRgba(out, cl->getColor());
                                }
                            }
                            out.push_back('}');
                        }
                        out.push_back('}');
                    }
                    out.push_back('}');
                }
                out.push_back('}');
            }
            out.push_back(']');
        }

        // Events
        auto &events = sd->getEvents();
        if (events.size() > 0) {
            out.append(",\"events\":{");
            for (size_t i = 0; i < events.size(); ++i) {
                if (i > 0) out.push_back(',');
                EventData *ed = events[i];
                appendJsonStr(out, ed->getName().buffer());
                out.append(":{");
                bool ef = true;
                auto esep = [&]() { if (!ef) out.push_back(','); ef = false; };
                if (ed->getIntValue() != 0) { esep(); out.append("\"int\":"); appendJsonInt(out, ed->getIntValue()); }
                if (ed->getFloatValue() != 0.0f) { esep(); out.append("\"float\":"); appendJsonFloat(out, ed->getFloatValue()); }
                if (!ed->getStringValue().isEmpty()) { esep(); out.append("\"string\":"); appendJsonStr(out, ed->getStringValue().buffer()); }
                if (!ed->getAudioPath().isEmpty()) {
                    esep(); out.append("\"audio\":"); appendJsonStr(out, ed->getAudioPath().buffer());
                    if (ed->getVolume() != 1.0f) { esep(); out.append("\"volume\":"); appendJsonFloat(out, ed->getVolume()); }
                    if (ed->getBalance() != 0.0f) { esep(); out.append("\"balance\":"); appendJsonFloat(out, ed->getBalance()); }
                }
                out.push_back('}');
            }
            out.push_back('}');
        }

        // Animations
        auto &anims = sd->getAnimations();
        out.append(",\"animations\":{");
        for (size_t ai = 0; ai < anims.size(); ++ai) {
            if (ai > 0) out.push_back(',');
            Animation *anim = anims[ai];
            appendJsonStr(out, anim->getName().buffer());
            out.append(":{");
            auto &timelines = anim->getTimelines();

            std::unordered_map<int, std::vector<Timeline *>> slotMap;
            std::vector<int> slotOrder;
            std::unordered_map<int, std::vector<Timeline *>> boneMap;
            std::vector<int> boneOrder;
            std::vector<IkConstraintTimeline *> ikTls;
            std::vector<TransformConstraintTimeline *> trTls;
            std::unordered_map<int, std::vector<Timeline *>> pathMap;
            std::vector<int> pathOrder;
            struct AttTl {
                String skinName;
                String slotName;
                String attKey;
                bool isSequence;
                Timeline *t;
            };
            std::vector<AttTl> attTls;
            DrawOrderTimeline *drawOrderTl = nullptr;
            EventTimeline *eventTl = nullptr;

            auto addSlot = [&](int idx, Timeline *t) {
                if (slotMap.find(idx) == slotMap.end()) slotOrder.push_back(idx);
                slotMap[idx].push_back(t);
            };
            auto addBone = [&](int idx, Timeline *t) {
                if (boneMap.find(idx) == boneMap.end()) boneOrder.push_back(idx);
                boneMap[idx].push_back(t);
            };
            auto addPath = [&](int idx, Timeline *t) {
                if (pathMap.find(idx) == pathMap.end()) pathOrder.push_back(idx);
                pathMap[idx].push_back(t);
            };

            for (size_t i = 0; i < timelines.size(); ++i) {
                Timeline *t = timelines[i];
                if (!t || t->getFrameCount() == 0) continue;
                const RTTI &rtti = t->getRTTI();
                if (rtti.isExactly(AttachmentTimeline::rtti)) addSlot(static_cast<AttachmentTimeline *>(t)->getSlotIndex(), t);
                else if (rtti.isExactly(RGBATimeline::rtti)) addSlot(static_cast<RGBATimeline *>(t)->getSlotIndex(), t);
                else if (rtti.isExactly(RGBTimeline::rtti)) addSlot(static_cast<RGBTimeline *>(t)->getSlotIndex(), t);
                else if (rtti.isExactly(RGBA2Timeline::rtti)) addSlot(static_cast<RGBA2Timeline *>(t)->getSlotIndex(), t);
                else if (rtti.isExactly(RGB2Timeline::rtti)) addSlot(static_cast<RGB2Timeline *>(t)->getSlotIndex(), t);
                else if (rtti.isExactly(AlphaTimeline::rtti)) addSlot(static_cast<AlphaTimeline *>(t)->getSlotIndex(), t);
                else if (rtti.isExactly(RotateTimeline::rtti)) addBone(static_cast<RotateTimeline *>(t)->getBoneIndex(), t);
                else if (rtti.isExactly(TranslateTimeline::rtti)) addBone(static_cast<TranslateTimeline *>(t)->getBoneIndex(), t);
                else if (rtti.isExactly(TranslateXTimeline::rtti)) addBone(static_cast<TranslateXTimeline *>(t)->getBoneIndex(), t);
                else if (rtti.isExactly(TranslateYTimeline::rtti)) addBone(static_cast<TranslateYTimeline *>(t)->getBoneIndex(), t);
                else if (rtti.isExactly(ScaleTimeline::rtti)) addBone(static_cast<ScaleTimeline *>(t)->getBoneIndex(), t);
                else if (rtti.isExactly(ScaleXTimeline::rtti)) addBone(static_cast<ScaleXTimeline *>(t)->getBoneIndex(), t);
                else if (rtti.isExactly(ScaleYTimeline::rtti)) addBone(static_cast<ScaleYTimeline *>(t)->getBoneIndex(), t);
                else if (rtti.isExactly(ShearTimeline::rtti)) addBone(static_cast<ShearTimeline *>(t)->getBoneIndex(), t);
                else if (rtti.isExactly(ShearXTimeline::rtti)) addBone(static_cast<ShearXTimeline *>(t)->getBoneIndex(), t);
                else if (rtti.isExactly(ShearYTimeline::rtti)) addBone(static_cast<ShearYTimeline *>(t)->getBoneIndex(), t);
                else if (rtti.isExactly(IkConstraintTimeline::rtti)) ikTls.push_back(static_cast<IkConstraintTimeline *>(t));
                else if (rtti.isExactly(TransformConstraintTimeline::rtti)) trTls.push_back(static_cast<TransformConstraintTimeline *>(t));
                else if (rtti.isExactly(PathConstraintPositionTimeline::rtti)) addPath(static_cast<PathConstraintPositionTimeline *>(t)->getPathConstraintIndex(), t);
                else if (rtti.isExactly(PathConstraintSpacingTimeline::rtti)) addPath(static_cast<PathConstraintSpacingTimeline *>(t)->getPathConstraintIndex(), t);
                else if (rtti.isExactly(PathConstraintMixTimeline::rtti)) addPath(static_cast<PathConstraintMixTimeline *>(t)->getPathConstraintIndex(), t);
                else if (rtti.isExactly(DeformTimeline::rtti)) {
                    DeformTimeline *dt = static_cast<DeformTimeline *>(t);
                    Skin *sk = nullptr; String key;
                    if (dt->getAttachment() && findAttachmentSkinAndKey41(sd, dt->getAttachment(), dt->getSlotIndex(), sk, key)
                        && dt->getSlotIndex() >= 0 && static_cast<size_t>(dt->getSlotIndex()) < slots.size()) {
                        attTls.push_back({sk->getName(), slots[dt->getSlotIndex()]->getName(), key, false, dt});
                    }
                } else if (rtti.isExactly(SequenceTimeline::rtti)) {
                    SequenceTimeline *st = static_cast<SequenceTimeline *>(t);
                    Skin *sk = nullptr; String key;
                    if (st->getAttachment() && findAttachmentSkinAndKey41(sd, st->getAttachment(), st->getSlotIndex(), sk, key)
                        && st->getSlotIndex() >= 0 && static_cast<size_t>(st->getSlotIndex()) < slots.size()) {
                        attTls.push_back({sk->getName(), slots[st->getSlotIndex()]->getName(), key, true, st});
                    }
                } else if (rtti.isExactly(DrawOrderTimeline::rtti)) drawOrderTl = static_cast<DrawOrderTimeline *>(t);
                else if (rtti.isExactly(EventTimeline::rtti)) eventTl = static_cast<EventTimeline *>(t);
            }

            bool firstSec = true;
            auto ssep = [&]() { if (!firstSec) out.push_back(','); firstSec = false; };

            // Slots
            if (!slotOrder.empty()) {
                ssep(); out.append("\"slots\":{");
                for (size_t idx = 0; idx < slotOrder.size(); ++idx) {
                    if (idx > 0) out.push_back(',');
                    int slotIdx = slotOrder[idx];
                    const char *sn = (slotIdx >= 0 && static_cast<size_t>(slotIdx) < slots.size())
                        ? slots[slotIdx]->getName().buffer() : "";
                    appendJsonStr(out, sn);
                    out.append(":{");
                    auto &list = slotMap[slotIdx];
                    for (size_t ti = 0; ti < list.size(); ++ti) {
                        if (ti > 0) out.push_back(',');
                        Timeline *t = list[ti];
                        const RTTI &rtti = t->getRTTI();
                        if (rtti.isExactly(AttachmentTimeline::rtti)) {
                            AttachmentTimeline *at = static_cast<AttachmentTimeline *>(t);
                            out.append("\"attachment\":[");
                            auto &fr = at->getFrames();
                            auto &nm = at->getAttachmentNames();
                            for (size_t fi = 0; fi < at->getFrameCount(); ++fi) {
                                if (fi > 0) out.push_back(',');
                                out.append("{\"time\":"); appendJsonFloat(out, fr[fi]);
                                if (!nm[fi].isEmpty()) { out.append(",\"name\":"); appendJsonStr(out, nm[fi].buffer()); }
                                out.push_back('}');
                            }
                            out.push_back(']');
                        } else if (rtti.isExactly(RGBATimeline::rtti)) {
                            RGBATimeline *ct = static_cast<RGBATimeline *>(t);
                            out.append("\"rgba\":[");
                            auto &fr = ct->getFrames();
                            size_t fc = ct->getFrameCount();
                            for (size_t fi = 0; fi < fc; ++fi) {
                                if (fi > 0) out.push_back(',');
                                size_t b = fi * 5;
                                out.append("{\"time\":"); appendJsonFloat(out, fr[b]);
                                out.append(",\"color\":"); appendJsonHexRgba4(out, fr[b+1], fr[b+2], fr[b+3], fr[b+4]);
                                if (fi + 1 < fc) appendJsonCurve41(out, ct, fi, 4);
                                out.push_back('}');
                            }
                            out.push_back(']');
                        } else if (rtti.isExactly(RGBTimeline::rtti)) {
                            RGBTimeline *ct = static_cast<RGBTimeline *>(t);
                            out.append("\"rgb\":[");
                            auto &fr = ct->getFrames();
                            size_t fc = ct->getFrameCount();
                            for (size_t fi = 0; fi < fc; ++fi) {
                                if (fi > 0) out.push_back(',');
                                size_t b = fi * 4;
                                out.append("{\"time\":"); appendJsonFloat(out, fr[b]);
                                out.append(",\"color\":"); appendJsonHexRgb3(out, fr[b+1], fr[b+2], fr[b+3]);
                                if (fi + 1 < fc) appendJsonCurve41(out, ct, fi, 3);
                                out.push_back('}');
                            }
                            out.push_back(']');
                        } else if (rtti.isExactly(RGBA2Timeline::rtti)) {
                            RGBA2Timeline *ct = static_cast<RGBA2Timeline *>(t);
                            out.append("\"rgba2\":[");
                            auto &fr = ct->getFrames();
                            size_t fc = ct->getFrameCount();
                            for (size_t fi = 0; fi < fc; ++fi) {
                                if (fi > 0) out.push_back(',');
                                size_t b = fi * 8;
                                out.append("{\"time\":"); appendJsonFloat(out, fr[b]);
                                out.append(",\"light\":"); appendJsonHexRgba4(out, fr[b+1], fr[b+2], fr[b+3], fr[b+4]);
                                out.append(",\"dark\":"); appendJsonHexRgb3(out, fr[b+5], fr[b+6], fr[b+7]);
                                if (fi + 1 < fc) appendJsonCurve41(out, ct, fi, 7);
                                out.push_back('}');
                            }
                            out.push_back(']');
                        } else if (rtti.isExactly(RGB2Timeline::rtti)) {
                            RGB2Timeline *ct = static_cast<RGB2Timeline *>(t);
                            out.append("\"rgb2\":[");
                            auto &fr = ct->getFrames();
                            size_t fc = ct->getFrameCount();
                            for (size_t fi = 0; fi < fc; ++fi) {
                                if (fi > 0) out.push_back(',');
                                size_t b = fi * 7;
                                out.append("{\"time\":"); appendJsonFloat(out, fr[b]);
                                out.append(",\"light\":"); appendJsonHexRgb3(out, fr[b+1], fr[b+2], fr[b+3]);
                                out.append(",\"dark\":"); appendJsonHexRgb3(out, fr[b+4], fr[b+5], fr[b+6]);
                                if (fi + 1 < fc) appendJsonCurve41(out, ct, fi, 6);
                                out.push_back('}');
                            }
                            out.push_back(']');
                        } else if (rtti.isExactly(AlphaTimeline::rtti)) {
                            AlphaTimeline *ct = static_cast<AlphaTimeline *>(t);
                            out.append("\"alpha\":[");
                            auto &fr = ct->getFrames();
                            size_t fc = ct->getFrameCount();
                            for (size_t fi = 0; fi < fc; ++fi) {
                                if (fi > 0) out.push_back(',');
                                size_t b = fi * 2;
                                out.append("{\"time\":"); appendJsonFloat(out, fr[b]);
                                out.append(",\"value\":"); appendJsonFloat(out, fr[b+1]);
                                if (fi + 1 < fc) appendJsonCurve41(out, ct, fi, 1);
                                out.push_back('}');
                            }
                            out.push_back(']');
                        }
                    }
                    out.push_back('}');
                }
                out.push_back('}');
            }

            // Bones
            if (!boneOrder.empty()) {
                ssep(); out.append("\"bones\":{");
                for (size_t idx = 0; idx < boneOrder.size(); ++idx) {
                    if (idx > 0) out.push_back(',');
                    int boneIdx = boneOrder[idx];
                    const char *bn = (boneIdx >= 0 && static_cast<size_t>(boneIdx) < bones.size())
                        ? bones[boneIdx]->getName().buffer() : "";
                    appendJsonStr(out, bn);
                    out.append(":{");
                    auto &list = boneMap[boneIdx];
                    for (size_t ti = 0; ti < list.size(); ++ti) {
                        if (ti > 0) out.push_back(',');
                        Timeline *t = list[ti];
                        const RTTI &rtti = t->getRTTI();
                        auto emit1 = [&](const char *key) {
                            CurveTimeline1 *ct = static_cast<CurveTimeline1 *>(t);
                            appendJsonStr(out, key); out.append(":[");
                            auto &fr = ct->getFrames();
                            size_t fc = ct->getFrameCount();
                            for (size_t fi = 0; fi < fc; ++fi) {
                                if (fi > 0) out.push_back(',');
                                out.append("{\"time\":"); appendJsonFloat(out, fr[fi * 2]);
                                out.append(",\"value\":"); appendJsonFloat(out, fr[fi * 2 + 1]);
                                if (fi + 1 < fc) appendJsonCurve41(out, ct, fi, 1);
                                out.push_back('}');
                            }
                            out.push_back(']');
                        };
                        auto emit2 = [&](const char *key) {
                            CurveTimeline2 *ct = static_cast<CurveTimeline2 *>(t);
                            appendJsonStr(out, key); out.append(":[");
                            auto &fr = ct->getFrames();
                            size_t fc = ct->getFrameCount();
                            for (size_t fi = 0; fi < fc; ++fi) {
                                if (fi > 0) out.push_back(',');
                                size_t b = fi * 3;
                                out.append("{\"time\":"); appendJsonFloat(out, fr[b]);
                                out.append(",\"x\":"); appendJsonFloat(out, fr[b + 1]);
                                out.append(",\"y\":"); appendJsonFloat(out, fr[b + 2]);
                                if (fi + 1 < fc) appendJsonCurve41(out, ct, fi, 2);
                                out.push_back('}');
                            }
                            out.push_back(']');
                        };
                        if (rtti.isExactly(RotateTimeline::rtti)) emit1("rotate");
                        else if (rtti.isExactly(TranslateTimeline::rtti)) emit2("translate");
                        else if (rtti.isExactly(TranslateXTimeline::rtti)) emit1("translatex");
                        else if (rtti.isExactly(TranslateYTimeline::rtti)) emit1("translatey");
                        else if (rtti.isExactly(ScaleTimeline::rtti)) emit2("scale");
                        else if (rtti.isExactly(ScaleXTimeline::rtti)) emit1("scalex");
                        else if (rtti.isExactly(ScaleYTimeline::rtti)) emit1("scaley");
                        else if (rtti.isExactly(ShearTimeline::rtti)) emit2("shear");
                        else if (rtti.isExactly(ShearXTimeline::rtti)) emit1("shearx");
                        else if (rtti.isExactly(ShearYTimeline::rtti)) emit1("sheary");
                    }
                    out.push_back('}');
                }
                out.push_back('}');
            }

            // IK
            if (!ikTls.empty()) {
                ssep(); out.append("\"ik\":{");
                for (size_t idx = 0; idx < ikTls.size(); ++idx) {
                    if (idx > 0) out.push_back(',');
                    IkConstraintTimeline *ikt = ikTls[idx];
                    int cIdx = ikt->getIkConstraintIndex();
                    const char *cn = (cIdx >= 0 && static_cast<size_t>(cIdx) < iks.size())
                        ? iks[cIdx]->getName().buffer() : "";
                    appendJsonStr(out, cn); out.append(":[");
                    auto &fr = ikt->getFrames();
                    size_t fc = ikt->getFrameCount();
                    for (size_t fi = 0; fi < fc; ++fi) {
                        if (fi > 0) out.push_back(',');
                        size_t b = fi * 6;
                        out.append("{\"time\":"); appendJsonFloat(out, fr[b]);
                        out.append(",\"mix\":"); appendJsonFloat(out, fr[b + 1]);
                        out.append(",\"softness\":"); appendJsonFloat(out, fr[b + 2]);
                        out.append(",\"bendPositive\":"); out.append(fr[b + 3] >= 0.0f ? "true" : "false");
                        out.append(",\"compress\":"); out.append(fr[b + 4] != 0.0f ? "true" : "false");
                        out.append(",\"stretch\":"); out.append(fr[b + 5] != 0.0f ? "true" : "false");
                        if (fi + 1 < fc) appendJsonCurve41(out, ikt, fi, 2);
                        out.push_back('}');
                    }
                    out.push_back(']');
                }
                out.push_back('}');
            }

            // Transform
            if (!trTls.empty()) {
                ssep(); out.append("\"transform\":{");
                for (size_t idx = 0; idx < trTls.size(); ++idx) {
                    if (idx > 0) out.push_back(',');
                    TransformConstraintTimeline *tct = trTls[idx];
                    int cIdx = tct->getTransformConstraintIndex();
                    const char *cn = (cIdx >= 0 && static_cast<size_t>(cIdx) < tcs.size())
                        ? tcs[cIdx]->getName().buffer() : "";
                    appendJsonStr(out, cn); out.append(":[");
                    auto &fr = tct->getFrames();
                    size_t fc = tct->getFrameCount();
                    for (size_t fi = 0; fi < fc; ++fi) {
                        if (fi > 0) out.push_back(',');
                        size_t b = fi * 7;
                        out.append("{\"time\":"); appendJsonFloat(out, fr[b]);
                        out.append(",\"mixRotate\":"); appendJsonFloat(out, fr[b + 1]);
                        out.append(",\"mixX\":"); appendJsonFloat(out, fr[b + 2]);
                        out.append(",\"mixY\":"); appendJsonFloat(out, fr[b + 3]);
                        out.append(",\"mixScaleX\":"); appendJsonFloat(out, fr[b + 4]);
                        out.append(",\"mixScaleY\":"); appendJsonFloat(out, fr[b + 5]);
                        out.append(",\"mixShearY\":"); appendJsonFloat(out, fr[b + 6]);
                        if (fi + 1 < fc) appendJsonCurve41(out, tct, fi, 6);
                        out.push_back('}');
                    }
                    out.push_back(']');
                }
                out.push_back('}');
            }

            // Path
            if (!pathOrder.empty()) {
                ssep(); out.append("\"path\":{");
                for (size_t idx = 0; idx < pathOrder.size(); ++idx) {
                    if (idx > 0) out.push_back(',');
                    int cIdx = pathOrder[idx];
                    const char *cn = (cIdx >= 0 && static_cast<size_t>(cIdx) < pcs.size())
                        ? pcs[cIdx]->getName().buffer() : "";
                    appendJsonStr(out, cn); out.append(":{");
                    auto &list = pathMap[cIdx];
                    for (size_t ti = 0; ti < list.size(); ++ti) {
                        if (ti > 0) out.push_back(',');
                        Timeline *t = list[ti];
                        const RTTI &rtti = t->getRTTI();
                        if (rtti.isExactly(PathConstraintPositionTimeline::rtti)
                            || rtti.isExactly(PathConstraintSpacingTimeline::rtti)) {
                            const char *key = rtti.isExactly(PathConstraintSpacingTimeline::rtti) ? "spacing" : "position";
                            CurveTimeline1 *ct = static_cast<CurveTimeline1 *>(t);
                            appendJsonStr(out, key); out.append(":[");
                            auto &fr = ct->getFrames();
                            size_t fc = ct->getFrameCount();
                            for (size_t fi = 0; fi < fc; ++fi) {
                                if (fi > 0) out.push_back(',');
                                out.append("{\"time\":"); appendJsonFloat(out, fr[fi * 2]);
                                out.append(",\"value\":"); appendJsonFloat(out, fr[fi * 2 + 1]);
                                if (fi + 1 < fc) appendJsonCurve41(out, ct, fi, 1);
                                out.push_back('}');
                            }
                            out.push_back(']');
                        } else if (rtti.isExactly(PathConstraintMixTimeline::rtti)) {
                            PathConstraintMixTimeline *pmt = static_cast<PathConstraintMixTimeline *>(t);
                            out.append("\"mix\":[");
                            auto &fr = pmt->getFrames();
                            size_t fc = pmt->getFrameCount();
                            for (size_t fi = 0; fi < fc; ++fi) {
                                if (fi > 0) out.push_back(',');
                                size_t b = fi * 4;
                                out.append("{\"time\":"); appendJsonFloat(out, fr[b]);
                                out.append(",\"mixRotate\":"); appendJsonFloat(out, fr[b + 1]);
                                out.append(",\"mixX\":"); appendJsonFloat(out, fr[b + 2]);
                                out.append(",\"mixY\":"); appendJsonFloat(out, fr[b + 3]);
                                if (fi + 1 < fc) appendJsonCurve41(out, pmt, fi, 3);
                                out.push_back('}');
                            }
                            out.push_back(']');
                        }
                    }
                    out.push_back('}');
                }
                out.push_back('}');
            }

            // Attachments (deform & sequence)
            if (!attTls.empty()) {
                ssep(); out.append("\"attachments\":{");
                // Group skin -> slot -> att -> list
                std::vector<std::string> skOrder;
                std::unordered_map<std::string, std::vector<std::string>> slOrder;
                std::unordered_map<std::string, std::unordered_map<std::string, std::vector<std::string>>> atOrder;
                std::unordered_map<std::string, std::unordered_map<std::string, std::unordered_map<std::string, std::vector<AttTl>>>> tree;
                for (const auto &e : attTls) {
                    std::string sk(e.skinName.buffer() ? e.skinName.buffer() : "default");
                    std::string sl(e.slotName.buffer() ? e.slotName.buffer() : "");
                    std::string ak(e.attKey.buffer() ? e.attKey.buffer() : "");
                    if (tree.find(sk) == tree.end()) skOrder.push_back(sk);
                    if (tree[sk].find(sl) == tree[sk].end()) slOrder[sk].push_back(sl);
                    if (tree[sk][sl].find(ak) == tree[sk][sl].end()) atOrder[sk][sl].push_back(ak);
                    tree[sk][sl][ak].push_back(e);
                }
                for (size_t ski = 0; ski < skOrder.size(); ++ski) {
                    if (ski > 0) out.push_back(',');
                    const auto &sk = skOrder[ski];
                    appendJsonStr(out, sk.c_str()); out.append(":{");
                    const auto &slo = slOrder[sk];
                    for (size_t sli = 0; sli < slo.size(); ++sli) {
                        if (sli > 0) out.push_back(',');
                        const auto &sl = slo[sli];
                        appendJsonStr(out, sl.c_str()); out.append(":{");
                        const auto &ato = atOrder[sk][sl];
                        for (size_t ati = 0; ati < ato.size(); ++ati) {
                            if (ati > 0) out.push_back(',');
                            const auto &ak = ato[ati];
                            appendJsonStr(out, ak.c_str()); out.append(":{");
                            const auto &list = tree[sk][sl][ak];
                            for (size_t li = 0; li < list.size(); ++li) {
                                if (li > 0) out.push_back(',');
                                const auto &item = list[li];
                                if (!item.isSequence) {
                                    DeformTimeline *dt = static_cast<DeformTimeline *>(item.t);
                                    VertexAttachment *va = dt->getAttachment();
                                    bool weighted = va->getBones().size() > 0;
                                    Vector<float> &baseVerts = va->getVertices();
                                    size_t deformLen = weighted ? (baseVerts.size() / 3 * 2) : baseVerts.size();
                                    auto &fr = dt->getFrames();
                                    auto &fvs = dt->getVertices();
                                    size_t fc = dt->getFrameCount();
                                    out.append("\"deform\":[");
                                    for (size_t fi = 0; fi < fc; ++fi) {
                                        if (fi > 0) out.push_back(',');
                                        out.append("{\"time\":"); appendJsonFloat(out, fr[fi]);
                                        Vector<float> &fv = fvs[fi];
                                        std::vector<float> diff(deformLen, 0.0f);
                                        for (size_t v = 0; v < deformLen && v < fv.size(); ++v) {
                                            diff[v] = weighted ? fv[v] : (fv[v] - (v < baseVerts.size() ? baseVerts[v] : 0.0f));
                                        }
                                        size_t start = deformLen, endExcl = 0;
                                        for (size_t v = 0; v < deformLen; ++v) {
                                            if (diff[v] != 0.0f) {
                                                if (start == deformLen) start = v;
                                                endExcl = v + 1;
                                            }
                                        }
                                        if (start < deformLen) {
                                            if (start > 0) {
                                                out.append(",\"offset\":"); appendJsonInt(out, static_cast<long long>(start));
                                            }
                                            out.append(",\"vertices\":[");
                                            for (size_t v = start; v < endExcl; ++v) {
                                                if (v > start) out.push_back(',');
                                                appendJsonFloat(out, diff[v]);
                                            }
                                            out.push_back(']');
                                        }
                                        if (fi + 1 < fc) appendJsonCurve41(out, dt, fi, 1);
                                        out.push_back('}');
                                    }
                                    out.push_back(']');
                                } else {
                                    SequenceTimeline *st = static_cast<SequenceTimeline *>(item.t);
                                    auto &fr = st->getFrames();
                                    size_t fc = st->getFrameCount();
                                    out.append("\"sequence\":[");
                                    for (size_t fi = 0; fi < fc; ++fi) {
                                        if (fi > 0) out.push_back(',');
                                        size_t b = fi * 3;
                                        int modeAndIndex = static_cast<int>(fr[b + 1]);
                                        SequenceMode mode = static_cast<SequenceMode>(modeAndIndex & 0xf);
                                        int index = modeAndIndex >> 4;
                                        out.append("{\"time\":"); appendJsonFloat(out, fr[b]);
                                        out.append(",\"mode\":"); appendJsonStr(out, sequenceModeName41(mode));
                                        out.append(",\"index\":"); appendJsonInt(out, index);
                                        out.append(",\"delay\":"); appendJsonFloat(out, fr[b + 2]);
                                        out.push_back('}');
                                    }
                                    out.push_back(']');
                                }
                            }
                            out.push_back('}');
                        }
                        out.push_back('}');
                    }
                    out.push_back('}');
                }
                out.push_back('}');
            }

            // DrawOrder
            if (drawOrderTl && drawOrderTl->getFrameCount() > 0) {
                ssep(); out.append("\"drawOrder\":[");
                auto &fr = drawOrderTl->getFrames();
                auto &orders = drawOrderTl->getDrawOrders();
                for (size_t fi = 0; fi < drawOrderTl->getFrameCount(); ++fi) {
                    if (fi > 0) out.push_back(',');
                    out.append("{\"time\":"); appendJsonFloat(out, fr[fi]);
                    auto offsets = computeDrawOrderOffsets41(slots.size(), orders[fi]);
                    if (!offsets.empty()) {
                        out.append(",\"offsets\":[");
                        for (size_t oi = 0; oi < offsets.size(); ++oi) {
                            if (oi > 0) out.push_back(',');
                            int si = offsets[oi].first;
                            const char *sn = (si >= 0 && static_cast<size_t>(si) < slots.size())
                                ? slots[si]->getName().buffer() : "";
                            out.append("{\"slot\":"); appendJsonStr(out, sn);
                            out.append(",\"offset\":"); appendJsonInt(out, offsets[oi].second);
                            out.push_back('}');
                        }
                        out.push_back(']');
                    }
                    out.push_back('}');
                }
                out.push_back(']');
            }

            // Events
            if (eventTl && eventTl->getFrameCount() > 0) {
                ssep(); out.append("\"events\":[");
                auto &evs = eventTl->getEvents();
                for (size_t fi = 0; fi < evs.size(); ++fi) {
                    if (fi > 0) out.push_back(',');
                    Event *ev = evs[fi];
                    const EventData &ed = ev->getData();
                    out.append("{\"time\":"); appendJsonFloat(out, ev->getTime());
                    out.append(",\"name\":"); appendJsonStr(out, ed.getName().buffer());
                    if (ev->getIntValue() != ed.getIntValue()) {
                        out.append(",\"int\":"); appendJsonInt(out, ev->getIntValue());
                    }
                    if (ev->getFloatValue() != ed.getFloatValue()) {
                        out.append(",\"float\":"); appendJsonFloat(out, ev->getFloatValue());
                    }
                    if (ev->getStringValue() != ed.getStringValue()) {
                        out.append(",\"string\":"); appendJsonStr(out, ev->getStringValue().buffer());
                    }
                    if (!ed.getAudioPath().isEmpty()) {
                        if (ev->getVolume() != ed.getVolume()) {
                            out.append(",\"volume\":"); appendJsonFloat(out, ev->getVolume());
                        }
                        if (ev->getBalance() != ed.getBalance()) {
                            out.append(",\"balance\":"); appendJsonFloat(out, ev->getBalance());
                        }
                    }
                    out.push_back('}');
                }
                out.push_back(']');
            }

            out.push_back('}');
        }
        out.append("}}");
        return true;
    }
};

} // namespace spine41

// ═══════════════════════════════════════════════════════════════════════════════
// extern "C" FFI Surface
// ═══════════════════════════════════════════════════════════════════════════════

extern "C" {

const char *spine41_last_error(void) {
    return g_last_error_41.c_str();
}

void spine41_free_string(char *ptr) {
    delete[] ptr;
}

// ── Atlas ─────────────────────────────────────────────────────────────────────
Spine41Atlas *spine41_atlas_load(const char *atlas_path) {
    g_last_error_41.clear();
    if (!atlas_path || !atlas_path[0]) {
        g_last_error_41 = "Atlas path is required.";
        return nullptr;
    }
    std::vector<unsigned char> bytes;
    if (!read_file_bytes(atlas_path, bytes) || bytes.empty()) {
        g_last_error_41 = std::string("Unable to read Spine 4.1 atlas file: ") + atlas_path;
        return nullptr;
    }
    std::string pstr(atlas_path);
    size_t slash = pstr.find_last_of("/\\");
    std::string dir = (slash == std::string::npos) ? "" : pstr.substr(0, slash);

    auto *sa = new Spine41Atlas();
    sa->atlas = new Atlas(
        reinterpret_cast<const char *>(bytes.data()),
        static_cast<int>(bytes.size()),
        dir.c_str(),
        &sa->loader,
        true
    );
    if (sa->atlas->getPages().size() == 0) {
        g_last_error_41 = "Spine 4.1 runtime could not parse any pages from atlas.";
        delete sa->atlas;
        delete sa;
        return nullptr;
    }
    return sa;
}

void spine41_atlas_free(Spine41Atlas *atlas) {
    if (!atlas) return;
    delete atlas->atlas;
    delete atlas;
}

int spine41_atlas_get_page_count(Spine41Atlas *atlas) {
    return atlas && atlas->atlas ? static_cast<int>(atlas->atlas->getPages().size()) : 0;
}

const char *spine41_atlas_get_page_path(Spine41Atlas *atlas, int page_index) {
    if (!atlas || !atlas->atlas || page_index < 0
        || page_index >= static_cast<int>(atlas->atlas->getPages().size())) return nullptr;
    return static_cast<const char *>(atlas->atlas->getPages()[page_index]->getRendererObject());
}

int spine41_atlas_set_page_size(Spine41Atlas *atlas, int page_index, int width, int height) {
    if (!atlas || !atlas->atlas || page_index < 0
        || page_index >= static_cast<int>(atlas->atlas->getPages().size())
        || width <= 0 || height <= 0) return -1;
    AtlasPage *page = atlas->atlas->getPages()[page_index];
    page->width = width;
    page->height = height;
    return 0;
}

// ── Skeleton data ─────────────────────────────────────────────────────────────
Spine41SkeletonData *spine41_skeleton_data_load_binary_bytes(
    Spine41Atlas *atlas,
    const unsigned char *bytes,
    int length
) {
    g_last_error_41.clear();
    if (!atlas || !atlas->atlas || !bytes || length <= 0) {
        g_last_error_41 = "Valid Spine 4.1 atlas and non-empty binary data are required.";
        return nullptr;
    }
    SkeletonBinary binary(atlas->atlas);
    SkeletonData *data = binary.readSkeletonData(bytes, length);
    if (!data) {
        g_last_error_41 = binary.getError().buffer() && binary.getError().length() > 0
            ? binary.getError().buffer()
            : "Spine 4.1 runtime rejected the binary skeleton.";
        return nullptr;
    }
    auto *sd = new Spine41SkeletonData();
    sd->data = data;
    sd->atlas_ref = atlas;
    return sd;
}

Spine41SkeletonData *spine41_skeleton_data_load_binary(Spine41Atlas *atlas, const char *skel_path) {
    g_last_error_41.clear();
    if (!atlas || !skel_path) {
        g_last_error_41 = "Atlas and skeleton paths are required.";
        return nullptr;
    }
    std::vector<unsigned char> bytes;
    if (!read_file_bytes(skel_path, bytes) || bytes.empty()
        || bytes.size() > static_cast<size_t>(std::numeric_limits<int>::max())) {
        g_last_error_41 = std::string("Unable to read Spine 4.1 binary skeleton: ") + skel_path;
        return nullptr;
    }
    return spine41_skeleton_data_load_binary_bytes(atlas, bytes.data(), static_cast<int>(bytes.size()));
}

Spine41SkeletonData *spine41_skeleton_data_load_internal_json(Spine41Atlas *atlas, const char *json_text) {
    g_last_error_41.clear();
    if (!atlas || !atlas->atlas || !json_text || !json_text[0]) {
        g_last_error_41 = "Valid Spine 4.1 atlas and internal JSON text are required.";
        return nullptr;
    }
    SkeletonJson json(atlas->atlas);
    SkeletonData *data = json.readSkeletonData(json_text);
    if (!data) {
        g_last_error_41 = json.getError().buffer() && json.getError().length() > 0
            ? json.getError().buffer()
            : "Spine 4.1 runtime failed to rebuild internal skeleton state.";
        return nullptr;
    }
    auto *sd = new Spine41SkeletonData();
    sd->data = data;
    sd->atlas_ref = atlas;
    return sd;
}

void spine41_skeleton_data_free(Spine41SkeletonData *data) {
    if (!data) return;
    delete data->data;
    delete data;
}

const char *spine41_skeleton_data_version(Spine41SkeletonData *data) {
    return data && data->data ? data->data->getVersion().buffer() : nullptr;
}

int spine41_skeleton_data_is_nonessential(Spine41SkeletonData *data) {
    return data && data->data && data->data->isNonessential() ? 1 : 0;
}

// ── Skeleton instance ─────────────────────────────────────────────────────────
Spine41Skeleton *spine41_skeleton_create(Spine41SkeletonData *data) {
    if (!data || !data->data) return nullptr;
    auto *ss = new Spine41Skeleton();
    ss->skeleton = new Skeleton(data->data);
    ss->data_ref = data;
    ss->custom_skin = nullptr;
    return ss;
}

void spine41_skeleton_free(Spine41Skeleton *sk) {
    if (!sk) return;
    if (sk->custom_skin) delete sk->custom_skin;
    delete sk->skeleton;
    delete sk;
}

void spine41_skeleton_update_world_transform(Spine41Skeleton *sk) {
    if (sk && sk->skeleton) sk->skeleton->updateWorldTransform();
}

void spine41_skeleton_set_to_setup_pose(Spine41Skeleton *sk) {
    if (sk && sk->skeleton) sk->skeleton->setToSetupPose();
}

int spine41_skeleton_set_skins(Spine41Skeleton *sk, const char **skin_names, int count) {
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
            sk->skeleton->setSkin(static_cast<Skin *>(nullptr));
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
        for (int i = 0; i < count; ++i) {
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

// ── Inspection ────────────────────────────────────────────────────────────────
int spine41_skeleton_get_bone_count(Spine41Skeleton *sk) {
    return sk && sk->skeleton ? static_cast<int>(sk->skeleton->getBones().size()) : 0;
}

int spine41_skeleton_get_slot_count(Spine41Skeleton *sk) {
    return sk && sk->skeleton ? static_cast<int>(sk->skeleton->getSlots().size()) : 0;
}

int spine41_skeleton_get_skin_count(Spine41SkeletonData *data) {
    return data && data->data ? static_cast<int>(data->data->getSkins().size()) : 0;
}

int spine41_skeleton_get_anim_count(Spine41SkeletonData *data) {
    return data && data->data ? static_cast<int>(data->data->getAnimations().size()) : 0;
}

int spine41_skeleton_get_bones(Spine41Skeleton *sk, SpineBoneInfo *out, int max) {
    if (!sk || !sk->skeleton || !out || max <= 0) return 0;
    auto &bones = sk->skeleton->getBones();
    int n = static_cast<int>(bones.size()) < max ? static_cast<int>(bones.size()) : max;
    for (int i = 0; i < n; ++i) {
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
        out[i].color        = pack_bone_rgba(b->getData().getColor());
    }
    return n;
}

int spine41_skeleton_data_get_ik_bone_flags(Spine41SkeletonData *data, int *out_flags, int max_bones) {
    if (!data || !data->data || !out_flags || max_bones <= 0) return 0;
    for (int i = 0; i < max_bones; ++i) out_flags[i] = 0;
    auto &ik = data->data->getIkConstraints();
    for (size_t c = 0; c < ik.size(); ++c) {
        auto &bones = ik[c]->getBones();
        for (size_t b = 0; b < bones.size(); ++b) {
            int idx = bones[b]->getIndex();
            if (idx >= 0 && idx < max_bones) out_flags[idx] = 1;
        }
    }
    return 1;
}

int spine41_skeleton_get_slots(Spine41Skeleton *sk, SpineSlotInfo *out, int max) {
    if (!sk || !sk->skeleton || !out || max <= 0) return 0;
    auto &slots = sk->skeleton->getSlots();
    int n = static_cast<int>(slots.size()) < max ? static_cast<int>(slots.size()) : max;
    for (int i = 0; i < n; ++i) {
        Slot *s = slots[i];
        out[i].name            = s->getData().getName().buffer();
        out[i].bone_name       = s->getData().getBoneData().getName().buffer();
        Attachment *att        = s->getAttachment();
        out[i].attachment_name = att ? resolve_attachment_placeholder_name(sk->skeleton, s, att) : nullptr;
        Color &c               = s->getColor();
        out[i].color           = { c.r, c.g, c.b, c.a };
    }
    return n;
}

int spine41_skeleton_get_skins(Spine41SkeletonData *data, SpineSkinInfo *out, int max) {
    if (!data || !data->data || !out || max <= 0) return 0;
    auto &skins = data->data->getSkins();
    int n = static_cast<int>(skins.size()) < max ? static_cast<int>(skins.size()) : max;
    for (int i = 0; i < n; ++i) out[i].name = skins[i]->getName().buffer();
    return n;
}

int spine41_skeleton_get_anims(Spine41SkeletonData *data, SpineAnimInfo *out, int max) {
    if (!data || !data->data || !out || max <= 0) return 0;
    auto &anims = data->data->getAnimations();
    int n = static_cast<int>(anims.size()) < max ? static_cast<int>(anims.size()) : max;
    for (int i = 0; i < n; ++i) {
        out[i].name     = anims[i]->getName().buffer();
        out[i].duration = anims[i]->getDuration();
    }
    return n;
}

int spine41_skeleton_data_get_skin_attachment_count(Spine41SkeletonData *data) {
    if (!data || !data->data) return 0;
    int total = 0;
    auto &skins = data->data->getSkins();
    for (size_t i = 0; i < skins.size(); ++i) {
        auto entries = skins[i]->getAttachments();
        while (entries.hasNext()) {
            entries.next();
            ++total;
        }
    }
    return total;
}

int spine41_skeleton_data_get_skin_attachments(Spine41SkeletonData *data, SpineSkinAttachmentInfo *out, int max) {
    if (!data || !data->data || !out || max <= 0) return 0;
    int written = 0;
    auto &skins = data->data->getSkins();
    auto &slots = data->data->getSlots();
    for (size_t i = 0; i < skins.size() && written < max; ++i) {
        Skin *skin = skins[i];
        auto entries = skin->getAttachments();
        while (entries.hasNext() && written < max) {
            auto &entry = entries.next();
            if (entry._slotIndex >= slots.size()) continue;
            out[written].skin_name       = skin->getName().buffer();
            out[written].slot_name       = slots[entry._slotIndex]->getName().buffer();
            out[written].attachment_name = entry._name.buffer();
            out[written].attachment_type = attachment_type_name(entry._attachment);
            ++written;
        }
    }
    return written;
}

int spine41_skeleton_data_find_region(
    Spine41SkeletonData *data,
    const char *region_name,
    SpineAtlasRegionInfo *out
) {
    if (!data || !data->atlas_ref || !data->atlas_ref->atlas || !region_name || !out) return -1;
    Atlas *atlas = data->atlas_ref->atlas;
    AtlasRegion *region = find_atlas_region_fallback(atlas, region_name);
    if (!region) return -1;
    int page_idx = page_index_for_region(atlas, region);
    out->page_index      = page_idx;
    out->x               = region->x;
    out->y               = region->y;
    out->width           = region->width;
    out->height          = region->height;
    out->degrees         = region->degrees;
    out->offset_x        = region->offsetX;
    out->offset_y        = region->offsetY;
    out->original_width  = region->originalWidth;
    out->original_height = region->originalHeight;
    out->u               = region->u;
    out->v               = region->v;
    out->u2              = region->u2;
    out->v2              = region->v2;
    return 0;
}

// ── Bone / Slot mutations ─────────────────────────────────────────────────────
int spine41_bone_set_x(Spine41Skeleton *sk, const char *bone, float v) {
    if (!sk || !sk->skeleton || !bone) return -1;
    Bone *b = sk->skeleton->findBone(bone);
    if (!b) return -1;
    b->setX(v);
    return 0;
}
int spine41_bone_set_y(Spine41Skeleton *sk, const char *bone, float v) {
    if (!sk || !sk->skeleton || !bone) return -1;
    Bone *b = sk->skeleton->findBone(bone);
    if (!b) return -1;
    b->setY(v);
    return 0;
}
int spine41_bone_set_rotation(Spine41Skeleton *sk, const char *bone, float v) {
    if (!sk || !sk->skeleton || !bone) return -1;
    Bone *b = sk->skeleton->findBone(bone);
    if (!b) return -1;
    b->setRotation(v);
    return 0;
}
int spine41_bone_set_scale_x(Spine41Skeleton *sk, const char *bone, float v) {
    if (!sk || !sk->skeleton || !bone) return -1;
    Bone *b = sk->skeleton->findBone(bone);
    if (!b) return -1;
    b->setScaleX(v);
    return 0;
}
int spine41_bone_set_scale_y(Spine41Skeleton *sk, const char *bone, float v) {
    if (!sk || !sk->skeleton || !bone) return -1;
    Bone *b = sk->skeleton->findBone(bone);
    if (!b) return -1;
    b->setScaleY(v);
    return 0;
}
int spine41_bone_set_pose_transform(
    Spine41Skeleton *sk, const char *bone,
    float x, float y, float rotation,
    float scale_x, float scale_y
) {
    if (!sk || !sk->skeleton || !bone) return -1;
    Bone *b = sk->skeleton->findBone(bone);
    if (!b) return -1;
    b->setX(x);
    b->setY(y);
    b->setRotation(rotation);
    b->setScaleX(scale_x);
    b->setScaleY(scale_y);
    return 0;
}
int spine41_bone_set_shear_x(Spine41Skeleton *sk, const char *bone, float v) {
    if (!sk || !sk->skeleton || !bone) return -1;
    Bone *b = sk->skeleton->findBone(bone);
    if (!b) return -1;
    b->setShearX(v);
    return 0;
}
int spine41_bone_set_shear_y(Spine41Skeleton *sk, const char *bone, float v) {
    if (!sk || !sk->skeleton || !bone) return -1;
    Bone *b = sk->skeleton->findBone(bone);
    if (!b) return -1;
    b->setShearY(v);
    return 0;
}
int spine41_bone_set_length(Spine41SkeletonData *data, const char *bone, float v) {
    if (!data || !data->data || !bone) return -1;
    BoneData *b = data->data->findBone(bone);
    if (!b) return -1;
    b->setLength(v);
    return 0;
}

int spine41_slot_set_color(Spine41Skeleton *sk, const char *slot, float r, float g, float b, float a) {
    if (!sk || !sk->skeleton || !slot) return -1;
    Slot *s = sk->skeleton->findSlot(slot);
    SkeletonData *sk_data = sk->skeleton->getData();
    SlotData *data = sk_data ? sk_data->findSlot(slot) : nullptr;
    if (!s || !data) return -1;
    s->getColor().set(r, g, b, a);
    data->getColor().set(r, g, b, a);
    return 0;
}

int spine41_slot_set_attachment(Spine41Skeleton *sk, const char *slot, const char *attachment_name) {
    if (!sk || !sk->skeleton || !slot) return -1;
    Slot *s = sk->skeleton->findSlot(slot);
    SkeletonData *sk_data = sk->skeleton->getData();
    SlotData *data = sk_data ? sk_data->findSlot(slot) : nullptr;
    if (!s || !data) return -1;
    if (!attachment_name || !attachment_name[0]) {
        s->setAttachment(nullptr);
        data->setAttachmentName(String(""));
    } else {
        int slot_index = s->getData().getIndex();
        Attachment *att = sk->skeleton->getAttachment(slot_index, attachment_name);
        if (!att) {
            bool found_in_any_skin = false;
            auto &skins = sk_data->getSkins();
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

// ── Animation state ───────────────────────────────────────────────────────────
Spine41AnimStateData *spine41_anim_state_data_create(Spine41SkeletonData *data) {
    if (!data || !data->data) return nullptr;
    auto *d = new Spine41AnimStateData();
    d->data = new AnimationStateData(data->data);
    return d;
}

void spine41_anim_state_data_free(Spine41AnimStateData *d) {
    if (!d) return;
    delete d->data;
    delete d;
}

Spine41AnimState *spine41_anim_state_create(Spine41AnimStateData *data) {
    if (!data || !data->data) return nullptr;
    auto *st = new Spine41AnimState();
    st->state = new AnimationState(data->data);
    return st;
}

void spine41_anim_state_free(Spine41AnimState *state) {
    if (!state) return;
    delete state->state;
    delete state;
}

int spine41_anim_state_set_animation(Spine41AnimState *state, const char *anim_name, int loop) {
    if (!state || !state->state || !anim_name) return -1;
    TrackEntry *te = state->state->setAnimation(0, anim_name, loop != 0);
    return te ? 0 : -1;
}

int spine41_anim_state_set_animation_at(
    Spine41AnimState *state,
    Spine41Skeleton *sk,
    const char *anim_name,
    int loop,
    float start_time
) {
    if (!state || !state->state || !sk || !sk->skeleton || !anim_name || !anim_name[0]) return -1;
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

int spine41_anim_state_set_time(
    Spine41AnimState *state,
    Spine41Skeleton *sk,
    const char *anim_name,
    float time
) {
    if (!state || !state->state || !sk || !sk->skeleton || !anim_name || !anim_name[0]) return -1;
    Animation *anim = sk->skeleton->getData()->findAnimation(anim_name);
    if (!anim) return -1;
    if (time < 0.0f) time = 0.0f;
    state->state->clearTracks();
    sk->skeleton->setToSetupPose();
    anim->apply(*sk->skeleton, time, time, false, nullptr, 1.0f, MixBlend_First, MixDirection_In);
    sk->skeleton->updateWorldTransform();
    return 0;
}

void spine41_anim_state_update(Spine41AnimState *state, float delta) {
    if (state && state->state) state->state->update(delta);
}

void spine41_anim_state_apply(Spine41AnimState *state, Spine41Skeleton *sk) {
    if (state && state->state && sk && sk->skeleton) state->state->apply(*sk->skeleton);
}

// ── Binary export & internal JSON reconstruction ──────────────────────────────
int spine41_export_binary_ex(
    Spine41SkeletonData *data,
    const char *out_path,
    int nonessential,
    const char *version_override
) {
    g_last_error_41.clear();
    if (!data || !data->data || !out_path) {
        g_last_error_41 = "Invalid arguments for Spine 4.1 binary export.";
        return -1;
    }
    return Spine41BinaryWriter::writeSkeletonData(
        data->data,
        out_path,
        nonessential != 0,
        version_override
    ) ? 0 : -1;
}

char *spine41_export_internal_json(Spine41SkeletonData *data, size_t *out_len) {
    g_last_error_41.clear();
    if (out_len) *out_len = 0;
    if (!data || !data->data) return nullptr;
    std::string json;
    if (!Spine41BinaryWriter::writeInternalJson(data->data, json)) return nullptr;
    char *buf = new char[json.size() + 1];
    std::memcpy(buf, json.data(), json.size());
    buf[json.size()] = '\0';
    if (out_len) *out_len = json.size();
    return buf;
}

// ── Render commands (native Spine 4.1 with Region, Mesh, Sequence & Clipping) ─
int spine41_skeleton_get_render_commands(
    Spine41Skeleton *sk,
    SpineVertex     *vbuf, int vcap,
    uint16_t        *ibuf, int icap,
    SpineRenderCmd  *cbuf, int ccap
) {
    if (!sk || !sk->skeleton || !sk->data_ref || !sk->data_ref->atlas_ref) return -1;
    Atlas *atlas = sk->data_ref->atlas_ref->atlas;
    SkeletonClipping clipper;

    int vcur = 0, icur = 0, ccur = 0;
    auto &slots = sk->skeleton->getDrawOrder();
    Color skelColor = sk->skeleton->getColor();

    for (size_t si = 0; si < slots.size(); ++si) {
        Slot *slot = slots[si];
        if (!slot->getBone().isActive()) {
            clipper.clipEnd(*slot);
            continue;
        }
        Attachment *att = slot->getAttachment();
        if (!att) {
            clipper.clipEnd(*slot);
            continue;
        }

        if (att->getRTTI().isExactly(ClippingAttachment::rtti)) {
            clipper.clipStart(*slot, static_cast<ClippingAttachment *>(att));
            continue;
        }

        if (att->getRTTI().isExactly(RegionAttachment::rtti)) {
            auto *ra = static_cast<RegionAttachment *>(att);
            float verts[8];
            ra->computeWorldVertices(*slot, verts, 0, 2);
            float *uvs = ra->getUVs().buffer();
            static unsigned short quadIndices[6] = {0, 1, 2, 2, 3, 0};

            int pageIdx = page_index_for_region(atlas, ra->getRegion());
            if (pageIdx < 0) {
                AtlasRegion *ar = find_atlas_region_fallback(atlas, ra->getPath().buffer());
                pageIdx = page_index_for_region(atlas, ar);
            }

            uint32_t col = pack_rgba_abgr(
                skelColor.r * slot->getColor().r * ra->getColor().r,
                skelColor.g * slot->getColor().g * ra->getColor().g,
                skelColor.b * slot->getColor().b * ra->getColor().b,
                skelColor.a * slot->getColor().a * ra->getColor().a
            );

            const float *outVerts = verts;
            const float *outUvs = uvs;
            const unsigned short *outIdx = quadIndices;
            int wvc = 4;
            int wic = 6;

            if (clipper.isClipping()) {
                clipper.clipTriangles(verts, quadIndices, 6, uvs, 2);
                wvc = static_cast<int>(clipper.getClippedVertices().size() / 2);
                wic = static_cast<int>(clipper.getClippedTriangles().size());
                if (wvc == 0 || wic == 0) {
                    clipper.clipEnd(*slot);
                    continue;
                }
                outVerts = clipper.getClippedVertices().buffer();
                outUvs = clipper.getClippedUVs().buffer();
                outIdx = clipper.getClippedTriangles().buffer();
            }

            if (vcur + wvc > vcap || icur + wic > icap || ccur + 1 > ccap) break;

            for (int k = 0; k < wvc; ++k) {
                vbuf[vcur + k] = { outVerts[k * 2], outVerts[k * 2 + 1], outUvs[k * 2], outUvs[k * 2 + 1], col };
            }
            for (int k = 0; k < wic; ++k) {
                ibuf[icur + k] = static_cast<uint16_t>(vcur + outIdx[k]);
            }

            const char *slot_att_name = resolve_attachment_placeholder_name(sk->skeleton, slot, att);
            cbuf[ccur] = {
                pageIdx,
                wvc, wic,
                vbuf + vcur,
                ibuf + icur,
                static_cast<int>(slot->getData().getBlendMode()),
                slot->getData().getName().buffer(),
                slot_att_name,
                0
            };
            vcur += wvc; icur += wic; ++ccur;

        } else if (att->getRTTI().isExactly(MeshAttachment::rtti)) {
            auto *ma = static_cast<MeshAttachment *>(att);
            int wvc = static_cast<int>(ma->getWorldVerticesLength() / 2);
            int wic = static_cast<int>(ma->getTriangles().size());
            if (wvc == 0 || wic == 0) {
                clipper.clipEnd(*slot);
                continue;
            }

            Vector<float> wv;
            wv.setSize(static_cast<size_t>(wvc) * 2, 0.0f);
            ma->computeWorldVertices(*slot, 0, static_cast<size_t>(wvc) * 2, wv.buffer(), 0, 2);

            float *uvs = ma->getUVs().buffer();
            auto &tri = ma->getTriangles();

            int pageIdx = page_index_for_region(atlas, ma->getRegion());
            if (pageIdx < 0) {
                AtlasRegion *ar = find_atlas_region_fallback(atlas, ma->getPath().buffer());
                pageIdx = page_index_for_region(atlas, ar);
            }

            uint32_t col = pack_rgba_abgr(
                skelColor.r * slot->getColor().r * ma->getColor().r,
                skelColor.g * slot->getColor().g * ma->getColor().g,
                skelColor.b * slot->getColor().b * ma->getColor().b,
                skelColor.a * slot->getColor().a * ma->getColor().a
            );

            const float *outVerts = wv.buffer();
            const float *outUvs = uvs;
            const unsigned short *outIdx = tri.buffer();

            if (clipper.isClipping()) {
                clipper.clipTriangles(wv.buffer(), tri.buffer(), tri.size(), uvs, 2);
                wvc = static_cast<int>(clipper.getClippedVertices().size() / 2);
                wic = static_cast<int>(clipper.getClippedTriangles().size());
                if (wvc == 0 || wic == 0) {
                    clipper.clipEnd(*slot);
                    continue;
                }
                outVerts = clipper.getClippedVertices().buffer();
                outUvs = clipper.getClippedUVs().buffer();
                outIdx = clipper.getClippedTriangles().buffer();
            }

            if (vcur + wvc > vcap || icur + wic > icap || ccur + 1 > ccap) break;

            for (int k = 0; k < wvc; ++k) {
                vbuf[vcur + k] = { outVerts[k * 2], outVerts[k * 2 + 1], outUvs[k * 2], outUvs[k * 2 + 1], col };
            }
            for (int k = 0; k < wic; ++k) {
                ibuf[icur + k] = static_cast<uint16_t>(vcur + outIdx[k]);
            }

            const char *slot_att_name = resolve_attachment_placeholder_name(sk->skeleton, slot, att);
            cbuf[ccur] = {
                pageIdx,
                wvc, wic,
                vbuf + vcur,
                ibuf + icur,
                static_cast<int>(slot->getData().getBlendMode()),
                slot->getData().getName().buffer(),
                slot_att_name,
                1
            };
            vcur += wvc; icur += wic; ++ccur;
        }

        clipper.clipEnd(*slot);
    }

    clipper.clipEnd();
    return ccur;
}

} // extern "C"
