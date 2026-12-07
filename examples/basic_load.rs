//! Example: basic_load – loads a skeleton, prints summary, samples one frame.
//!
//! Run with:
//!   cargo run --example basic_load -- --input path/to/my.json

use anyhow::Result;
use spine_toolkit::{loader::SpineAsset, preview};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();

    // Simple arg parsing (no clap to keep the example self-contained)
    let input = args
        .windows(2)
        .find(|w| w[0] == "--input")
        .map(|w| w[1].as_str())
        .unwrap_or("tests/assets/example.json");

    let atlas = args
        .windows(2)
        .find(|w| w[0] == "--atlas")
        .map(|w| w[1].as_str());

    println!("Loading: {input}");
    let asset = SpineAsset::load(input, atlas)?;

    asset.print_summary();

    // Sample one frame of the first animation (if any)
    let anims = asset.data.animations();
    if let Some(first) = anims.first() {
        println!("\nSampling first frame of '{}'…", first.name);
        let batches = preview::sample_animation(&asset, &first.name, 30.0, 1, true)?;
        if let Some(frame) = batches.first() {
            println!("  {} render batch(es)", frame.len());
            for (i, b) in frame.iter().enumerate() {
                println!(
                    "  batch[{i}]: {} verts, {} indices, page={}, blend={}",
                    b.vertices.len(),
                    b.indices.len(),
                    b.page_index,
                    b.blend_mode
                );
            }
        }
    }

    Ok(())
}
