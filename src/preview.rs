//! Preview module – step-based animation sampler and render batch producer.

use crate::loader::SpineAsset;
use crate::model::RenderBatch;
use anyhow::Result;

// ── Frame sampling ────────────────────────────────────────────────────────────

/// Sample one rendered frame from a `SpineAsset` and return the draw batches.
pub fn sample_frame(asset: &SpineAsset) -> Vec<RenderBatch> {
    sample_skeleton_frame(&asset.skel)
}

/// Sample one rendered frame directly from any `Skeleton` instance without touching
/// the live workspace's `AnimationState` or `Skeleton`.
pub fn sample_skeleton_frame(skel: &crate::model::Skeleton) -> Vec<RenderBatch> {
    skel.render_batches()
}

/// Sample `frame_count` frames of animation `anim_name` at `fps`.
/// Returns a Vec of frame batches.
pub fn sample_animation(
    asset: &SpineAsset,
    anim_name: &str,
    fps: f32,
    frame_count: u32,
    looping: bool,
) -> Result<Vec<Vec<RenderBatch>>> {
    asset.anim.set_animation(anim_name, looping)?;

    let dt = 1.0 / fps.max(1.0);
    let mut frames = Vec::with_capacity(frame_count as usize);

    for _ in 0..frame_count {
        crate::editor::step(asset, dt);
        frames.push(sample_frame(asset));
    }

    Ok(frames)
}

// ── Window preview ────────────────────────────────────────────────────────────

/// Launch a preview window (CLI summary stub).
pub fn run_preview_window(asset: &SpineAsset, anim: Option<&str>, fps: f32) -> Result<()> {
    println!("╔══════════════════════════════════════════════════╗");
    println!("║  Spine Toolkit – Preview (window renderer stub)  ║");
    println!("╚══════════════════════════════════════════════════╝");
    println!("  Bones  : {}", asset.skel.bone_count());
    println!("  Slots  : {}", asset.skel.slot_count());
    println!("  Anims  : {}", asset.data.anim_count());

    if let Some(name) = anim {
        println!("  Playing: {name} @ {fps:.1} fps");

        let n = (fps as u32).max(1);
        let frames = sample_animation(asset, name, fps, n, true)?;
        println!(
            "  Sampled {} frame(s), first frame has {} batches.",
            frames.len(),
            frames.first().map(|f| f.len()).unwrap_or(0)
        );
    }

    println!("\n  [Window renderer not yet enabled – use `sede_gui` or `sede_web`]");
    Ok(())
}
