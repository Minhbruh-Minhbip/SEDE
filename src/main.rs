//! Spine Toolkit CLI – `spine_toolkit <SUBCOMMAND> [OPTIONS]`
//!
//! Subcommands:
//!   load    – Load and inspect a Spine file
//!   edit    – Apply mutations (bone, slot, animation)
//!   preview – Render a preview and open it in the system viewer
//!   export  – Serialize modified skeleton to disk
//!   batch   – Process all skeletons in a directory

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Mutex;

use spine_toolkit::{
    editor,
    exporter::{self, ExportFormat},
    loader::SpineAsset,
};

// ═══════════════════════════════════════════════════════════════════════════════
// CLI definition
// ═══════════════════════════════════════════════════════════════════════════════

#[derive(Parser)]
#[command(
    name = "spine_toolkit",
    about = "Spine 2D Toolkit – load, inspect, edit, preview and export Spine assets",
    version
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Load a Spine skeleton and print its contents.
    Load {
        /// Path to the .json or .skel file.
        #[arg(short, long)]
        input: PathBuf,

        /// Path to the companion .atlas file (auto-detected if omitted).
        #[arg(short, long)]
        atlas: Option<String>,

        /// Output raw JSON summary to stdout.
        #[arg(long)]
        json: bool,
    },

    /// Apply mutations to a skeleton.
    Edit {
        /// Path to the .json or .skel file.
        #[arg(short, long)]
        input: PathBuf,

        /// Path to the companion .atlas file.
        #[arg(short, long)]
        atlas: Option<String>,

        /// Output directory for the edited skeleton (defaults to <name>_edited).
        #[arg(short, long)]
        out: Option<PathBuf>,

        #[command(subcommand)]
        mutation: Mutation,
    },

    /// Render an animation preview and open it in the system viewer.
    Preview {
        /// Path to the .json or .skel file.
        #[arg(short, long)]
        input: PathBuf,

        /// Path to the companion .atlas file.
        #[arg(short, long)]
        atlas: Option<String>,

        /// Animation name to play.
        #[arg(long)]
        animation: Option<String>,

        /// Frames per second (default: 30).
        #[arg(long, default_value = "30")]
        fps: f32,
    },

    /// Export a skeleton to JSON or binary.
    Export {
        /// Path to the .json or .skel file.
        #[arg(short, long)]
        input: PathBuf,

        /// Path to the companion .atlas file.
        #[arg(short, long)]
        atlas: Option<String>,

        /// Output directory.
        #[arg(short, long)]
        out: PathBuf,

        /// Output format: json (default) or binary.
        #[arg(long, default_value = "json")]
        format: String,

        /// Also copy .atlas and PNG textures to output directory.
        #[arg(long)]
        copy_textures: bool,
    },

    /// Batch-process all skeletons in a directory.
    Batch {
        /// Source directory containing .json/.skel files.
        #[arg(short, long)]
        dir: PathBuf,

        /// Output directory.
        #[arg(short, long)]
        out: PathBuf,

        /// Output format: json (default) or binary.
        #[arg(long, default_value = "json")]
        format: String,

        /// Scale every bone length by this factor.
        #[arg(long)]
        scale_bones: Option<f32>,
    },
}

