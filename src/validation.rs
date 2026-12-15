//! Round-trip data integrity validation (`Import -> Edit -> Export -> Import`).
//!
//! Compares two [`SpineDocument`] instances structurally and numerically across
//! skeleton metadata, bones, slots/draw order, skins/attachments, constraints,
//! events, and animations, and provides an end-to-end harness exercising the
//! real session import, standardized editing, export, and fresh re-import paths.

use crate::app_backend::{self, GuiSession};
use crate::codec_v43::SpineVersion;
use crate::document::SpineDocument;
use crate::vfs as fs;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static VALIDATION_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn create(prefix: &str) -> Result<Self, String> {
        let seq = VALIDATION_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = fs::temp_dir().join(format!("spine-rt-{prefix}-{}-{seq}", fs::process_id()));
        fs::create_dir_all(&dir)
            .map_err(|e| format!("Failed to create validation tempdir {}: {e}", dir.display()))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Comparison tolerance and scope options for [`compare_documents`].
#[derive(Debug, Clone)]
pub struct ValidationTolerance {
    pub float_eps: f64,
    pub time_eps: f64,
    pub require_same_version: bool,
    pub check_animations: bool,
    pub check_constraints: bool,
    pub check_bone_colors: bool,
}

impl Default for ValidationTolerance {
    fn default() -> Self {
        Self {
            float_eps: 1e-2,
            time_eps: 1e-3,
            require_same_version: true,
            check_animations: true,
            check_constraints: true,
            check_bone_colors: false,
        }
    }
}

/// Classification of a single mismatch found during validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffKind {
    Missing,
    Extra,
    ValueMismatch,
    OrderMismatch,
    StructuralMismatch,
}

/// A concrete structural or numeric discrepancy between expected and actual documents.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValidationDiff {
    pub path: String,
    pub kind: DiffKind,
    pub expected: String,
    pub actual: String,
}

/// Full report returned by [`compare_documents`].
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ValidationReport {
    pub passed: bool,
    pub expected_version: String,
    pub actual_version: String,
    pub checked_bones: usize,
    pub checked_slots: usize,
    pub checked_attachments: usize,
    pub checked_constraints: usize,
    pub checked_events: usize,
    pub checked_animations: usize,
    pub diffs: Vec<ValidationDiff>,
}

impl ValidationReport {
    /// Human-readable summary of all discrepancies (or `"PASS"` if clean).
    pub fn format_summary(&self) -> String {
        if self.passed {
            return format!(
                "PASS ({} -> {}): {} bones, {} slots, {} attachments, {} constraints, {} events, {} animations",
                self.expected_version,
                self.actual_version,
                self.checked_bones,
                self.checked_slots,
                self.checked_attachments,
                self.checked_constraints,
                self.checked_events,
                self.checked_animations
            );
        }
        let mut lines = vec![format!(
            "FAIL ({} -> {}): {} diff(s) across {} bones, {} slots, {} attachments, {} constraints, {} animations",
            self.expected_version,
            self.actual_version,
            self.diffs.len(),
            self.checked_bones,
            self.checked_slots,
            self.checked_attachments,
            self.checked_constraints,
            self.checked_animations
        )];
        for d in self.diffs.iter().take(25) {
            lines.push(format!(
                "  - [{:?}] {}: expected `{}`, actual `{}`",
                d.kind, d.path, d.expected, d.actual
            ));
        }
        if self.diffs.len() > 25 {
            lines.push(format!("  ... and {} more", self.diffs.len() - 25));
        }
        lines.join("\n")
    }

    pub fn assert_passed(&self) {
        assert!(self.passed, "{}", self.format_summary());
    }
}

/// Outcome of an end-to-end [`validate_round_trip`] run.
#[derive(Debug, Clone)]
pub struct RoundTripOutcome {
    pub expected_doc: SpineDocument,
    pub actual_doc: SpineDocument,
    pub exported_files: Vec<PathBuf>,
    pub report: ValidationReport,
}

