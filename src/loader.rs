//! Loader module – high-level API for loading Spine assets from disk.
//!
//! Detects file type and Spine version (`3.8.x`, `4.1.x`, `4.3.x`) and loads
//! directly into the pure-Rust Spine runtime engine (MIT-licensed).

use crate::codec_v43::{
    convert_43_to_38, detect_skeleton_version, read_skel_43_to_json, SpineVersion,
};
use crate::model::{AnimationState, Atlas, Skeleton, SkeletonData};
use crate::vfs;
use anyhow::{anyhow, Context, Result};
use std::path::Path;

/// A fully loaded Spine asset ready for inspection, editing and export.
pub struct SpineAsset {
    pub data: SkeletonData,
    pub skel: Skeleton,
    pub anim: AnimationState,
    pub spine_version: SpineVersion,
    pub raw_spine_version: Option<String>,
}

impl SpineAsset {
    /// Load from a `.json` or `.skel` file (auto-detecting Spine `3.8.x`, `4.1.x`, and `4.3.x`).
    ///
    /// `atlas_path` is the path to the companion `.atlas` file.
    /// If `atlas_path` is `None`, the loader tries `<skeleton_base>.atlas`
    /// in the same directory as the skeleton file.
    pub fn load<P: AsRef<Path>>(skeleton_path: P, atlas_path: Option<&str>) -> Result<Self> {
        let sk_path = skeleton_path.as_ref();

        // ── Resolve atlas path ────────────────────────────────────────────────
        let resolved_atlas: String;
        let atlas_str = match atlas_path {
            Some(p) => p,
            None => {
                // Replace skeleton extension with .atlas
                let base = sk_path.with_extension("atlas");
                resolved_atlas = base
                    .to_str()
                    .ok_or_else(|| anyhow!("Non-UTF-8 path"))?
                    .to_string();
                &resolved_atlas
            }
        };

        let (spine_version, raw_spine_version) = detect_skeleton_version(sk_path)?;
        let sk_str = sk_path.to_str().ok_or_else(|| anyhow!("Non-UTF-8 path"))?;
        let ext = sk_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        // ── Spine 4.1.x pure-Rust runtime ─────────────────────────────────────
        if spine_version == SpineVersion::V41 {
            let atlas = Atlas::load_v41(atlas_str)?;
            let data = match ext.as_str() {
                "json" => SkeletonData::load_json_v41(atlas, sk_str)?,
                "skel" | "spine" => SkeletonData::load_binary_v41(atlas, sk_str)?,
                other => return Err(anyhow!("Unknown skeleton extension: .{other}")),
            };
            let runtime_ver = data.version_v41().or(raw_spine_version);
            let skel = Skeleton::create(&data)?;
            skel.set_to_setup_pose();
            skel.update_world_transform();
            let anim = AnimationState::create(&data)?;
            return Ok(SpineAsset {
                data,
                skel,
                anim,
                spine_version: SpineVersion::V41,
                raw_spine_version: runtime_ver,
            });
        }

        // ── Spine 3.8.x / 4.3.x pure-Rust runtime ─────────────────────────────
        let atlas = Atlas::load(atlas_str)?;

        let data = match ext.as_str() {
            "json" => {
                if spine_version == SpineVersion::V43 {
                    let raw = vfs::read_to_string(sk_path)
                        .with_context(|| format!("Read skeleton JSON {}", sk_path.display()))?;
                    let v43: serde_json::Value = serde_json::from_str(&raw)
                        .with_context(|| format!("Parse skeleton JSON {}", sk_path.display()))?;
                    load_v43_json_via_v38_bridge(atlas, &v43)?
                } else {
                    SkeletonData::load_json(atlas, sk_str)?
                }
            }
            "skel" | "spine" => {
                if spine_version == SpineVersion::V43 {
                    let bytes = vfs::read(sk_path)
                        .with_context(|| format!("Read binary skeleton {}", sk_path.display()))?;
                    let v43 = read_skel_43_to_json(&bytes)?;
                    load_v43_json_via_v38_bridge(atlas, &v43)?
                } else {
                    SkeletonData::load_binary(atlas, sk_str)?
                }
            }
            other => return Err(anyhow!("Unknown skeleton extension: .{other}")),
        };

        // ── Create instance and animation state ───────────────────────────────
        let skel = Skeleton::create(&data)?;
        skel.set_to_setup_pose();
        skel.update_world_transform();

        let anim = AnimationState::create(&data)?;

        Ok(SpineAsset {
            data,
            skel,
            anim,
            spine_version,
            raw_spine_version,
        })
    }

    /// Build a Spine 3.8 runtime `SpineAsset` directly from an in-memory JSON string (zero temp files).
    pub fn load_json_str_v38(
        atlas_path: &str,
        json_text: &str,
        spine_version: SpineVersion,
        raw_spine_version: Option<String>,
    ) -> Result<Self> {
        let atlas = Atlas::load(atlas_path)?;
        let data = SkeletonData::load_json_str(atlas, json_text)?;
        let skel = Skeleton::create(&data)?;
        skel.set_to_setup_pose();
        skel.update_world_transform();
        let anim = AnimationState::create(&data)?;
        Ok(SpineAsset {
            data,
            skel,
            anim,
            spine_version,
            raw_spine_version,
        })
    }