#[derive(Subcommand)]
enum Mutation {
    /// Set the rest-pose length of a bone.
    SetBoneLength {
        #[arg(long)]
        bone: String,
        #[arg(long)]
        length: f32,
    },
    /// Set the pose X offset of a bone.
    SetBoneX {
        #[arg(long)]
        bone: String,
        #[arg(long)]
        x: f32,
    },
    /// Set the pose Y offset of a bone.
    SetBoneY {
        #[arg(long)]
        bone: String,
        #[arg(long)]
        y: f32,
    },
    /// Set the pose rotation of a bone (degrees).
    SetBoneRotation {
        #[arg(long)]
        bone: String,
        #[arg(long)]
        rotation: f32,
    },
    /// Set the pose scale of a bone uniformly.
    SetBoneScale {
        #[arg(long)]
        bone: String,
        #[arg(long)]
        scale: f32,
    },
    /// Scale every bone length by a factor.
    ScaleBones {
        #[arg(long)]
        factor: f32,
    },
    /// Set a slot's RGBA color (each 0.0–1.0).
    SetSlotColor {
        #[arg(long)]
        slot: String,
        #[arg(long)]
        r: f32,
        #[arg(long)]
        g: f32,
        #[arg(long)]
        b: f32,
        #[arg(long, default_value = "1.0")]
        a: f32,
    },
    /// Change the attachment shown in a slot.
    SetSlotAttachment {
        #[arg(long)]
        slot: String,
        #[arg(long)]
        attachment: Option<String>,
    },
    /// Play an animation (sample one tick to verify it exists).
    PlayAnimation {
        #[arg(long)]
        animation: String,
        #[arg(long)]
        looping: bool,
    },
}

// ═══════════════════════════════════════════════════════════════════════════════
// Entry point
// ═══════════════════════════════════════════════════════════════════════════════

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        // ── Load ──────────────────────────────────────────────────────────────
        Command::Load { input, atlas, json } => {
            let asset = load_asset(&input, atlas.as_deref())?;
            if json {
                let bones = asset.skel.bones();
                let slots = asset.skel.slots();
                let skins = asset.data.skins();
                let anims = asset.data.animations();
                let summary = serde_json::json!({
                    "version": asset.raw_spine_version,
                    "bones": bones,
                    "slots": slots,
                    "skins": skins,
                    "animations": anims,
                });
                println!("{}", serde_json::to_string_pretty(&summary)?);
            } else {
                asset.print_summary();
            }
        }

        // ── Edit ──────────────────────────────────────────────────────────────
        Command::Edit {
            input,
            atlas,
            out,
            mutation,
        } => {
            let atlas = resolve_atlas(&input, atlas.as_deref())?;
            let state = Mutex::new(spine_toolkit::app_backend::GuiSession::default());
            let summary = spine_toolkit::app_backend::dispatch_command(
                &state,
                "inspect_spine",
                serde_json::json!({"input":input,"atlas":atlas}),
            )
            .map_err(anyhow::Error::msg)?;
            let edits = mutation_commands(&input, atlas.as_deref(), mutation, &summary)?;
            for (command, args) in edits {
                spine_toolkit::app_backend::dispatch_command(&state, command, args)
                    .map_err(anyhow::Error::msg)?;
            }
            let output_dir = out.unwrap_or_else(|| {
                let stem = input
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("skeleton");
                input
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join(format!("{stem}_edited"))
            });
            let version = summary["spine_version"].as_str().unwrap_or_default();
            let output_format = if version.starts_with("4.1") {
                "binary"
            } else {
                "json"
            };
            let exported = spine_toolkit::app_backend::dispatch_command(
                &state,
                "export_spine",
                serde_json::json!({
                    "input": input.to_string_lossy(),
                    "atlas": atlas,
                    "outputDir": output_dir.to_string_lossy(),
                    "format": output_format,
                    "copyTextures": true,
                    "prettyPrint": true,
                    "warnings": true
                }),
            )
            .map_err(anyhow::Error::msg)?;
            println!("{}", serde_json::to_string_pretty(&exported)?);
        }

        // ── Preview ───────────────────────────────────────────────────────────
        Command::Preview {
            input,
            atlas,
            animation,
            fps,
        } => {
            let atlas = resolve_atlas(&input, atlas.as_deref())?;
            let output_path = std::env::temp_dir()
                .join(format!("spine-toolkit-preview-{}.gif", std::process::id()))
                .to_string_lossy()
                .into_owned();
            let options = spine_toolkit::gif_export::GifExportOptions {
                input: input.to_string_lossy().into_owned(),
                atlas,
                animation_name: animation.clone(),
                current_animation: animation.clone(),
                animations_mode: if animation.is_some() {
                    "current"
                } else {
                    "all"
                }
                .to_owned(),
                fps: fps.max(1.0).round() as u32,
                output_path,
                ..Default::default()
            };
            let state = Mutex::new(spine_toolkit::app_backend::GuiSession::default());
            spine_toolkit::app_backend::export_gif(options.clone(), &state)
                .map_err(anyhow::Error::msg)?;
            open_preview_file(Path::new(&options.output_path))?;
        }

        // ── Export ────────────────────────────────────────────────────────────
        Command::Export {
            input,
            atlas,
            out,
            format,
            copy_textures,
        } => {
            let atlas = resolve_atlas(&input, atlas.as_deref())?;
            let state = Mutex::new(spine_toolkit::app_backend::GuiSession::default());
            let result = spine_toolkit::app_backend::dispatch_command(
                &state,
                "export_spine",
                serde_json::json!({
                    "input": input.to_string_lossy(),
                    "atlas": atlas,
                    "outputDir": out.to_string_lossy(),
                    "format": format,
                    "copyTextures": copy_textures,
                    "prettyPrint": true,
                    "warnings": true
                }),
            )
            .map_err(anyhow::Error::msg)?;
            println!("{}", serde_json::to_string_pretty(&result)?);
        }

        // ── Batch ─────────────────────────────────────────────────────────────
        Command::Batch {
            dir,
            out,
            format,
            scale_bones,
        } => {
            let fmt = ExportFormat::from_str(&format)?;
            let transform: Option<exporter::BatchTransformFn> =
                scale_bones.map(|factor| -> exporter::BatchTransformFn {
                    Box::new(move |asset| editor::scale_all_bone_lengths(asset, factor))
                });

            exporter::batch_export(&dir, &out, fmt, transform)?;
        }
    }

    Ok(())
}