/// Compare two version-independent [`SpineDocument`]s for structural and numeric parity.
pub fn compare_documents(
    expected: &SpineDocument,
    actual: &SpineDocument,
    tol: &ValidationTolerance,
) -> ValidationReport {
    let mut diffs = Vec::new();

    if tol.require_same_version && expected.version() != actual.version() {
        diffs.push(ValidationDiff {
            path: "skeleton.version".to_owned(),
            kind: DiffKind::ValueMismatch,
            expected: expected.version().export_str().to_owned(),
            actual: actual.version().export_str().to_owned(),
        });
    }

    // 1. Skeleton metadata
    let exp_meta = expected.skeleton_meta();
    let act_meta = actual.skeleton_meta();
    check_f64(
        &mut diffs,
        "skeleton.x",
        exp_meta.x,
        act_meta.x,
        tol.float_eps,
    );
    check_f64(
        &mut diffs,
        "skeleton.y",
        exp_meta.y,
        act_meta.y,
        tol.float_eps,
    );
    check_f64(
        &mut diffs,
        "skeleton.width",
        exp_meta.width,
        act_meta.width,
        tol.float_eps,
    );
    check_f64(
        &mut diffs,
        "skeleton.height",
        exp_meta.height,
        act_meta.height,
        tol.float_eps,
    );

    // 2. Bones (exact order, hierarchy, inherit/transform mode, numeric setup transforms)
    let exp_bones = expected.bones();
    let act_bones = actual.bones();
    let checked_bones = exp_bones.len();
    if exp_bones.len() != act_bones.len() {
        diffs.push(ValidationDiff {
            path: "bones.length".to_owned(),
            kind: DiffKind::StructuralMismatch,
            expected: exp_bones.len().to_string(),
            actual: act_bones.len().to_string(),
        });
    }
    let act_bone_map: HashMap<&str, (usize, _)> = act_bones
        .iter()
        .enumerate()
        .map(|(i, b)| (b.name.as_str(), (i, b)))
        .collect();
    for (idx, eb) in exp_bones.iter().enumerate() {
        let prefix = format!("bones[{}]", eb.name);
        let Some((act_idx, ab)) = act_bone_map.get(eb.name.as_str()) else {
            diffs.push(ValidationDiff {
                path: prefix,
                kind: DiffKind::Missing,
                expected: eb.name.clone(),
                actual: "<missing>".to_owned(),
            });
            continue;
        };
        if *act_idx != idx {
            diffs.push(ValidationDiff {
                path: format!("{prefix}.index"),
                kind: DiffKind::OrderMismatch,
                expected: idx.to_string(),
                actual: act_idx.to_string(),
            });
        }
        check_eq(
            &mut diffs,
            &format!("{prefix}.parent"),
            eb.parent.as_deref().unwrap_or("<root>"),
            ab.parent.as_deref().unwrap_or("<root>"),
        );
        check_eq(
            &mut diffs,
            &format!("{prefix}.inherit_mode"),
            &eb.inherit_mode,
            &ab.inherit_mode,
        );
        if eb.skin != ab.skin {
            diffs.push(ValidationDiff {
                path: format!("{prefix}.skin"),
                kind: DiffKind::ValueMismatch,
                expected: eb.skin.to_string(),
                actual: ab.skin.to_string(),
            });
        }
        check_f64(
            &mut diffs,
            &format!("{prefix}.length"),
            eb.length,
            ab.length,
            tol.float_eps,
        );
        check_f64(
            &mut diffs,
            &format!("{prefix}.x"),
            eb.x,
            ab.x,
            tol.float_eps,
        );
        check_f64(
            &mut diffs,
            &format!("{prefix}.y"),
            eb.y,
            ab.y,
            tol.float_eps,
        );
        check_f64(
            &mut diffs,
            &format!("{prefix}.rotation"),
            eb.rotation,
            ab.rotation,
            tol.float_eps,
        );
        check_f64(
            &mut diffs,
            &format!("{prefix}.scale_x"),
            eb.scale_x,
            ab.scale_x,
            tol.float_eps,
        );
        check_f64(
            &mut diffs,
            &format!("{prefix}.scale_y"),
            eb.scale_y,
            ab.scale_y,
            tol.float_eps,
        );
        check_f64(
            &mut diffs,
            &format!("{prefix}.shear_x"),
            eb.shear_x,
            ab.shear_x,
            tol.float_eps,
        );
        check_f64(
            &mut diffs,
            &format!("{prefix}.shear_y"),
            eb.shear_y,
            ab.shear_y,
            tol.float_eps,
        );
        if tol.check_bone_colors {
            check_eq(
                &mut diffs,
                &format!("{prefix}.color"),
                eb.color.as_deref().unwrap_or("default"),
                ab.color.as_deref().unwrap_or("default"),
            );
        }
    }

    // 3. Slots & Draw Order
    let exp_slots = expected.slots();
    let act_slots = actual.slots();
    let checked_slots = exp_slots.len();
    if exp_slots.len() != act_slots.len() {
        diffs.push(ValidationDiff {
            path: "slots.length".to_owned(),
            kind: DiffKind::StructuralMismatch,
            expected: exp_slots.len().to_string(),
            actual: act_slots.len().to_string(),
        });
    }
    let act_slot_map: HashMap<&str, (usize, _)> = act_slots
        .iter()
        .enumerate()
        .map(|(i, s)| (s.name.as_str(), (i, s)))
        .collect();
    for (idx, es) in exp_slots.iter().enumerate() {
        let prefix = format!("slots[{}]", es.name);
        let Some((act_idx, aslot)) = act_slot_map.get(es.name.as_str()) else {
            diffs.push(ValidationDiff {
                path: prefix,
                kind: DiffKind::Missing,
                expected: es.name.clone(),
                actual: "<missing>".to_owned(),
            });
            continue;
        };
        if *act_idx != idx {
            diffs.push(ValidationDiff {
                path: format!("{prefix}.draw_order_index"),
                kind: DiffKind::OrderMismatch,
                expected: idx.to_string(),
                actual: act_idx.to_string(),
            });
        }
        check_eq(&mut diffs, &format!("{prefix}.bone"), &es.bone, &aslot.bone);
        check_eq(
            &mut diffs,
            &format!("{prefix}.attachment"),
            es.attachment.as_deref().unwrap_or("<none>"),
            aslot.attachment.as_deref().unwrap_or("<none>"),
        );
        check_eq(
            &mut diffs,
            &format!("{prefix}.color"),
            &es.color,
            &aslot.color,
        );
        check_eq(
            &mut diffs,
            &format!("{prefix}.blend"),
            &es.blend,
            &aslot.blend,
        );
    }

    // 4. Skins & Attachments
    let exp_skins = expected.skins();
    let act_skins = actual.skins();
    let mut checked_attachments = 0usize;
    let act_skin_map: HashMap<&str, _> = act_skins.iter().map(|s| (s.name.as_str(), s)).collect();
    for eskin in &exp_skins {
        let Some(askin) = act_skin_map.get(eskin.name.as_str()) else {
            diffs.push(ValidationDiff {
                path: format!("skins[{}]", eskin.name),
                kind: DiffKind::Missing,
                expected: eskin.name.clone(),
                actual: "<missing>".to_owned(),
            });
            continue;
        };
        let act_att_map: HashMap<(&str, &str), _> = askin
            .attachments
            .iter()
            .map(|a| ((a.slot.as_str(), a.key.as_str()), a))
            .collect();
        for eatt in &eskin.attachments {
            checked_attachments += 1;
            let prefix = format!("skins[{}].{}[{}]", eskin.name, eatt.slot, eatt.key);
            let Some(aatt) = act_att_map.get(&(eatt.slot.as_str(), eatt.key.as_str())) else {
                diffs.push(ValidationDiff {
                    path: prefix,
                    kind: DiffKind::Missing,
                    expected: eatt.key.clone(),
                    actual: "<missing>".to_owned(),
                });
                continue;
            };
            check_eq(
                &mut diffs,
                &format!("{prefix}.kind"),
                &eatt.kind,
                &aatt.kind,
            );
            if eatt.weighted != aatt.weighted {
                diffs.push(ValidationDiff {
                    path: format!("{prefix}.weighted"),
                    kind: DiffKind::ValueMismatch,
                    expected: eatt.weighted.to_string(),
                    actual: aatt.weighted.to_string(),
                });
            }
            if eatt.kind == "region" {
                check_f64(
                    &mut diffs,
                    &format!("{prefix}.x"),
                    eatt.x,
                    aatt.x,
                    tol.float_eps,
                );
                check_f64(
                    &mut diffs,
                    &format!("{prefix}.y"),
                    eatt.y,
                    aatt.y,
                    tol.float_eps,
                );
                check_f64(
                    &mut diffs,
                    &format!("{prefix}.rotation"),
                    eatt.rotation,
                    aatt.rotation,
                    tol.float_eps,
                );
                check_f64(
                    &mut diffs,
                    &format!("{prefix}.scale_x"),
                    eatt.scale_x,
                    aatt.scale_x,
                    tol.float_eps,
                );
                check_f64(
                    &mut diffs,
                    &format!("{prefix}.scale_y"),
                    eatt.scale_y,
                    aatt.scale_y,
                    tol.float_eps,
                );
            } else if eatt.kind == "mesh" {
                if eatt.vertex_count != aatt.vertex_count {
                    diffs.push(ValidationDiff {
                        path: format!("{prefix}.vertex_count"),
                        kind: DiffKind::StructuralMismatch,
                        expected: eatt.vertex_count.to_string(),
                        actual: aatt.vertex_count.to_string(),
                    });
                }
                if eatt.triangle_count != aatt.triangle_count {
                    diffs.push(ValidationDiff {
                        path: format!("{prefix}.triangle_count"),
                        kind: DiffKind::StructuralMismatch,
                        expected: eatt.triangle_count.to_string(),
                        actual: aatt.triangle_count.to_string(),
                    });
                }
            }
        }
    }

    // 5. Constraints
    let exp_cons = expected.constraints();
    let act_cons = actual.constraints();
    let checked_constraints = if tol.check_constraints {
        exp_cons.len()
    } else {
        0
    };
    if tol.check_constraints {
        let act_con_map: HashMap<(&str, &str), _> = act_cons
            .iter()
            .map(|c| ((c.kind.as_str(), c.name.as_str()), c))
            .collect();
        for ec in &exp_cons {
            // Physics constraints exist only in Spine 4.3+
            if ec.kind == "physics" && actual.version() != SpineVersion::V43 {
                continue;
            }
            let prefix = format!("constraints[{}:{}]", ec.kind, ec.name);
            let Some(ac) = act_con_map.get(&(ec.kind.as_str(), ec.name.as_str())) else {
                diffs.push(ValidationDiff {
                    path: prefix,
                    kind: DiffKind::Missing,
                    expected: ec.name.clone(),
                    actual: "<missing>".to_owned(),
                });
                continue;
            };
            if ec.bones != ac.bones {
                diffs.push(ValidationDiff {
                    path: format!("{prefix}.bones"),
                    kind: DiffKind::ValueMismatch,
                    expected: format!("{:?}", ec.bones),
                    actual: format!("{:?}", ac.bones),
                });
            }
            check_eq(
                &mut diffs,
                &format!("{prefix}.target"),
                ec.target.as_deref().unwrap_or("<none>"),
                ac.target.as_deref().unwrap_or("<none>"),
            );
            for (fk, fv) in &ec.fields {
                if let Some(av) = ac.fields.get(fk) {
                    compare_json_scalar(
                        &mut diffs,
                        &format!("{prefix}.{fk}"),
                        fv,
                        av,
                        tol.float_eps,
                    );
                }
            }
        }
    }

    // 6. Events
    let exp_events = expected.events();
    let act_events = actual.events();
    let checked_events = exp_events.len();
    let act_event_map: HashMap<&str, _> = act_events.iter().map(|e| (e.name.as_str(), e)).collect();
    for ee in &exp_events {
        let prefix = format!("events[{}]", ee.name);
        let Some(ae) = act_event_map.get(ee.name.as_str()) else {
            diffs.push(ValidationDiff {
                path: prefix,
                kind: DiffKind::Missing,
                expected: ee.name.clone(),
                actual: "<missing>".to_owned(),
            });
            continue;
        };
        if ee.int_value != ae.int_value {
            diffs.push(ValidationDiff {
                path: format!("{prefix}.int"),
                kind: DiffKind::ValueMismatch,
                expected: ee.int_value.to_string(),
                actual: ae.int_value.to_string(),
            });
        }
        check_f64(
            &mut diffs,
            &format!("{prefix}.float"),
            ee.float_value,
            ae.float_value,
            tol.float_eps,
        );
        check_eq(
            &mut diffs,
            &format!("{prefix}.string"),
            &ee.string_value,
            &ae.string_value,
        );
    }

    // 7. Animations & Timelines
    let exp_anims = expected
        .as_value()
        .get("animations")
        .and_then(Value::as_object);
    let act_anims = actual
        .as_value()
        .get("animations")
        .and_then(Value::as_object);
    let checked_animations = exp_anims.map_or(0, |m| m.len());
    if tol.check_animations {
        if let Some(em) = exp_anims {
            for (anim_name, eanim) in em {
                let Some(aanim) = act_anims.and_then(|am| am.get(anim_name)) else {
                    diffs.push(ValidationDiff {
                        path: format!("animations[{anim_name}]"),
                        kind: DiffKind::Missing,
                        expected: anim_name.clone(),
                        actual: "<missing>".to_owned(),
                    });
                    continue;
                };
                compare_animation_timelines(&mut diffs, anim_name, eanim, aanim, tol);
            }
        }
    }

    ValidationReport {
        passed: diffs.is_empty(),
        expected_version: expected.effective_version_str().to_owned(),
        actual_version: actual.effective_version_str().to_owned(),
        checked_bones,
        checked_slots,
        checked_attachments,
        checked_constraints,
        checked_events,
        checked_animations,
        diffs,
    }
}

