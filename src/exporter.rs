//! Exporter module – serialize the modified skeleton back to disk and copy textures.

use crate::loader::SpineAsset;
use crate::vfs;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

/// Output format for `export`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    Json,
    Binary,
}

impl std::str::FromStr for ExportFormat {
    type Err = anyhow::Error;
    fn from_str(s: &str) -> Result<Self> {
        match s.to_lowercase().as_str() {
            "json" => Ok(ExportFormat::Json),
            "binary" | "bin" => Ok(ExportFormat::Binary),
            other => bail!("Unknown export format: '{other}'. Use 'json' or 'binary'."),
        }
    }
}

/// Export options.
pub struct ExportOptions<'a> {
    /// Directory to write outputs into.
    pub out_dir: &'a Path,
    /// Desired output format.
    pub format: ExportFormat,
    /// Whether to also copy the atlas file and referenced PNG textures.
    pub copy_textures: bool,
    /// Original atlas file path (needed when `copy_textures = true`).
    pub atlas_path: Option<&'a Path>,
}

/// Export a `SpineAsset` to `out_dir`, using `original_skeleton_path` to derive
/// the base filename.
pub fn export(
    asset: &SpineAsset,
    original_skeleton_path: &Path,
    opts: ExportOptions<'_>,
) -> Result<Vec<PathBuf>> {
    vfs::create_dir_all(opts.out_dir).context("Failed to create output directory")?;

    let stem = original_skeleton_path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow::anyhow!("Cannot determine file stem"))?;

    let mut written = Vec::new();

    // ── Skeleton ──────────────────────────────────────────────────────────────
    let (ext, do_json) = match opts.format {
        ExportFormat::Json => ("json", true),
        ExportFormat::Binary => ("skel", false),
    };
    let skel_out = opts.out_dir.join(format!("{stem}.{ext}"));
    let skel_str = skel_out
        .to_str()
        .ok_or_else(|| anyhow::anyhow!("Non-UTF-8 path"))?;

    if do_json {
        asset
            .data
            .export_json(skel_str)
            .with_context(|| format!("Export JSON → {skel_str}"))?;
    } else {
        asset
            .data
            .export_binary(skel_str)
            .with_context(|| format!("Export binary → {skel_str}"))?;
    }
    written.push(skel_out);

    // ── Atlas & textures ──────────────────────────────────────────────────────
    if opts.copy_textures {
        if let Some(atlas_src) = opts.atlas_path {
            written.extend(copy_atlas_and_textures(atlas_src, opts.out_dir)?);
        }
    }

    Ok(written)
}

/// Export a Spine 4.1 `.skel` file through the pure-Rust Spine 4.1 binary writer,
/// targeting the latest Spine 4.1.x format version (`4.1.24`) by default.
pub fn export_v41(
    skeleton_path: &Path,
    out_dir: &Path,
    atlas_path: Option<&Path>,
    copy_textures: bool,
) -> Result<Vec<PathBuf>> {
    let resolved_atlas: Option<PathBuf> = atlas_path.map(Path::to_path_buf).or_else(|| {
        let sibling = skeleton_path.with_extension("atlas");
        if vfs::is_file(&sibling) {
            return Some(sibling);
        }
        skeleton_path.parent().and_then(|parent| {
            vfs::read_dir(parent)
                .ok()?
                .into_iter()
                .map(|entry| entry.path())
                .find(|path| path.extension().and_then(|ext| ext.to_str()) == Some("atlas"))
        })
    });
    let atlas_str = resolved_atlas
        .as_deref()
        .and_then(|p| p.to_str())
        .ok_or_else(|| {
            anyhow::anyhow!(
                "Spine 4.1 export requires a companion .atlas file next to {}",
                skeleton_path.display()
            )
        })?;
    let asset = SpineAsset::load(skeleton_path, Some(atlas_str))
        .with_context(|| format!("Load Spine 4.1 skeleton {}", skeleton_path.display()))?;
    export(
        &asset,
        skeleton_path,
        ExportOptions {
            out_dir,
            format: ExportFormat::Binary,
            copy_textures,
            atlas_path: resolved_atlas.as_deref(),
        },
    )
}

/// Copy an `.atlas` file and all referenced PNG page images to `out_dir`,
/// preserving the original `.atlas` format.
pub fn copy_atlas_and_textures(atlas_src: &Path, out_dir: &Path) -> Result<Vec<PathBuf>> {
    copy_atlas_and_textures_for_version(atlas_src, out_dir, None)
}

