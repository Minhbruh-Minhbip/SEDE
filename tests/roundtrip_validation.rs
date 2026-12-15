//! End-to-end Round-trip Validation Integration Tests (`Import -> Edit -> Export -> Import`).
//!
//! Runs self-contained fixtures for Spine `3.8.75`, `4.1.24`, and `4.3.26` (both JSON
//! and binary `.skel`, plus cross-version export/re-import and version-specific feature
//! preservation), so every test executes deterministically in CI without external files.

use serde_json::json;
use spine_toolkit::codec_v43::{self, SpineVersion};
use spine_toolkit::document::{BonePropertiesEdit, BoneTransformEdit, SlotEdit};
use spine_toolkit::loader::SpineAsset;
use spine_toolkit::validation::{validate_round_trip, write_test_png, ValidationTolerance};
use std::fs;
use std::path::Path;

fn write_v38_atlas(dir: &Path, stem: &str) -> std::path::PathBuf {
    let png = dir.join(format!("{stem}.png"));
    write_test_png(&png, 64, 64).expect("write v38 png");
    let atlas = dir.join(format!("{stem}.atlas"));
    let text = format!(
        "\n{stem}.png\nsize: 64,64\nformat: RGBA8888\nfilter: Linear,Linear\nrepeat: none\nbody\n  rotate: false\n  xy: 2, 2\n  size: 28, 28\n  orig: 28, 28\n  offset: 0, 0\n  index: -1\narm\n  rotate: false\n  xy: 32, 2\n  size: 28, 16\n  orig: 28, 16\n  offset: 0, 0\n  index: -1\n"
    );
    fs::write(&atlas, text).expect("write v38 atlas");
    atlas
}

fn write_v4_atlas(dir: &Path, stem: &str) -> std::path::PathBuf {
    let png = dir.join(format!("{stem}.png"));
    write_test_png(&png, 64, 64).expect("write v4 png");
    let atlas = dir.join(format!("{stem}.atlas"));
    let text = format!(
        "{stem}.png\nsize:64,64\nfilter:Linear,Linear\nbody\n  bounds:2,2,28,28\narm\n  bounds:32,2,28,16\n"
    );
    fs::write(&atlas, text).expect("write v4 atlas");
    atlas
}

fn sample_v38_json() -> serde_json::Value {
    json!({
        "skeleton": { "hash": "rt38hash", "spine": "3.8.75", "x": -14, "y": -14, "width": 60, "height": 40, "fps": 30 },
        "bones": [
            { "name": "root" },
            { "name": "torso", "parent": "root", "length": 30, "x": 0, "y": 10 },
            { "name": "arm", "parent": "torso", "length": 24, "x": 12, "y": 6, "rotation": 10 },
            { "name": "ik_target", "parent": "root", "x": 40, "y": 18 }
        ],
        "slots": [
            { "name": "body_slot", "bone": "torso", "attachment": "body" },
            { "name": "arm_slot", "bone": "arm", "attachment": "arm" }
        ],
        "ik": [
            { "name": "arm_ik", "order": 0, "bones": ["arm"], "target": "ik_target", "mix": 0.75 }
        ],
        "skins": [
            {
                "name": "default",
                "attachments": {
                    "body_slot": { "body": { "width": 28, "height": 28 } },
                    "arm_slot": { "arm": { "x": 4, "y": 2, "width": 28, "height": 16 } }
                }
            }
        ],
        "events": {
            "hit": { "int": 7, "float": 1.5, "string": "boom" }
        },
        "animations": {
            "walk": {
                "bones": {
                    "arm": {
                        "rotate": [
                            { "time": 0.0, "angle": 0.0 },
                            { "time": 0.5, "angle": 45.0 }
                        ],
                        "translate": [
                            { "time": 0.0, "x": 0.0, "y": 0.0 },
                            { "time": 0.5, "x": 5.0, "y": -3.0 }
                        ]
                    }
                },
                "slots": {
                    "arm_slot": {
                        "attachment": [
                            { "time": 0.0, "name": "arm" },
                            { "time": 0.25, "name": null }
                        ]
                    }
                },
                "events": [
                    { "time": 0.2, "name": "hit" }
                ]
            }
        }
    })
}

