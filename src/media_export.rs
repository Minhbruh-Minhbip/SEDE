//! Self-contained pure-Rust encoders for Spine Image & Video export:
//! - PNG (lossless RGB/RGBA with configurable compression)
//! - APNG (spec-compliant Animated PNG 1.0 with full alpha, per-frame timing & loop control)
//! - PSD (Adobe Photoshop v1 with per-slot named RGBA layers, Spine blend modes & PackBits RLE)
//! - JPEG (RGB with configurable quality 1..=100)
//! - AVI (RIFF AVI 1.0 with PNG/MPNG alpha, Motion-JPEG/MJPG, or uncompressed RAW DIB)
//! - MOV (QuickTime ISO BMFF with Apple PNG alpha, Photo-JPEG, or uncompressed RAW ARGB/RGB)
//! - MP4 (ISO BMFF with H.264/AVC Baseline I_PCM or optional FFmpeg libx264, plus Motion-JPEG)

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};
#[cfg(not(target_arch = "wasm32"))]
use std::io::Write;
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};

// ── Shared helpers ────────────────────────────────────────────────────────────

fn rgba_to_rgb(rgba: &[u8]) -> Vec<u8> {
    let px = rgba.len() / 4;
    let mut rgb = Vec::with_capacity(px * 3);
    for chunk in rgba.as_chunks::<4>().0 {
        rgb.push(chunk[0]);
        rgb.push(chunk[1]);
        rgb.push(chunk[2]);
    }
    rgb
}

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    let crc_start = out.len();
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let crc = crc32_ieee(&out[crc_start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

// ── 1. PNG Encoder ────────────────────────────────────────────────────────────

pub fn encode_png(
    rgba: &[u8],
    width: u32,
    height: u32,
    transparent: bool,
    compression: u32,
) -> Result<Vec<u8>, String> {
    let (comp, filter) = match compression.min(9) {
        0..=2 => (CompressionType::Fast, FilterType::Sub),
        3..=7 => (CompressionType::Default, FilterType::Adaptive),
        _ => (CompressionType::Best, FilterType::Adaptive),
    };
    let mut out = Vec::new();
    let encoder = PngEncoder::new_with_quality(&mut out, comp, filter);
    if transparent {
        encoder
            .write_image(rgba, width, height, ExtendedColorType::Rgba8)
            .map_err(|e| format!("PNG encode failed: {e}"))?;
    } else {
        let rgb = rgba_to_rgb(rgba);
        encoder
            .write_image(&rgb, width, height, ExtendedColorType::Rgb8)
            .map_err(|e| format!("PNG encode failed: {e}"))?;
    }
    Ok(out)
}

// ── 2. JPEG Encoder ───────────────────────────────────────────────────────────

pub fn encode_jpeg(rgba: &[u8], width: u32, height: u32, quality: u32) -> Result<Vec<u8>, String> {
    let rgb = rgba_to_rgb(rgba);
    let q = quality.clamp(1, 100) as u8;
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, q);
    encoder
        .encode(&rgb, width, height, ExtendedColorType::Rgb8)
        .map_err(|e| format!("JPEG encode failed: {e}"))?;
    Ok(out)
}

// ── 3. APNG Encoder ───────────────────────────────────────────────────────────

fn extract_png_ihdr_and_idat(png_bytes: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    const SIG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
    if png_bytes.len() < 8 || png_bytes[..8] != SIG {
        return Err("Invalid PNG stream while building APNG.".to_owned());
    }
    let mut pos = 8usize;
    let mut ihdr = None;
    let mut idat = Vec::new();
    while pos + 12 <= png_bytes.len() {
        let len = u32::from_be_bytes(png_bytes[pos..pos + 4].try_into().unwrap()) as usize;
        let ctype = &png_bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start.saturating_add(len);
        if data_end + 4 > png_bytes.len() {
            break;
        }
        let data = &png_bytes[data_start..data_end];
        if ctype == b"IHDR" {
            ihdr = Some(data.to_vec());
        } else if ctype == b"IDAT" {
            idat.extend_from_slice(data);
        } else if ctype == b"IEND" {
            break;
        }
        pos = data_end + 4;
    }
    let ihdr = ihdr.ok_or_else(|| "Missing IHDR chunk while building APNG.".to_owned())?;
    Ok((ihdr, idat))
}

/// Encode RGBA frames with `(rgba, delay_num, delay_den)` into a spec-compliant Animated PNG.
pub fn encode_apng(
    frames: &[(Vec<u8>, u16, u16)],
    width: u32,
    height: u32,
    transparent: bool,
    compression: u32,
    forever: bool,
) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err("APNG export requires at least one frame.".to_owned());
    }
    if frames.len() == 1 {
        return encode_png(&frames[0].0, width, height, transparent, compression);
    }

    let first_png = encode_png(&frames[0].0, width, height, transparent, compression)?;
    let (ihdr, first_idat) = extract_png_ihdr_and_idat(&first_png)?;

    let mut out = Vec::with_capacity(first_png.len() * frames.len());
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    write_png_chunk(&mut out, b"IHDR", &ihdr);

    // acTL: num_frames, num_plays (0 = infinite)
    let mut actl = [0u8; 8];
    actl[0..4].copy_from_slice(&(frames.len() as u32).to_be_bytes());
    actl[4..8].copy_from_slice(&(if forever { 0u32 } else { 1u32 }).to_be_bytes());
    write_png_chunk(&mut out, b"acTL", &actl);

    let mut seq: u32 = 0;
    let write_fctl = |dst: &mut Vec<u8>, seq_num: u32, delay_num: u16, delay_den: u16| {
        let mut fctl = [0u8; 26];
        fctl[0..4].copy_from_slice(&seq_num.to_be_bytes());
        fctl[4..8].copy_from_slice(&width.to_be_bytes());
        fctl[8..12].copy_from_slice(&height.to_be_bytes());
        // x_offset = 0, y_offset = 0
        fctl[20..22].copy_from_slice(&delay_num.to_be_bytes());
        fctl[22..24].copy_from_slice(&delay_den.to_be_bytes());
        fctl[24] = 1; // APNG_DISPOSE_OP_BACKGROUND
        fctl[25] = 0; // APNG_BLEND_OP_SOURCE
        write_png_chunk(dst, b"fcTL", &fctl);
    };

    // Frame 0 uses IDAT
    write_fctl(&mut out, seq, frames[0].1, frames[0].2);
    seq += 1;
    write_png_chunk(&mut out, b"IDAT", &first_idat);

    // Frames 1..N use fdAT
    for (rgba, delay_num, delay_den) in &frames[1..] {
        let png = encode_png(rgba, width, height, transparent, compression)?;
        let (_, idat) = extract_png_ihdr_and_idat(&png)?;
        write_fctl(&mut out, seq, *delay_num, *delay_den);
        seq += 1;
        let mut fdat = Vec::with_capacity(4 + idat.len());
        fdat.extend_from_slice(&seq.to_be_bytes());
        seq += 1;
        fdat.extend_from_slice(&idat);
        write_png_chunk(&mut out, b"fdAT", &fdat);
    }

    write_png_chunk(&mut out, b"IEND", &[]);
    Ok(out)
}

// ── 4. PSD (Adobe Photoshop v1) Layered Encoder ───────────────────────────────

pub struct PsdLayer {
    pub name: String,
    /// Spine blend mode: 0 = Normal, 1 = Additive, 2 = Multiply, 3 = Screen.
    pub blend_mode: i32,
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    /// Straight RGBA8 pixels (`width * height * 4`).
    pub rgba: Vec<u8>,
}

fn packbits_encode_row(src: &[u8], dst: &mut Vec<u8>) {
    let mut i = 0;
    let n = src.len();
    while i < n {
        // Check run of identical bytes
        let mut run = 1;
        while i + run < n && run < 128 && src[i + run] == src[i] {
            run += 1;
        }
        if run >= 3 {
            dst.push((257usize - run) as u8);
            dst.push(src[i]);
            i += run;
            continue;
        }
        // Literal run
        let lit_start = i;
        let mut lit = 0;
        while i < n && lit < 128 {
            let mut next_run = 1;
            while i + next_run < n && next_run < 3 && src[i + next_run] == src[i] {
                next_run += 1;
            }
            if next_run >= 3 && lit > 0 {
                break;
            }
            i += 1;
            lit += 1;
        }
        dst.push((lit - 1) as u8);
        dst.extend_from_slice(&src[lit_start..lit_start + lit]);
    }
}