// ═══════════════════════════════════════════════════════════════════════════════
// Helpers
// ═══════════════════════════════════════════════════════════════════════════════

fn load_asset(input: &Path, atlas: Option<&str>) -> Result<SpineAsset> {
    if !input.exists() {
        bail!("File not found: {}", input.display());
    }
    SpineAsset::load(input, atlas).with_context(|| format!("Loading {}", input.display()))
}

fn resolve_atlas(input: &Path, atlas: Option<&str>) -> Result<Option<String>> {
    if let Some(path) = atlas.filter(|path| !path.trim().is_empty()) {
        return Ok(Some(path.to_owned()));
    }
    let sibling = input.with_extension("atlas");
    if sibling.is_file() {
        Ok(Some(sibling.to_string_lossy().into_owned()))
    } else {
        bail!("Companion .atlas file not found for {}", input.display())
    }
}

fn open_preview_file(path: &Path) -> Result<()> {
    #[cfg(target_os = "windows")]
    let mut command = {
        let mut cmd = std::process::Command::new("explorer.exe");
        cmd.arg(path);
        cmd
    };
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut cmd = std::process::Command::new("open");
        cmd.arg(path);
        cmd
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut cmd = std::process::Command::new("xdg-open");
        cmd.arg(path);
        cmd
    };
    command
        .spawn()
        .with_context(|| format!("Opening preview {}", path.display()))?;
    Ok(())
}