fn sample_v43_json() -> serde_json::Value {
    json!({
        "skeleton": { "hash": "rt43hash", "spine": "4.3.26", "x": -14, "y": -14, "width": 60, "height": 40, "fps": 30 },
        "bones": [
            { "name": "root" },
            { "name": "torso", "parent": "root", "length": 30, "x": 0, "y": 10 },
            { "name": "arm", "parent": "torso", "length": 24, "x": 12, "y": 6, "rotation": 10, "inherit": "noScale" },
            { "name": "ik_target", "parent": "root", "x": 40, "y": 18 }
        ],
        "slots": [
            { "name": "body_slot", "bone": "torso", "attachment": "body" },
            { "name": "arm_slot", "bone": "arm", "attachment": "arm" }
        ],
        "constraints": [
            { "type": "ik", "name": "arm_ik", "order": 0, "bones": ["arm"], "target": "ik_target", "mix": 0.75 },
            { "type": "physics", "name": "cape_phys", "order": 1, "bone": "arm", "inertia": 1.25, "strength": 85.0, "damping": 0.8 }
        ],
        "skins": [
            {
                "name": "default",
                "attachments": {
                    "body_slot": { "body": { "width": 28, "height": 28 } },
                    "arm_slot": { "arm": { "x": 4, "y": 2, "width": 28, "height": 16 } }
                }
            }
        ],
        "events": {
            "hit": { "int": 7, "float": 1.5, "string": "boom" }
        },
        "animations": {
            "walk": {
                "bones": {
                    "arm": {
                        "rotate": [
                            { "time": 0.0, "value": 0.0 },
                            { "time": 0.5, "value": 45.0 }
                        ],
                        "translatex": [
                            { "time": 0.0, "value": 0.0 },
                            { "time": 0.5, "value": 5.0 }
                        ],
                        "translatey": [
                            { "time": 0.0, "value": 0.0 },
                            { "time": 0.5, "value": -3.0 }
                        ]
                    }
                },
                "slots": {
                    "arm_slot": {
                        "attachment": [
                            { "time": 0.0, "name": "arm" },
                            { "time": 0.25 }
                        ]
                    }
                },
                "events": [
                    { "time": 0.2, "name": "hit" }
                ]
            }
        }
    })
}

fn apply_standard_edits(doc: &mut spine_toolkit::document::SpineDocument) -> Result<(), String> {
    doc.set_bone_transform(
        "arm",
        BoneTransformEdit {
            x: 18.5,
            y: 9.25,
            rotation: 27.5,
            scale_x: 1.15,
            scale_y: 0.9,
        },
    )?;
    doc.set_bone_properties(BonePropertiesEdit {
        bone_name: "arm",
        inherit_mode: Some("noRotationOrReflection"),
        ..Default::default()
    })?;
    doc.set_slot_properties(SlotEdit {
        slot_name: "arm_slot",
        color: Some([0.8, 0.4, 0.2, 1.0]),
        blend: Some("additive"),
        ..Default::default()
    })?;
    doc.reorder_draw_order(&["arm_slot".to_owned(), "body_slot".to_owned()])?;
    doc.set_slot_attachment_keyframe("walk", "arm_slot", 0.4, Some("arm"))?;
    doc.set_constraint_property("ik", "arm_ik", "mix", json!(0.5))?;
    doc.validate_structure().map_err(|errs| errs.join("; "))
}