/// Copy an `.atlas` file and its PNG page textures to `out_dir`, optionally converting
/// the `.atlas` format to `target_version` (`3.8` vs `4.3`) when it differs from source.
pub fn copy_atlas_and_textures_for_version(
    atlas_src: &Path,
    out_dir: &Path,
    target_version: Option<crate::atlas_io::AtlasVersion>,
) -> Result<Vec<PathBuf>> {
    vfs::create_dir_all(out_dir).context("Failed to create output directory")?;
    let mut written = Vec::new();
    let atlas_dst = out_dir.join(atlas_src.file_name().unwrap_or_default());
    let atlas_text = vfs::read_to_string(atlas_src)
        .with_context(|| format!("Read atlas {}", atlas_src.display()))?;

    let rendered = match target_version {
        Some(target) if crate::atlas_io::detect_atlas_version(&atlas_text) != target => {
            crate::atlas_io::AtlasDoc::parse(&atlas_text)
                .ok()
                .filter(|doc| !doc.pages.is_empty())
                .map(|doc| doc.render(target))
        }
        _ => None,
    };

    if let Some(text) = rendered {
        vfs::write(&atlas_dst, text.as_bytes())
            .with_context(|| format!("Write converted atlas {}", atlas_dst.display()))?;
    } else {
        vfs::copy(atlas_src, &atlas_dst)
            .with_context(|| format!("Copy atlas {}", atlas_src.display()))?;
    }
    written.push(atlas_dst);

    if let Some(atlas_dir) = atlas_src.parent() {
        for png_name in parse_atlas_pages(&atlas_text) {
            let png_src = atlas_dir.join(&png_name);
            if vfs::exists(&png_src) {
                let png_dst = out_dir.join(&png_name);
                if let Some(parent) = png_dst.parent() {
                    vfs::create_dir_all(parent)?;
                }
                vfs::copy(&png_src, &png_dst)
                    .with_context(|| format!("Copy texture {}", png_src.display()))?;
                written.push(png_dst);
            }
        }
    }
    Ok(written)
}

/// Parse a `.atlas` text file and return the PNG filenames listed as page names.
fn parse_atlas_pages(atlas_text: &str) -> Vec<String> {
    crate::atlas_io::parse_atlas_pages(atlas_text)
}

// ── Batch export ──────────────────────────────────────────────────────────────

use crate::loader::SpineAsset as SA;

/// Optional transform callback applied to each loaded asset during [`batch_export`].
pub type BatchTransformFn = Box<dyn Fn(&SA) -> Result<()>>;

/// Batch-export all Spine JSON/skel files in `in_dir` into `out_dir`.
/// Optionally applies `transform` to each loaded asset before exporting.
pub fn batch_export(
    in_dir: &Path,
    out_dir: &Path,
    format: ExportFormat,
    transform: Option<BatchTransformFn>,
) -> Result<()> {
    vfs::create_dir_all(out_dir)?;

    let extensions = ["json", "skel", "spine"];
    let mut count = 0;

    for entry in vfs::read_dir(in_dir)? {
        let path = entry.path();
        if !entry.is_file() {
            continue;
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        if !extensions.contains(&ext.as_str()) {
            continue;
        }

        if crate::codec_v43::detect_skeleton_version(&path)
            .is_ok_and(|(version, _)| version == crate::codec_v43::SpineVersion::V41)
            && format != ExportFormat::Binary
        {
            eprintln!(
                "  skip {}: Spine 4.1 JSON export is not implemented",
                path.display()
            );
            continue;
        }

        // Try loading; skip files that fail (e.g. no companion atlas).
        let asset = match SA::load(&path, None) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("  skip {}: {e}", path.display());
                continue;
            }
        };

        // Apply optional transform
        if let Some(ref t) = transform {
            if let Err(e) = t(&asset) {
                eprintln!("  transform error {}: {e}", path.display());
                continue;
            }
        }

        // Find companion atlas in same directory
        let atlas_path = path.with_extension("atlas");
        let atlas_opt = if vfs::exists(&atlas_path) {
            Some(atlas_path.as_path())
        } else {
            None
        };

        let opts = ExportOptions {
            out_dir,
            format,
            copy_textures: true,
            atlas_path: atlas_opt,
        };

        match export(&asset, &path, opts) {
            Ok(files) => {
                count += 1;
                for f in files {
                    println!("  wrote {}", f.display());
                }
            }
            Err(e) => eprintln!("  export error {}: {e}", path.display()),
        }
    }

    println!("Batch complete: {count} skeleton(s) exported.");
    Ok(())
}