fn compare_animation_timelines(
    diffs: &mut Vec<ValidationDiff>,
    anim_name: &str,
    expected: &Value,
    actual: &Value,
    tol: &ValidationTolerance,
) {
    // Compare bone timelines
    if let Some(ebones) = expected.get("bones").and_then(Value::as_object) {
        let abones = actual.get("bones").and_then(Value::as_object);
        for (bone_name, etracks) in ebones {
            let Some(etracks_obj) = etracks.as_object() else {
                continue;
            };
            let atracks_obj = abones
                .and_then(|m| m.get(bone_name))
                .and_then(Value::as_object);
            for (prop, eframes_val) in etracks_obj {
                let Some(eframes) = eframes_val.as_array() else {
                    continue;
                };
                if eframes.is_empty() {
                    continue;
                }
                let path = format!("animations[{anim_name}].bones[{bone_name}].{prop}");
                let Some(aframes) = atracks_obj
                    .and_then(|m| m.get(prop))
                    .and_then(Value::as_array)
                else {
                    // When comparing across 4.3 split axes vs 3.8 combined axes, only enforce exact prop match within same version.
                    if tol.require_same_version {
                        diffs.push(ValidationDiff {
                            path,
                            kind: DiffKind::Missing,
                            expected: format!("{} keyframes", eframes.len()),
                            actual: "<missing>".to_owned(),
                        });
                    }
                    continue;
                };
                compare_keyframe_list(diffs, &path, eframes, aframes, tol);
            }
        }
    }

    // Compare slot timelines (attachment / color / rgba)
    if let Some(eslots) = expected.get("slots").and_then(Value::as_object) {
        let aslots = actual.get("slots").and_then(Value::as_object);
        for (slot_name, etracks) in eslots {
            let Some(etracks_obj) = etracks.as_object() else {
                continue;
            };
            let atracks_obj = aslots
                .and_then(|m| m.get(slot_name))
                .and_then(Value::as_object);
            for (prop, eframes_val) in etracks_obj {
                let Some(eframes) = eframes_val.as_array() else {
                    continue;
                };
                if eframes.is_empty() {
                    continue;
                }
                let path = format!("animations[{anim_name}].slots[{slot_name}].{prop}");
                let alt_prop = match prop.as_str() {
                    "color" => "rgba",
                    "rgba" => "color",
                    _ => prop.as_str(),
                };
                let Some(aframes) = atracks_obj
                    .and_then(|m| m.get(prop).or_else(|| m.get(alt_prop)))
                    .and_then(Value::as_array)
                else {
                    diffs.push(ValidationDiff {
                        path,
                        kind: DiffKind::Missing,
                        expected: format!("{} keyframes", eframes.len()),
                        actual: "<missing>".to_owned(),
                    });
                    continue;
                };
                compare_keyframe_list(diffs, &path, eframes, aframes, tol);
            }
        }
    }

    // Compare drawOrder & events counts and keyframe times
    for section in ["drawOrder", "events"] {
        if let Some(eframes) = expected.get(section).and_then(Value::as_array) {
            if eframes.is_empty() {
                continue;
            }
            let path = format!("animations[{anim_name}].{section}");
            let Some(aframes) = actual.get(section).and_then(Value::as_array) else {
                diffs.push(ValidationDiff {
                    path,
                    kind: DiffKind::Missing,
                    expected: format!("{} keyframes", eframes.len()),
                    actual: "<missing>".to_owned(),
                });
                continue;
            };
            if eframes.len() != aframes.len() {
                diffs.push(ValidationDiff {
                    path: format!("{path}.length"),
                    kind: DiffKind::StructuralMismatch,
                    expected: eframes.len().to_string(),
                    actual: aframes.len().to_string(),
                });
            }
        }
    }
}