/// Encode a single 8-bit planar channel using PSD PackBits RLE (compression = 1).
fn encode_psd_channel_rle(plane: &[u8], width: usize, height: usize) -> Vec<u8> {
    if width == 0 || height == 0 {
        return vec![0, 0]; // raw empty
    }
    let mut rows_encoded = Vec::with_capacity(plane.len() / 2 + 16);
    let mut row_counts = Vec::with_capacity(height);
    for y in 0..height {
        let start = rows_encoded.len();
        packbits_encode_row(&plane[y * width..(y + 1) * width], &mut rows_encoded);
        let row_len = rows_encoded.len() - start;
        if row_len > u16::MAX as usize {
            // Fallback to raw uncompressed if a huge scanline exceeds u16
            let mut raw = Vec::with_capacity(2 + plane.len());
            raw.extend_from_slice(&0u16.to_be_bytes());
            raw.extend_from_slice(plane);
            return raw;
        }
        row_counts.push(row_len as u16);
    }
    let mut out = Vec::with_capacity(2 + height * 2 + rows_encoded.len());
    out.extend_from_slice(&1u16.to_be_bytes()); // RLE PackBits
    for c in row_counts {
        out.extend_from_slice(&c.to_be_bytes());
    }
    out.extend_from_slice(&rows_encoded);
    out
}

fn spine_blend_to_psd_key(blend_mode: i32) -> &'static [u8; 4] {
    match blend_mode {
        1 => b"lddg", // Additive -> Linear Dodge (Add)
        2 => b"mul ", // Multiply
        3 => b"scrn", // Screen
        _ => b"norm", // Normal
    }
}

/// Trim a full-frame RGBA layer down to its tight non-transparent bounding box to keep PSD files compact.
pub fn make_trimmed_psd_layer(
    name: String,
    blend_mode: i32,
    frame_rgba: &[u8],
    frame_w: u32,
    frame_h: u32,
) -> Option<PsdLayer> {
    let fw = frame_w as usize;
    let fh = frame_h as usize;
    let mut min_x = fw;
    let mut min_y = fh;
    let mut max_x = 0usize;
    let mut max_y = 0usize;
    let mut any = false;
    for y in 0..fh {
        let row = y * fw;
        for x in 0..fw {
            if frame_rgba[(row + x) * 4 + 3] > 0 {
                any = true;
                if x < min_x {
                    min_x = x;
                }
                if x > max_x {
                    max_x = x;
                }
                if y < min_y {
                    min_y = y;
                }
                if y > max_y {
                    max_y = y;
                }
            }
        }
    }
    if !any {
        return None;
    }
    let lw = (max_x - min_x + 1) as u32;
    let lh = (max_y - min_y + 1) as u32;
    let mut cropped = Vec::with_capacity((lw * lh * 4) as usize);
    for y in min_y..=max_y {
        let start = (y * fw + min_x) * 4;
        let end = start + (lw as usize) * 4;
        cropped.extend_from_slice(&frame_rgba[start..end]);
    }
    Some(PsdLayer {
        name,
        blend_mode,
        left: min_x as i32,
        top: min_y as i32,
        width: lw,
        height: lh,
        rgba: cropped,
    })
}

pub fn encode_psd(
    width: u32,
    height: u32,
    layers: &[PsdLayer],
    composite_rgba: &[u8],
) -> Result<Vec<u8>, String> {
    if width == 0 || height == 0 || width > 30_000 || height > 30_000 {
        return Err(format!(
            "PSD dimensions {width}x{height} are outside Adobe PSD v1 limits (1..30000)."
        ));
    }

    let mut out = Vec::new();

    // 1. File Header Section (26 bytes)
    out.extend_from_slice(b"8BPS");
    out.extend_from_slice(&1u16.to_be_bytes()); // version 1
    out.extend_from_slice(&[0u8; 6]); // reserved
    out.extend_from_slice(&4u16.to_be_bytes()); // 4 channels: R, G, B, A
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&8u16.to_be_bytes()); // 8 bits per channel
    out.extend_from_slice(&3u16.to_be_bytes()); // RGB Color mode

    // 2. Color Mode Data Section (empty)
    out.extend_from_slice(&0u32.to_be_bytes());

    // 3. Image Resources Section (empty)
    out.extend_from_slice(&0u32.to_be_bytes());

    // 4. Layer and Mask Information Section
    let mut layer_info = Vec::new();
    let effective_layers: Vec<&PsdLayer> = layers.iter().collect();
    // Negative layer count indicates the composite alpha channel holds transparency
    let layer_count_i16 = -(effective_layers.len().min(i16::MAX as usize) as i16);
    layer_info.extend_from_slice(&layer_count_i16.to_be_bytes());

    // Pre-encode all layer channels so record byte sizes are exact
    struct EncodedLayerChannels {
        alpha: Vec<u8>,
        r: Vec<u8>,
        g: Vec<u8>,
        b: Vec<u8>,
    }
    let mut encoded_layers = Vec::with_capacity(effective_layers.len());

    for layer in &effective_layers {
        let lw = layer.width as usize;
        let lh = layer.height as usize;
        let px = lw * lh;
        let mut r_plane = Vec::with_capacity(px);
        let mut g_plane = Vec::with_capacity(px);
        let mut b_plane = Vec::with_capacity(px);
        let mut a_plane = Vec::with_capacity(px);
        for chunk in layer.rgba.as_chunks::<4>().0 {
            r_plane.push(chunk[0]);
            g_plane.push(chunk[1]);
            b_plane.push(chunk[2]);
            a_plane.push(chunk[3]);
        }
        let enc = EncodedLayerChannels {
            alpha: encode_psd_channel_rle(&a_plane, lw, lh),
            r: encode_psd_channel_rle(&r_plane, lw, lh),
            g: encode_psd_channel_rle(&g_plane, lw, lh),
            b: encode_psd_channel_rle(&b_plane, lw, lh),
        };

        let top = layer.top;
        let left = layer.left;
        let bottom = top + layer.height as i32;
        let right = left + layer.width as i32;
        layer_info.extend_from_slice(&top.to_be_bytes());
        layer_info.extend_from_slice(&left.to_be_bytes());
        layer_info.extend_from_slice(&bottom.to_be_bytes());
        layer_info.extend_from_slice(&right.to_be_bytes());

        layer_info.extend_from_slice(&4u16.to_be_bytes()); // 4 channels: -1, 0, 1, 2
        for (cid, data) in [
            (-1i16, &enc.alpha),
            (0i16, &enc.r),
            (1i16, &enc.g),
            (2i16, &enc.b),
        ] {
            layer_info.extend_from_slice(&cid.to_be_bytes());
            layer_info.extend_from_slice(&(data.len() as u32).to_be_bytes());
        }

        layer_info.extend_from_slice(b"8BIM");
        layer_info.extend_from_slice(spine_blend_to_psd_key(layer.blend_mode));
        layer_info.push(255); // opacity
        layer_info.push(0); // clipping: base
        layer_info.push(0x08); // visible, useful flags
        layer_info.push(0); // filler

        // Extra data field: mask(4) + blending ranges(4) + pascal name (padded to 4) + luni unicode block
        let mut extra = Vec::new();
        extra.extend_from_slice(&0u32.to_be_bytes()); // layer mask data
        extra.extend_from_slice(&0u32.to_be_bytes()); // layer blending ranges

        let ascii_name: Vec<u8> = layer
            .name
            .bytes()
            .take(255)
            .map(|b| if (32..127).contains(&b) { b } else { b'_' })
            .collect();
        extra.push(ascii_name.len() as u8);
        extra.extend_from_slice(&ascii_name);
        // Ensure Pascal string block itself is padded to multiple of 4 bytes
        while (extra.len() - 8) % 4 != 0 {
            extra.push(0);
        }

        // Unicode layer name tagged block ('luni')
        let utf16: Vec<u16> = layer.name.encode_utf16().collect();
        let mut luni_data = Vec::with_capacity(4 + utf16.len() * 2 + 2);
        luni_data.extend_from_slice(&(utf16.len() as u32).to_be_bytes());
        for u in utf16 {
            luni_data.extend_from_slice(&u.to_be_bytes());
        }
        while luni_data.len() % 4 != 0 {
            luni_data.push(0);
        }
        extra.extend_from_slice(b"8BIM");
        extra.extend_from_slice(b"luni");
        extra.extend_from_slice(&(luni_data.len() as u32).to_be_bytes());
        extra.extend_from_slice(&luni_data);

        layer_info.extend_from_slice(&(extra.len() as u32).to_be_bytes());
        layer_info.extend_from_slice(&extra);

        encoded_layers.push(enc);
    }

    for enc in &encoded_layers {
        layer_info.extend_from_slice(&enc.alpha);
        layer_info.extend_from_slice(&enc.r);
        layer_info.extend_from_slice(&enc.g);
        layer_info.extend_from_slice(&enc.b);
    }
    if layer_info.len() % 2 != 0 {
        layer_info.push(0);
    }

    let mut layer_mask_section = Vec::with_capacity(layer_info.len() + 8);
    layer_mask_section.extend_from_slice(&(layer_info.len() as u32).to_be_bytes());
    layer_mask_section.extend_from_slice(&layer_info);
    layer_mask_section.extend_from_slice(&0u32.to_be_bytes()); // global layer mask info

    out.extend_from_slice(&(layer_mask_section.len() as u32).to_be_bytes());
    out.extend_from_slice(&layer_mask_section);

    // 5. Image Data Section (merged composite: R, G, B, A planes)
    let w = width as usize;
    let h = height as usize;
    let px = w * h;
    let mut planes = [
        Vec::with_capacity(px),
        Vec::with_capacity(px),
        Vec::with_capacity(px),
        Vec::with_capacity(px),
    ];
    for chunk in composite_rgba.as_chunks::<4>().0 {
        planes[0].push(chunk[0]);
        planes[1].push(chunk[1]);
        planes[2].push(chunk[2]);
        planes[3].push(chunk[3]);
    }

    // Encode composite with PackBits RLE (compression = 1) for small files
    let mut comp_counts = Vec::with_capacity(4 * h);
    let mut comp_data = Vec::with_capacity(px);
    let mut use_rle = true;
    'outer: for plane in &planes {
        for y in 0..h {
            let start = comp_data.len();
            packbits_encode_row(&plane[y * w..(y + 1) * w], &mut comp_data);
            let row_len = comp_data.len() - start;
            if row_len > u16::MAX as usize {
                use_rle = false;
                break 'outer;
            }
            comp_counts.push(row_len as u16);
        }
    }
    if use_rle {
        out.extend_from_slice(&1u16.to_be_bytes());
        for c in comp_counts {
            out.extend_from_slice(&c.to_be_bytes());
        }
        out.extend_from_slice(&comp_data);
    } else {
        out.extend_from_slice(&0u16.to_be_bytes());
        for plane in &planes {
            out.extend_from_slice(plane);
        }
    }

    Ok(out)
}

