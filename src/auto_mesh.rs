//! Auto-mesh generation & mesh-to-region extraction ported from SpineMeshGenerator (`spine-skins-tool.py`).

use crate::model::AtlasRegionInfo;
use image::GenericImageView;
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Debug, Clone, Copy)]
pub struct AttachmentTransform {
    pub x: f64,
    pub y: f64,
    pub rotation: f64,
    pub scale_x: f64,
    pub scale_y: f64,
}

impl Default for AttachmentTransform {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            rotation: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AutoMeshParams {
    pub detail: i32,
    pub concavity: i32,
    pub refinement: i32,
    pub alpha_thresh: i32,
    pub padding: i32,
    pub include_optional_fields: bool,
}

impl Default for AutoMeshParams {
    fn default() -> Self {
        Self {
            detail: 100,
            concavity: 20,
            refinement: 50,
            alpha_thresh: 8,
            padding: 1,
            include_optional_fields: false,
        }
    }
}

fn round_n(val: f64, decimals: i32) -> f64 {
    let factor = 10_f64.powi(decimals);
    let rounded = (val * factor).round() / factor;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

/// Solve a 3x3 linear system `M * sol = rhs` using Gaussian elimination with partial pivoting.
fn solve_3x3(mut m: [[f64; 3]; 3], mut rhs: [f64; 3]) -> Option<[f64; 3]> {
    for col in 0..3 {
        let mut pivot_row = col;
        let mut max_val = m[col][col].abs();
        for (offset, row) in m.iter().enumerate().skip(col + 1) {
            let v = row[col].abs();
            if v > max_val {
                max_val = v;
                pivot_row = offset;
            }
        }
        if max_val < 1e-12 {
            return None;
        }
        if pivot_row != col {
            m.swap(col, pivot_row);
            rhs.swap(col, pivot_row);
        }
        let diag = m[col][col];
        for r in (col + 1)..3 {
            let factor = m[r][col] / diag;
            for c in col..3 {
                m[r][c] -= factor * m[col][c];
            }
            rhs[r] -= factor * rhs[col];
        }
    }
    let mut sol = [0.0; 3];
    for r in (0..3).rev() {
        let mut sum = rhs[r];
        for c in (r + 1)..3 {
            sum -= m[r][c] * sol[c];
        }
        sol[r] = sum / m[r][r];
    }
    Some(sol)
}

fn fit_lstsq_3(rows: &[[f64; 3]], target: &[f64]) -> Option<[f64; 3]> {
    let mut ata = [[0.0_f64; 3]; 3];
    let mut atb = [0.0_f64; 3];
    for (row, &y) in rows.iter().zip(target.iter()) {
        for i in 0..3 {
            atb[i] += row[i] * y;
            for j in 0..3 {
                ata[i][j] += row[i] * row[j];
            }
        }
    }
    solve_3x3(ata, atb)
}

/// Port of `SpineMeshGenerator.extract_transform`.
pub fn extract_transform(
    template_att: Option<&Value>,
    img_w: Option<u32>,
    img_h: Option<u32>,
) -> AttachmentTransform {
    let Some(att) = template_att.and_then(Value::as_object) else {
        return AttachmentTransform::default();
    };

    let att_type = att.get("type").and_then(Value::as_str).unwrap_or("");
    if att.contains_key("x") || att.contains_key("y") || att_type != "mesh" {
        return AttachmentTransform {
            x: att.get("x").and_then(Value::as_f64).unwrap_or(0.0),
            y: att.get("y").and_then(Value::as_f64).unwrap_or(0.0),
            rotation: att.get("rotation").and_then(Value::as_f64).unwrap_or(0.0),
            scale_x: att.get("scaleX").and_then(Value::as_f64).unwrap_or(1.0),
            scale_y: att.get("scaleY").and_then(Value::as_f64).unwrap_or(1.0),
        };
    }

    let uvs: Vec<f64> = att
        .get("uvs")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();
    let verts: Vec<f64> = att
        .get("vertices")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_f64).collect())
        .unwrap_or_default();

    if uvs.len() >= 6 && uvs.len() == verts.len() && uvs.len().is_multiple_of(2) {
        let has_wh = att.contains_key("width") && att.contains_key("height");
        let w = att
            .get("width")
            .and_then(Value::as_f64)
            .or_else(|| img_w.map(|v| v as f64))
            .unwrap_or(100.0);
        let h = att
            .get("height")
            .and_then(Value::as_f64)
            .or_else(|| img_h.map(|v| v as f64))
            .unwrap_or(100.0);

        let n = uvs.len() / 2;
        let mut rows_a = Vec::with_capacity(n);
        let mut rows_b = Vec::with_capacity(n);
        let mut vx_arr = Vec::with_capacity(n);
        let mut vy_arr = Vec::with_capacity(n);
        for i in 0..n {
            let u = uvs[i * 2];
            let v = uvs[i * 2 + 1];
            let lx = (u - 0.5) * w;
            let ly = (0.5 - v) * h;
            rows_a.push([1.0, lx, -ly]);
            rows_b.push([1.0, lx, ly]);
            vx_arr.push(verts[i * 2]);
            vy_arr.push(verts[i * 2 + 1]);
        }

        if let (Some([tx, a, b]), Some([ty, c, d])) =
            (fit_lstsq_3(&rows_a, &vx_arr), fit_lstsq_3(&rows_b, &vy_arr))
        {
            let rot_deg = c.atan2(a).to_degrees();
            let (sx, sy) = if has_wh || (img_w.is_some() && img_h.is_some()) {
                (a.hypot(c), b.hypot(d))
            } else {
                (1.0, 1.0)
            };
            return AttachmentTransform {
                x: round_n(tx, 2),
                y: round_n(ty, 2),
                rotation: round_n(rot_deg, 2),
                scale_x: round_n(sx, 4),
                scale_y: round_n(sy, 4),
            };
        }
    }

    AttachmentTransform::default()
}