fn compare_keyframe_list(
    diffs: &mut Vec<ValidationDiff>,
    path: &str,
    expected: &[Value],
    actual: &[Value],
    tol: &ValidationTolerance,
) {
    if expected.len() != actual.len() {
        diffs.push(ValidationDiff {
            path: format!("{path}.length"),
            kind: DiffKind::StructuralMismatch,
            expected: expected.len().to_string(),
            actual: actual.len().to_string(),
        });
        return;
    }
    for (i, (ef, af)) in expected.iter().zip(actual.iter()).enumerate() {
        let fpath = format!("{path}[{i}]");
        let et = ef.get("time").and_then(Value::as_f64).unwrap_or(0.0);
        let at = af.get("time").and_then(Value::as_f64).unwrap_or(0.0);
        check_f64(diffs, &format!("{fpath}.time"), et, at, tol.time_eps);

        // Compare numeric/string keyframe values (normalizing 3.8 `angle` <-> 4.x `value`)
        if let (Some(eo), Some(ao)) = (ef.as_object(), af.as_object()) {
            let numeric_keys = ["x", "y", "value", "angle"];
            for key in numeric_keys {
                if let Some(ev) = eo.get(key).and_then(Value::as_f64) {
                    let av = ao
                        .get(key)
                        .or_else(|| match key {
                            "angle" => ao.get("value"),
                            "value" => ao.get("angle"),
                            _ => None,
                        })
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    check_f64(diffs, &format!("{fpath}.{key}"), ev, av, tol.float_eps);
                }
            }
            if eo.contains_key("name") || ao.contains_key("name") {
                let en = eo
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                let an = ao
                    .get("name")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                if en != an {
                    diffs.push(ValidationDiff {
                        path: format!("{fpath}.name"),
                        kind: DiffKind::ValueMismatch,
                        expected: en.unwrap_or("<null>").to_owned(),
                        actual: an.unwrap_or("<null>").to_owned(),
                    });
                }
            }
        }
    }
}