// ── 5. AVI (RIFF AVI 1.0) Encoder ─────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AviEncoding {
    Png,
    Jpeg,
    Raw,
}

impl AviEncoding {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "jpeg" | "mjpeg" | "jpg" => Self::Jpeg,
            "raw" | "uncompressed" | "dib" => Self::Raw,
            _ => Self::Png,
        }
    }
}

fn encode_avi_raw_dib(rgba: &[u8], width: u32, height: u32, transparent: bool) -> Vec<u8> {
    let w = width as usize;
    let h = height as usize;
    if transparent {
        // Bottom-up 32-bit BGRA
        let mut out = Vec::with_capacity(w * h * 4);
        for y in (0..h).rev() {
            let row = y * w;
            for x in 0..w {
                let i = (row + x) * 4;
                out.push(rgba[i + 2]);
                out.push(rgba[i + 1]);
                out.push(rgba[i]);
                out.push(rgba[i + 3]);
            }
        }
        out
    } else {
        // Bottom-up 24-bit BGR with 4-byte scanline stride padding
        let row_bytes = w * 3;
        let stride = (row_bytes + 3) & !3;
        let pad = stride - row_bytes;
        let mut out = Vec::with_capacity(stride * h);
        for y in (0..h).rev() {
            let row = y * w;
            for x in 0..w {
                let i = (row + x) * 4;
                out.push(rgba[i + 2]);
                out.push(rgba[i + 1]);
                out.push(rgba[i]);
            }
            out.resize(out.len() + pad, 0);
        }
        out
    }
}

#[allow(clippy::too_many_arguments)]
pub fn encode_avi(
    frames: &[Vec<u8>],
    width: u32,
    height: u32,
    fps: u32,
    encoding: AviEncoding,
    transparent: bool,
    quality: u32,
    compression: u32,
) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err("AVI export requires at least one frame.".to_owned());
    }
    let fps = fps.max(1);
    let mut encoded_frames: Vec<Vec<u8>> = Vec::with_capacity(frames.len());
    let mut max_frame_size = 0usize;
    let mut total_payload: u64 = 0;

    for rgba in frames {
        let payload = match encoding {
            AviEncoding::Png => encode_png(rgba, width, height, transparent, compression)?,
            AviEncoding::Jpeg => encode_jpeg(rgba, width, height, quality)?,
            AviEncoding::Raw => encode_avi_raw_dib(rgba, width, height, transparent),
        };
        max_frame_size = max_frame_size.max(payload.len());
        total_payload += payload.len() as u64 + 16;
        if total_payload > 3_900_000_000 {
            return Err(
                "AVI file size exceeds the 4GB RIFF AVI limit. Try JPEG/PNG encoding, smaller Size, or MOV/MP4."
                    .to_owned(),
            );
        }
        encoded_frames.push(payload);
    }

    let (handler_fcc, bi_compression, bit_count, chunk_id): ([u8; 4], u32, u16, [u8; 4]) =
        match encoding {
            AviEncoding::Png => (
                *b"MPNG",
                u32::from_le_bytes(*b"MPNG"),
                if transparent { 32 } else { 24 },
                *b"00dc",
            ),
            AviEncoding::Jpeg => (*b"MJPG", u32::from_le_bytes(*b"MJPG"), 24, *b"00dc"),
            AviEncoding::Raw => (*b"DIB ", 0u32, if transparent { 32 } else { 24 }, *b"00db"),
        };

    let frame_count = encoded_frames.len() as u32;
    let us_per_frame = (1_000_000u32 / fps).max(1);
    let max_bytes_per_sec = (max_frame_size as u32).saturating_mul(fps);
    let bi_size_image = if encoding == AviEncoding::Raw {
        max_frame_size as u32
    } else {
        width
            .saturating_mul(height)
            .saturating_mul(u32::from(bit_count / 8))
    };

    // Build avih (56 bytes)
    let mut avih = Vec::with_capacity(56);
    avih.extend_from_slice(&us_per_frame.to_le_bytes());
    avih.extend_from_slice(&max_bytes_per_sec.to_le_bytes());
    avih.extend_from_slice(&0u32.to_le_bytes()); // dwPaddingGranularity
    avih.extend_from_slice(&0x0000_0110u32.to_le_bytes()); // AVIF_HASINDEX | AVIF_ISINTERLEAVED
    avih.extend_from_slice(&frame_count.to_le_bytes());
    avih.extend_from_slice(&0u32.to_le_bytes()); // dwInitialFrames
    avih.extend_from_slice(&1u32.to_le_bytes()); // dwStreams
    avih.extend_from_slice(&(max_frame_size as u32).to_le_bytes());
    avih.extend_from_slice(&width.to_le_bytes());
    avih.extend_from_slice(&height.to_le_bytes());
    avih.extend_from_slice(&[0u8; 16]); // reserved

    // Build strh (56 bytes)
    let mut strh = Vec::with_capacity(56);
    strh.extend_from_slice(b"vids");
    strh.extend_from_slice(&handler_fcc);
    strh.extend_from_slice(&0u32.to_le_bytes()); // dwFlags
    strh.extend_from_slice(&0u16.to_le_bytes()); // wPriority
    strh.extend_from_slice(&0u16.to_le_bytes()); // wLanguage
    strh.extend_from_slice(&0u32.to_le_bytes()); // dwInitialFrames
    strh.extend_from_slice(&1u32.to_le_bytes()); // dwScale
    strh.extend_from_slice(&fps.to_le_bytes()); // dwRate
    strh.extend_from_slice(&0u32.to_le_bytes()); // dwStart
    strh.extend_from_slice(&frame_count.to_le_bytes()); // dwLength
    strh.extend_from_slice(&(max_frame_size as u32).to_le_bytes());
    strh.extend_from_slice(&10_000u32.to_le_bytes()); // dwQuality
    strh.extend_from_slice(&0u32.to_le_bytes()); // dwSampleSize
    strh.extend_from_slice(&0i16.to_le_bytes());
    strh.extend_from_slice(&0i16.to_le_bytes());
    strh.extend_from_slice(&(width.min(i16::MAX as u32) as i16).to_le_bytes());
    strh.extend_from_slice(&(height.min(i16::MAX as u32) as i16).to_le_bytes());

    // Build strf (40 bytes BITMAPINFOHEADER)
    let mut strf = Vec::with_capacity(40);
    strf.extend_from_slice(&40u32.to_le_bytes());
    strf.extend_from_slice(&(width as i32).to_le_bytes());
    strf.extend_from_slice(&(height as i32).to_le_bytes());
    strf.extend_from_slice(&1u16.to_le_bytes()); // planes
    strf.extend_from_slice(&bit_count.to_le_bytes());
    strf.extend_from_slice(&bi_compression.to_le_bytes());
    strf.extend_from_slice(&bi_size_image.to_le_bytes());
    strf.extend_from_slice(&0i32.to_le_bytes());
    strf.extend_from_slice(&0i32.to_le_bytes());
    strf.extend_from_slice(&0u32.to_le_bytes());
    strf.extend_from_slice(&0u32.to_le_bytes());

    let make_chunk = |fcc: &[u8; 4], data: &[u8]| -> Vec<u8> {
        let mut v = Vec::with_capacity(8 + data.len() + (data.len() & 1));
        v.extend_from_slice(fcc);
        v.extend_from_slice(&(data.len() as u32).to_le_bytes());
        v.extend_from_slice(data);
        if data.len() & 1 != 0 {
            v.push(0);
        }
        v
    };
    let make_list = |list_type: &[u8; 4], body: &[u8]| -> Vec<u8> {
        let mut v = Vec::with_capacity(12 + body.len());
        v.extend_from_slice(b"LIST");
        v.extend_from_slice(&((4 + body.len()) as u32).to_le_bytes());
        v.extend_from_slice(list_type);
        v.extend_from_slice(body);
        v
    };

    let mut strl_body = Vec::new();
    strl_body.extend_from_slice(&make_chunk(b"strh", &strh));
    strl_body.extend_from_slice(&make_chunk(b"strf", &strf));
    let strl_list = make_list(b"strl", &strl_body);

    let mut hdrl_body = Vec::new();
    hdrl_body.extend_from_slice(&make_chunk(b"avih", &avih));
    hdrl_body.extend_from_slice(&strl_list);
    let hdrl_list = make_list(b"hdrl", &hdrl_body);

    // Build movi + idx1
    let mut movi_body = Vec::with_capacity(total_payload as usize);
    let mut idx1_body = Vec::with_capacity(encoded_frames.len() * 16);
    for payload in &encoded_frames {
        // Offset relative to start of "movi" FourCC (4 bytes before movi_body[0])
        let offset = (4 + movi_body.len()) as u32;
        movi_body.extend_from_slice(&chunk_id);
        movi_body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        movi_body.extend_from_slice(payload);
        if payload.len() & 1 != 0 {
            movi_body.push(0);
        }
        idx1_body.extend_from_slice(&chunk_id);
        idx1_body.extend_from_slice(&0x0000_0010u32.to_le_bytes()); // AVIIF_KEYFRAME
        idx1_body.extend_from_slice(&offset.to_le_bytes());
        idx1_body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    }
    let movi_list = make_list(b"movi", &movi_body);
    let idx1_chunk = make_chunk(b"idx1", &idx1_body);

    let riff_body_len = 4 + hdrl_list.len() + movi_list.len() + idx1_chunk.len();
    if riff_body_len > u32::MAX as usize {
        return Err("AVI file exceeds 4GB limit.".to_owned());
    }
    let mut out = Vec::with_capacity(8 + riff_body_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(riff_body_len as u32).to_le_bytes());
    out.extend_from_slice(b"AVI ");
    out.extend_from_slice(&hdrl_list);
    out.extend_from_slice(&movi_list);
    out.extend_from_slice(&idx1_chunk);
    Ok(out)
}