/// Extract the original (untrimmed, unrotated) attachment alpha channel using exact `MeshAttachment::updateUVs` mapping.
pub fn extract_region_alpha_from_page(
    page_path: &str,
    region: &AtlasRegionInfo,
) -> Result<(u32, u32, Vec<u8>), String> {
    let img = image::open(page_path)
        .map_err(|e| format!("Không thể mở trang PNG atlas `{page_path}`: {e}"))?;
    let (page_w, page_h) = img.dimensions();
    if page_w == 0 || page_h == 0 {
        return Err("Ảnh PNG atlas có kích thước bằng 0.".to_owned());
    }
    let rgba = img.to_rgba8();

    let orig_w = region.original_width.max(region.width).max(1) as u32;
    let orig_h = region.original_height.max(region.height).max(1) as u32;
    let mut alpha_buf = vec![0_u8; (orig_w as usize) * (orig_h as usize)];

    let reg_u = region.u as f64;
    let reg_v = region.v as f64;
    let reg_u2 = region.u2 as f64;
    let reg_v2 = region.v2 as f64;
    let rw = region.width.max(1) as f64;
    let rh = region.height.max(1) as f64;
    let ox = region.offset_x as f64;
    let oy = region.offset_y as f64;
    let ow = orig_w as f64;
    let oh = orig_h as f64;

    let du = (reg_u2 - reg_u).max(1e-9);
    let dv = (reg_v2 - reg_v).max(1e-9);

    for py in 0..orig_h {
        let vr = (py as f64 + 0.5) / oh;
        for px in 0..orig_w {
            let ur = (px as f64 + 0.5) / ow;
            let (au, av) = match region.degrees {
                90 => {
                    let tw = rh / du;
                    let th = rw / dv;
                    let u0 = reg_u - (oh - oy - rh) / tw;
                    let v0 = reg_v - (ow - ox - rw) / th;
                    let w_span = oh / tw;
                    let h_span = ow / th;
                    (u0 + vr * w_span, v0 + (1.0 - ur) * h_span)
                }
                180 => {
                    let tw = rw / du;
                    let th = rh / dv;
                    let u0 = reg_u - (ow - ox - rw) / tw;
                    let v0 = reg_v - oy / th;
                    let w_span = ow / tw;
                    let h_span = oh / th;
                    (u0 + (1.0 - ur) * w_span, v0 + (1.0 - vr) * h_span)
                }
                270 => {
                    let tw = rw / du;
                    let th = rh / dv;
                    let u0 = reg_u - oy / tw;
                    let v0 = reg_v - ox / th;
                    let w_span = oh / tw;
                    let h_span = ow / th;
                    (u0 + (1.0 - vr) * w_span, v0 + ur * h_span)
                }
                _ => {
                    let tw = rw / du;
                    let th = rh / dv;
                    let u0 = reg_u - ox / tw;
                    let v0 = reg_v - (oh - oy - rh) / th;
                    let w_span = ow / tw;
                    let h_span = oh / th;
                    (u0 + ur * w_span, v0 + vr * h_span)
                }
            };

            if au < reg_u || au >= reg_u2 || av < reg_v || av >= reg_v2 {
                continue;
            }
            let ax = ((au * page_w as f64).floor() as i64).clamp(0, page_w as i64 - 1) as u32;
            let ay = ((av * page_h as f64).floor() as i64).clamp(0, page_h as i64 - 1) as u32;
            alpha_buf[(py * orig_w + px) as usize] = rgba.get_pixel(ax, ay).0[3];
        }
    }

    Ok((orig_w, orig_h, alpha_buf))
}

fn dilate_mask(src: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    if radius == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let mut horiz = vec![0_u8; w * h];
    for y in 0..h {
        let row = y * w;
        let mut count = 0usize;
        let mut x_end = radius.min(w - 1);
        for x in 0..=x_end {
            if src[row + x] != 0 {
                count += 1;
            }
        }
        for x in 0..w {
            horiz[row + x] = if count > 0 { 255 } else { 0 };
            if x >= radius && src[row + (x - radius)] != 0 {
                count = count.saturating_sub(1);
            }
            let next = x + radius + 1;
            if next < w && src[row + next] != 0 {
                count += 1;
            }
        }
        let _ = &mut x_end;
    }

    let mut out = vec![0_u8; w * h];
    for x in 0..w {
        let mut count = 0usize;
        let y_end = radius.min(h - 1);
        for y in 0..=y_end {
            if horiz[y * w + x] != 0 {
                count += 1;
            }
        }
        for y in 0..h {
            out[y * w + x] = if count > 0 { 255 } else { 0 };
            if y >= radius && horiz[(y - radius) * w + x] != 0 {
                count = count.saturating_sub(1);
            }
            let next = y + radius + 1;
            if next < h && horiz[next * w + x] != 0 {
                count += 1;
            }
        }
    }
    out
}

/// Find the largest 8-connected foreground component and return `(component_mask, area)`.
fn largest_component_mask(mask: &[u8], w: usize, h: usize) -> Option<(Vec<u8>, usize)> {
    let mut visited = vec![false; w * h];
    let mut best_pixels: Vec<usize> = Vec::new();
    let mut queue = VecDeque::new();

    for idx in 0..(w * h) {
        if mask[idx] == 0 || visited[idx] {
            continue;
        }
        visited[idx] = true;
        queue.push_back(idx);
        let mut comp = Vec::new();
        while let Some(cur) = queue.pop_front() {
            comp.push(cur);
            let cx = cur % w;
            let cy = cur / w;
            for dy in -1_isize..=1 {
                for dx in -1_isize..=1 {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = cx as isize + dx;
                    let ny = cy as isize + dy;
                    if nx >= 0 && nx < w as isize && ny >= 0 && ny < h as isize {
                        let nidx = ny as usize * w + nx as usize;
                        if mask[nidx] != 0 && !visited[nidx] {
                            visited[nidx] = true;
                            queue.push_back(nidx);
                        }
                    }
                }
            }
        }
        if comp.len() > best_pixels.len() {
            best_pixels = comp;
        }
    }

    if best_pixels.len() < 4 {
        return None;
    }
    let area = best_pixels.len();
    let mut comp_mask = vec![0_u8; w * h];
    for idx in best_pixels {
        comp_mask[idx] = 1;
    }
    Some((comp_mask, area))
}

/// Trace the outer boundary of a binary foreground component using Moore-Neighbor tracing.
fn trace_outer_contour(comp: &[u8], w: usize, h: usize) -> Vec<[f64; 2]> {
    // 8 clockwise directions starting from West: W, NW, N, NE, E, SE, S, SW
    const DIRS: [(isize, isize); 8] = [
        (-1, 0),
        (-1, -1),
        (0, -1),
        (1, -1),
        (1, 0),
        (1, 1),
        (0, 1),
        (-1, 1),
    ];

    let Some(start_idx) = comp.iter().position(|&v| v != 0) else {
        return Vec::new();
    };
    let sx = (start_idx % w) as isize;
    let sy = (start_idx / w) as isize;

    let is_fg = |x: isize, y: isize| -> bool {
        x >= 0
            && x < w as isize
            && y >= 0
            && y < h as isize
            && comp[y as usize * w + x as usize] != 0
    };

    let mut contour = Vec::new();
    let mut cx = sx;
    let mut cy = sy;
    let mut enter_dir = 0usize; // entered from West background
    let max_steps = w * h * 4 + 16;

    for step in 0..max_steps {
        contour.push([cx as f64 + 0.5, cy as f64 + 0.5]);
        let mut found = None;
        for offset in 0..8 {
            let dir = (enter_dir + offset) % 8;
            let nx = cx + DIRS[dir].0;
            let ny = cy + DIRS[dir].1;
            if is_fg(nx, ny) {
                found = Some((nx, ny, dir));
                break;
            }
        }
        let Some((nx, ny, dir)) = found else {
            break;
        };
        if step > 1 && nx == sx && ny == sy {
            break;
        }
        cx = nx;
        cy = ny;
        // Backtrack direction from the new pixel toward the previous background
        enter_dir = (dir + 5) % 8;
    }

    contour
}

fn dist_point_to_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len_sq = dx * dx + dy * dy;
    if len_sq <= 1e-12 {
        return (p[0] - a[0]).hypot(p[1] - a[1]);
    }
    let t = (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len_sq).clamp(0.0, 1.0);
    let proj_x = a[0] + t * dx;
    let proj_y = a[1] + t * dy;
    (p[0] - proj_x).hypot(p[1] - proj_y)
}

