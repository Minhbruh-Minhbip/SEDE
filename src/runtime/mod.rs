//! Clean-room, MIT-licensed Pure Rust Spine Runtime Engine supporting Spine 3.8, 4.1, and 4.3.
//!
//! Provides 100% safe Rust (`Send + Sync`, zero `unsafe`) implementations of Spine
//! atlas loading, skeleton data parsing, skeletal kinematics (IK, Transform, Path
//! constraints), animation evaluation (Spine 3.8 & 4.1 curves, Deform, Sequence,
//! DrawOrder), and polygon-clipped render batch generation.

pub mod animation;
pub mod atlas;
pub mod data;
pub mod pose;
pub mod render;

pub use animation::AnimStateInner;
pub use atlas::{RuntimeAtlas, RuntimeAtlasPage, RuntimeAtlasRegion};
pub use data::{Rgba, SkeletonDataInner, SpineRuntimeVersion};
pub use pose::SkeletonPose;
pub use render::build_render_batches;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::SpineAsset;
    use crate::preview::sample_frame;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn make_temp_atlas(dir: &std::path::Path) -> Arc<RuntimeAtlas> {
        let png_path = dir.join("tex.png");
        let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 255, 255, 255]));
        img.save(&png_path).unwrap();
        let atlas_path = dir.join("tex.atlas");
        std::fs::write(
            &atlas_path,
            "tex.png\nsize:64,64\nfilter:Linear,Linear\nbox\nbounds:0,0,32,32\nframe01\nbounds:0,0,16,16\nframe02\nbounds:16,0,16,16\n",
        )
        .unwrap();
        Arc::new(RuntimeAtlas::load(atlas_path.to_str().unwrap()).unwrap())
    }

    #[test]
    fn pure_rust_ik_two_bone_and_transform_and_clipping_and_sequence() {
        let tmp = tempfile::tempdir().unwrap();
        let atlas = make_temp_atlas(tmp.path());

        let doc = json!({
            "skeleton": { "spine": "4.1.24" },
            "bones": [
                { "name": "root" },
                { "name": "upper", "parent": "root", "length": 100.0 },
                { "name": "lower", "parent": "upper", "x": 100.0, "length": 100.0 },
                { "name": "ik_target", "parent": "root", "x": 100.0, "y": 100.0 },
                { "name": "follower", "parent": "root" }
            ],
            "slots": [
                { "name": "clip_slot", "bone": "root", "attachment": "clip" },
                { "name": "box_slot", "bone": "root", "attachment": "box" },
                { "name": "seq_slot", "bone": "root", "attachment": "seq" }
            ],
            "ik": [
                { "name": "arm_ik", "order": 0, "bones": ["upper", "lower"], "target": "ik_target", "mix": 1.0 }
            ],
            "transform": [
                { "name": "follow_tc", "order": 1, "bones": ["follower"], "target": "ik_target", "mixX": 0.5, "mixY": 0.5, "mixRotate": 0.0, "mixScaleX": 0.0, "mixScaleY": 0.0, "mixShearY": 0.0 }
            ],
            "skins": [{
                "name": "default",
                "attachments": {
                    "clip_slot": {
                        "clip": {
                            "type": "clipping",
                            "end": "box_slot",
                            "vertexCount": 4,
                            "vertices": [-10.0, -10.0, 10.0, -10.0, 10.0, 10.0, -10.0, 10.0]
                        }
                    },
                    "box_slot": {
                        "box": { "width": 40.0, "height": 40.0 }
                    },
                    "seq_slot": {
                        "seq": {
                            "path": "frame",
                            "width": 16.0,
                            "height": 16.0,
                            "sequence": { "count": 2, "start": 1, "digits": 2, "setup": 0 }
                        }
                    }
                }
            }],
            "animations": {
                "play": {
                    "attachments": {
                        "default": {
                            "seq_slot": {
                                "seq": {
                                    "sequence": [{ "time": 0.0, "mode": "once", "delay": 0.1 }]
                                }
                            }
                        }
                    }
                }
            }
        });

        let data =
            SkeletonDataInner::from_json_value(atlas, doc, SpineRuntimeVersion::V41).unwrap();
        let mut pose = SkeletonPose::new(&data);

        // 2-bone IK: upper(100) + lower(100) reaching (100, 100) -> tip at (100, 100)
        let lower = &pose.bones[2];
        let tip_x = lower.world_x + 100.0 * lower.a;
        let tip_y = lower.world_y + 100.0 * lower.c;
        assert!((tip_x - 100.0).abs() < 0.05, "IK tip_x={tip_x}");
        assert!((tip_y - 100.0).abs() < 0.05, "IK tip_y={tip_y}");

        // Transform constraint at 50% X/Y mix toward (100, 100) -> (50, 50)
        let follower = &pose.bones[4];
        assert!((follower.world_x - 50.0).abs() < 0.05);
        assert!((follower.world_y - 50.0).abs() < 0.05);

        // Clipping: 40x40 box clipped to [-10, 10]x[-10, 10]
        let batches = build_render_batches(&data, &pose);
        assert_eq!(batches.len(), 2);
        let box_batch = &batches[0];
        assert_eq!(box_batch.slot_name, "box_slot");
        for v in &box_batch.vertices {
            assert!(
                v.x >= -10.05 && v.x <= 10.05,
                "clipped x out of bounds: {}",
                v.x
            );
            assert!(
                v.y >= -10.05 && v.y <= 10.05,
                "clipped y out of bounds: {}",
                v.y
            );
        }

        // Sequence animation advances from frame01 (u=0..0.25) to frame02 (u=0.25..0.5)
        let mut anim = AnimStateInner::new();
        anim.set_time(&data, &mut pose, "play", 0.15).unwrap();
        assert_eq!(pose.slots[2].sequence_index, 1);
        let batches_after = build_render_batches(&data, &pose);
        let seq_batch = &batches_after[1];
        assert!(
            seq_batch
                .vertices
                .iter()
                .all(|v| v.u >= 0.24 && v.u <= 0.51),
            "expected frame02 UV u in [0.25, 0.50], got {:?}",
            seq_batch.vertices
        );
    }

    #[test]
    fn pure_rust_runtime_loads_and_renders_38_and_41_fixtures() {
        let v38_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("3.8.75 export data test");
        let v38_skel = v38_dir.join("spearton.skel");
        let v38_atlas = v38_dir.join("spearton.atlas");
        if v38_skel.is_file() && v38_atlas.is_file() {
            let asset = SpineAsset::load(&v38_skel, Some(v38_atlas.to_str().unwrap())).unwrap();
            assert!(asset.skel.bone_count() > 10);
            assert!(!sample_frame(&asset).is_empty());
        }

        let v41_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("4.1.x export data test")
            .join("Hell_Fist");
        let v41_skel = v41_dir.join("hell-fist.skel");
        let v41_atlas = v41_dir.join("hell-fist.atlas");
        if v41_skel.is_file() && v41_atlas.is_file() {
            let asset = SpineAsset::load(&v41_skel, Some(v41_atlas.to_str().unwrap())).unwrap();
            assert!(asset.skel.bone_count() > 5);
            assert!(!sample_frame(&asset).is_empty());
        }
    }

    #[test]
    fn effective_skin_cache_preserves_multi_skin_precedence() {
        let dir = tempfile::tempdir().unwrap();
        let png_path = dir.path().join("skins.png");
        image::RgbaImage::from_pixel(64, 64, image::Rgba([255, 255, 255, 255]))
            .save(&png_path)
            .unwrap();
        let atlas_path = dir.path().join("skins.atlas");
        let atlas_text = concat!(
            "skins.png\n",
            "size: 64, 64\n",
            "format: RGBA8888\n",
            "filter: Linear, Linear\n",
            "repeat: none\n",
            "def_img\n",
            "  bounds: 0, 0, 16, 16\n",
            "skin_a_img\n",
            "  bounds: 16, 0, 16, 16\n",
            "skin_b_img\n",
            "  bounds: 32, 0, 16, 16\n",
        );
        std::fs::write(&atlas_path, atlas_text).unwrap();

        let json_val = serde_json::json!({
            "skeleton": { "spine": "4.3.26" },
            "bones": [{ "name": "root" }],
            "slots": [
                { "name": "body", "bone": "root", "attachment": "body_att" },
                { "name": "hat", "bone": "root", "attachment": "hat_att" }
            ],
            "skins": [
                {
                    "name": "default",
                    "attachments": {
                        "body": { "body_att": { "name": "def_img", "width": 16, "height": 16 } }
                    }
                },
                {
                    "name": "skinA",
                    "attachments": {
                        "hat": { "hat_att": { "name": "skin_a_img", "width": 16, "height": 16 } }
                    }
                },
                {
                    "name": "skinB",
                    "attachments": {
                        "hat": { "hat_att": { "name": "skin_b_img", "width": 16, "height": 16 } }
                    }
                }
            ],
            "animations": {}
        });

        let asset = SpineAsset::load_json_value_v38(atlas_path.to_str().unwrap(), &json_val)
            .expect("load multi-skin json");

        // Single skin: inherits default slot + adds skinA hat
        asset.skel.set_skins(&["skinA"]).unwrap();
        let batches_a = sample_frame(&asset);
        assert_eq!(batches_a.len(), 2);
        assert_eq!(batches_a[0].attachment_name, "body_att");
        assert_eq!(batches_a[1].attachment_name, "hat_att");
        assert!((batches_a[1].vertices[0].u - 0.25).abs() < 0.02);

        // Multi-skin: later skin (skinB) overrides earlier skin (skinA)
        asset.skel.set_skins(&["skinA", "skinB"]).unwrap();
        let batches_ab = sample_frame(&asset);
        assert_eq!(batches_ab.len(), 2);
        assert!((batches_ab[1].vertices[0].u - 0.50).abs() < 0.02);

        // Reversed order: skinA overrides skinB
        asset.skel.set_skins(&["skinB", "skinA"]).unwrap();
        let batches_ba = sample_frame(&asset);
        assert_eq!(batches_ba.len(), 2);
        assert!((batches_ba[1].vertices[0].u - 0.25).abs() < 0.02);

        // Empty skins: falls back to default only
        asset.skel.set_skins(&[]).unwrap();
        let batches_def = sample_frame(&asset);
        assert_eq!(batches_def.len(), 1);
        assert_eq!(batches_def[0].attachment_name, "body_att");
    }
}