// ── 6. ISO BMFF / QuickTime Box Builder (shared by MOV & MP4) ─────────────────

fn qt_box(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let total = 8u32.saturating_add(payload.len() as u32);
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(fourcc);
    out.extend_from_slice(payload);
    out
}

fn qt_full_box(fourcc: &[u8; 4], version: u8, flags: u32, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + payload.len());
    body.push(version);
    body.push(((flags >> 16) & 0xFF) as u8);
    body.push(((flags >> 8) & 0xFF) as u8);
    body.push((flags & 0xFF) as u8);
    body.extend_from_slice(payload);
    qt_box(fourcc, &body)
}

fn build_video_sample_entry(
    fourcc: &[u8; 4],
    width: u16,
    height: u16,
    compressor_name: &str,
    depth: u16,
    extra_boxes: &[u8],
) -> Vec<u8> {
    let mut body = Vec::with_capacity(78 + extra_boxes.len());
    body.extend_from_slice(&[0u8; 6]); // reserved
    body.extend_from_slice(&1u16.to_be_bytes()); // data_reference_index
    body.extend_from_slice(&0u16.to_be_bytes()); // pre_defined / version
    body.extend_from_slice(&0u16.to_be_bytes()); // revision
    body.extend_from_slice(&[0u8; 12]); // vendor + temporal/spatial quality
    body.extend_from_slice(&width.to_be_bytes());
    body.extend_from_slice(&height.to_be_bytes());
    body.extend_from_slice(&0x0048_0000u32.to_be_bytes()); // horiz resolution 72 dpi
    body.extend_from_slice(&0x0048_0000u32.to_be_bytes()); // vert resolution 72 dpi
    body.extend_from_slice(&0u32.to_be_bytes()); // data_size
    body.extend_from_slice(&1u16.to_be_bytes()); // frame_count
    let mut name_buf = [0u8; 32];
    let nb = compressor_name.as_bytes();
    let nlen = nb.len().min(31);
    name_buf[0] = nlen as u8;
    name_buf[1..1 + nlen].copy_from_slice(&nb[..nlen]);
    body.extend_from_slice(&name_buf);
    body.extend_from_slice(&depth.to_be_bytes()); // 24 = RGB, 32 = RGBA
    body.extend_from_slice(&(-1i16).to_be_bytes()); // color table ID = -1 (default)
    body.extend_from_slice(extra_boxes);
    qt_box(fourcc, &body)
}