fn rdp_open(pts: &[[f64; 2]], epsilon: f64, out: &mut Vec<[f64; 2]>) {
    if pts.len() <= 2 {
        out.extend_from_slice(pts);
        return;
    }
    let first = pts[0];
    let last = pts[pts.len() - 1];
    let mut max_dist = -1.0_f64;
    let mut split = 0usize;
    for (idx, &p) in pts.iter().enumerate().take(pts.len() - 1).skip(1) {
        let d = dist_point_to_segment(p, first, last);
        if d > max_dist {
            max_dist = d;
            split = idx;
        }
    }
    if max_dist > epsilon && split > 0 && split < pts.len() - 1 {
        let mut left = Vec::new();
        let mut right = Vec::new();
        rdp_open(&pts[..=split], epsilon, &mut left);
        rdp_open(&pts[split..], epsilon, &mut right);
        if !left.is_empty() {
            left.pop();
        }
        out.extend(left);
        out.extend(right);
    } else {
        out.push(first);
        out.push(last);
    }
}

fn simplify_closed_contour(contour: &[[f64; 2]], epsilon: f64) -> Vec<[f64; 2]> {
    if contour.len() <= 3 {
        return contour.to_vec();
    }
    let p0 = contour[0];
    let mut far_idx = 1usize;
    let mut far_dist = -1.0_f64;
    for (idx, &p) in contour.iter().enumerate().skip(1) {
        let d = (p[0] - p0[0]).hypot(p[1] - p0[1]);
        if d > far_dist {
            far_dist = d;
            far_idx = idx;
        }
    }
    let mut half1 = Vec::new();
    rdp_open(&contour[..=far_idx], epsilon, &mut half1);
    let mut second_chain = Vec::with_capacity(contour.len() - far_idx + 1);
    second_chain.extend_from_slice(&contour[far_idx..]);
    second_chain.push(contour[0]);
    let mut half2 = Vec::new();
    rdp_open(&second_chain, epsilon, &mut half2);

    if !half1.is_empty() {
        half1.pop();
    }
    if !half2.is_empty() {
        half2.pop();
    }
    half1.extend(half2);
    half1
}