#[test]
fn round_trip_v38_json_and_binary_preserve_structure_and_edits() {
    let dir = tempfile::tempdir().expect("tempdir");
    let atlas = write_v38_atlas(dir.path(), "hero38");
    let json_path = dir.path().join("hero38.json");
    fs::write(
        &json_path,
        serde_json::to_vec_pretty(&sample_v38_json()).unwrap(),
    )
    .unwrap();

    let tol = ValidationTolerance::default();

    // 1. Spine 3.8 JSON -> Edit -> Export JSON -> Re-import
    let json_rt = validate_round_trip(
        &json_path,
        &atlas,
        "json",
        Some("3.8.75"),
        apply_standard_edits,
        &tol,
    )
    .expect("v38 JSON round-trip");
    json_rt.report.assert_passed();
    assert_eq!(json_rt.actual_doc.version(), SpineVersion::V38);
    assert_eq!(json_rt.actual_doc.slots()[0].name, "arm_slot");
    assert_eq!(
        json_rt.actual_doc.bones()[2].inherit_mode,
        "noRotationOrReflection"
    );

    // 2. Spine 3.8 JSON -> Edit -> Export Binary (.skel) -> Re-import
    let bin_rt = validate_round_trip(
        &json_path,
        &atlas,
        "binary",
        Some("3.8.75"),
        apply_standard_edits,
        &tol,
    )
    .expect("v38 binary round-trip");
    bin_rt.report.assert_passed();
    assert_eq!(bin_rt.actual_doc.version(), SpineVersion::V38);
    assert_eq!(bin_rt.actual_doc.slots()[0].blend, "additive");
    assert!((bin_rt.actual_doc.bones()[2].rotation - 27.5).abs() < 1e-2);
}

#[test]
fn round_trip_v43_json_and_binary_preserve_physics_and_inherit() {
    let dir = tempfile::tempdir().expect("tempdir");
    let atlas = write_v4_atlas(dir.path(), "hero43");
    let skel_path = dir.path().join("hero43.skel");
    let skel_bytes = codec_v43::write_json_to_skel_43(&sample_v43_json(), true)
        .expect("encode synthetic v43 skel");
    fs::write(&skel_path, skel_bytes).unwrap();

    let tol = ValidationTolerance::default();

    // 1. Spine 4.3 .skel -> Edit -> Export .skel -> Re-import
    let bin_rt = validate_round_trip(
        &skel_path,
        &atlas,
        "binary",
        Some("4.3.26"),
        apply_standard_edits,
        &tol,
    )
    .expect("v43 binary round-trip");
    bin_rt.report.assert_passed();
    assert_eq!(bin_rt.actual_doc.version(), SpineVersion::V43);
    // Verify 4.3-specific physics constraint survived Import -> Edit -> Export -> Import intact!
    let phys = bin_rt
        .actual_doc
        .constraints()
        .into_iter()
        .find(|c| c.kind == "physics" && c.name == "cape_phys")
        .expect("4.3 physics constraint preserved");
    assert_eq!(phys.bones, vec!["arm"]);
    assert!(
        (phys
            .fields
            .get("inertia")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0)
            - 1.25)
            .abs()
            < 1e-2
    );

    // 2. Spine 4.3 .skel -> Edit -> Export JSON -> Re-import
    let json_rt = validate_round_trip(
        &skel_path,
        &atlas,
        "json",
        Some("4.3.26"),
        apply_standard_edits,
        &tol,
    )
    .expect("v43 JSON round-trip");
    json_rt.report.assert_passed();
    assert_eq!(json_rt.actual_doc.slots()[0].name, "arm_slot");

    // 3. Cross-version: Spine 4.3 -> Edit -> Export 3.8.75 Binary -> Re-import
    let cross_tol = ValidationTolerance {
        require_same_version: false,
        ..ValidationTolerance::default()
    };
    let cross_rt = validate_round_trip(
        &skel_path,
        &atlas,
        "binary",
        Some("3.8.75"),
        apply_standard_edits,
        &cross_tol,
    )
    .expect("4.3 -> 3.8 cross-version round-trip");
    cross_rt.report.assert_passed();
    assert_eq!(cross_rt.actual_doc.version(), SpineVersion::V38);
    assert_eq!(cross_rt.actual_doc.slots()[0].name, "arm_slot");
    assert!((cross_rt.actual_doc.bones()[2].x - 18.5).abs() < 1e-2);
}