    /// Build a Spine 3.8 runtime `SpineAsset` directly from an in-memory `serde_json::Value` (zero temp files).
    pub fn load_json_value_v38(atlas_path: &str, v38_json: &serde_json::Value) -> Result<Self> {
        let json_text =
            serde_json::to_string(v38_json).context("Serialize v3.8 runtime JSON value")?;
        let raw_ver = v38_json
            .get("skeleton")
            .and_then(|s| s.get("spine"))
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned);
        Self::load_json_str_v38(atlas_path, &json_text, SpineVersion::V38, raw_ver)
    }

    /// Internal-only: rebuild a Spine 4.1 `SpineAsset` from an edited in-memory 4.1 JSON document.
    pub(crate) fn load_internal_json_v41(
        atlas_path: &str,
        v41_json: &serde_json::Value,
        raw_spine_version: Option<String>,
    ) -> Result<Self> {
        let atlas = Atlas::load_v41(atlas_path)?;
        let json_text = serde_json::to_string(v41_json)
            .context("Serialize internal Spine 4.1 skeleton document")?;
        let data = SkeletonData::load_internal_json_v41(atlas, &json_text)?;
        let runtime_ver = raw_spine_version.or_else(|| data.version_v41());
        let skel = Skeleton::create(&data)?;
        skel.set_to_setup_pose();
        skel.update_world_transform();
        let anim = AnimationState::create(&data)?;
        Ok(SpineAsset {
            data,
            skel,
            anim,
            spine_version: SpineVersion::V41,
            raw_spine_version: runtime_ver,
        })
    }

    /// Print a human-readable summary to stdout.
    pub fn print_summary(&self) {
        println!("── Skeleton ──────────────────────────────────────");
        if let Some(ref ver) = self.raw_spine_version {
            println!("  Spine : {ver}");
        }
        println!("  Bones : {}", self.skel.bone_count());
        println!("  Slots : {}", self.skel.slot_count());
        println!("  Skins : {}", self.data.skin_count());
        println!("  Anims : {}", self.data.anim_count());

        println!("\n── Bones ─────────────────────────────────────────");
        for (i, b) in self.skel.bones().iter().enumerate() {
            let parent = b
                .parent_index
                .map(|p| p.to_string())
                .unwrap_or("(root)".into());
            println!(
                "  [{i:3}] {:30} parent={parent:3} len={:.1} rot={:.1}°",
                b.name, b.length, b.rotation
            );
        }

        println!("\n── Slots ─────────────────────────────────────────");
        for s in self.skel.slots() {
            let att = s.attachment_name.as_deref().unwrap_or("-");
            println!("  {:30} bone={:20} att={}", s.name, s.bone_name, att);
        }

        println!("\n── Skins ─────────────────────────────────────────");
        for s in self.data.skins() {
            println!("  {}", s.name);
        }

        println!("\n── Animations ────────────────────────────────────");
        for a in self.data.animations() {
            println!("  {:30} {:.3}s", a.name, a.duration);
        }
    }
}

fn load_v43_json_via_v38_bridge(atlas: Atlas, v43: &serde_json::Value) -> Result<SkeletonData> {
    let v38 = convert_43_to_38(v43);
    let json_text = serde_json::to_string(&v38).context("Serialize v3.8 runtime bridge JSON")?;
    SkeletonData::load_json_str(atlas, &json_text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn loads_real_43_skel_json_and_atlas_through_runtime_bridge() {
        let spearton_dir = PathBuf::from(r"c:\Users\Minhbip\Downloads\Spearton\SkelTest");
        if spearton_dir.is_dir() {
            let atlas = spearton_dir.join("spearton.atlas");
            let atlas_str = atlas.to_string_lossy().into_owned();
            for name in ["spearton.skel", "spearton.json"] {
                let sk = spearton_dir.join(name);
                if sk.is_file() {
                    let asset = SpineAsset::load(&sk, Some(&atlas_str))
                        .unwrap_or_else(|e| panic!("Failed to load 4.3 {name}: {e:#}"));
                    assert_eq!(asset.spine_version, SpineVersion::V43);
                    assert!(asset.skel.bone_count() > 20);
                    assert!(asset.data.anim_count() >= 1);
                }
            }
        }

        let ex = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("spine-4.3-godot")
            .join("example-v4")
            .join("assets");
        for (skel_rel, atlas_rel) in [
            ("coin/export/coin-pro.skel", "coin/export/coin.atlas"),
            (
                "raptor/export/raptor-pro.skel",
                "raptor/export/raptor.atlas",
            ),
            (
                "spineboy/export/spineboy-pro.skel",
                "spineboy/export/spineboy.atlas",
            ),
            (
                "celestial-circus/export/celestial-circus.skel",
                "celestial-circus/export/celestial-circus.atlas",
            ),
        ] {
            let sk = ex.join(skel_rel);
            let at = ex.join(atlas_rel);
            if sk.is_file() && at.is_file() {
                let asset = SpineAsset::load(&sk, Some(at.to_string_lossy().as_ref()))
                    .unwrap_or_else(|e| panic!("Failed to load {skel_rel}: {e:#}"));
                assert_eq!(asset.spine_version, SpineVersion::V43);
                assert!(asset.skel.bone_count() >= 1);
            }
        }
    }
}