fn point_in_polygon(pt: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let n = poly.len();
    if n < 3 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let xi = poly[i][0];
        let yi = poly[i][1];
        let xj = poly[j][0];
        let yj = poly[j][1];
        let intersect = ((yi > pt[1]) != (yj > pt[1]))
            && (pt[0] < (xj - xi) * (pt[1] - yi) / ((yj - yi) + 1e-18) + xi);
        if intersect {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn signed_distance_to_polygon(pt: [f64; 2], poly: &[[f64; 2]]) -> f64 {
    let n = poly.len();
    if n < 3 {
        return -1.0;
    }
    let mut min_dist = f64::INFINITY;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        let d = dist_point_to_segment(pt, a, b);
        if d < min_dist {
            min_dist = d;
        }
    }
    if point_in_polygon(pt, poly) {
        min_dist
    } else {
        -min_dist
    }
}

fn circumcircle_contains(a: [f64; 2], b: [f64; 2], c: [f64; 2], p: [f64; 2]) -> bool {
    let ax = a[0] - p[0];
    let ay = a[1] - p[1];
    let bx = b[0] - p[0];
    let by = b[1] - p[1];
    let cx = c[0] - p[0];
    let cy = c[1] - p[1];

    let det_orient = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if det_orient.abs() < 1e-12 {
        return false;
    }
    let det = (ax * ax + ay * ay) * (bx * cy - cx * by) - (bx * bx + by * by) * (ax * cy - cx * ay)
        + (cx * cx + cy * cy) * (ax * by - bx * ay);
    if det_orient > 0.0 {
        det > 1e-9
    } else {
        det < -1e-9
    }
}

/// Bowyer-Watson 2D Delaunay triangulation returning CCW/consistent triangle vertex indices.
fn delaunay_triangulate(pts: &[[f64; 2]]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for p in pts {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    let dx = (max_x - min_x).max(1.0);
    let dy = (max_y - min_y).max(1.0);
    let delta_max = dx.max(dy);
    let mid_x = (min_x + max_x) * 0.5;
    let mid_y = (min_y + max_y) * 0.5;

    let mut work_pts = pts.to_vec();
    let st0 = work_pts.len();
    work_pts.push([mid_x - 20.0 * delta_max, mid_y - delta_max]);
    let st1 = work_pts.len();
    work_pts.push([mid_x, mid_y + 20.0 * delta_max]);
    let st2 = work_pts.len();
    work_pts.push([mid_x + 20.0 * delta_max, mid_y - delta_max]);

    let mut triangles = vec![[st0, st1, st2]];

    for (pi, &p) in pts.iter().enumerate() {
        let mut bad_indices = Vec::new();
        for (ti, tri) in triangles.iter().enumerate() {
            if circumcircle_contains(work_pts[tri[0]], work_pts[tri[1]], work_pts[tri[2]], p) {
                bad_indices.push(ti);
            }
        }
        if bad_indices.is_empty() {
            continue;
        }

        let mut edge_counts: HashMap<(usize, usize), usize> = HashMap::new();
        for &ti in &bad_indices {
            let tri = triangles[ti];
            for (u, v) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
                let key = if u < v { (u, v) } else { (v, u) };
                *edge_counts.entry(key).or_insert(0) += 1;
            }
        }

        let bad_set: HashSet<usize> = bad_indices.iter().copied().collect();
        let mut next_tris = Vec::with_capacity(triangles.len() + edge_counts.len());
        for (ti, tri) in triangles.into_iter().enumerate() {
            if !bad_set.contains(&ti) {
                next_tris.push(tri);
            }
        }

        for ((u, v), count) in edge_counts {
            if count == 1 {
                let mut a = u;
                let mut b = v;
                let cross = (work_pts[b][0] - work_pts[a][0]) * (p[1] - work_pts[a][1])
                    - (work_pts[b][1] - work_pts[a][1]) * (p[0] - work_pts[a][0]);
                if cross.abs() <= 1e-12 {
                    continue;
                }
                if cross < 0.0 {
                    std::mem::swap(&mut a, &mut b);
                }
                next_tris.push([a, b, pi]);
            }
        }
        triangles = next_tris;
    }

    triangles
        .into_iter()
        .filter(|tri| tri[0] < n && tri[1] < n && tri[2] < n)
        .collect()
}

fn build_quad_mesh(
    w: u32,
    h: u32,
    tf: AttachmentTransform,
    include_optional_fields: bool,
) -> Value {
    let wf = w as f64;
    let hf = h as f64;
    let rad = tf.rotation.to_radians();
    let (sin_r, cos_r) = rad.sin_cos();

    let pts = [[wf, hf], [0.0, hf], [0.0, 0.0], [wf, 0.0]];
    let mut uvs = Vec::with_capacity(8);
    let mut vertices = Vec::with_capacity(8);
    for [px, py] in pts {
        uvs.push(Value::from(round_n(px / wf, 5)));
        uvs.push(Value::from(round_n(py / hf, 5)));
        let lx = (px - wf * 0.5) * tf.scale_x;
        let ly = (hf * 0.5 - py) * tf.scale_y;
        let vx = round_n(tf.x + (lx * cos_r - ly * sin_r), 2);
        let vy = round_n(tf.y + (lx * sin_r + ly * cos_r), 2);
        vertices.push(Value::from(vx));
        vertices.push(Value::from(vy));
    }

    let mut mesh = Map::new();
    mesh.insert("type".to_owned(), Value::String("mesh".to_owned()));
    mesh.insert("uvs".to_owned(), Value::Array(uvs));
    mesh.insert(
        "triangles".to_owned(),
        Value::Array([1, 2, 3, 1, 3, 0].into_iter().map(Value::from).collect()),
    );
    mesh.insert("vertices".to_owned(), Value::Array(vertices));
    mesh.insert("hull".to_owned(), Value::from(4));
    if include_optional_fields {
        mesh.insert(
            "edges".to_owned(),
            Value::Array(
                [0, 2, 2, 4, 4, 6, 6, 0]
                    .into_iter()
                    .map(Value::from)
                    .collect(),
            ),
        );
        mesh.insert("width".to_owned(), Value::from(w));
        mesh.insert("height".to_owned(), Value::from(h));
    }
    Value::Object(mesh)
}

/// Port of `SpineMeshGenerator.generate_mesh_from_png` running on an extracted alpha mask.
pub fn generate_mesh_from_alpha(
    w: u32,
    h: u32,
    alpha: &[u8],
    template_att: Option<&Value>,
    params: AutoMeshParams,
) -> Value {
    let tf = extract_transform(template_att, Some(w), Some(h));
    let wi = w.max(1) as usize;
    let hi = h.max(1) as usize;
    if alpha.len() != wi * hi {
        return build_quad_mesh(w.max(1), h.max(1), tf, params.include_optional_fields);
    }

    let thresh = params.alpha_thresh.clamp(0, 255) as u8;
    let bin_mask: Vec<u8> = alpha
        .iter()
        .map(|&a| if a > thresh { 255 } else { 0 })
        .collect();
    let padded_mask = dilate_mask(&bin_mask, wi, hi, params.padding.clamp(0, 32) as usize);

    let Some((comp_mask, _area)) = largest_component_mask(&padded_mask, wi, hi) else {
        return build_quad_mesh(w, h, tf, params.include_optional_fields);
    };
    let contour = trace_outer_contour(&comp_mask, wi, hi);
    if contour.len() < 3 {
        return build_quad_mesh(w, h, tf, params.include_optional_fields);
    }

    let mut perimeter = 0.0_f64;
    for i in 0..contour.len() {
        let a = contour[i];
        let b = contour[(i + 1) % contour.len()];
        perimeter += (b[0] - a[0]).hypot(b[1] - a[1]);
    }
    let detail_factor = ((101 - params.detail.clamp(1, 100)) as f64 * 0.0004).max(0.001);
    let concavity_factor = ((101 - params.concavity.clamp(0, 100)) as f64 * 0.02).max(0.1);
    let epsilon = perimeter * detail_factor * concavity_factor;

    let mut hull_pts = simplify_closed_contour(&contour, epsilon);
    hull_pts.retain(|p| p[0].is_finite() && p[1].is_finite());
    // Deduplicate consecutive very close hull vertices
    let mut dedup_hull: Vec<[f64; 2]> = Vec::with_capacity(hull_pts.len());
    for p in hull_pts {
        let clamped = [p[0].clamp(0.0, w as f64), p[1].clamp(0.0, h as f64)];
        if dedup_hull
            .iter()
            .all(|q: &[f64; 2]| (q[0] - clamped[0]).hypot(q[1] - clamped[1]) > 0.25)
        {
            dedup_hull.push(clamped);
        }
    }
    if dedup_hull.len() < 3 {
        return build_quad_mesh(w, h, tf, params.include_optional_fields);
    }

    let num_hull = dedup_hull.len();
    let mut all_pts = dedup_hull.clone();

    if params.refinement > 0 {
        let ref_norm = params.refinement.clamp(0, 100) as f64 / 100.0;
        let step_x = (w as f64 / (2.0 + ref_norm * 12.0)).max(8.0);
        let step_y = (h as f64 / (2.0 + ref_norm * 12.0)).max(8.0);
        let mut y = step_y * 0.5;
        while y < h as f64 {
            let mut x = step_x * 0.5;
            while x < w as f64 {
                let pt = [x, y];
                if signed_distance_to_polygon(pt, &dedup_hull) > 3.0
                    && all_pts.iter().all(|q| (q[0] - x).hypot(q[1] - y) > 1.0)
                {
                    all_pts.push(pt);
                }
                x += step_x;
            }
            y += step_y;
        }
    }

    let tris = delaunay_triangulate(&all_pts);
    let mut valid_triangles = Vec::new();
    for [i0, i1, i2] in tris {
        let centroid = [
            (all_pts[i0][0] + all_pts[i1][0] + all_pts[i2][0]) / 3.0,
            (all_pts[i0][1] + all_pts[i1][1] + all_pts[i2][1]) / 3.0,
        ];
        if signed_distance_to_polygon(centroid, &dedup_hull) >= -0.001 {
            valid_triangles.push(i0);
            valid_triangles.push(i1);
            valid_triangles.push(i2);
        }
    }

    if valid_triangles.is_empty() {
        return build_quad_mesh(w, h, tf, params.include_optional_fields);
    }

    let wf = w as f64;
    let hf = h as f64;
    let rad = tf.rotation.to_radians();
    let (sin_r, cos_r) = rad.sin_cos();

    let mut uvs = Vec::with_capacity(all_pts.len() * 2);
    let mut vertices = Vec::with_capacity(all_pts.len() * 2);
    for [px, py] in all_pts {
        uvs.push(Value::from(round_n(px / wf, 5)));
        uvs.push(Value::from(round_n(py / hf, 5)));
        let lx = (px - wf * 0.5) * tf.scale_x;
        let ly = (hf * 0.5 - py) * tf.scale_y;
        let vx = round_n(tf.x + (lx * cos_r - ly * sin_r), 2);
        let vy = round_n(tf.y + (lx * sin_r + ly * cos_r), 2);
        vertices.push(Value::from(vx));
        vertices.push(Value::from(vy));
    }

    let mut mesh = Map::new();
    mesh.insert("type".to_owned(), Value::String("mesh".to_owned()));
    mesh.insert("uvs".to_owned(), Value::Array(uvs));
    mesh.insert(
        "triangles".to_owned(),
        Value::Array(valid_triangles.into_iter().map(Value::from).collect()),
    );
    mesh.insert("vertices".to_owned(), Value::Array(vertices));
    mesh.insert("hull".to_owned(), Value::from(num_hull));
    if params.include_optional_fields {
        let mut edges = Vec::with_capacity(num_hull * 2);
        for i in 0..num_hull {
            let n_idx = (i + 1) % num_hull;
            edges.push(Value::from(i * 2));
            edges.push(Value::from(n_idx * 2));
        }
        mesh.insert("edges".to_owned(), Value::Array(edges));
        mesh.insert("width".to_owned(), Value::from(w));
        mesh.insert("height".to_owned(), Value::from(h));
    }
    Value::Object(mesh)
}

/// Convert an attachment JSON value from `mesh` / `linkedmesh` back into a `region` attachment.
/// True if a mesh attachment JSON object contains bone weight bindings (both 3.8 `"bones"` and 4.3 `vertices.len() > uvs.len()`).
pub fn is_weighted_mesh_obj(obj: &Map<String, Value>) -> bool {
    if obj
        .get("bones")
        .and_then(Value::as_array)
        .is_some_and(|b| !b.is_empty())
    {
        return true;
    }
    let vert_len = obj
        .get("vertices")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let uv_len = obj.get("uvs").and_then(Value::as_array).map_or(0, Vec::len);
    (uv_len > 0 && vert_len != uv_len) || !vert_len.is_multiple_of(2)
}

pub fn mesh_to_region_attachment(
    old_att: &Value,
    attachment_key: &str,
    img_w: u32,
    img_h: u32,
) -> Result<Value, String> {
    let old_obj = old_att
        .as_object()
        .ok_or_else(|| "Attachment không phải JSON object hợp lệ.".to_owned())?;
    if old_obj.get("type").and_then(Value::as_str) == Some("linkedmesh") {
        return Err(format!(
            "Không thể Xóa Mesh cho linkedmesh `{attachment_key}`; hãy chỉnh sửa mesh gốc."
        ));
    }
    if is_weighted_mesh_obj(old_obj) {
        return Err(format!(
            "Không thể chuyển weighted mesh `{attachment_key}` thành Region trực tiếp vì mesh đang gắn trọng số bone."
        ));
    }
    let tf = extract_transform(Some(old_att), Some(img_w), Some(img_h));

    let mut region = Map::new();
    if let Some(name) = old_obj.get("name").and_then(Value::as_str) {
        if name != attachment_key {
            region.insert("name".to_owned(), Value::String(name.to_owned()));
        }
    }
    if let Some(path) = old_obj.get("path").and_then(Value::as_str) {
        region.insert("path".to_owned(), Value::String(path.to_owned()));
    }
    if let Some(color) = old_obj.get("color").and_then(Value::as_str) {
        region.insert("color".to_owned(), Value::String(color.to_owned()));
    }
    if let Some(export_val) = old_obj.get("export") {
        region.insert("export".to_owned(), export_val.clone());
    }
    if tf.x.abs() > 1e-4 {
        region.insert("x".to_owned(), Value::from(round_n(tf.x, 2)));
    }
    if tf.y.abs() > 1e-4 {
        region.insert("y".to_owned(), Value::from(round_n(tf.y, 2)));
    }
    if tf.rotation.abs() > 1e-4 {
        region.insert("rotation".to_owned(), Value::from(round_n(tf.rotation, 2)));
    }
    if (tf.scale_x - 1.0).abs() > 1e-4 {
        region.insert("scaleX".to_owned(), Value::from(round_n(tf.scale_x, 4)));
    }
    if (tf.scale_y - 1.0).abs() > 1e-4 {
        region.insert("scaleY".to_owned(), Value::from(round_n(tf.scale_y, 4)));
    }
    let w = old_obj
        .get("width")
        .and_then(Value::as_u64)
        .unwrap_or(img_w as u64);
    let h = old_obj
        .get("height")
        .and_then(Value::as_u64)
        .unwrap_or(img_h as u64);
    region.insert("width".to_owned(), Value::from(w));
    region.insert("height".to_owned(), Value::from(h));
    Ok(Value::Object(region))
}

/// Reset a mesh attachment to a clean 4-vertex quad preserving its transform (`x, y, rotation, scaleX, scaleY`) and metadata (`name`, `path`, `export`).
pub fn reset_mesh_to_quad(old_att: &Value, img_w: u32, img_h: u32) -> Value {
    let old_obj = old_att.as_object();
    let w = old_obj
        .and_then(|o| o.get("width"))
        .and_then(Value::as_u64)
        .unwrap_or(img_w as u64)
        .max(1) as u32;
    let h = old_obj
        .and_then(|o| o.get("height"))
        .and_then(Value::as_u64)
        .unwrap_or(img_h as u64)
        .max(1) as u32;
    let tf = extract_transform(Some(old_att), Some(w), Some(h));
    let include_opt = old_obj
        .map(|o| o.contains_key("edges") || o.contains_key("width") || o.contains_key("height"))
        .unwrap_or(false);
    let mut quad = build_quad_mesh(w, h, tf, include_opt);
    if let (Some(qobj), Some(old)) = (quad.as_object_mut(), old_obj) {
        for key in ["name", "path", "export"] {
            if let Some(val) = old.get(key) {
                qobj.insert(key.to_owned(), val.clone());
            }
        }
    }
    quad
}

fn orient2d(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn segments_strictly_intersect(a: [f64; 2], b: [f64; 2], c: [f64; 2], d: [f64; 2]) -> bool {
    let eps = 1e-9;
    let o1 = orient2d(a, b, c);
    let o2 = orient2d(a, b, d);
    let o3 = orient2d(c, d, a);
    let o4 = orient2d(c, d, b);
    ((o1 > eps && o2 < -eps) || (o1 < -eps && o2 > eps))
        && ((o3 > eps && o4 < -eps) || (o3 < -eps && o4 > eps))
}

fn is_strictly_convex_quad(p: [f64; 2], r: [f64; 2], q: [f64; 2], s: [f64; 2]) -> bool {
    let eps = 1e-9;
    let c1 = orient2d(p, r, q);
    let c2 = orient2d(r, q, s);
    let c3 = orient2d(q, s, p);
    let c4 = orient2d(s, p, r);
    (c1 > eps && c2 > eps && c3 > eps && c4 > eps)
        || (c1 < -eps && c2 < -eps && c3 < -eps && c4 < -eps)
}

fn canon_edge(a: usize, b: usize) -> (usize, usize) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}

fn make_ccw(pts: &[[f64; 2]], a: usize, b: usize, c: usize) -> [usize; 3] {
    if orient2d(pts[a], pts[b], pts[c]) >= 0.0 {
        [a, b, c]
    } else {
        [a, c, b]
    }
}

fn tri_has_edge(tri: [usize; 3], e: (usize, usize)) -> bool {
    canon_edge(tri[0], tri[1]) == e
        || canon_edge(tri[1], tri[2]) == e
        || canon_edge(tri[2], tri[0]) == e
}

fn tri_opposite_vertex(tri: [usize; 3], e: (usize, usize)) -> Option<usize> {
    if !tri_has_edge(tri, e) {
        return None;
    }
    tri.into_iter().find(|&v| v != e.0 && v != e.1)
}

/// Constrained Delaunay triangulation enforcing both hull perimeter edges (`0..hull_count`)
/// and manually drawn user internal edges (`user_edges`).
pub fn triangulate_constrained(
    pts: &[[f64; 2]],
    hull_count: usize,
    user_edges: &[[usize; 2]],
) -> Vec<usize> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let hull_n = hull_count.min(n);

    let mut tris = delaunay_triangulate(pts);
    if tris.is_empty() {
        return Vec::new();
    }

    let mut constrained_list: Vec<(usize, usize)> = Vec::new();
    let mut constrained_set: HashSet<(usize, usize)> = HashSet::new();
    if hull_n >= 3 {
        for i in 0..hull_n {
            let e = canon_edge(i, (i + 1) % hull_n);
            if constrained_set.insert(e) {
                constrained_list.push(e);
            }
        }
    }
    for &[u, v] in user_edges {
        if u < n && v < n && u != v {
            let e = canon_edge(u, v);
            if constrained_set.insert(e) {
                constrained_list.push(e);
            }
        }
    }

    // Sloan edge-flip enforcement for every constrained edge
    let mut new_edges: Vec<(usize, usize)> = Vec::new();
    for &(cu, cv) in &constrained_list {
        let ce = canon_edge(cu, cv);
        if tris.iter().any(|&t| tri_has_edge(t, ce)) {
            continue;
        }
        let mut intersecting: VecDeque<(usize, usize)> = VecDeque::new();
        let mut seen_init: HashSet<(usize, usize)> = HashSet::new();
        for &t in &tris {
            for (u, v) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let e = canon_edge(u, v);
                if e.0 == cu || e.0 == cv || e.1 == cu || e.1 == cv {
                    continue;
                }
                if seen_init.insert(e)
                    && segments_strictly_intersect(pts[cu], pts[cv], pts[e.0], pts[e.1])
                {
                    intersecting.push_back(e);
                }
            }
        }

        let max_steps = (tris.len() * 8 + 64).min(4096);
        let mut stalled = 0usize;
        for _ in 0..max_steps {
            let Some(edge) = intersecting.pop_front() else {
                break;
            };
            if stalled > intersecting.len() + 2 {
                break;
            }
            let adj: Vec<usize> = tris
                .iter()
                .enumerate()
                .filter_map(|(idx, &t)| tri_has_edge(t, edge).then_some(idx))
                .collect();
            if adj.len() != 2 {
                stalled += 1;
                continue;
            }
            let t0 = tris[adj[0]];
            let t1 = tris[adj[1]];
            let (Some(r), Some(s)) = (tri_opposite_vertex(t0, edge), tri_opposite_vertex(t1, edge))
            else {
                stalled += 1;
                continue;
            };
            if r == s || !is_strictly_convex_quad(pts[edge.0], pts[r], pts[edge.1], pts[s]) {
                intersecting.push_back(edge);
                stalled += 1;
                continue;
            }
            // Flip diagonal (edge.0, edge.1) -> (r, s)
            tris[adj[0]] = make_ccw(pts, r, s, edge.0);
            tris[adj[1]] = make_ccw(pts, s, r, edge.1);
            stalled = 0;

            let diag = canon_edge(r, s);
            if diag != ce {
                if r != cu
                    && r != cv
                    && s != cu
                    && s != cv
                    && segments_strictly_intersect(pts[cu], pts[cv], pts[r], pts[s])
                {
                    intersecting.push_back(diag);
                } else {
                    new_edges.push(diag);
                }
            }
        }
    }

    // Local Delaunay restoration pass on non-constrained flipped edges
    for _pass in 0..6 {
        let mut swapped_any = false;
        for edge in new_edges.clone() {
            if constrained_set.contains(&edge) {
                continue;
            }
            let adj: Vec<usize> = tris
                .iter()
                .enumerate()
                .filter_map(|(idx, &t)| tri_has_edge(t, edge).then_some(idx))
                .collect();
            if adj.len() != 2 {
                continue;
            }
            let t0 = tris[adj[0]];
            let t1 = tris[adj[1]];
            let (Some(r), Some(s)) = (tri_opposite_vertex(t0, edge), tri_opposite_vertex(t1, edge))
            else {
                continue;
            };
            if r == s || !is_strictly_convex_quad(pts[edge.0], pts[r], pts[edge.1], pts[s]) {
                continue;
            }
            if circumcircle_contains(pts[t0[0]], pts[t0[1]], pts[t0[2]], pts[s]) {
                tris[adj[0]] = make_ccw(pts, r, s, edge.0);
                tris[adj[1]] = make_ccw(pts, s, r, edge.1);
                swapped_any = true;
            }
        }
        if !swapped_any {
            break;
        }
    }

    let mut filtered = Vec::with_capacity(tris.len() * 3);
    if hull_n >= 3 {
        let hull_poly = &pts[..hull_n];
        for &[i0, i1, i2] in &tris {
            let centroid = [
                (pts[i0][0] + pts[i1][0] + pts[i2][0]) / 3.0,
                (pts[i0][1] + pts[i1][1] + pts[i2][1]) / 3.0,
            ];
            if signed_distance_to_polygon(centroid, hull_poly) >= -1e-4 {
                filtered.push(i0);
                filtered.push(i1);
                filtered.push(i2);
            }
        }
    }
    if filtered.is_empty() {
        for [i0, i1, i2] in tris {
            filtered.push(i0);
            filtered.push(i1);
            filtered.push(i2);
        }
    }
    filtered
}