#[test]
fn round_trip_v41_binary_preserves_structure_and_edits() {
    let dir = tempfile::tempdir().expect("tempdir");
    let atlas = write_v4_atlas(dir.path(), "hero41");
    let atlas_str = atlas.to_string_lossy().into_owned();

    // Synthesize a real native Spine 4.1.24 .skel file via the embedded spine-4.1-godot runtime
    let v41_doc = spine_toolkit::codec_v41::convert_38_to_41(&sample_v38_json(), "4.1.24");
    let skel_path = dir.path().join("hero41.skel");
    let skel_str = skel_path.to_string_lossy().into_owned();
    let v41_asset = SpineAsset::load(
        &{
            let tmp_json = dir.path().join("hero41_src.json");
            fs::write(&tmp_json, serde_json::to_vec(&v41_doc).unwrap()).unwrap();
            tmp_json
        },
        Some(&atlas_str),
    )
    .expect("load synthetic v41 json via spine-4.1 runtime");
    v41_asset
        .data
        .export_binary_v41(&skel_str, true, Some("4.1.24"))
        .expect("export synthetic v41 .skel");

    let tol = ValidationTolerance::default();
    let rt = validate_round_trip(
        &skel_path,
        &atlas,
        "binary",
        Some("4.1.24"),
        apply_standard_edits,
        &tol,
    )
    .expect("v41 binary round-trip");
    rt.report.assert_passed();
    assert_eq!(rt.actual_doc.version(), SpineVersion::V41);
    assert_eq!(rt.actual_doc.slots()[0].name, "arm_slot");
    assert_eq!(rt.actual_doc.slots()[0].blend, "additive");
    assert!((rt.actual_doc.bones()[2].rotation - 27.5).abs() < 1e-2);
}

#[test]
fn round_trip_checked_in_43_example_fixture() {
    let ex = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("spine-4.3-godot")
        .join("example-v4")
        .join("assets")
        .join("coin")
        .join("export");
    let skel = ex.join("coin-pro.skel");
    let atlas = ex.join("coin.atlas");
    if !skel.is_file() || !atlas.is_file() {
        return;
    }

    let tol = ValidationTolerance::default();
    let rt = validate_round_trip(
        &skel,
        &atlas,
        "binary",
        Some("4.3.26"),
        |doc| {
            let bones = doc.bones();
            if let Some(target) = bones.get(1).or_else(|| bones.first()) {
                let name = target.name.clone();
                doc.set_bone_number(&name, "rotation", (target.rotation as f32) + 12.5)?;
            }
            Ok(())
        },
        &tol,
    )
    .expect("coin-pro.skel round-trip");
    rt.report.assert_passed();
}