fn build_isobmff_video(
    ftyp_payload: &[u8],
    is_quicktime: bool,
    width: u32,
    height: u32,
    fps: u32,
    sample_entry: &[u8],
    samples: &[Vec<u8>],
) -> Result<Vec<u8>, String> {
    let fps = fps.max(1);
    let timescale: u32 = fps.saturating_mul(100);
    let sample_delta: u32 = 100;
    let total_samples = samples.len() as u32;
    let duration: u32 = total_samples.saturating_mul(sample_delta);

    let ftyp = qt_box(b"ftyp", ftyp_payload);

    // Helper to build `moov` given the absolute byte offset of `mdat` payload start
    let build_moov = |mdat_data_offset: u64, use_co64: bool| -> Vec<u8> {
        // mvhd (version 0, 96 bytes payload)
        let mut mvhd_p = Vec::with_capacity(96);
        mvhd_p.extend_from_slice(&0u32.to_be_bytes()); // creation
        mvhd_p.extend_from_slice(&0u32.to_be_bytes()); // modification
        mvhd_p.extend_from_slice(&timescale.to_be_bytes());
        mvhd_p.extend_from_slice(&duration.to_be_bytes());
        mvhd_p.extend_from_slice(&0x0001_0000u32.to_be_bytes()); // rate 1.0
        mvhd_p.extend_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
        mvhd_p.extend_from_slice(&[0u8; 10]); // reserved
                                              // unity 3x3 matrix
        for val in [
            0x0001_0000u32,
            0,
            0,
            0,
            0x0001_0000u32,
            0,
            0,
            0,
            0x4000_0000u32,
        ] {
            mvhd_p.extend_from_slice(&val.to_be_bytes());
        }
        mvhd_p.extend_from_slice(&[0u8; 24]); // pre_defined
        mvhd_p.extend_from_slice(&2u32.to_be_bytes()); // next_track_ID
        let mvhd = qt_full_box(b"mvhd", 0, 0, &mvhd_p);

        // tkhd (version 0, flags = 3: enabled + in_movie)
        let mut tkhd_p = Vec::with_capacity(80);
        tkhd_p.extend_from_slice(&0u32.to_be_bytes()); // creation
        tkhd_p.extend_from_slice(&0u32.to_be_bytes()); // modification
        tkhd_p.extend_from_slice(&1u32.to_be_bytes()); // track_ID
        tkhd_p.extend_from_slice(&0u32.to_be_bytes()); // reserved
        tkhd_p.extend_from_slice(&duration.to_be_bytes());
        tkhd_p.extend_from_slice(&[0u8; 8]); // reserved
        tkhd_p.extend_from_slice(&0u16.to_be_bytes()); // layer
        tkhd_p.extend_from_slice(&0u16.to_be_bytes()); // alternate_group
        tkhd_p.extend_from_slice(&0u16.to_be_bytes()); // volume (0 for video)
        tkhd_p.extend_from_slice(&0u16.to_be_bytes()); // reserved
        for val in [
            0x0001_0000u32,
            0,
            0,
            0,
            0x0001_0000u32,
            0,
            0,
            0,
            0x4000_0000u32,
        ] {
            tkhd_p.extend_from_slice(&val.to_be_bytes());
        }
        tkhd_p.extend_from_slice(&(width << 16).to_be_bytes()); // 16.16 fixed
        tkhd_p.extend_from_slice(&(height << 16).to_be_bytes()); // 16.16 fixed
        let tkhd = qt_full_box(b"tkhd", 0, 3, &tkhd_p);

        // mdhd (version 0)
        let mut mdhd_p = Vec::with_capacity(20);
        mdhd_p.extend_from_slice(&0u32.to_be_bytes());
        mdhd_p.extend_from_slice(&0u32.to_be_bytes());
        mdhd_p.extend_from_slice(&timescale.to_be_bytes());
        mdhd_p.extend_from_slice(&duration.to_be_bytes());
        mdhd_p.extend_from_slice(&0x55C4u16.to_be_bytes()); // language 'und'
        mdhd_p.extend_from_slice(&0u16.to_be_bytes());
        let mdhd = qt_full_box(b"mdhd", 0, 0, &mdhd_p);

        // hdlr
        let mut hdlr_p = Vec::new();
        if is_quicktime {
            hdlr_p.extend_from_slice(b"mhlr");
        } else {
            hdlr_p.extend_from_slice(&0u32.to_be_bytes());
        }
        hdlr_p.extend_from_slice(b"vide");
        hdlr_p.extend_from_slice(&[0u8; 12]);
        if is_quicktime {
            let nm = b"VideoHandler";
            hdlr_p.push(nm.len() as u8);
            hdlr_p.extend_from_slice(nm);
        } else {
            hdlr_p.extend_from_slice(b"VideoHandler\0");
        }
        let hdlr = qt_full_box(b"hdlr", 0, 0, &hdlr_p);

        // vmhd (flags = 1)
        let vmhd = qt_full_box(b"vmhd", 0, 1, &[0u8; 8]);

        // dinf -> dref -> url / alis (self-contained, flags = 1)
        let ref_entry = if is_quicktime {
            qt_full_box(b"alis", 0, 1, &[])
        } else {
            qt_full_box(b"url ", 0, 1, &[])
        };
        let mut dref_p = Vec::with_capacity(4 + ref_entry.len());
        dref_p.extend_from_slice(&1u32.to_be_bytes());
        dref_p.extend_from_slice(&ref_entry);
        let dref = qt_full_box(b"dref", 0, 0, &dref_p);
        let dinf = qt_box(b"dinf", &dref);

        // stsd
        let mut stsd_p = Vec::with_capacity(4 + sample_entry.len());
        stsd_p.extend_from_slice(&1u32.to_be_bytes());
        stsd_p.extend_from_slice(sample_entry);
        let stsd = qt_full_box(b"stsd", 0, 0, &stsd_p);

        // stts (all frames same duration)
        let mut stts_p = Vec::with_capacity(12);
        stts_p.extend_from_slice(&1u32.to_be_bytes());
        stts_p.extend_from_slice(&total_samples.to_be_bytes());
        stts_p.extend_from_slice(&sample_delta.to_be_bytes());
        let stts = qt_full_box(b"stts", 0, 0, &stts_p);

        // stss (every frame is a sync / key frame)
        let mut stss_p = Vec::with_capacity(4 + samples.len() * 4);
        stss_p.extend_from_slice(&total_samples.to_be_bytes());
        for i in 1..=total_samples {
            stss_p.extend_from_slice(&i.to_be_bytes());
        }
        let stss = qt_full_box(b"stss", 0, 0, &stss_p);

        // stsc (1 chunk containing all samples)
        let mut stsc_p = Vec::with_capacity(16);
        stsc_p.extend_from_slice(&1u32.to_be_bytes());
        stsc_p.extend_from_slice(&1u32.to_be_bytes()); // first_chunk
        stsc_p.extend_from_slice(&total_samples.to_be_bytes()); // samples_per_chunk
        stsc_p.extend_from_slice(&1u32.to_be_bytes()); // sample_description_index
        let stsc = qt_full_box(b"stsc", 0, 0, &stsc_p);

        // stsz
        let mut stsz_p = Vec::with_capacity(8 + samples.len() * 4);
        stsz_p.extend_from_slice(&0u32.to_be_bytes()); // variable sample size
        stsz_p.extend_from_slice(&total_samples.to_be_bytes());
        for s in samples {
            stsz_p.extend_from_slice(&(s.len() as u32).to_be_bytes());
        }
        let stsz = qt_full_box(b"stsz", 0, 0, &stsz_p);

        // stco or co64
        let chunk_off_box = if use_co64 {
            let mut co64_p = Vec::with_capacity(12);
            co64_p.extend_from_slice(&1u32.to_be_bytes());
            co64_p.extend_from_slice(&mdat_data_offset.to_be_bytes());
            qt_full_box(b"co64", 0, 0, &co64_p)
        } else {
            let mut stco_p = Vec::with_capacity(8);
            stco_p.extend_from_slice(&1u32.to_be_bytes());
            stco_p.extend_from_slice(&(mdat_data_offset as u32).to_be_bytes());
            qt_full_box(b"stco", 0, 0, &stco_p)
        };

        let mut stbl_p = Vec::new();
        stbl_p.extend_from_slice(&stsd);
        stbl_p.extend_from_slice(&stts);
        stbl_p.extend_from_slice(&stss);
        stbl_p.extend_from_slice(&stsc);
        stbl_p.extend_from_slice(&stsz);
        stbl_p.extend_from_slice(&chunk_off_box);
        let stbl = qt_box(b"stbl", &stbl_p);

        let mut minf_p = Vec::new();
        minf_p.extend_from_slice(&vmhd);
        minf_p.extend_from_slice(&dinf);
        minf_p.extend_from_slice(&stbl);
        let minf = qt_box(b"minf", &minf_p);

        let mut mdia_p = Vec::new();
        mdia_p.extend_from_slice(&mdhd);
        mdia_p.extend_from_slice(&hdlr);
        mdia_p.extend_from_slice(&minf);
        let mdia = qt_box(b"mdia", &mdia_p);

        let mut trak_p = Vec::new();
        trak_p.extend_from_slice(&tkhd);
        trak_p.extend_from_slice(&mdia);
        let trak = qt_box(b"trak", &trak_p);

        let mut moov_p = Vec::new();
        moov_p.extend_from_slice(&mvhd);
        moov_p.extend_from_slice(&trak);
        qt_box(b"moov", &moov_p)
    };

    let mdat_payload_len: u64 = samples.iter().map(|s| s.len() as u64).sum();
    let use_mdat64 = mdat_payload_len + 8 > u32::MAX as u64;
    let mdat_hdr_len: u64 = if use_mdat64 { 16 } else { 8 };

    // Two-pass fast-start layout: ftyp + moov + mdat
    let probe_moov = build_moov(0, false);
    let mdat_data_offset = (ftyp.len() + probe_moov.len()) as u64 + mdat_hdr_len;
    let use_co64 = mdat_data_offset > u32::MAX as u64;
    let final_moov = if use_co64 {
        let probe64 = build_moov(0, true);
        let off64 = (ftyp.len() + probe64.len()) as u64 + mdat_hdr_len;
        build_moov(off64, true)
    } else {
        build_moov(mdat_data_offset, false)
    };

    let total_size =
        ftyp.len() + final_moov.len() + mdat_hdr_len as usize + mdat_payload_len as usize;
    let mut out = Vec::with_capacity(total_size);
    out.extend_from_slice(&ftyp);
    out.extend_from_slice(&final_moov);
    if use_mdat64 {
        out.extend_from_slice(&1u32.to_be_bytes());
        out.extend_from_slice(b"mdat");
        out.extend_from_slice(&(mdat_payload_len + 16).to_be_bytes());
    } else {
        out.extend_from_slice(&((mdat_payload_len + 8) as u32).to_be_bytes());
        out.extend_from_slice(b"mdat");
    }
    for s in samples {
        out.extend_from_slice(s);
    }
    Ok(out)
}