fn check_f64(diffs: &mut Vec<ValidationDiff>, path: &str, expected: f64, actual: f64, eps: f64) {
    if (expected - actual).abs() > eps {
        diffs.push(ValidationDiff {
            path: path.to_owned(),
            kind: DiffKind::ValueMismatch,
            expected: format!("{expected:.4}"),
            actual: format!("{actual:.4}"),
        });
    }
}

fn check_eq(diffs: &mut Vec<ValidationDiff>, path: &str, expected: &str, actual: &str) {
    if expected != actual {
        diffs.push(ValidationDiff {
            path: path.to_owned(),
            kind: DiffKind::ValueMismatch,
            expected: expected.to_owned(),
            actual: actual.to_owned(),
        });
    }
}

fn compare_json_scalar(
    diffs: &mut Vec<ValidationDiff>,
    path: &str,
    expected: &Value,
    actual: &Value,
    eps: f64,
) {
    match (expected, actual) {
        (Value::Number(en), Value::Number(an)) => {
            if let (Some(ef), Some(af)) = (en.as_f64(), an.as_f64()) {
                check_f64(diffs, path, ef, af, eps);
            }
        }
        (Value::Bool(eb), Value::Bool(ab)) if eb != ab => {
            diffs.push(ValidationDiff {
                path: path.to_owned(),
                kind: DiffKind::ValueMismatch,
                expected: eb.to_string(),
                actual: ab.to_string(),
            });
        }
        (Value::String(es), Value::String(as_)) if es != as_ => {
            diffs.push(ValidationDiff {
                path: path.to_owned(),
                kind: DiffKind::ValueMismatch,
                expected: es.clone(),
                actual: as_.clone(),
            });
        }
        _ => {}
    }
}

