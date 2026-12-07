//! Preview module – step-based animation sampler and (future) window renderer.
//!
//! The software-raster window (pixels/winit) is behind a feature flag.
//! What is always available: `sample_frames()` which produces a Vec of render
//! batches that can be fed into any renderer or image encoder.

use crate::ffi;
use crate::loader::SpineAsset;
use crate::model::{RenderBatch, Vertex};
use anyhow::Result;
use std::cell::RefCell;

// ── Frame sampling ────────────────────────────────────────────────────────────

const MAX_V: usize = 65536;
const MAX_I: usize = 131072;
const MAX_C: usize = 1024;

struct SampleScratch {
    vbuf: Vec<ffi::SpineVertex>,
    ibuf: Vec<u16>,
    cbuf: Vec<ffi::SpineRenderCmd>,
}

impl SampleScratch {
    fn new() -> Self {
        // SAFETY: SpineVertex and SpineRenderCmd are C POD structs; zero-initializing
        // them once per thread eliminates ~1.6 MB of heap allocation per sampled frame.
        let mut vbuf = Vec::with_capacity(MAX_V);
        vbuf.resize_with(MAX_V, || unsafe { std::mem::zeroed::<ffi::SpineVertex>() });
        let ibuf = vec![0u16; MAX_I];
        let mut cbuf = Vec::with_capacity(MAX_C);
        cbuf.resize_with(MAX_C, || unsafe { std::mem::zeroed::<ffi::SpineRenderCmd>() });
        Self { vbuf, ibuf, cbuf }
    }
}

thread_local! {
    static SAMPLE_SCRATCH: RefCell<SampleScratch> = RefCell::new(SampleScratch::new());
}

/// Sample one rendered frame from a `SpineAsset` and return the draw batches.
pub fn sample_frame(asset: &SpineAsset) -> Vec<RenderBatch> {
    sample_skeleton_frame(&asset.skel)
}

/// Sample one rendered frame directly from any `Skeleton` instance without touching
/// the live workspace's `AnimationState` or `Skeleton`.
pub fn sample_skeleton_frame(skel: &crate::model::Skeleton) -> Vec<RenderBatch> {
    SAMPLE_SCRATCH.with(|cell| {
        let mut scratch = cell.borrow_mut();
        let SampleScratch { vbuf, ibuf, cbuf } = &mut *scratch;

        let n = unsafe {
            skel.get_render_commands_raw(
                vbuf.as_mut_ptr(),
                MAX_V as i32,
                ibuf.as_mut_ptr(),
                MAX_I as i32,
                cbuf.as_mut_ptr(),
                MAX_C as i32,
            )
        };

        if n <= 0 {
            return Vec::new();
        }

        let v_base_ptr = vbuf.as_ptr();
        let i_base_ptr = ibuf.as_ptr();

        cbuf[..n as usize]
            .iter()
            .map(|cmd| {
                let vc = cmd.vertex_count as usize;
                let ic = cmd.index_count as usize;

                // Safe copy from the pointer offsets inside vbuf/ibuf.
                let v_offset = unsafe { cmd.vertices.offset_from(v_base_ptr) } as usize;
                let i_offset = unsafe { cmd.indices.offset_from(i_base_ptr) } as usize;

                let mut vertices = Vec::with_capacity(vc);
                for v in &vbuf[v_offset..v_offset + vc] {
                    vertices.push(Vertex {
                        x: v.x,
                        y: v.y,
                        u: v.u,
                        v: v.v,
                        color: v.color,
                    });
                }

                let mut indices = Vec::with_capacity(ic);
                for index in &ibuf[i_offset..i_offset + ic] {
                    indices.push((*index as usize - v_offset) as u16);
                }

                RenderBatch {
                    page_index: cmd.page_index,
                    blend_mode: cmd.blend_mode,
                    slot_name: unsafe {
                        if cmd.slot_name.is_null() {
                            String::new()
                        } else {
                            std::ffi::CStr::from_ptr(cmd.slot_name)
                                .to_string_lossy()
                                .into_owned()
                        }
                    },
                    attachment_name: unsafe {
                        if cmd.attachment_name.is_null() {
                            String::new()
                        } else {
                            std::ffi::CStr::from_ptr(cmd.attachment_name)
                                .to_string_lossy()
                                .into_owned()
                        }
                    },
                    is_mesh: cmd.is_mesh != 0,
                    vertices,
                    indices,
                }
            })
            .collect()
    })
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

/// Launch a preview window (stub – will be replaced with pixels/wgpu implementation).
///
/// Enable the `pixels` and `winit` dependencies in `Cargo.toml` and uncomment
/// the body below when the full renderer is ready.
pub fn run_preview_window(asset: &SpineAsset, anim: Option<&str>, fps: f32) -> Result<()> {
    // ── Stub ──────────────────────────────────────────────────────────────────
    println!("╔══════════════════════════════════════════════════╗");
    println!("║  Spine Toolkit – Preview (window renderer stub)  ║");
    println!("╚══════════════════════════════════════════════════╝");
    println!("  Bones  : {}", asset.skel.bone_count());
    println!("  Slots  : {}", asset.skel.slot_count());
    println!("  Anims  : {}", asset.data.anim_count());

    if let Some(name) = anim {
        println!("  Playing: {name} @ {fps:.1} fps");

        // Sample 1 s of frames as a sanity check
        let n = (fps as u32).max(1);
        let frames = sample_animation(asset, name, fps, n, true)?;
        println!(
            "  Sampled {} frame(s), first frame has {} batches.",
            frames.len(),
            frames.first().map(|f| f.len()).unwrap_or(0)
        );
    }

    println!("\n  [Window renderer not yet enabled – compile with pixels/wgpu feature]");
    // ── End stub ──────────────────────────────────────────────────────────────

    // ── Full implementation (pixels + winit) ──────────────────────────────────
    // Uncomment and add `pixels = "0.13"`, `winit = "0.29"` to Cargo.toml.
    //
    // use pixels::{Pixels, SurfaceTexture};
    // use winit::event::{Event, WindowEvent};
    // use winit::event_loop::{ControlFlow, EventLoop};
    // use winit::window::WindowBuilder;
    //
    // let event_loop = EventLoop::new();
    // let window = WindowBuilder::new()
    //     .with_title("Spine Toolkit Preview")
    //     .with_inner_size(winit::dpi::LogicalSize::new(800u32, 600u32))
    //     .build(&event_loop)?;
    //
    // let (width, height) = (800u32, 600u32);
    // let surface = SurfaceTexture::new(width, height, &window);
    // let mut pixels = Pixels::new(width, height, surface)?;
    // ... (render loop)
    // ── End full implementation ───────────────────────────────────────────────

    Ok(())
}
