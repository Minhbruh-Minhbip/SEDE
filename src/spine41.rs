//! Spine 4.1 pure-Rust regression and round-trip verification tests.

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
                vec![
                    0.0,
                    oa.duration * 0.25,
                    oa.duration * 0.5,
                    oa.duration * 0.9,
                ]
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

        let asset1 =
            SpineAsset::load_internal_json_v41(&atlas_str, &full_doc, Some("4.1.21".to_owned()))?;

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
        assert_eq!(
            hdr_noness.hash,
            [0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef]
        );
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
}
