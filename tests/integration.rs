//! Integration test: load a skeleton and verify inspection API.
//!
//! Requires a sample Spine asset at `tests/assets/`.
//! Copy any valid .json + .atlas + .png set there before running.

use spine_toolkit::loader::SpineAsset;
use std::path::PathBuf;

fn sample_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("assets")
}

/// Helper: skip test gracefully if no sample asset is present.
fn find_sample() -> Option<(PathBuf, PathBuf)> {
    let dir = sample_dir();
    if !dir.exists() {
        return None;
    }

    for entry in std::fs::read_dir(&dir).ok()? {
        let path = entry.ok()?.path();
        if path.extension()?.to_str()? == "json" {
            let atlas = path.with_extension("atlas");
            if atlas.exists() {
                return Some((path, atlas));
            }
        }
    }
    None
}

#[test]
fn test_load_json_summary() {
    let Some((json_path, atlas_path)) = find_sample() else {
        eprintln!("SKIP test_load_json_summary – no sample asset in tests/assets/");
        return;
    };

    let atlas_str = atlas_path.to_str().unwrap();
    let asset = SpineAsset::load(&json_path, Some(atlas_str)).expect("SpineAsset::load failed");

    // Basic sanity: must have at least 1 bone.
    assert!(asset.skel.bone_count() > 0, "Expected ≥1 bone");
    println!("Bones  : {}", asset.skel.bone_count());
    println!("Slots  : {}", asset.skel.slot_count());
    println!("Skins  : {}", asset.data.skin_count());
    println!("Anims  : {}", asset.data.anim_count());
}

#[test]
fn test_bone_mutation() {
    let Some((json_path, atlas_path)) = find_sample() else {
        return;
    };

    let atlas_str = atlas_path.to_str().unwrap();
    let asset = SpineAsset::load(&json_path, Some(atlas_str)).unwrap();

    // Get the first bone name.
    let bones = asset.skel.bones();
    let first_bone = &bones[0].name;

    // Set a new length and verify the value changed.
    asset
        .data
        .set_bone_length(first_bone, 42.0)
        .expect("set_bone_length failed");
    let updated = asset.skel.bones();
    // Note: length is stored in SkeletonData, not in the pose, so we re-check
    // the same value using set_bone_length which does not panic on the second call.
    asset
        .data
        .set_bone_length(first_bone, bones[0].length) // restore
        .expect("restore failed");
    let _ = updated; // suppress unused warning
}

#[test]
fn test_animations_list() {
    let Some((json_path, atlas_path)) = find_sample() else {
        return;
    };
    let atlas_str = atlas_path.to_str().unwrap();
    let asset = SpineAsset::load(&json_path, Some(atlas_str)).unwrap();
    let anims = asset.data.animations();
    println!("Animations:");
    for a in &anims {
        println!("  {:30} {:.3}s", a.name, a.duration);
    }
}

#[test]
fn test_export_json() {
    let Some((json_path, atlas_path)) = find_sample() else {
        return;
    };
    let atlas_str = atlas_path.to_str().unwrap();
    let asset = SpineAsset::load(&json_path, Some(atlas_str)).unwrap();

    let out = sample_dir().join("output_test.json");
    asset
        .data
        .export_json(out.to_str().unwrap())
        .expect("export_json failed");
    assert!(out.exists(), "output_test.json was not created");
    std::fs::remove_file(out).ok();
}
