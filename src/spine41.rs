//! Native Spine 4.1 FFI bindings backed by `spine-4.1-godot` (`src/spine41_wrapper.h/.cpp`).

use std::ffi::CStr;

pub(crate) mod ffi {
    #![allow(non_camel_case_types, dead_code, improper_ctypes)]

    use crate::ffi::{
        SpineAnimInfo, SpineAtlasRegionInfo, SpineBoneInfo, SpineRenderCmd, SpineSkinAttachmentInfo,
        SpineSkinInfo, SpineSlotInfo, SpineVertex,
    };
    use std::os::raw::{c_char, c_float, c_int, c_uchar, c_ushort};

    #[repr(C)]
    pub struct Spine41Atlas {
        _priv: [u8; 0],
    }

    #[repr(C)]
    pub struct Spine41SkeletonData {
        _priv: [u8; 0],
    }

    #[repr(C)]
    pub struct Spine41Skeleton {
        _priv: [u8; 0],
    }

    #[repr(C)]
    pub struct Spine41AnimStateData {
        _priv: [u8; 0],
    }

    #[repr(C)]
    pub struct Spine41AnimState {
        _priv: [u8; 0],
    }

    extern "C" {
        pub fn spine41_last_error() -> *const c_char;
        pub fn spine41_free_string(ptr: *mut c_char);

        // Atlas
        pub fn spine41_atlas_load(atlas_path: *const c_char) -> *mut Spine41Atlas;
        pub fn spine41_atlas_free(atlas: *mut Spine41Atlas);
        pub fn spine41_atlas_get_page_count(atlas: *mut Spine41Atlas) -> c_int;
        pub fn spine41_atlas_get_page_path(
            atlas: *mut Spine41Atlas,
            page_index: c_int,
        ) -> *const c_char;
        pub fn spine41_atlas_set_page_size(
            atlas: *mut Spine41Atlas,
            page_index: c_int,
            width: c_int,
            height: c_int,
        ) -> c_int;

        // Skeleton data
        pub fn spine41_skeleton_data_load_binary(
            atlas: *mut Spine41Atlas,
            skel_path: *const c_char,
        ) -> *mut Spine41SkeletonData;
        pub fn spine41_skeleton_data_load_binary_bytes(
            atlas: *mut Spine41Atlas,
            bytes: *const c_uchar,
            length: c_int,
        ) -> *mut Spine41SkeletonData;
        pub fn spine41_skeleton_data_load_internal_json(
            atlas: *mut Spine41Atlas,
            json_text: *const c_char,
        ) -> *mut Spine41SkeletonData;
        pub fn spine41_skeleton_data_free(data: *mut Spine41SkeletonData);
        pub fn spine41_skeleton_data_version(data: *mut Spine41SkeletonData) -> *const c_char;
        pub fn spine41_skeleton_data_is_nonessential(data: *mut Spine41SkeletonData) -> c_int;

        // Skeleton instance
        pub fn spine41_skeleton_create(data: *mut Spine41SkeletonData) -> *mut Spine41Skeleton;
        pub fn spine41_skeleton_free(sk: *mut Spine41Skeleton);
        pub fn spine41_skeleton_update_world_transform(sk: *mut Spine41Skeleton);
        pub fn spine41_skeleton_set_to_setup_pose(sk: *mut Spine41Skeleton);
        pub fn spine41_skeleton_set_skins(
            sk: *mut Spine41Skeleton,
            skin_names: *const *const c_char,
            count: c_int,
        ) -> c_int;

        // Inspection
        pub fn spine41_skeleton_get_bone_count(sk: *mut Spine41Skeleton) -> c_int;
        pub fn spine41_skeleton_get_slot_count(sk: *mut Spine41Skeleton) -> c_int;
        pub fn spine41_skeleton_get_skin_count(data: *mut Spine41SkeletonData) -> c_int;
        pub fn spine41_skeleton_get_anim_count(data: *mut Spine41SkeletonData) -> c_int;

        pub fn spine41_skeleton_get_bones(
            sk: *mut Spine41Skeleton,
            out: *mut SpineBoneInfo,
            max: c_int,
        ) -> c_int;
        pub fn spine41_skeleton_data_get_ik_bone_flags(
            data: *mut Spine41SkeletonData,
            out_flags: *mut c_int,
            max_bones: c_int,
        ) -> c_int;
        pub fn spine41_skeleton_get_slots(
            sk: *mut Spine41Skeleton,
            out: *mut SpineSlotInfo,
            max: c_int,
        ) -> c_int;
        pub fn spine41_skeleton_get_skins(
            data: *mut Spine41SkeletonData,
            out: *mut SpineSkinInfo,
            max: c_int,
        ) -> c_int;
        pub fn spine41_skeleton_get_anims(
            data: *mut Spine41SkeletonData,
            out: *mut SpineAnimInfo,
            max: c_int,
        ) -> c_int;
        pub fn spine41_skeleton_data_get_skin_attachment_count(
            data: *mut Spine41SkeletonData,
        ) -> c_int;
        pub fn spine41_skeleton_data_get_skin_attachments(
            data: *mut Spine41SkeletonData,
            out: *mut SpineSkinAttachmentInfo,
            max: c_int,
        ) -> c_int;
        pub fn spine41_skeleton_data_find_region(
            data: *mut Spine41SkeletonData,
            region_name: *const c_char,
            out: *mut SpineAtlasRegionInfo,
        ) -> c_int;

        // Bone / Slot mutations
        pub fn spine41_bone_set_x(
            sk: *mut Spine41Skeleton,
            bone: *const c_char,
            v: c_float,
        ) -> c_int;
        pub fn spine41_bone_set_y(
            sk: *mut Spine41Skeleton,
            bone: *const c_char,
            v: c_float,
        ) -> c_int;
        pub fn spine41_bone_set_rotation(
            sk: *mut Spine41Skeleton,
            bone: *const c_char,
            v: c_float,
        ) -> c_int;
        pub fn spine41_bone_set_scale_x(
            sk: *mut Spine41Skeleton,
            bone: *const c_char,
            v: c_float,
        ) -> c_int;
        pub fn spine41_bone_set_scale_y(
            sk: *mut Spine41Skeleton,
            bone: *const c_char,
            v: c_float,
        ) -> c_int;
        pub fn spine41_bone_set_pose_transform(
            sk: *mut Spine41Skeleton,
            bone: *const c_char,
            x: c_float,
            y: c_float,
            rotation: c_float,
            scale_x: c_float,
            scale_y: c_float,
        ) -> c_int;
        pub fn spine41_bone_set_shear_x(
            sk: *mut Spine41Skeleton,
            bone: *const c_char,
            v: c_float,
        ) -> c_int;
        pub fn spine41_bone_set_shear_y(
            sk: *mut Spine41Skeleton,
            bone: *const c_char,
            v: c_float,
        ) -> c_int;
        pub fn spine41_bone_set_length(
            data: *mut Spine41SkeletonData,
            bone: *const c_char,
            v: c_float,
        ) -> c_int;

        pub fn spine41_slot_set_color(
            sk: *mut Spine41Skeleton,
            slot: *const c_char,
            r: c_float,
            g: c_float,
            b: c_float,
            a: c_float,
        ) -> c_int;
        pub fn spine41_slot_set_attachment(
            sk: *mut Spine41Skeleton,
            slot: *const c_char,
            attachment_name: *const c_char,
        ) -> c_int;

        // Animation state
        pub fn spine41_anim_state_data_create(
            data: *mut Spine41SkeletonData,
        ) -> *mut Spine41AnimStateData;
        pub fn spine41_anim_state_data_free(d: *mut Spine41AnimStateData);
        pub fn spine41_anim_state_create(
            data: *mut Spine41AnimStateData,
        ) -> *mut Spine41AnimState;
        pub fn spine41_anim_state_free(state: *mut Spine41AnimState);

        pub fn spine41_anim_state_set_animation(
            state: *mut Spine41AnimState,
            anim_name: *const c_char,
            loop_: c_int,
        ) -> c_int;
        pub fn spine41_anim_state_set_animation_at(
            state: *mut Spine41AnimState,
            sk: *mut Spine41Skeleton,
            anim_name: *const c_char,
            loop_: c_int,
            start_time: c_float,
        ) -> c_int;
        pub fn spine41_anim_state_set_time(
            state: *mut Spine41AnimState,
            sk: *mut Spine41Skeleton,
            anim_name: *const c_char,
            time: c_float,
        ) -> c_int;
        pub fn spine41_anim_state_update(state: *mut Spine41AnimState, delta: c_float);
        pub fn spine41_anim_state_apply(state: *mut Spine41AnimState, sk: *mut Spine41Skeleton);

        // Export & internal reconstruction
        pub fn spine41_export_binary_ex(
            data: *mut Spine41SkeletonData,
            out_path: *const c_char,
            nonessential: c_int,
            version_override: *const c_char,
        ) -> c_int;
        pub fn spine41_export_internal_json(
            data: *mut Spine41SkeletonData,
            out_len: *mut usize,
        ) -> *mut c_char;

        // Renderer feed
        pub fn spine41_skeleton_get_render_commands(
            sk: *mut Spine41Skeleton,
            vbuf: *mut SpineVertex,
            vcap: c_int,
            ibuf: *mut c_ushort,
            icap: c_int,
            cbuf: *mut SpineRenderCmd,
            ccap: c_int,
        ) -> c_int;
    }
}

