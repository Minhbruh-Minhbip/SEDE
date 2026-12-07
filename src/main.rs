//! Spine Toolkit CLI – `spine_toolkit <SUBCOMMAND> [OPTIONS]`
//!
//! Subcommands:
//!   load    – Load and inspect a Spine file
//!   edit    – Apply mutations (bone, slot, animation)
//!   preview – Open preview window (stub until pixels/wgpu enabled)
//!   export  – Serialize modified skeleton to disk
//!   batch   – Process all skeletons in a directory

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use spine_toolkit::{
    editor,
    exporter::{self, ExportFormat, ExportOptions},
    loader::SpineAsset,
    preview,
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

        #[command(subcommand)]
        mutation: Mutation,
    },

    /// Preview a skeleton animation in a window.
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
            mutation,
        } => {
            let asset = load_asset(&input, atlas.as_deref())?;
            apply_mutation(&asset, mutation)?;
            println!("Done. Use 'export' to save the result.");
        }

        // ── Preview ───────────────────────────────────────────────────────────
        Command::Preview {
            input,
            atlas,
            animation,
            fps,
        } => {
            let asset = load_asset(&input, atlas.as_deref())?;
            preview::run_preview_window(&asset, animation.as_deref(), fps)?;
        }

        // ── Export ────────────────────────────────────────────────────────────
        Command::Export {
            input,
            atlas,
            out,
            format,
            copy_textures,
        } => {
            let fmt = ExportFormat::from_str(&format)?;

            let atlas_path: Option<PathBuf> = atlas.as_deref().map(PathBuf::from).or_else(|| {
                let p = input.with_extension("atlas");
                if p.exists() {
                    Some(p)
                } else {
                    None
                }
            });

            let (version, _) = spine_toolkit::codec_v43::detect_skeleton_version(&input)?;
            if version == spine_toolkit::codec_v43::SpineVersion::V41 && fmt != ExportFormat::Binary
            {
                bail!("Spine 4.1 JSON export is not implemented; choose binary (.skel).");
            }
            let asset = load_asset(&input, atlas.as_deref())?;
            let opts = ExportOptions {
                out_dir: &out,
                format: fmt,
                copy_textures,
                atlas_path: atlas_path.as_deref(),
            };
            let written = exporter::export(&asset, &input, opts)?;
            for f in &written {
                println!("wrote {}", f.display());
            }
        }

        // ── Batch ─────────────────────────────────────────────────────────────
        Command::Batch {
            dir,
            out,
            format,
            scale_bones,
        } => {
            let fmt = ExportFormat::from_str(&format)?;
            let transform: Option<Box<dyn Fn(&SpineAsset) -> Result<()>>> =
                scale_bones.map(|factor| -> Box<dyn Fn(&SpineAsset) -> Result<()>> {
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

fn apply_mutation(asset: &SpineAsset, mutation: Mutation) -> Result<()> {
    match mutation {
        Mutation::SetBoneLength { bone, length } => editor::set_bone_length(asset, &bone, length),
        Mutation::SetBoneX { bone, x } => editor::set_bone_x(asset, &bone, x),
        Mutation::SetBoneY { bone, y } => editor::set_bone_y(asset, &bone, y),
        Mutation::SetBoneRotation { bone, rotation } => {
            editor::set_bone_rotation(asset, &bone, rotation)
        }
        Mutation::SetBoneScale { bone, scale } => editor::set_bone_scale(asset, &bone, scale),
        Mutation::ScaleBones { factor } => editor::scale_all_bone_lengths(asset, factor),
        Mutation::SetSlotColor { slot, r, g, b, a } => {
            editor::set_slot_color(asset, &slot, r, g, b, a)
        }
        Mutation::SetSlotAttachment { slot, attachment } => {
            editor::set_slot_attachment(asset, &slot, attachment.as_deref())
        }
        Mutation::PlayAnimation { animation, looping } => {
            editor::play_animation(asset, &animation, looping)
        }
    }
}