// ── 7. MOV (QuickTime) Encoder ────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MovEncoding {
    Png,
    Jpeg,
    Raw,
}

impl MovEncoding {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "jpeg" | "mjpeg" | "jpg" | "photo-jpeg" => Self::Jpeg,
            "raw" | "uncompressed" => Self::Raw,
            _ => Self::Png,
        }
    }
}

fn encode_mov_raw(rgba: &[u8], transparent: bool) -> Vec<u8> {
    if transparent {
        // QuickTime 'raw ' 32-bit is big-endian ARGB top-to-bottom
        let mut out = Vec::with_capacity(rgba.len());
        for c in rgba.as_chunks::<4>().0 {
            out.push(c[3]);
            out.push(c[0]);
            out.push(c[1]);
            out.push(c[2]);
        }
        out
    } else {
        rgba_to_rgb(rgba)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn encode_mov(
    frames: &[Vec<u8>],
    width: u32,
    height: u32,
    fps: u32,
    encoding: MovEncoding,
    transparent: bool,
    quality: u32,
    compression: u32,
) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err("MOV export requires at least one frame.".to_owned());
    }
    let mut samples = Vec::with_capacity(frames.len());
    for rgba in frames {
        let s = match encoding {
            MovEncoding::Png => encode_png(rgba, width, height, transparent, compression)?,
            MovEncoding::Jpeg => encode_jpeg(rgba, width, height, quality)?,
            MovEncoding::Raw => encode_mov_raw(rgba, transparent),
        };
        samples.push(s);
    }

    let (fourcc, name, depth): (&[u8; 4], &str, u16) = match encoding {
        MovEncoding::Png => (b"png ", "PNG", if transparent { 32 } else { 24 }),
        MovEncoding::Jpeg => (b"jpeg", "Photo - JPEG", 24),
        MovEncoding::Raw => (b"raw ", "None", if transparent { 32 } else { 24 }),
    };
    let sample_entry = build_video_sample_entry(
        fourcc,
        width.min(u16::MAX as u32) as u16,
        height.min(u16::MAX as u32) as u16,
        name,
        depth,
        &[],
    );

    let mut ftyp_p = Vec::with_capacity(12);
    ftyp_p.extend_from_slice(b"qt  ");
    ftyp_p.extend_from_slice(&0x0000_0200u32.to_be_bytes());
    ftyp_p.extend_from_slice(b"qt  ");

    build_isobmff_video(&ftyp_p, true, width, height, fps, &sample_entry, &samples)
}

// ── 8. MP4 (H.264/AVC Baseline I_PCM + optional FFmpeg + MJPEG) Encoder ───────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mp4Encoding {
    H264,
    Mjpeg,
}

impl Mp4Encoding {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "mjpeg" | "jpeg" | "jpg" => Self::Mjpeg,
            _ => Self::H264,
        }
    }
}

struct BitWriter {
    bytes: Vec<u8>,
    cur: u8,
    bits_used: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            bytes: Vec::new(),
            cur: 0,
            bits_used: 0,
        }
    }

    #[inline]
    fn write_bit(&mut self, bit: u8) {
        self.cur = (self.cur << 1) | (bit & 1);
        self.bits_used += 1;
        if self.bits_used == 8 {
            self.bytes.push(self.cur);
            self.cur = 0;
            self.bits_used = 0;
        }
    }

    fn write_bits(&mut self, value: u32, count: u8) {
        for i in (0..count).rev() {
            self.write_bit(((value >> i) & 1) as u8);
        }
    }

    /// Exp-Golomb unsigned `ue(v)`
    fn write_ue(&mut self, val: u32) {
        let code_num = val + 1;
        let bits = 32 - code_num.leading_zeros();
        let leading_zeros = (bits - 1) as u8;
        for _ in 0..leading_zeros {
            self.write_bit(0);
        }
        self.write_bits(code_num, bits as u8);
    }

    /// Exp-Golomb signed `se(v)`
    fn write_se(&mut self, val: i32) {
        let mapped = if val <= 0 {
            (-val * 2) as u32
        } else {
            (val * 2 - 1) as u32
        };
        self.write_ue(mapped);
    }

    fn byte_align_zeros(&mut self) {
        if self.bits_used > 0 {
            self.cur <<= 8 - self.bits_used;
            self.bytes.push(self.cur);
            self.cur = 0;
            self.bits_used = 0;
        }
    }

    fn write_raw_bytes_aligned(&mut self, data: &[u8]) {
        self.byte_align_zeros();
        self.bytes.extend_from_slice(data);
    }

    fn write_rbsp_trailing_bits(&mut self) {
        self.write_bit(1);
        self.byte_align_zeros();
    }

    fn into_nal_with_epb(self, nal_header: u8) -> Vec<u8> {
        let mut nal = Vec::with_capacity(1 + self.bytes.len() + self.bytes.len() / 128);
        nal.push(nal_header);
        let mut zero_run = 0u32;
        for b in self.bytes {
            if zero_run >= 2 && b <= 3 {
                nal.push(0x03); // Emulation prevention three byte
                zero_run = 0;
            }
            nal.push(b);
            if b == 0 {
                zero_run += 1;
            } else {
                zero_run = 0;
            }
        }
        nal
    }
}

fn build_h264_sps(even_w: u32, even_h: u32) -> Vec<u8> {
    let mb_w = even_w.div_ceil(16);
    let mb_h = even_h.div_ceil(16);
    let crop_right = (mb_w * 16 - even_w) / 2;
    let crop_bottom = (mb_h * 16 - even_h) / 2;
    let has_crop = crop_right > 0 || crop_bottom > 0;
    let level_idc: u32 = if mb_w * mb_h > 8192 { 51 } else { 41 };

    let mut bw = BitWriter::new();
    bw.write_bits(66, 8); // profile_idc = 66 (Baseline)
    bw.write_bits(0xC0, 8); // constraint_set0_flag=1, constraint_set1_flag=1
    bw.write_bits(level_idc, 8);
    bw.write_ue(0); // seq_parameter_set_id
    bw.write_ue(0); // log2_max_frame_num_minus4 (4 bits frame_num)
    bw.write_ue(2); // pic_order_cnt_type = 2
    bw.write_ue(1); // max_num_ref_frames
    bw.write_bit(0); // gaps_in_frame_num_value_allowed_flag
    bw.write_ue(mb_w - 1);
    bw.write_ue(mb_h - 1);
    bw.write_bit(1); // frame_mbs_only_flag = 1 (progressive)
    bw.write_bit(1); // direct_8x8_inference_flag = 1
    if has_crop {
        bw.write_bit(1); // frame_cropping_flag
        bw.write_ue(0); // left
        bw.write_ue(crop_right);
        bw.write_ue(0); // top
        bw.write_ue(crop_bottom);
    } else {
        bw.write_bit(0);
    }
    bw.write_bit(0); // vui_parameters_present_flag
    bw.write_rbsp_trailing_bits();
    bw.into_nal_with_epb(0x67) // nal_ref_idc=3, nal_unit_type=7 (SPS)
}

fn build_h264_pps() -> Vec<u8> {
    let mut bw = BitWriter::new();
    bw.write_ue(0); // pic_parameter_set_id
    bw.write_ue(0); // seq_parameter_set_id
    bw.write_bit(0); // entropy_coding_mode_flag = 0 (CAVLC)
    bw.write_bit(0); // bottom_field_pic_order_in_frame_present_flag
    bw.write_ue(0); // num_slice_groups_minus1
    bw.write_ue(0); // num_ref_idx_l0_default_active_minus1
    bw.write_ue(0); // num_ref_idx_l1_default_active_minus1
    bw.write_bit(0); // weighted_pred_flag
    bw.write_bits(0, 2); // weighted_bipred_idc
    bw.write_se(0); // pic_init_qp_minus26
    bw.write_se(0); // pic_init_qs_minus26
    bw.write_se(0); // chroma_qp_index_offset
    bw.write_bit(0); // deblocking_filter_control_present_flag
    bw.write_bit(0); // constrained_intra_pred_flag
    bw.write_bit(0); // redundant_pic_cnt_present_flag
    bw.write_rbsp_trailing_bits();
    bw.into_nal_with_epb(0x68) // nal_ref_idc=3, nal_unit_type=8 (PPS)
}