/// Fit an affine map `u = a0 + a1*vx + a2*vy`, `v = b0 + b1*vx + b2*vy` from current mesh vertices & UVs.
pub fn fit_local_to_uv(vertices: &[[f64; 2]], uvs: &[[f64; 2]]) -> Option<([f64; 3], [f64; 3])> {
    if vertices.len() < 3 || vertices.len() != uvs.len() {
        return None;
    }
    let rows: Vec<[f64; 3]> = vertices.iter().map(|v| [1.0, v[0], v[1]]).collect();
    let us: Vec<f64> = uvs.iter().map(|uv| uv[0]).collect();
    let vs: Vec<f64> = uvs.iter().map(|uv| uv[1]).collect();
    let cu = fit_lstsq_3(&rows, &us)?;
    let cv = fit_lstsq_3(&rows, &vs)?;
    Some((cu, cv))
}

pub fn eval_local_to_uv(map: ([f64; 3], [f64; 3]), x: f64, y: f64) -> [f64; 2] {
    let (cu, cv) = map;
    let u = cu[0] + cu[1] * x + cu[2] * y;
    let v = cv[0] + cv[1] * x + cv[2] * y;
    [round_n(u, 5), round_n(v, 5)]
}

#[derive(Debug, Clone)]
pub struct MeshTopology {
    pub vertices: Vec<[f64; 2]>,
    pub uvs: Vec<[f64; 2]>,
    pub hull: usize,
    /// Manual internal constrained edges (vertex indices, NOT doubled component offsets).
    pub user_edges: Vec<[usize; 2]>,
}