/// Run a full end-to-end `Import -> Edit -> Export -> Re-import` validation against
/// the live backend session pipeline.
pub fn validate_round_trip<F>(
    input_path: &Path,
    atlas_path: &Path,
    export_format: &str,
    target_version: Option<&str>,
    edit_fn: F,
    tolerance: &ValidationTolerance,
) -> Result<RoundTripOutcome, String>
where
    F: FnOnce(&mut SpineDocument) -> Result<(), String>,
{
    let input_str = input_path.to_string_lossy().into_owned();
    let atlas_str = atlas_path.to_string_lossy().into_owned();

    // 1. Import into a fresh GuiSession
    let session_state = Mutex::new(GuiSession::default());
    let _initial =
        app_backend::inspect_spine(input_str.clone(), Some(atlas_str.clone()), &session_state)?;

    // 2. Edit via the version-independent SpineDocument API
    let _edited_summary = app_backend::apply_document_edit(
        input_str.clone(),
        Some(atlas_str.clone()),
        &session_state,
        edit_fn,
    )?;

    // 3. Snapshot expected SpineDocument
    let expected_doc = {
        let guard = session_state
            .lock()
            .map_err(|_| "GUI session lock poisoned".to_owned())?;
        guard
            .active_document()
            .ok_or_else(|| "Session has no active SpineDocument after edit".to_owned())?
    };

    // 4. Export to an isolated temp directory (including matching .atlas + .png)
    let out_dir = TempDirGuard::create("export")?;
    let out_dir_str = out_dir.path().to_string_lossy().into_owned();
    let exported = app_backend::export_spine(
        input_str,
        Some(atlas_str),
        out_dir_str,
        export_format.to_owned(),
        true,
        None,
        None,
        Some(true),
        Some(true),
        Some(false),
        Some(true),
        Some(false),
        target_version.map(str::to_owned),
        &session_state,
    )?;

    let exported_paths: Vec<PathBuf> = exported.files.iter().map(PathBuf::from).collect();
    let exported_skel = exported_paths
        .iter()
        .find(|p| {
            p.extension().and_then(|e| e.to_str()).is_some_and(|ext| {
                ext.eq_ignore_ascii_case("skel") || ext.eq_ignore_ascii_case("json")
            })
        })
        .cloned()
        .ok_or_else(|| "Export produced no .skel or .json file".to_owned())?;
    let exported_atlas = exported_paths
        .iter()
        .find(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("atlas"))
        })
        .cloned()
        .unwrap_or_else(|| atlas_path.to_path_buf());

    // 5. Re-import exported asset into a brand-new GuiSession
    let reimport_state = Mutex::new(GuiSession::default());
    let reimported_summary = app_backend::inspect_spine(
        exported_skel.to_string_lossy().into_owned(),
        Some(exported_atlas.to_string_lossy().into_owned()),
        &reimport_state,
    )?;
    if reimported_summary.bone_count == 0 {
        return Err("Re-imported skeleton has 0 bones".to_owned());
    }

    // 6. Verify preview sampling succeeds without errors on the re-imported asset
    let _preview_frame = app_backend::workspace_frame_opts(
        exported_skel.to_string_lossy().into_owned(),
        Some(exported_atlas.to_string_lossy().into_owned()),
        false,
        &reimport_state,
    )?;

    // 7. Snapshot re-imported SpineDocument and compare structure & values
    let actual_doc = {
        let guard = reimport_state
            .lock()
            .map_err(|_| "Re-import session lock poisoned".to_owned())?;
        guard
            .active_document()
            .ok_or_else(|| "Re-imported session has no active SpineDocument".to_owned())?
    };

    let report = compare_documents(&expected_doc, &actual_doc, tolerance);
    let _ = BTreeMap::<String, ()>::new(); // keep tempdir alive until comparison completes
    drop(out_dir);

    Ok(RoundTripOutcome {
        expected_doc,
        actual_doc,
        exported_files: exported_paths,
        report,
    })
}