fn encode_h264_ipcm_idr_avcc(
    rgba: &[u8],
    src_w: u32,
    src_h: u32,
    even_w: u32,
    even_h: u32,
    frame_idx: usize,
) -> Vec<u8> {
    let sw = src_w as usize;
    let sh = src_h as usize;
    let mb_w = even_w.div_ceil(16) as usize;
    let mb_h = even_h.div_ceil(16) as usize;
    let pad_w = mb_w * 16;
    let pad_h = mb_h * 16;

    // Convert RGBA -> YUV 4:2:0 (BT.601 studio range 16..235 / 16..240)
    let mut y_plane = vec![16u8; pad_w * pad_h];
    let uv_w = pad_w / 2;
    let uv_h = pad_h / 2;
    let mut cb_plane = vec![128u8; uv_w * uv_h];
    let mut cr_plane = vec![128u8; uv_w * uv_h];

    let sample_rgb = |x: usize, y: usize| -> (i32, i32, i32) {
        let sx = x.min(sw.saturating_sub(1));
        let sy = y.min(sh.saturating_sub(1));
        let i = (sy * sw + sx) * 4;
        (
            i32::from(rgba[i]),
            i32::from(rgba[i + 1]),
            i32::from(rgba[i + 2]),
        )
    };

    for y in 0..pad_h {
        let row = y * pad_w;
        for x in 0..pad_w {
            let (r, g, b) = sample_rgb(x, y);
            let yv = ((66 * r + 129 * g + 25 * b + 128) >> 8) + 16;
            y_plane[row + x] = yv.clamp(16, 235) as u8;
        }
    }
    for cy in 0..uv_h {
        let y0 = cy * 2;
        let y1 = y0 + 1;
        let crow = cy * uv_w;
        for cx in 0..uv_w {
            let x0 = cx * 2;
            let x1 = x0 + 1;
            let (r00, g00, b00) = sample_rgb(x0, y0);
            let (r10, g10, b10) = sample_rgb(x1, y0);
            let (r01, g01, b01) = sample_rgb(x0, y1);
            let (r11, g11, b11) = sample_rgb(x1, y1);
            let r = (r00 + r10 + r01 + r11 + 2) >> 2;
            let g = (g00 + g10 + g01 + g11 + 2) >> 2;
            let b = (b00 + b10 + b01 + b11 + 2) >> 2;
            let cb = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
            let cr = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
            cb_plane[crow + cx] = cb.clamp(16, 240) as u8;
            cr_plane[crow + cx] = cr.clamp(16, 240) as u8;
        }
    }

    let mut bw = BitWriter::new();
    // IDR Slice Header
    bw.write_ue(0); // first_mb_in_slice
    bw.write_ue(7); // slice_type = 7 (I slice, all macroblocks intra)
    bw.write_ue(0); // pic_parameter_set_id
    bw.write_bits(0, 4); // frame_num = 0 (always 0 for IDR)
    bw.write_ue((frame_idx & 1) as u32); // idr_pic_id alternates 0/1
    bw.write_bit(0); // dec_ref_pic_marking: no_output_of_prior_pics_flag
    bw.write_bit(0); // dec_ref_pic_marking: long_term_reference_flag
    bw.write_se(0); // slice_qp_delta

    let mut mb_buf = [0u8; 384];
    for mby in 0..mb_h {
        for mbx in 0..mb_w {
            bw.write_ue(25); // mb_type = 25 (I_PCM)
                             // Copy 16x16 Y
            let mut k = 0;
            for r in 0..16 {
                let src = (mby * 16 + r) * pad_w + mbx * 16;
                mb_buf[k..k + 16].copy_from_slice(&y_plane[src..src + 16]);
                k += 16;
            }
            // Copy 8x8 Cb
            for r in 0..8 {
                let src = (mby * 8 + r) * uv_w + mbx * 8;
                mb_buf[k..k + 8].copy_from_slice(&cb_plane[src..src + 8]);
                k += 8;
            }
            // Copy 8x8 Cr
            for r in 0..8 {
                let src = (mby * 8 + r) * uv_w + mbx * 8;
                mb_buf[k..k + 8].copy_from_slice(&cr_plane[src..src + 8]);
                k += 8;
            }
            bw.write_raw_bytes_aligned(&mb_buf);
        }
    }
    bw.write_rbsp_trailing_bits();
    let nal = bw.into_nal_with_epb(0x65); // nal_ref_idc=3, nal_unit_type=5 (IDR slice)

    // AVCC length-prefixed NAL unit
    let mut avcc_sample = Vec::with_capacity(4 + nal.len());
    avcc_sample.extend_from_slice(&(nal.len() as u32).to_be_bytes());
    avcc_sample.extend_from_slice(&nal);
    avcc_sample
}

#[cfg(target_arch = "wasm32")]
fn try_encode_mp4_via_ffmpeg(
    _frames: &[Vec<u8>],
    _width: u32,
    _height: u32,
    _fps: u32,
    _quality: u32,
) -> Option<Vec<u8>> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn try_encode_mp4_via_ffmpeg(
    frames: &[Vec<u8>],
    width: u32,
    height: u32,
    fps: u32,
    quality: u32,
) -> Option<Vec<u8>> {
    // Map quality 1..100 -> x264 CRF 36..14
    let crf = (36.0 - (quality.clamp(1, 100) as f32 / 100.0) * 22.0).round() as u32;
    let tmp = std::env::temp_dir().join(format!(
        "spine-toolkit-mp4-{}-{}.mp4",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let mut child = Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            &format!("{width}x{height}"),
            "-r",
            &fps.to_string(),
            "-i",
            "pipe:0",
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            "-c:v",
            "libx264",
            "-crf",
            &crf.to_string(),
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ])
        .arg(&tmp)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        for f in frames {
            if stdin.write_all(f).is_err() {
                let _ = child.kill();
                let _ = std::fs::remove_file(&tmp);
                return None;
            }
        }
    }
    let status = child.wait().ok()?;
    if !status.success() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
    let bytes = std::fs::read(&tmp).ok();
    let _ = std::fs::remove_file(&tmp);
    bytes.filter(|b| b.len() >= 32)
}