pub fn is_hull_edge(a: usize, b: usize, hull: usize) -> bool {
    if hull < 3 || a >= hull || b >= hull {
        return false;
    }
    (a + 1) % hull == b || (b + 1) % hull == a
}

pub fn parse_mesh_topology(att: &Value) -> Result<MeshTopology, String> {
    let obj = att
        .as_object()
        .ok_or_else(|| "Attachment is not a valid JSON object.".to_owned())?;
    if obj.get("type").and_then(Value::as_str) == Some("linkedmesh") {
        return Err(
            "Cannot edit topology of a Linked Mesh directly; edit its parent mesh.".to_owned(),
        );
    }
    if is_weighted_mesh_obj(obj) {
        return Err("Editing topology of weighted meshes is not yet supported.".to_owned());
    }
    let verts_raw = obj
        .get("vertices")
        .and_then(Value::as_array)
        .ok_or_else(|| "Mesh attachment has no vertices.".to_owned())?;
    let uvs_raw = obj
        .get("uvs")
        .and_then(Value::as_array)
        .ok_or_else(|| "Mesh attachment has no UVs.".to_owned())?;
    if verts_raw.len() < 6 || verts_raw.len() != uvs_raw.len() || verts_raw.len() % 2 != 0 {
        return Err("Invalid unweighted mesh vertex/UV arrays.".to_owned());
    }
    let vertices: Vec<[f64; 2]> = verts_raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| [p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0)])
        .collect();
    let uvs: Vec<[f64; 2]> = uvs_raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| [p[0].as_f64().unwrap_or(0.0), p[1].as_f64().unwrap_or(0.0)])
        .collect();
    let n = vertices.len();
    let hull = obj
        .get("hull")
        .and_then(Value::as_u64)
        .map(|v| (v as usize).min(n))
        .unwrap_or(n)
        .max(3.min(n));

    let mut user_edges = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    if let Some(edges_arr) = obj.get("edges").and_then(Value::as_array) {
        for pair in edges_arr.as_chunks::<2>().0 {
            let a = (pair[0].as_u64().unwrap_or(0) / 2) as usize;
            let b = (pair[1].as_u64().unwrap_or(0) / 2) as usize;
            if a < n && b < n && a != b && !is_hull_edge(a, b, hull) {
                let c = canon_edge(a, b);
                if seen.insert(c) {
                    user_edges.push([c.0, c.1]);
                }
            }
        }
    }

    Ok(MeshTopology {
        vertices,
        uvs,
        hull,
        user_edges,
    })
}