pub(crate) fn last_error() -> String {
    unsafe {
        let ptr = ffi::spine41_last_error();
        if ptr.is_null() {
            String::new()
        } else {
            CStr::from_ptr(ptr).to_string_lossy().into_owned()
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::atlas_io::AtlasVersion;
    use crate::codec_v41::{parse_skel_41_header, SPINE_41_LATEST_VERSION};
    use crate::codec_v43::{detect_skeleton_version, SpineVersion};
    use crate::exporter::copy_atlas_and_textures_for_version;
    use crate::loader::SpineAsset;
    use crate::model::{BoneInfo, RenderBatch};
    use crate::preview;
    use anyhow::{Context, Result};
    use serde_json::json;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn collect_files_with_ext(dir: &Path, ext: &str, out: &mut Vec<PathBuf>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                collect_files_with_ext(&path, ext, out)?;
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
            {
                out.push(path);
            }
        }
        out.sort();
        Ok(())
    }

    fn matching_atlas(skeleton: &Path) -> Option<PathBuf> {
        let sibling = skeleton.with_extension("atlas");
        if sibling.is_file() {
            return Some(sibling);
        }
        let parent = skeleton.parent()?;
        fs::read_dir(parent)
            .ok()?
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .find(|path| path.extension().and_then(|ext| ext.to_str()) == Some("atlas"))
    }

    fn assert_bones_close(ctx: &str, orig: &[BoneInfo], got: &[BoneInfo], eps: f32) {
        assert_eq!(orig.len(), got.len(), "{ctx}: bone count mismatch");
        for (i, (a, b)) in orig.iter().zip(got.iter()).enumerate() {
            assert_eq!(a.name, b.name, "{ctx}: bone[{i}] name mismatch");
            assert_eq!(
                a.parent_index, b.parent_index,
                "{ctx}: bone[{i}] ({}) parent mismatch",
                a.name
            );
            for (field, va, vb) in [
                ("world_x", a.world_x, b.world_x),
                ("world_y", a.world_y, b.world_y),
                ("a", a.a, b.a),
                ("b", a.b, b.b),
                ("c", a.c, b.c),
                ("d", a.d, b.d),
                ("length", a.length, b.length),
            ] {
                assert!(
                    (va - vb).abs() <= eps,
                    "{ctx}: bone[{i}] ({}) {field} drift: orig={va} got={vb} (diff={})",
                    a.name,
                    (va - vb).abs()
                );
            }
        }
    }

    fn assert_batches_close(ctx: &str, orig: &[RenderBatch], got: &[RenderBatch], eps: f32) {
        assert_eq!(orig.len(), got.len(), "{ctx}: batch count mismatch");
        for (bi, (a, b)) in orig.iter().zip(got.iter()).enumerate() {
            assert_eq!(a.page_index, b.page_index, "{ctx}: batch[{bi}] page_index");
            assert_eq!(a.blend_mode, b.blend_mode, "{ctx}: batch[{bi}] blend_mode");
            assert_eq!(a.slot_name, b.slot_name, "{ctx}: batch[{bi}] slot_name");
            assert_eq!(
                a.attachment_name, b.attachment_name,
                "{ctx}: batch[{bi}] attachment_name"
            );
            assert_eq!(a.is_mesh, b.is_mesh, "{ctx}: batch[{bi}] is_mesh");
            assert_eq!(a.indices, b.indices, "{ctx}: batch[{bi}] indices");
            assert_eq!(
                a.vertices.len(),
                b.vertices.len(),
                "{ctx}: batch[{bi}] vertex count"
            );
            for (vi, (va, vb)) in a.vertices.iter().zip(b.vertices.iter()).enumerate() {
                assert!(
                    (va.x - vb.x).abs() <= eps && (va.y - vb.y).abs() <= eps,
                    "{ctx}: batch[{bi}] ({}) v[{vi}] xy drift: orig=({},{}) got=({},{})",
                    a.slot_name,
                    va.x,
                    va.y,
                    vb.x,
                    vb.y
                );
                assert!(
                    (va.u - vb.u).abs() <= 1e-4 && (va.v - vb.v).abs() <= 1e-4,
                    "{ctx}: batch[{bi}] ({}) v[{vi}] uv drift: orig=({},{}) got=({},{})",
                    a.slot_name,
                    va.u,
                    va.v,
                    vb.u,
                    vb.v
                );
                for shift in [0u32, 8, 16, 24] {
                    let ca = ((va.color >> shift) & 0xff) as i32;
                    let cb = ((vb.color >> shift) & 0xff) as i32;
                    assert!(
                        (ca - cb).abs() <= 1,
                        "{ctx}: batch[{bi}] ({}) v[{vi}] color channel mismatch: orig={:#010x} got={:#010x}",
                        a.slot_name,
                        va.color,
                        vb.color
                    );
                }
            }
        }
    }

    fn compare_evaluated_poses(
        label: &str,
        orig: &SpineAsset,
        got: &SpineAsset,
        eps: f32,
        require_same_anim_order: bool,
    ) -> Result<()> {
        orig.skel.set_to_setup_pose();
        orig.skel.update_world_transform();
        got.skel.set_to_setup_pose();
        got.skel.update_world_transform();
        assert_bones_close(
            &format!("{label} [setup]"),
            &orig.skel.bones(),
            &got.skel.bones(),
            eps,
        );
        assert_batches_close(
            &format!("{label} [setup]"),
            &preview::sample_frame(orig),
            &preview::sample_frame(got),
            eps,
        );

        let orig_anims = orig.data.animations();
        let got_anims = got.data.animations();
        assert_eq!(orig_anims.len(), got_anims.len(), "{label}: anim count");
        for (idx, oa) in orig_anims.iter().enumerate() {
            let ga = if require_same_anim_order {
                let candidate = &got_anims[idx];
                assert_eq!(oa.name, candidate.name, "{label}: anim[{idx}] name");
                candidate
            } else {
                got_anims
                    .iter()
                    .find(|g| g.name == oa.name)
                    .unwrap_or_else(|| panic!("{label}: missing animation '{}'", oa.name))
            };
            assert!(
                (oa.duration - ga.duration).abs() <= 1e-4,
                "{label}: anim '{}' duration drift: {} vs {}",
                oa.name,
                oa.duration,
                ga.duration
            );
            // Sample up to 6 animations deeply per skeleton to keep test suite fast while covering all tracks.
            if idx >= 6 {
                continue;
            }
            let sample_times = if oa.duration > 1e-4 {
                vec![0.0, oa.duration * 0.25, oa.duration * 0.5, oa.duration * 0.9]
            } else {
                vec![0.0]
            };
            for t in sample_times {
                orig.skel.set_to_setup_pose();
                orig.anim.set_time(&orig.skel, &oa.name, t)?;
                got.skel.set_to_setup_pose();
                got.anim.set_time(&got.skel, &ga.name, t)?;
                let ctx = format!("{label} [anim='{}' t={t:.4}]", oa.name);
                assert_bones_close(&ctx, &orig.skel.bones(), &got.skel.bones(), eps);
                assert_batches_close(
                    &ctx,
                    &preview::sample_frame(orig),
                    &preview::sample_frame(got),
                    eps,
                );
            }
        }
        Ok(())
    }

    #[test]
    fn runtime_loads_renders_and_binary_roundtrips_all_repository_41_binaries() -> Result<()> {
        let fixture_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("4.1.x export data test");
        let mut skeletons = Vec::new();
        collect_files_with_ext(&fixture_root, "skel", &mut skeletons)?;
        assert_eq!(
            skeletons.len(),
            27,
            "Expected all 27 Spine 4.1 binary fixtures"
        );

        let temp = tempfile::tempdir()?;
        let mut loaded = 0usize;
        for skeleton in skeletons {
            let Some(atlas) = matching_atlas(&skeleton) else {
                continue;
            };
            let label = skeleton
                .strip_prefix(&fixture_root)
                .unwrap_or(&skeleton)
                .display()
                .to_string();
            let atlas_str = atlas.to_string_lossy().into_owned();
            let orig_bytes = fs::read(&skeleton)?;
            let orig_hdr = parse_skel_41_header(&orig_bytes)
                .with_context(|| format!("Header parse failed for {label}"))?;

            let asset = SpineAsset::load(&skeleton, Some(&atlas_str))
                .with_context(|| format!("Spine 4.1 runtime failed to read {label}"))?;
            assert!(
                asset
                    .raw_spine_version
                    .as_deref()
                    .unwrap_or("")
                    .starts_with("4.1."),
                "Unexpected version for {label}: {:?}",
                asset.raw_spine_version
            );
            assert!(asset.skel.bone_count() > 0);

            // 1. Direct binary -> Spine41BinaryWriter -> reload (preserving nonessential & targeting 4.1.24)
            let out_dir = temp.path().join(format!("fixture-{loaded}"));
            fs::create_dir_all(&out_dir)?;
            let output = out_dir.join(skeleton.file_name().unwrap());
            let out_str = output.to_string_lossy().into_owned();
            asset
                .data
                .export_binary_v41(
                    &out_str,
                    asset.data.is_nonessential_v41(),
                    Some(SPINE_41_LATEST_VERSION),
                )
                .with_context(|| format!("Spine 4.1 binary writer failed for {label}"))?;
            copy_atlas_and_textures_for_version(&atlas, &out_dir, Some(AtlasVersion::V43))?;
            let out_atlas = out_dir.join(atlas.file_name().unwrap());
            assert_eq!(
                fs::read(&out_atlas)?,
                fs::read(&atlas)?,
                "{label}: exported .atlas must stay byte-identical to original 4.1 .atlas"
            );

            let exp_bytes = fs::read(&output)?;
            let exp_hdr = parse_skel_41_header(&exp_bytes)
                .with_context(|| format!("Exported header parse failed for {label}"))?;
            assert_eq!(exp_hdr.version, SPINE_41_LATEST_VERSION);
            assert_eq!(exp_hdr.hash, orig_hdr.hash, "{label}: raw hash mismatch");
            assert_eq!(exp_hdr.nonessential, orig_hdr.nonessential);
            assert!((exp_hdr.x - orig_hdr.x).abs() <= 1e-4);
            assert!((exp_hdr.y - orig_hdr.y).abs() <= 1e-4);
            assert!((exp_hdr.width - orig_hdr.width).abs() <= 1e-4);
            assert!((exp_hdr.height - orig_hdr.height).abs() <= 1e-4);

            let out_atlas_str = out_atlas.to_string_lossy().into_owned();
            let reloaded = SpineAsset::load(&output, Some(&out_atlas_str))
                .with_context(|| format!("Reload failed for {label}"))?;
            assert_eq!(
                reloaded.raw_spine_version.as_deref(),
                Some(SPINE_41_LATEST_VERSION)
            );
            assert_eq!(reloaded.skel.slots().len(), asset.skel.slots().len());
            assert_eq!(reloaded.data.skins().len(), asset.data.skins().len());
            assert_eq!(
                reloaded.data.skin_attachments().len(),
                asset.data.skin_attachments().len(),
                "{label}: skin attachments count mismatch"
            );
            compare_evaluated_poses(
                &format!("{label} [direct-bin]"),
                &asset,
                &reloaded,
                1e-3,
                true,
            )?;

            // 2. Reconstruct internal JSON -> reload -> Spine41BinaryWriter (nonessential=true) -> reload -> compare!
            let internal_json = asset
                .data
                .to_internal_json_v41()
                .with_context(|| format!("Internal JSON reconstruction failed for {label}"))?;
            let rebuilt = SpineAsset::load_internal_json_v41(
                &atlas_str,
                &internal_json,
                asset.raw_spine_version.clone(),
            )
            .with_context(|| format!("Internal JSON reload failed for {label}"))?;
            let output_noness = out_dir.join("rebuilt-nonessential.skel");
            let out_noness_str = output_noness.to_string_lossy().into_owned();
            rebuilt
                .data
                .export_binary_v41(&out_noness_str, true, Some(SPINE_41_LATEST_VERSION))
                .with_context(|| format!("Rebuilt nonessential binary write failed for {label}"))?;
            let noness_hdr = parse_skel_41_header(&fs::read(&output_noness)?)?;
            assert_eq!(noness_hdr.version, SPINE_41_LATEST_VERSION);
            assert_eq!(
                noness_hdr.hash, orig_hdr.hash,
                "{label}: hash lost across internal JSON reconstruction"
            );
            assert!(noness_hdr.nonessential);

            let reloaded_from_json = SpineAsset::load(&output_noness, Some(&out_atlas_str))
                .with_context(|| format!("Reload from rebuilt binary failed for {label}"))?;
            compare_evaluated_poses(
                &format!("{label} [reconstructed-bin]"),
                &asset,
                &reloaded_from_json,
                2e-3,
                false,
            )?;

            loaded += 1;
        }
        assert_eq!(
            loaded, 27,
            "Expected all 27 Spine 4.1 fixtures to have atlases"
        );
        Ok(())
    }

    #[test]
    fn recognizes_and_loads_all_41_json_and_skel_fixtures() -> Result<()> {
        let fixture_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("4.1.x export data test");
        let mut jsons = Vec::new();
        collect_files_with_ext(&fixture_root, "json", &mut jsons)?;
        assert_eq!(jsons.len(), 5, "Expected 5 Spine 4.1 .json files in test dataset");

        let temp = tempfile::tempdir()?;
        let mut seen_json_tags = Vec::new();
        for (idx, json_path) in jsons.iter().enumerate() {
            let (ver, raw) = detect_skeleton_version(json_path)?;
            assert_eq!(ver, SpineVersion::V41, "Expected V41 for {}", json_path.display());
            let tag = raw.expect("4.1 json should carry exact version tag");
            assert!(tag.starts_with("4.1."), "unexpected tag {tag}");
            seen_json_tags.push(tag);

            // Spine 4.1 .json + .atlas must load, render, and binary-roundtrip cleanly!
            let atlas = matching_atlas(json_path)
                .unwrap_or_else(|| panic!("Missing companion atlas for {}", json_path.display()));
            let atlas_str = atlas.to_string_lossy().into_owned();
            let asset = SpineAsset::load(json_path, Some(&atlas_str))
                .with_context(|| format!("Failed to load Spine 4.1 JSON {}", json_path.display()))?;
            assert_eq!(asset.spine_version, SpineVersion::V41);
            assert!(asset.skel.bone_count() > 0);
            let setup_batches = preview::sample_frame(&asset);
            assert!(
                !setup_batches.is_empty(),
                "Expected visible setup pose batches for {}",
                json_path.display()
            );

            // Binary round-trip verification for every 4.1 JSON fixture (including Crawler 4.1.17)
            let out_dir = temp.path().join(format!("json_rt_{idx}"));
            fs::create_dir_all(&out_dir)?;
            let out_skel = out_dir.join("out.skel");
            asset.data.export_binary_v41(
                out_skel.to_str().unwrap(),
                true,
                Some(SPINE_41_LATEST_VERSION),
            )?;
            let reloaded = SpineAsset::load(&out_skel, Some(&atlas_str))
                .with_context(|| format!("Failed to reload binary from {}", json_path.display()))?;
            compare_evaluated_poses(
                &json_path.display().to_string(),
                &asset,
                &reloaded,
                2e-3,
                false,
            )?;
        }
        assert!(seen_json_tags.iter().any(|t| t == "4.1.01"));
        assert!(seen_json_tags.iter().any(|t| t == "4.1.14"));
        assert!(seen_json_tags.iter().any(|t| t == "4.1.17"));

        let mut skels = Vec::new();
        collect_files_with_ext(&fixture_root, "skel", &mut skels)?;
        let mut seen_skel_tags = Vec::new();
        for skel_path in &skels {
            let (ver, raw) = detect_skeleton_version(skel_path)?;
            assert_eq!(ver, SpineVersion::V41);
            seen_skel_tags.push(raw.expect("4.1 skel should carry exact version tag"));
        }
        for expected in ["4.1.19", "4.1.21", "4.1.23", "4.1.24"] {
            assert!(
                seen_skel_tags.iter().any(|t| t == expected),
                "Missing expected 4.1.x tag {expected} in {:?}",
                seen_skel_tags
            );
        }
        Ok(())
    }

    #[test]
    fn synthetic_all_features_41_binary_and_internal_json_roundtrip() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let png_path = temp.path().join("sheet.png");
        let img = image::RgbaImage::from_pixel(32, 32, image::Rgba([220, 140, 80, 255]));
        img.save(&png_path)?;

        let atlas_path = temp.path().join("sheet.atlas");
        let atlas_text = "\
sheet.png
size:32,32
filter:Linear,Linear
pma:true
body
bounds:0,0,16,16
seq01
bounds:16,0,8,8
seq02
bounds:24,0,8,8
";
        fs::write(&atlas_path, atlas_text)?;
        let atlas_str = atlas_path.to_string_lossy().into_owned();

        // Full Spine 4.1 internal JSON exercising EVERY attachment, constraint, sequence, curve & timeline type.
        let full_doc = json!({
            "skeleton": {
                "hash": "testHash",
                "_rawHashHex": "0123456789abcdef",
                "_nonessential": true,
                "spine": "4.1.21",
                "x": -40.0,
                "y": -30.0,
                "width": 120.0,
                "height": 140.0,
                "fps": 60.0,
                "images": "./images/",
                "audio": "./audio/"
            },
            "bones": [
                { "name": "root", "color": "ff0000ff" },
                { "name": "upper", "parent": "root", "length": 40.0, "x": 10.0, "y": 5.0, "rotation": 15.0, "transform": "noScale", "color": "00ff00ff" },
                { "name": "lower", "parent": "upper", "length": 35.0, "x": 40.0, "transform": "onlyTranslation" },
                { "name": "ik_target", "parent": "root", "x": 60.0, "y": 20.0, "transform": "noRotationOrReflection" },
                { "name": "tf_bone", "parent": "root", "x": 5.0, "y": 10.0, "transform": "noScaleOrReflection" },
                { "name": "path_bone", "parent": "root", "length": 20.0 }
            ],
            "slots": [
                { "name": "clip_slot", "bone": "root", "attachment": "clip_poly" },
                { "name": "body_slot", "bone": "upper", "color": "ffeeddcc", "dark": "112233", "attachment": "body_reg", "blend": "additive" },
                { "name": "mesh_slot", "bone": "lower", "attachment": "body_mesh", "blend": "multiply" },
                { "name": "linked_slot", "bone": "lower", "attachment": "linked_mesh", "blend": "screen" },
                { "name": "seq_slot", "bone": "tf_bone", "attachment": "seq_reg" },
                { "name": "path_slot", "bone": "root", "attachment": "rail" },
                { "name": "meta_slot", "bone": "root", "attachment": "bbox" }
            ],
            "ik": [
                {
                    "name": "arm_ik",
                    "order": 0,
                    "bones": ["upper", "lower"],
                    "target": "ik_target",
                    "mix": 0.75,
                    "softness": 4.5,
                    "bendPositive": false,
                    "compress": true,
                    "stretch": true,
                    "uniform": true
                }
            ],
            "transform": [
                {
                    "name": "tf_con",
                    "order": 1,
                    "bones": ["tf_bone"],
                    "target": "ik_target",
                    "rotation": 12.0,
                    "x": 3.0,
                    "y": -4.0,
                    "scaleX": 0.2,
                    "scaleY": -0.1,
                    "shearY": 5.0,
                    "mixRotate": 0.5,
                    "mixX": 0.8,
                    "mixY": 0.4,
                    "mixScaleX": 0.6,
                    "mixScaleY": 0.3,
                    "mixShearY": 0.25,
                    "local": true,
                    "relative": true
                }
            ],
            "path": [
                {
                    "name": "rail_con",
                    "order": 2,
                    "bones": ["path_bone"],
                    "target": "path_slot",
                    "positionMode": "fixed",
                    "spacingMode": "proportional",
                    "rotateMode": "chainScale",
                    "rotation": 10.0,
                    "position": 5.0,
                    "spacing": 12.0,
                    "mixRotate": 0.7,
                    "mixX": 0.9,
                    "mixY": 0.2
                }
            ],
            "skins": [
                {
                    "name": "default",
                    "attachments": {
                        "clip_slot": {
                            "clip_poly": {
                                "type": "clipping",
                                "end": "body_slot",
                                "vertexCount": 4,
                                "vertices": [-200.0, -200.0, 200.0, -200.0, 200.0, 200.0, -200.0, 200.0],
                                "color": "ce3a3aff"
                            }
                        },
                        "body_slot": {
                            "body_reg": {
                                "path": "body",
                                "x": 2.0,
                                "y": -3.0,
                                "rotation": 15.0,
                                "scaleX": 1.2,
                                "scaleY": 0.9,
                                "width": 16.0,
                                "height": 16.0,
                                "color": "ccddffee"
                            }
                        },
                        "mesh_slot": {
                            "body_mesh": {
                                "type": "mesh",
                                "path": "body",
                                "uvs": [0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0],
                                "triangles": [0, 1, 2, 0, 2, 3],
                                "vertices": [
                                    1, 1, -8.0, 8.0, 1.0,
                                    2, 1, 8.0, 8.0, 0.5, 2, -2.0, 8.0, 0.5,
                                    1, 2, 8.0, -8.0, 1.0,
                                    1, 1, -8.0, -8.0, 1.0
                                ],
                                "hull": 4,
                                "edges": [0, 2, 2, 4, 4, 6, 6, 0],
                                "width": 16.0,
                                "height": 16.0,
                                "color": "aabbccff"
                            },
                            "linked_mesh_same_slot": {
                                "type": "linkedmesh",
                                "path": "body",
                                "skin": "default",
                                "parent": "body_mesh",
                                "timelines": true,
                                "width": 16.0,
                                "height": 16.0
                            }
                        },
                        "linked_slot": {
                            "linked_mesh": {
                                "path": "body",
                                "width": 16.0,
                                "height": 16.0
                            }
                        },
                        "seq_slot": {
                            "seq_reg": {
                                "path": "seq",
                                "width": 8.0,
                                "height": 8.0,
                                "sequence": { "count": 2, "start": 1, "digits": 2, "setupIndex": 0 }
                            }
                        },
                        "path_slot": {
                            "rail": {
                                "type": "path",
                                "closed": false,
                                "constantSpeed": true,
                                "lengths": [50.0, 100.0],
                                "vertexCount": 6,
                                "vertices": [0.0, 0.0, 0.0, 0.0, 20.0, 0.0, 30.0, 20.0, 50.0, 20.0, 70.0, 20.0],
                                "color": "ff7f00ff"
                            }
                        },
                        "meta_slot": {
                            "bbox": {
                                "type": "boundingbox",
                                "vertexCount": 3,
                                "vertices": [0.0, 0.0, 10.0, 0.0, 5.0, 10.0],
                                "color": "60f000ff"
                            },
                            "pt": {
                                "type": "point",
                                "x": 12.0,
                                "y": -6.0,
                                "rotation": 45.0,
                                "color": "f1f100ff"
                            }
                        }
                    }
                },
                {
                    "name": "alt",
                    "bones": ["tf_bone"],
                    "ik": ["arm_ik"],
                    "transform": ["tf_con"],
                    "path": ["rail_con"],
                    "attachments": {}
                }
            ],
            "events": {
                "step": {
                    "int": 7,
                    "float": 1.25,
                    "string": "footstep",
                    "audio": "step.wav",
                    "volume": 0.8,
                    "balance": -0.2
                }
            },
            "animations": {
                "full": {
                    "slots": {
                        "body_slot": {
                            "attachment": [
                                { "time": 0.0, "name": "body_reg" },
                                { "time": 0.5, "name": null },
                                { "time": 0.8, "name": "body_reg" }
                            ],
                            "rgba2": [
                                { "time": 0.0, "light": "ffffffff", "dark": "000000", "curve": [0.1, 1.0, 0.4, 0.5, 0.1, 1.0, 0.4, 0.5, 0.1, 1.0, 0.4, 0.5, 0.1, 1.0, 0.4, 0.5, 0.1, 0.0, 0.4, 0.5, 0.1, 0.0, 0.4, 0.5, 0.1, 0.0, 0.4, 0.5] },
                                { "time": 1.0, "light": "8090a0ff", "dark": "405060" }
                            ]
                        },
                        "mesh_slot": {
                            "rgba": [
                                { "time": 0.0, "color": "ffffffff", "curve": "stepped" },
                                { "time": 1.0, "color": "80ffffff" }
                            ]
                        },
                        "linked_slot": {
                            "rgb": [
                                { "time": 0.0, "color": "ffffff" },
                                { "time": 1.0, "color": "ff8040" }
                            ],
                            "alpha": [
                                { "time": 0.0, "value": 1.0, "curve": [0.2, 0.9, 0.8, 0.3] },
                                { "time": 1.0, "value": 0.25 }
                            ]
                        },
                        "seq_slot": {
                            "rgb2": [
                                { "time": 0.0, "light": "ffffff", "dark": "102030" },
                                { "time": 1.0, "light": "80a0c0", "dark": "302010" }
                            ]
                        }
                    },
                    "bones": {
                        "upper": {
                            "rotate": [
                                { "time": 0.0, "value": 0.0, "curve": [0.25, 10.0, 0.75, 35.0] },
                                { "time": 1.0, "value": 45.0 }
                            ],
                            "translate": [
                                { "time": 0.0, "x": 0.0, "y": 0.0, "curve": [0.2, 5.0, 0.7, 15.0, 0.3, -2.0, 0.8, -8.0] },
                                { "time": 1.0, "x": 20.0, "y": -10.0 }
                            ],
                            "scale": [
                                { "time": 0.0, "x": 1.0, "y": 1.0 },
                                { "time": 1.0, "x": 1.25, "y": 0.85 }
                            ],
                            "shear": [
                                { "time": 0.0, "x": 0.0, "y": 0.0 },
                                { "time": 1.0, "x": 4.0, "y": -3.0 }
                            ]
                        },
                        "lower": {
                            "translatex": [
                                { "time": 0.0, "value": 0.0, "curve": [0.2, 2.0, 0.8, 6.0] },
                                { "time": 1.0, "value": 8.0 }
                            ],
                            "translatey": [
                                { "time": 0.0, "value": 0.0 },
                                { "time": 1.0, "value": -5.0 }
                            ],
                            "scalex": [
                                { "time": 0.0, "value": 1.0 },
                                { "time": 1.0, "value": 1.15 }
                            ],
                            "scaley": [
                                { "time": 0.0, "value": 1.0, "curve": "stepped" },
                                { "time": 1.0, "value": 0.9 }
                            ],
                            "shearx": [
                                { "time": 0.0, "value": 0.0 },
                                { "time": 1.0, "value": 2.5 }
                            ],
                            "sheary": [
                                { "time": 0.0, "value": 0.0 },
                                { "time": 1.0, "value": -2.5 }
                            ]
                        }
                    },
                    "ik": {
                        "arm_ik": [
                            { "time": 0.0, "mix": 0.5, "softness": 2.0, "bendPositive": true, "compress": false, "stretch": true, "curve": [0.2, 0.6, 0.8, 0.9, 0.2, 3.0, 0.8, 5.0] },
                            { "time": 1.0, "mix": 1.0, "softness": 6.0, "bendPositive": false, "compress": true, "stretch": false }
                        ]
                    },
                    "transform": {
                        "tf_con": [
                            { "time": 0.0, "mixRotate": 0.2, "mixX": 0.3, "mixY": 0.4, "mixScaleX": 0.5, "mixScaleY": 0.6, "mixShearY": 0.7 },
                            { "time": 1.0, "mixRotate": 0.9, "mixX": 0.8, "mixY": 0.7, "mixScaleX": 0.6, "mixScaleY": 0.5, "mixShearY": 0.4 }
                        ]
                    },
                    "path": {
                        "rail_con": {
                            "position": [
                                { "time": 0.0, "value": 0.0, "curve": [0.25, 10.0, 0.75, 40.0] },
                                { "time": 1.0, "value": 50.0 }
                            ],
                            "spacing": [
                                { "time": 0.0, "value": 10.0 },
                                { "time": 1.0, "value": 20.0 }
                            ],
                            "mix": [
                                { "time": 0.0, "mixRotate": 0.2, "mixX": 0.9, "mixY": 0.1 },
                                { "time": 1.0, "mixRotate": 0.8, "mixX": 0.3, "mixY": 0.95 }
                            ]
                        }
                    },
                    "attachments": {
                        "default": {
                            "mesh_slot": {
                                "body_mesh": {
                                    "deform": [
                                        { "time": 0.0, "offset": 2, "vertices": [1.0, -1.0, 2.0, 0.5], "curve": [0.25, 0.2, 0.75, 0.8] },
                                        { "time": 1.0, "offset": 2, "vertices": [4.0, -3.0, 5.0, 2.0] }
                                    ]
                                }
                            },
                            "seq_slot": {
                                "seq_reg": {
                                    "sequence": [
                                        { "time": 0.0, "mode": "loop", "index": 0, "delay": 0.15 },
                                        { "time": 0.6, "mode": "pingpongReverse", "index": 1, "delay": 0.2 }
                                    ]
                                }
                            }
                        }
                    },
                    "drawOrder": [
                        { "time": 0.25, "offsets": [{ "slot": "seq_slot", "offset": -2 }] },
                        { "time": 0.75, "offsets": [{ "slot": "body_slot", "offset": 2 }] }
                    ],
                    "events": [
                        { "time": 0.5, "name": "step", "int": 9, "float": 2.5, "string": "boom", "volume": 0.6, "balance": 0.3 }
                    ]
                }
            }
        });

        let asset1 = SpineAsset::load_internal_json_v41(
            &atlas_str,
            &full_doc,
            Some("4.1.21".to_owned()),
        )?;

        // Export binary with nonessential=true AND nonessential=false
        let bin_noness = temp.path().join("all_features_noness.skel");
        let bin_ess = temp.path().join("all_features_ess.skel");
        asset1.data.export_binary_v41(
            bin_noness.to_str().unwrap(),
            true,
            Some(SPINE_41_LATEST_VERSION),
        )?;
        asset1.data.export_binary_v41(
            bin_ess.to_str().unwrap(),
            false,
            Some(SPINE_41_LATEST_VERSION),
        )?;

        let hdr_noness = parse_skel_41_header(&fs::read(&bin_noness)?)?;
        assert_eq!(hdr_noness.version, SPINE_41_LATEST_VERSION);
        assert_eq!(hdr_noness.hash, [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]);
        assert!(hdr_noness.nonessential);
        assert_eq!(hdr_noness.fps, Some(60.0));
        assert_eq!(hdr_noness.images_path.as_deref(), Some("./images/"));
        assert_eq!(hdr_noness.audio_path.as_deref(), Some("./audio/"));

        let hdr_ess = parse_skel_41_header(&fs::read(&bin_ess)?)?;
        assert_eq!(hdr_ess.version, SPINE_41_LATEST_VERSION);
        assert_eq!(hdr_ess.hash, hdr_noness.hash);
        assert!(!hdr_ess.nonessential);

        let reloaded_noness = SpineAsset::load(&bin_noness, Some(&atlas_str))?;
        let reloaded_ess = SpineAsset::load(&bin_ess, Some(&atlas_str))?;
        compare_evaluated_poses("synthetic-noness", &asset1, &reloaded_noness, 1e-3, true)?;
        compare_evaluated_poses("synthetic-ess", &asset1, &reloaded_ess, 1e-3, true)?;

        // Verify PathConstraintMixTimeline distinct mixX vs mixY survived binary roundtrip (catches Y=2 bug!).
        let rebuilt_doc = reloaded_noness.data.to_internal_json_v41()?;
        let path_mix = rebuilt_doc["animations"]["full"]["path"]["rail_con"]["mix"]
            .as_array()
            .expect("path mix timeline should survive binary roundtrip");
        assert_eq!(path_mix.len(), 2);
        assert!((path_mix[0]["mixX"].as_f64().unwrap() - 0.9).abs() < 1e-4);
        assert!((path_mix[0]["mixY"].as_f64().unwrap() - 0.1).abs() < 1e-4);
        assert!((path_mix[1]["mixX"].as_f64().unwrap() - 0.3).abs() < 1e-4);
        assert!((path_mix[1]["mixY"].as_f64().unwrap() - 0.95).abs() < 1e-4);

        // Verify exact bezier handles survived binary roundtrip!
        let rot_curve = rebuilt_doc["animations"]["full"]["bones"]["upper"]["rotate"][0]["curve"]
            .as_array()
            .expect("rotate bezier curve should survive binary roundtrip");
        assert_eq!(rot_curve.len(), 4);
        assert!((rot_curve[0].as_f64().unwrap() - 0.25).abs() < 1e-4);
        assert!((rot_curve[1].as_f64().unwrap() - 10.0).abs() < 1e-4);
        assert!((rot_curve[2].as_f64().unwrap() - 0.75).abs() < 1e-4);
        assert!((rot_curve[3].as_f64().unwrap() - 35.0).abs() < 1e-4);

        // Verify sequence timeline & drawOrder survived binary roundtrip!
        let seq_tl = rebuilt_doc["animations"]["full"]["attachments"]["default"]["seq_slot"]
            ["seq_reg"]["sequence"]
            .as_array()
            .expect("sequence timeline should survive binary roundtrip");
        assert_eq!(seq_tl.len(), 2);
        assert_eq!(seq_tl[0]["mode"].as_str(), Some("loop"));
        assert_eq!(seq_tl[1]["mode"].as_str(), Some("pingpongReverse"));
        let draw_order = rebuilt_doc["animations"]["full"]["drawOrder"]
            .as_array()
            .expect("drawOrder timeline should survive binary roundtrip");
        assert_eq!(draw_order.len(), 2);
        assert_eq!(draw_order[0]["offsets"][0]["offset"].as_i64(), Some(-2));
        assert_eq!(draw_order[1]["offsets"][0]["offset"].as_i64(), Some(2));

        // Verify nonessential mesh width/height/edges/hull & bone colors survived!
        assert_eq!(rebuilt_doc["bones"][0]["color"].as_str(), Some("ff0000ff"));
        let mesh_obj = &rebuilt_doc["skins"][0]["attachments"]["mesh_slot"]["body_mesh"];
        assert_eq!(mesh_obj["hull"].as_i64(), Some(4));
        assert_eq!(mesh_obj["edges"].as_array().map(Vec::len), Some(8));

        Ok(())
    }

    #[test]
    fn export_v41_collection_to_v38_binary_has_valid_curves_and_mesh_edges() -> Result<()> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("4.1.x export data test")
            .join("Collection");
        let skel_path = dir.join("skeleton.skel");
        let atlas_path = dir.join("skeleton.atlas");
        if !skel_path.is_file() || !atlas_path.is_file() {
            return Ok(());
        }

        let temp = tempfile::tempdir()?;
        let atlas_str = atlas_path.to_str().unwrap();

        let asset41 = SpineAsset::load(&skel_path, Some(atlas_str))?;
        let doc41 = asset41.data.to_internal_json_v41()?;
        let doc38 = crate::codec_v41::convert_41_to_38(&doc41);

        // Verify all converted 3.8 curves have cx1/cx2 strictly within [0.0, 1.0]
        if let Some(anims) = doc38.get("animations").and_then(serde_json::Value::as_object) {
            fn check_curves(v: &serde_json::Value) {
                match v {
                    serde_json::Value::Object(map) => {
                        if let Some(arr) = map.get("curve").and_then(serde_json::Value::as_array) {
                            if arr.len() >= 4 {
                                let c1 = arr[0].as_f64().unwrap();
                                let c2 = arr[1].as_f64().unwrap();
                                let c3 = arr[2].as_f64().unwrap();
                                let c4 = arr[3].as_f64().unwrap();
                                assert!(
                                    (0.0..=1.0).contains(&c1) && (0.0..=1.0).contains(&c3),
                                    "Invalid 3.8 curve X handles: [{c1}, {c2}, {c3}, {c4}]"
                                );
                                assert!(c2.is_finite() && c4.is_finite());
                            }
                        }
                        for child in map.values() {
                            check_curves(child);
                        }
                    }
                    serde_json::Value::Array(items) => {
                        for item in items {
                            check_curves(item);
                        }
                    }
                    _ => {}
                }
            }
            check_curves(&serde_json::Value::Object(anims.clone()));
        }

        let json38_path = temp.path().join("skeleton38.json");
        fs::write(&json38_path, serde_json::to_vec(&doc38)?)?;
        let loaded_from_json = SpineAsset::load(&json38_path, Some(atlas_str))?;

        let bin38_path = temp.path().join("skeleton38.skel");
        loaded_from_json
            .data
            .export_binary_with_options(bin38_path.to_str().unwrap(), true)?;

        // Reload exported 3.8.75 binary via official spine-cpp 3.8 SkeletonBinary
        let reloaded_bin = SpineAsset::load(&bin38_path, Some(atlas_str))?;
        assert_eq!(reloaded_bin.data.bone_count(), asset41.data.bone_count());
        assert_eq!(reloaded_bin.skel.slot_count(), asset41.skel.slot_count());
        assert_eq!(reloaded_bin.data.skin_count(), asset41.data.skin_count());
        assert_eq!(
            reloaded_bin.data.animations().len(),
            asset41.data.animations().len()
        );

        // Export reloaded 3.8 binary back to 3.8 JSON and verify meshes have real sizes & edges
        let roundtrip_json_path = temp.path().join("roundtrip38.json");
        reloaded_bin
            .data
            .export_json(roundtrip_json_path.to_str().unwrap())?;
        let rt_doc: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&roundtrip_json_path)?)?;
        let mut meshes_checked = 0usize;
        let mut meshes_with_edges = 0usize;
        let mut meshes_non_32 = 0usize;
        if let Some(skins) = rt_doc.get("skins").and_then(serde_json::Value::as_array) {
            for skin in skins {
                if let Some(atts) = skin.get("attachments").and_then(serde_json::Value::as_object) {
                    for slot_atts in atts.values() {
                        if let Some(slot_map) = slot_atts.as_object() {
                            for att in slot_map.values() {
                                if att.get("type").and_then(serde_json::Value::as_str) == Some("mesh") {
                                    meshes_checked += 1;
                                    if att.get("edges").and_then(serde_json::Value::as_array).is_some_and(|e| !e.is_empty()) {
                                        meshes_with_edges += 1;
                                    }
                                    let w = att.get("width").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
                                    let h = att.get("height").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
                                    assert!(w > 0.0 && h > 0.0);
                                    if (w - 32.0).abs() > 0.5 || (h - 32.0).abs() > 0.5 {
                                        meshes_non_32 += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(meshes_checked > 0, "expected meshes in Collection");
        assert_eq!(meshes_with_edges, meshes_checked, "all meshes should have valid hull edges");
        assert!(meshes_non_32 > 0, "meshes should use real atlas region dimensions instead of 32x32");
        Ok(())
    }
}