/// Helper for tests: create a minimal valid PNG file on disk so real runtimes can load atlases cleanly.
pub fn write_test_png(path: &Path, width: u32, height: u32) -> Result<(), String> {
    let img = image::RgbaImage::from_pixel(width, height, image::Rgba([220, 180, 90, 255]));
    img.save_with_format(path, image::ImageFormat::Png)
        .map_err(|e| format!("Failed to write test PNG {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::{BonePropertiesEdit, BoneTransformEdit, SlotEdit};
    use serde_json::json;

    #[test]
    fn compare_documents_detects_value_and_order_regressions() {
        let base = SpineDocument::from_json(json!({
            "skeleton": { "spine": "4.3.26", "width": 100, "height": 100 },
            "bones": [
                { "name": "root" },
                { "name": "arm", "parent": "root", "length": 40, "x": 10, "y": 5, "rotation": 15 }
            ],
            "slots": [
                { "name": "s1", "bone": "root", "attachment": "a1" },
                { "name": "s2", "bone": "arm", "attachment": "a2" }
            ],
            "skins": [{
                "name": "default",
                "attachments": {
                    "s1": { "a1": { "width": 32, "height": 32 } },
                    "s2": { "a2": { "width": 32, "height": 32 } }
                }
            }],
            "animations": {
                "idle": {
                    "bones": {
                        "arm": { "rotate": [{ "time": 0.0, "value": 0.0 }, { "time": 0.5, "value": 30.0 }] }
                    }
                }
            }
        }));

        let identical = compare_documents(&base, &base, &ValidationTolerance::default());
        identical.assert_passed();

        let mut drifted = base.clone();
        drifted
            .set_bone_transform(
                "arm",
                BoneTransformEdit {
                    x: 25.0,
                    y: 5.0,
                    rotation: 15.0,
                    scale_x: 1.0,
                    scale_y: 1.0,
                },
            )
            .unwrap();
        drifted
            .set_bone_properties(BonePropertiesEdit {
                bone_name: "arm",
                inherit_mode: Some("noScale"),
                ..Default::default()
            })
            .unwrap();
        drifted
            .set_slot_properties(SlotEdit {
                slot_name: "s2",
                blend: Some("additive"),
                ..Default::default()
            })
            .unwrap();
        drifted
            .reorder_draw_order(&["s2".into(), "s1".into()])
            .unwrap();

        let failed = compare_documents(&base, &drifted, &ValidationTolerance::default());
        assert!(!failed.passed);
        assert!(failed.diffs.iter().any(|d| d.path == "bones[arm].x"));
        assert!(failed
            .diffs
            .iter()
            .any(|d| d.path == "bones[arm].inherit_mode"));
        assert!(failed.diffs.iter().any(|d| d.path == "slots[s2].blend"));
        assert!(failed
            .diffs
            .iter()
            .any(|d| d.path == "slots[s1].draw_order_index" && d.kind == DiffKind::OrderMismatch));
    }
}