pub fn write_mesh_topology(
    att: &mut Value,
    topo: &MeshTopology,
    retriangulate: bool,
) -> Result<(), String> {
    let obj = att
        .as_object_mut()
        .ok_or_else(|| "Attachment is not a valid JSON object.".to_owned())?;
    let mut verts_val = Vec::with_capacity(topo.vertices.len() * 2);
    let mut uvs_val = Vec::with_capacity(topo.uvs.len() * 2);
    for v in &topo.vertices {
        verts_val.push(Value::from(round_n(v[0], 2)));
        verts_val.push(Value::from(round_n(v[1], 2)));
    }
    for uv in &topo.uvs {
        uvs_val.push(Value::from(round_n(uv[0], 5)));
        uvs_val.push(Value::from(round_n(uv[1], 5)));
    }
    obj.insert("type".to_owned(), Value::String("mesh".to_owned()));
    obj.insert("vertices".to_owned(), Value::Array(verts_val));
    obj.insert("uvs".to_owned(), Value::Array(uvs_val));
    obj.insert("hull".to_owned(), Value::from(topo.hull));

    if retriangulate {
        let tris = triangulate_constrained(&topo.vertices, topo.hull, &topo.user_edges);
        obj.insert(
            "triangles".to_owned(),
            Value::Array(tris.into_iter().map(Value::from).collect()),
        );
    }

    // Write edges: all hull edges + all manual orange internal edges (component offsets = idx * 2)
    let mut edges_val = Vec::with_capacity((topo.hull + topo.user_edges.len()) * 2);
    for i in 0..topo.hull {
        let j = (i + 1) % topo.hull;
        edges_val.push(Value::from(i * 2));
        edges_val.push(Value::from(j * 2));
    }
    for &[a, b] in &topo.user_edges {
        edges_val.push(Value::from(a * 2));
        edges_val.push(Value::from(b * 2));
    }
    obj.insert("edges".to_owned(), Value::Array(edges_val));
    Ok(())
}

pub fn mesh_create_vertex(
    att: &mut Value,
    x: f64,
    y: f64,
    hull_edge_index: Option<usize>,
    connect_from: Option<usize>,
) -> Result<usize, String> {
    let mut topo = parse_mesh_topology(att)?;
    let uv_map = fit_local_to_uv(&topo.vertices, &topo.uvs);
    let new_uv = uv_map
        .map(|m| eval_local_to_uv(m, x, y))
        .unwrap_or([0.5, 0.5]);

    let new_idx = if let Some(edge_i) = hull_edge_index {
        let insert_at = (edge_i % topo.hull) + 1;
        topo.vertices.insert(insert_at, [x, y]);
        topo.uvs.insert(insert_at, new_uv);
        topo.hull += 1;
        for edge in &mut topo.user_edges {
            if edge[0] >= insert_at {
                edge[0] += 1;
            }
            if edge[1] >= insert_at {
                edge[1] += 1;
            }
        }
        insert_at
    } else {
        let idx = topo.vertices.len();
        topo.vertices.push([x, y]);
        topo.uvs.push(new_uv);
        if let Some(src) = connect_from {
            if src < idx {
                let c = canon_edge(src, idx);
                if !is_hull_edge(c.0, c.1, topo.hull) && !topo.user_edges.contains(&[c.0, c.1]) {
                    topo.user_edges.push([c.0, c.1]);
                }
            }
        }
        idx
    };

    write_mesh_topology(att, &topo, true)?;
    Ok(new_idx)
}

pub fn mesh_create_edge(att: &mut Value, v0: usize, v1: usize) -> Result<(), String> {
    let mut topo = parse_mesh_topology(att)?;
    let n = topo.vertices.len();
    if v0 >= n || v1 >= n || v0 == v1 {
        return Err("Invalid vertex indices for edge.".to_owned());
    }
    if is_hull_edge(v0, v1, topo.hull) {
        return Ok(());
    }
    let c = canon_edge(v0, v1);
    if !topo.user_edges.contains(&[c.0, c.1]) {
        topo.user_edges.push([c.0, c.1]);
    }
    write_mesh_topology(att, &topo, true)
}

pub fn mesh_delete_edge(att: &mut Value, v0: usize, v1: usize) -> Result<(), String> {
    let mut topo = parse_mesh_topology(att)?;
    let c = canon_edge(v0, v1);
    topo.user_edges.retain(|&e| canon_edge(e[0], e[1]) != c);
    write_mesh_topology(att, &topo, true)
}