fn mutation_commands(
    input: &Path,
    atlas: Option<&str>,
    mutation: Mutation,
    summary: &serde_json::Value,
) -> Result<Vec<(&'static str, serde_json::Value)>> {
    let base = || serde_json::json!({"input":input.to_string_lossy(),"atlas":atlas});
    let one = |command, extra: serde_json::Value| {
        let mut args = base();
        if let (Some(dst), Some(src)) = (args.as_object_mut(), extra.as_object()) {
            dst.extend(src.clone());
        }
        vec![(command, args)]
    };
    Ok(match mutation {
        Mutation::SetBoneLength { bone, length } => one(
            "apply_bone_edit",
            serde_json::json!({"bone":bone,"property":"length","value":length}),
        ),
        Mutation::SetBoneX { bone, x } => one(
            "apply_bone_edit",
            serde_json::json!({"bone":bone,"property":"x","value":x}),
        ),
        Mutation::SetBoneY { bone, y } => one(
            "apply_bone_edit",
            serde_json::json!({"bone":bone,"property":"y","value":y}),
        ),
        Mutation::SetBoneRotation { bone, rotation } => one(
            "apply_bone_edit",
            serde_json::json!({"bone":bone,"property":"rotation","value":rotation}),
        ),
        Mutation::SetBoneScale { bone, scale } => {
            let info = summary["bones"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["name"] == bone))
                .ok_or_else(|| anyhow::anyhow!("Bone not found: {bone}"))?;
            one(
                "apply_bone_transform",
                serde_json::json!({"bone":bone,"x":info["x"],"y":info["y"],"rotation":info["rotation"],"scaleX":scale,"scaleY":scale}),
            )
        }
        Mutation::ScaleBones { factor } => {
            let bones = summary["bones"]
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("Bone summary missing"))?;
            let mut edits = Vec::with_capacity(bones.len());
            for bone in bones {
                let name = bone["name"].as_str().unwrap_or_default();
                let length = bone["length"].as_f64().unwrap_or(0.0) as f32 * factor;
                edits.push(("apply_bone_edit", {
                    let mut args = base();
                    args.as_object_mut().unwrap().extend(
                        serde_json::json!({"bone":name,"property":"length","value":length})
                            .as_object()
                            .unwrap()
                            .clone(),
                    );
                    args
                }));
            }
            edits
        }
        Mutation::SetSlotColor { slot, r, g, b, a } => {
            let info = summary["slots"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["name"] == slot))
                .ok_or_else(|| anyhow::anyhow!("Slot not found: {slot}"))?;
            one(
                "apply_slot_edit",
                serde_json::json!({"slot":slot,"color":[r,g,b,a],"attachment":info["attachment_name"]}),
            )
        }
        Mutation::SetSlotAttachment { slot, attachment } => {
            let info = summary["slots"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["name"] == slot))
                .ok_or_else(|| anyhow::anyhow!("Slot not found: {slot}"))?;
            let c = &info["color"];
            let color = [
                c["r"].as_f64().unwrap_or(1.0) as f32,
                c["g"].as_f64().unwrap_or(1.0) as f32,
                c["b"].as_f64().unwrap_or(1.0) as f32,
                c["a"].as_f64().unwrap_or(1.0) as f32,
            ];
            one(
                "apply_slot_edit",
                serde_json::json!({"slot":slot,"color":color,"attachment":attachment}),
            )
        }
        Mutation::PlayAnimation { .. } => {
            bail!("PlayAnimation is a preview operation and cannot be persisted by edit.")
        }
    })
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    #[test]
    fn cli_slot_edits_keep_the_other_slot_properties() {
        let summary = serde_json::json!({
            "slots": [{
                "name": "hand-slot",
                "attachment_name": "hand",
                "color": {"r": 0.2, "g": 0.3, "b": 0.4, "a": 0.8}
            }]
        });
        let color = mutation_commands(
            Path::new("hero.json"),
            Some("hero.atlas"),
            Mutation::SetSlotColor {
                slot: "hand-slot".to_owned(),
                r: 1.0,
                g: 0.5,
                b: 0.25,
                a: 1.0,
            },
            &summary,
        )
        .unwrap();
        assert_eq!(color[0].1["attachment"], "hand");

        let attachment = mutation_commands(
            Path::new("hero.json"),
            Some("hero.atlas"),
            Mutation::SetSlotAttachment {
                slot: "hand-slot".to_owned(),
                attachment: Some("glove".to_owned()),
            },
            &summary,
        )
        .unwrap();
        for (index, expected) in [0.2f64, 0.3, 0.4, 0.8].into_iter().enumerate() {
            let actual = attachment[0].1["color"][index].as_f64().unwrap();
            assert!((actual - expected).abs() < 1e-6);
        }
    }
}