pub fn encode_mp4(
    frames: &[Vec<u8>],
    width: u32,
    height: u32,
    fps: u32,
    encoding: Mp4Encoding,
    quality: u32,
) -> Result<Vec<u8>, String> {
    if frames.is_empty() {
        return Err("MP4 export requires at least one frame.".to_owned());
    }
    let fps = fps.max(1);

    if encoding == Mp4Encoding::H264 {
        // Use FFmpeg libx264 when available on PATH for high compression; fall back seamlessly to pure-Rust H.264 I_PCM
        if let Some(bytes) = try_encode_mp4_via_ffmpeg(frames, width, height, fps, quality) {
            return Ok(bytes);
        }

        let even_w = (width + 1) & !1;
        let even_h = (height + 1) & !1;
        let sps = build_h264_sps(even_w, even_h);
        let pps = build_h264_pps();

        let mut samples = Vec::with_capacity(frames.len());
        for (idx, rgba) in frames.iter().enumerate() {
            samples.push(encode_h264_ipcm_idr_avcc(
                rgba, width, height, even_w, even_h, idx,
            ));
        }

        // Build avcC box
        let mut avcc_p = Vec::with_capacity(11 + sps.len() + pps.len());
        avcc_p.push(1); // configurationVersion
        avcc_p.push(sps[1]); // AVCProfileIndication (66)
        avcc_p.push(sps[2]); // profile_compatibility (0xC0)
        avcc_p.push(sps[3]); // AVCLevelIndication
        avcc_p.push(0xFF); // lengthSizeMinusOne = 3 (4-byte NAL lengths)
        avcc_p.push(0xE1); // numOfSequenceParameterSets = 1
        avcc_p.extend_from_slice(&(sps.len() as u16).to_be_bytes());
        avcc_p.extend_from_slice(&sps);
        avcc_p.push(1); // numOfPictureParameterSets = 1
        avcc_p.extend_from_slice(&(pps.len() as u16).to_be_bytes());
        avcc_p.extend_from_slice(&pps);
        let avcc = qt_box(b"avcC", &avcc_p);

        let sample_entry = build_video_sample_entry(
            b"avc1",
            even_w.min(u16::MAX as u32) as u16,
            even_h.min(u16::MAX as u32) as u16,
            "AVC Coding",
            24,
            &avcc,
        );

        let mut ftyp_p = Vec::with_capacity(24);
        ftyp_p.extend_from_slice(b"isom");
        ftyp_p.extend_from_slice(&0x0000_0200u32.to_be_bytes());
        ftyp_p.extend_from_slice(b"isom");
        ftyp_p.extend_from_slice(b"iso2");
        ftyp_p.extend_from_slice(b"avc1");
        ftyp_p.extend_from_slice(b"mp41");

        return build_isobmff_video(&ftyp_p, false, even_w, even_h, fps, &sample_entry, &samples);
    }

    // Mp4Encoding::Mjpeg (mp4v + esds objectTypeIndication 0x6C = JPEG)
    let mut samples = Vec::with_capacity(frames.len());
    let mut max_sz = 0u32;
    let mut sum_sz = 0u64;
    for rgba in frames {
        let jpg = encode_jpeg(rgba, width, height, quality)?;
        max_sz = max_sz.max(jpg.len() as u32);
        sum_sz += jpg.len() as u64;
        samples.push(jpg);
    }
    let avg_bitrate = ((sum_sz * 8 * u64::from(fps)) / (frames.len() as u64).max(1)) as u32;
    let max_bitrate = max_sz.saturating_mul(8).saturating_mul(fps);

    // ES_Descriptor for ISO/IEC 14496-14 JPEG-in-MP4 (objectTypeIndication = 0x6C)
    let mut esds_p = Vec::new();
    esds_p.push(0x03); // ES_DescrTag
    esds_p.push(23); // length
    esds_p.extend_from_slice(&1u16.to_be_bytes()); // ES_ID
    esds_p.push(0x00); // flags
    esds_p.push(0x04); // DecoderConfigDescrTag
    esds_p.push(15); // length
    esds_p.push(0x6C); // objectTypeIndication = JPEG (108)
    esds_p.push(0x11); // streamType = visual (4 << 2 | 1)
    esds_p.extend_from_slice(&[0x00, 0x00, 0x00]); // bufferSizeDB
    esds_p.extend_from_slice(&max_bitrate.to_be_bytes());
    esds_p.extend_from_slice(&avg_bitrate.to_be_bytes());
    esds_p.push(0x06); // SLConfigDescrTag
    esds_p.push(1);
    esds_p.push(0x02); // predefined = MP4
    let esds = qt_full_box(b"esds", 0, 0, &esds_p);

    let sample_entry = build_video_sample_entry(
        b"mp4v",
        width.min(u16::MAX as u32) as u16,
        height.min(u16::MAX as u32) as u16,
        "Motion JPEG",
        24,
        &esds,
    );

    let mut ftyp_p = Vec::with_capacity(20);
    ftyp_p.extend_from_slice(b"isom");
    ftyp_p.extend_from_slice(&0x0000_0200u32.to_be_bytes());
    ftyp_p.extend_from_slice(b"isom");
    ftyp_p.extend_from_slice(b"iso2");
    ftyp_p.extend_from_slice(b"mp41");

    build_isobmff_video(&ftyp_p, false, width, height, fps, &sample_entry, &samples)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_rgba(w: u32, h: u32, frame: u8) -> Vec<u8> {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let inside = x >= 2 && x < w - 2 && y >= 2 && y < h - 2;
                buf[i] = ((x * 9 + u32::from(frame) * 40) & 255) as u8;
                buf[i + 1] = ((y * 11 + 50) & 255) as u8;
                buf[i + 2] = 190;
                buf[i + 3] = if inside { 255 } else { 0 };
            }
        }
        buf
    }

    #[test]
    fn encodes_png_apng_jpeg_psd_avi_mov_mp4_cleanly() {
        let w = 21u32; // odd width tests H.264 cropping & AVI padding!
        let h = 19u32;
        let f0 = sample_rgba(w, h, 0);
        let f1 = sample_rgba(w, h, 1);

        // PNG (transparent & opaque)
        let png_t = encode_png(&f0, w, h, true, 6).unwrap();
        assert_eq!(&png_t[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        let decoded_png = image::load_from_memory(&png_t).unwrap();
        assert_eq!((decoded_png.width(), decoded_png.height()), (w, h));

        let png_o = encode_png(&f0, w, h, false, 9).unwrap();
        assert_eq!(image::load_from_memory(&png_o).unwrap().width(), w);

        // JPEG
        let jpg = encode_jpeg(&f0, w, h, 88).unwrap();
        assert_eq!(&jpg[..2], &[0xFF, 0xD8]);
        let decoded_jpg = image::load_from_memory(&jpg).unwrap();
        assert_eq!((decoded_jpg.width(), decoded_jpg.height()), (w, h));

        // APNG
        let apng = encode_apng(
            &[(f0.clone(), 1, 30), (f1.clone(), 1, 30)],
            w,
            h,
            true,
            6,
            true,
        )
        .unwrap();
        assert_eq!(&apng[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert!(apng.windows(4).any(|c| c == b"acTL"));
        assert!(apng.windows(4).any(|c| c == b"fcTL"));
        assert!(apng.windows(4).any(|c| c == b"fdAT"));
        let decoded_apng = image::load_from_memory(&apng).unwrap();
        assert_eq!((decoded_apng.width(), decoded_apng.height()), (w, h));

        // PSD (layered)
        let layer = make_trimmed_psd_layer("body".to_owned(), 0, &f0, w, h).unwrap();
        assert_eq!(
            (layer.left, layer.top, layer.width, layer.height),
            (2, 2, w - 4, h - 4)
        );
        let psd = encode_psd(w, h, &[layer], &f0).unwrap();
        assert_eq!(&psd[..4], b"8BPS");
        assert_eq!(u16::from_be_bytes([psd[4], psd[5]]), 1);
        assert_eq!(u16::from_be_bytes([psd[12], psd[13]]), 4); // RGBA
        assert!(psd.windows(4).any(|c| c == b"8BIM"));
        assert!(psd.windows(4).any(|c| c == b"luni"));

        // AVI (PNG, JPEG, RAW)
        for enc in [AviEncoding::Png, AviEncoding::Jpeg, AviEncoding::Raw] {
            let avi = encode_avi(&[f0.clone(), f1.clone()], w, h, 30, enc, true, 90, 6).unwrap();
            assert_eq!(&avi[..4], b"RIFF");
            assert_eq!(&avi[8..12], b"AVI ");
            assert!(avi.windows(4).any(|c| c == b"movi"));
            assert!(avi.windows(4).any(|c| c == b"idx1"));
        }

        // MOV (PNG, JPEG, RAW)
        for enc in [MovEncoding::Png, MovEncoding::Jpeg, MovEncoding::Raw] {
            let mov = encode_mov(&[f0.clone(), f1.clone()], w, h, 30, enc, true, 90, 6).unwrap();
            assert_eq!(&mov[4..8], b"ftyp");
            assert_eq!(&mov[8..12], b"qt  ");
            assert!(mov.windows(4).any(|c| c == b"moov"));
            assert!(mov.windows(4).any(|c| c == b"mdat"));
        }

        // MP4 (H264 & MJPEG)
        let mp4_h264 =
            encode_mp4(&[f0.clone(), f1.clone()], w, h, 30, Mp4Encoding::H264, 90).unwrap();
        assert_eq!(&mp4_h264[4..8], b"ftyp");
        assert!(mp4_h264.windows(4).any(|c| c == b"avc1"));
        assert!(mp4_h264.windows(4).any(|c| c == b"avcC"));
        assert!(mp4_h264.windows(4).any(|c| c == b"mdat"));

        let mp4_mjpg = encode_mp4(&[f0, f1], w, h, 30, Mp4Encoding::Mjpeg, 85).unwrap();
        assert_eq!(&mp4_mjpg[4..8], b"ftyp");
        assert!(mp4_mjpg.windows(4).any(|c| c == b"mp4v"));
        assert!(mp4_mjpg.windows(4).any(|c| c == b"esds"));
    }
}