pub fn mesh_delete_vertices(att: &mut Value, indices: &[usize]) -> Result<(), String> {
    let mut topo = parse_mesh_topology(att)?;
    let n = topo.vertices.len();
    let del_set: HashSet<usize> = indices.iter().copied().filter(|&i| i < n).collect();
    if del_set.is_empty() {
        return Ok(());
    }
    let removed_hull = del_set.iter().filter(|&&i| i < topo.hull).count();
    if topo.hull.saturating_sub(removed_hull) < 3 {
        return Err("A mesh hull must retain at least 3 vertices.".to_owned());
    }

    let mut old_to_new: Vec<Option<usize>> = vec![None; n];
    let mut new_verts = Vec::with_capacity(n - del_set.len());
    let mut new_uvs = Vec::with_capacity(n - del_set.len());
    for i in 0..n {
        if !del_set.contains(&i) {
            old_to_new[i] = Some(new_verts.len());
            new_verts.push(topo.vertices[i]);
            new_uvs.push(topo.uvs[i]);
        }
    }
    let new_hull = topo.hull - removed_hull;
    let mut new_edges = Vec::new();
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    for &[a, b] in &topo.user_edges {
        if let (Some(na), Some(nb)) = (old_to_new[a], old_to_new[b]) {
            if na != nb && !is_hull_edge(na, nb, new_hull) {
                let c = canon_edge(na, nb);
                if seen.insert(c) {
                    new_edges.push([c.0, c.1]);
                }
            }
        }
    }

    topo.vertices = new_verts;
    topo.uvs = new_uvs;
    topo.hull = new_hull;
    topo.user_edges = new_edges;
    write_mesh_topology(att, &topo, true)
}

pub fn mesh_modify_vertices(
    att: &mut Value,
    moves: &[(usize, f64, f64)],
    deformed: bool,
) -> Result<(), String> {
    let mut topo = parse_mesh_topology(att)?;
    let uv_map = if !deformed {
        fit_local_to_uv(&topo.vertices, &topo.uvs)
    } else {
        None
    };
    for &(idx, nx, ny) in moves {
        if idx >= topo.vertices.len() {
            return Err(format!("Vertex index {idx} out of range."));
        }
        topo.vertices[idx] = [nx, ny];
        if let Some(map) = uv_map {
            topo.uvs[idx] = eval_local_to_uv(map, nx, ny);
        }
    }
    // When Deformed is unchecked (cutout edit), re-triangulate cleanly; when Deformed is checked, keep existing triangles & UVs
    write_mesh_topology(att, &topo, !deformed)
}

pub fn mesh_generate_grid(att: &mut Value, density: i32) -> Result<usize, String> {
    let mut topo = parse_mesh_topology(att)?;
    if topo.hull < 3 {
        return Err("Mesh hull needs at least 3 vertices.".to_owned());
    }
    let uv_map = fit_local_to_uv(&topo.vertices, &topo.uvs);
    let hull_poly: Vec<[f64; 2]> = topo.vertices[..topo.hull].to_vec();

    // Remove previous non-hull vertices and user edges referencing them
    topo.vertices.truncate(topo.hull);
    topo.uvs.truncate(topo.hull);
    topo.user_edges
        .retain(|e| e[0] < topo.hull && e[1] < topo.hull);

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for p in &hull_poly {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    }
    let span_x = (max_x - min_x).max(1.0);
    let span_y = (max_y - min_y).max(1.0);
    let d_norm = density.clamp(5, 100) as f64 / 100.0;
    let cols = (2.0 + d_norm * 8.0).round().max(2.0);
    let rows = (2.0 + d_norm * 8.0).round().max(2.0);
    let step_x = span_x / (cols + 1.0);
    let step_y = span_y / (rows + 1.0);
    let margin = (step_x.min(step_y) * 0.35).max(2.0);

    let mut added = 0usize;
    let mut y = min_y + step_y;
    while y < max_y - margin * 0.5 {
        let mut x = min_x + step_x;
        while x < max_x - margin * 0.5 {
            let pt = [x, y];
            if signed_distance_to_polygon(pt, &hull_poly) > margin
                && topo
                    .vertices
                    .iter()
                    .all(|q| (q[0] - x).hypot(q[1] - y) > margin * 0.6)
            {
                topo.vertices.push(pt);
                let uv = uv_map
                    .map(|m| eval_local_to_uv(m, x, y))
                    .unwrap_or([0.5, 0.5]);
                topo.uvs.push(uv);
                added += 1;
            }
            x += step_x;
        }
        y += step_y;
    }

    write_mesh_topology(att, &topo, true)?;
    Ok(added)
}

pub fn build_linked_mesh_json(
    parent_name: &str,
    parent_skin: &str,
    target_skin: &str,
    inherit_deform: bool,
    path: Option<&str>,
) -> Value {
    let mut obj = Map::new();
    obj.insert("type".to_owned(), Value::String("linkedmesh".to_owned()));
    obj.insert("parent".to_owned(), Value::String(parent_name.to_owned()));
    if parent_skin != target_skin && !parent_skin.is_empty() {
        obj.insert("skin".to_owned(), Value::String(parent_skin.to_owned()));
    }
    if !inherit_deform {
        obj.insert("deform".to_owned(), Value::Bool(false));
    }
    if let Some(p) = path.map(str::trim).filter(|s| !s.is_empty()) {
        obj.insert("path".to_owned(), Value::String(p.to_owned()));
    }
    Value::Object(obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constrained_triangulation_enforces_orange_edge_and_topology_ops() {
        let mut mesh = build_quad_mesh(100, 100, AttachmentTransform::default(), true);
        // Add an internal vertex in the center
        let center_idx = mesh_create_vertex(&mut mesh, 0.0, 0.0, None, None).unwrap();
        assert_eq!(center_idx, 4);
        assert_eq!(mesh["hull"].as_u64(), Some(4));

        // Add a forced manual edge from vertex 0 -> vertex 2 (diagonal through center won't split 0..2 cleanly if collinear; test 1->3 vs 0->2 on off-center point)
        let off_idx = mesh_create_vertex(&mut mesh, 18.0, 12.0, None, None).unwrap();
        assert_eq!(off_idx, 5);
        mesh_create_edge(&mut mesh, 0, 5).unwrap();
        let tris: Vec<usize> = mesh["triangles"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_u64().map(|x| x as usize))
            .collect();
        assert!(tris.len() >= 12);
        let has_edge = tris
            .as_chunks::<3>()
            .0
            .iter()
            .any(|t| tri_has_edge([t[0], t[1], t[2]], canon_edge(0, 5)));
        assert!(
            has_edge,
            "Constrained triangulation must preserve manual edge (0,5)"
        );

        // Modify vertex with deformed=false updates UVs; with deformed=true keeps UVs fixed
        let uvs_before = mesh["uvs"].clone();
        mesh_modify_vertices(&mut mesh, &[(5, 28.0, -5.0)], false).unwrap();
        assert_ne!(mesh["uvs"], uvs_before, "Deformed=false must recompute UVs");
        let uvs_after_cutout = mesh["uvs"].clone();
        mesh_modify_vertices(&mut mesh, &[(5, 34.0, -10.0)], true).unwrap();
        assert_eq!(
            mesh["uvs"], uvs_after_cutout,
            "Deformed=true must keep UVs fixed"
        );

        // Split hull edge 0 -> inserts at index 1, hull becomes 5
        let inserted = mesh_create_vertex(&mut mesh, 0.0, -50.0, Some(0), None).unwrap();
        assert_eq!(inserted, 1);
        assert_eq!(mesh["hull"].as_u64(), Some(5));

        // Delete internal vertices & verify hull remains intact
        mesh_delete_vertices(&mut mesh, &[5, 6]).unwrap();
        assert_eq!(mesh["hull"].as_u64(), Some(5));

        // Generate internal grid
        let added = mesh_generate_grid(&mut mesh, 60).unwrap();
        assert!(added > 0, "Generate grid should insert interior vertices");
    }
}