#[test]
fn fast_import_header_detection_hint_import_and_binary_texture_read() {
    let dir = tempfile::tempdir().expect("tempdir");
    let atlas = write_v4_atlas(dir.path(), "fast43");
    let json_path = dir.path().join("fast43.json");
    fs::write(&json_path, serde_json::to_vec(&sample_v43_json()).unwrap()).unwrap();

    // 1. Header-only version detection works on JSON and .skel without full parse
    let (ver, raw) = codec_v43::detect_skeleton_version(&json_path).expect("detect json version");
    assert_eq!(ver, SpineVersion::V43);
    assert_eq!(raw.as_deref(), Some("4.3.26"));

    // 2. Folder inspection + hinted import skip redundant scan & populate session cleanly
    let folder = dir.path().to_string_lossy().into_owned();
    let inspect = spine_toolkit::app_backend::inspect_import_folder(folder.clone());
    assert!(inspect.can_import);
    assert!(inspect.version_match);

    let state = std::sync::Mutex::new(spine_toolkit::app_backend::GuiSession::default());
    let imported = spine_toolkit::app_backend::import_folder_assets_with_hint(
        folder,
        Some(json_path.to_string_lossy().into_owned()),
        Some(atlas.to_string_lossy().into_owned()),
        Some(1),
        &state,
    )
    .expect("hinted folder import");
    let imported_json = serde_json::to_value(&imported).expect("serialize FolderImportResult");
    assert_eq!(imported_json["png_count"], 1);

    // 3. Raw binary texture fetch returns exact PNG header bytes (no Base64 overhead)
    let raw_png = spine_toolkit::app_backend::read_preview_texture_bytes(0, &state)
        .expect("read binary texture page 0");
    assert!(raw_png.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
}

#[test]
fn fast_undo_redo_cached_asset_and_slot_patch_preserve_pose_and_data() {
    let dir = tempfile::tempdir().expect("tempdir");
    let atlas = write_v4_atlas(dir.path(), "undo43");
    let json_path = dir.path().join("undo43.json");
    fs::write(&json_path, serde_json::to_vec(&sample_v43_json()).unwrap()).unwrap();

    let input = json_path.to_string_lossy().into_owned();
    let atlas_s = atlas.to_string_lossy().into_owned();
    let state = std::sync::Mutex::new(spine_toolkit::app_backend::GuiSession::default());
    let _ = spine_toolkit::app_backend::inspect_spine(input.clone(), Some(atlas_s.clone()), &state)
        .expect("inspect");

    // 1. Bone edit pushes live SpineAsset onto undo_stack
    let _ = spine_toolkit::app_backend::apply_bone_edit(
        input.clone(),
        Some(atlas_s.clone()),
        "arm".to_owned(),
        "rotation".to_owned(),
        77.5,
        &state,
    )
    .expect("bone edit");

    // 2. Fast in-place slot attachment toggle pushes slot-only history entry
    let cleared = spine_toolkit::app_backend::toggle_slot_attachment_fast(
        input.clone(),
        Some(atlas_s.clone()),
        "arm_slot".to_owned(),
        [1.0, 1.0, 1.0, 1.0],
        None,
        vec![],
        None,
        None,
        &state,
    )
    .expect("clear arm_slot attachment");
    assert_eq!(cleared.attachment, None);
    assert!(!cleared.batches.iter().any(|b| b.slot_name == "arm_slot"));

    // 3. Undo #1 (fast in-place slot patch) restores arm_slot attachment & batches
    let u1 = spine_toolkit::app_backend::undo_spine_fast(
        input.clone(),
        Some(atlas_s.clone()),
        None,
        None,
        &state,
    )
    .expect("undo slot toggle");
    assert!(u1.batches.iter().any(|b| b.slot_name == "arm_slot"));
    assert!((u1.bones[2].rotation - 77.5).abs() < 1e-2);

    // 4. Undo #2 (O(1) cached live SpineAsset swap) restores original rotation=10 in animate pose
    let u2 = spine_toolkit::app_backend::undo_spine_fast(
        input.clone(),
        Some(atlas_s.clone()),
        Some("walk".to_owned()),
        Some(0.25),
        &state,
    )
    .expect("undo bone edit in animate mode");
    assert!(!u2.batches.is_empty());
    let doc_after_u2 = state.lock().unwrap().active_document().unwrap();
    assert!((doc_after_u2.bones()[2].rotation - 10.0).abs() < 1e-2);

    // 5. Redo #1 & Redo #2 restore rotation=77.5 and cleared arm_slot
    let r1 = spine_toolkit::app_backend::redo_spine_fast(
        input.clone(),
        Some(atlas_s.clone()),
        None,
        None,
        &state,
    )
    .expect("redo bone edit");
    assert!((r1.bones[2].rotation - 77.5).abs() < 1e-2);

    let r2 = spine_toolkit::app_backend::redo_spine_fast(input, Some(atlas_s), None, None, &state)
        .expect("redo slot clear");
    assert!(!r2.batches.iter().any(|b| b.slot_name == "arm_slot"));
}
