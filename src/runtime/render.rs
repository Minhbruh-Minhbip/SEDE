//! Pure Rust Spine render batch generator (Regions, Meshes, Sequences, Clipping).

use crate::model::{RenderBatch, Vertex};
use crate::runtime::data::{
    compute_mesh_uvs, compute_region_offsets, compute_region_uvs, AttachmentData, SkeletonDataInner,
};
use crate::runtime::pose::SkeletonPose;

const QUAD_INDICES: [u16; 6] = [0, 1, 2, 2, 3, 0];

fn pack_rgba_abgr(r: f32, g: f32, b: f32, a: f32) -> u32 {
    let ch = |v: f32| -> u32 {
        if v <= 0.0 {
            0
        } else if v >= 1.0 {
            255
        } else {
            (v * 255.0 + 0.5) as u32
        }
    };
    ch(r) | (ch(g) << 8) | (ch(b) << 16) | (ch(a) << 24)
}

struct ActiveClip {
    end_slot: Option<usize>,
    /// Clipping polygon decomposed into CCW triangles.
    triangles: Vec<[[f32; 2]; 3]>,
}

/// Generate all visible [`RenderBatch`]es for the current skeleton pose in draw order.
pub fn build_render_batches(data: &SkeletonDataInner, pose: &SkeletonPose) -> Vec<RenderBatch> {
    let mut batches = Vec::with_capacity(pose.draw_order.len());
    let mut active_clip: Option<ActiveClip> = None;
    let skel_col = pose.color;

    for &slot_idx in &pose.draw_order {
        let Some(slot_data) = data.slots.get(slot_idx) else {
            continue;
        };
        let slot = &pose.slots[slot_idx];
        let bone = &pose.bones[slot_data.bone_index];

        if !bone.active {
            end_clip_if_match(&mut active_clip, slot_idx);
            continue;
        }
        let Some(aref) = slot.attachment else {
            end_clip_if_match(&mut active_clip, slot_idx);
            continue;
        };
        let Some(att) = SkeletonPose::resolve_attachment(data, aref) else {
            end_clip_if_match(&mut active_clip, slot_idx);
            continue;
        };

        match att {
            AttachmentData::Clipping(clip) => {
                if active_clip.is_none() && clip.vertices.world_vertices_length >= 6 {
                    let mut poly_flat = vec![0.0f32; clip.vertices.world_vertices_length];
                    pose.compute_vertex_slice(
                        data,
                        slot_idx,
                        &clip.vertices,
                        0,
                        clip.vertices.world_vertices_length,
                        &mut poly_flat,
                    );
                    let mut poly: Vec<[f32; 2]> = poly_flat.as_chunks::<2>().0.to_vec();
                    let tris = triangulate_polygon_ccw(&mut poly);
                    if !tris.is_empty() {
                        active_clip = Some(ActiveClip {
                            end_slot: clip.end_slot,
                            triangles: tris,
                        });
                    }
                }
                continue;
            }
            AttachmentData::Region(ra) => {
                let (region_idx, offset, uvs) = if let Some(ref seq) = ra.sequence {
                    let seq_i = if slot.sequence_index >= 0 {
                        slot.sequence_index as usize
                    } else {
                        seq.setup_index.max(0) as usize
                    };
                    let ri = seq
                        .region_indices
                        .get(seq_i)
                        .copied()
                        .flatten()
                        .or(ra.region_index);
                    let reg = ri.and_then(|i| data.atlas.regions.get(i));
                    (
                        ri,
                        compute_region_offsets(
                            ra.x,
                            ra.y,
                            ra.rotation,
                            ra.scale_x,
                            ra.scale_y,
                            ra.width,
                            ra.height,
                            reg,
                        ),
                        compute_region_uvs(reg),
                    )
                } else {
                    (ra.region_index, ra.offset, ra.uvs)
                };

                let page_index = region_idx
                    .and_then(|i| data.atlas.regions.get(i))
                    .map(|r| r.page_index as i32)
                    .unwrap_or(-1);

                let mut verts = [0.0f32; 8];
                for k in 0..4 {
                    let ox = offset[k * 2];
                    let oy = offset[k * 2 + 1];
                    verts[k * 2] = ox * bone.a + oy * bone.b + bone.world_x;
                    verts[k * 2 + 1] = ox * bone.c + oy * bone.d + bone.world_y;
                }

                let color = pack_rgba_abgr(
                    skel_col.r * slot.color.r * ra.color.r,
                    skel_col.g * slot.color.g * ra.color.g,
                    skel_col.b * slot.color.b * ra.color.b,
                    skel_col.a * slot.color.a * ra.color.a,
                );

                let (vertices, indices) = if let Some(ref clip) = active_clip {
                    clip_triangles_to_vertices(&verts, &uvs, &QUAD_INDICES, &clip.triangles, color)
                } else {
                    let v = (0..4)
                        .map(|k| Vertex {
                            x: verts[k * 2],
                            y: verts[k * 2 + 1],
                            u: uvs[k * 2],
                            v: uvs[k * 2 + 1],
                            color,
                        })
                        .collect();
                    (v, QUAD_INDICES.to_vec())
                };

                if !vertices.is_empty() && !indices.is_empty() {
                    let placeholder = pose.resolve_placeholder_name(data, slot_idx, aref);
                    batches.push(RenderBatch {
                        page_index,
                        blend_mode: slot_data.blend_mode as i32,
                        slot_name: slot_data.name.clone(),
                        attachment_name: placeholder.to_owned(),
                        is_mesh: false,
                        vertices,
                        indices,
                    });
                }
            }
            AttachmentData::Mesh(ma) => {
                let wvl = ma.vertices.world_vertices_length;
                if wvl == 0 || ma.triangles.is_empty() {
                    end_clip_if_match(&mut active_clip, slot_idx);
                    continue;
                }

                let (region_idx, dynamic_uvs) = if let Some(ref seq) = ma.sequence {
                    let seq_i = if slot.sequence_index >= 0 {
                        slot.sequence_index as usize
                    } else {
                        seq.setup_index.max(0) as usize
                    };
                    let ri = seq
                        .region_indices
                        .get(seq_i)
                        .copied()
                        .flatten()
                        .or(ma.region_index);
                    let reg = ri.and_then(|i| data.atlas.regions.get(i));
                    (ri, Some(compute_mesh_uvs(&ma.region_uvs, reg, &data.atlas)))
                } else {
                    (ma.region_index, None)
                };

                let uvs = dynamic_uvs.as_deref().unwrap_or(&ma.uvs);
                let page_index = region_idx
                    .and_then(|i| data.atlas.regions.get(i))
                    .map(|r| r.page_index as i32)
                    .unwrap_or(-1);

                let mut wv = vec![0.0f32; wvl];
                pose.compute_vertex_slice(data, slot_idx, &ma.vertices, 0, wvl, &mut wv);

                let color = pack_rgba_abgr(
                    skel_col.r * slot.color.r * ma.color.r,
                    skel_col.g * slot.color.g * ma.color.g,
                    skel_col.b * slot.color.b * ma.color.b,
                    skel_col.a * slot.color.a * ma.color.a,
                );

                let (vertices, indices) = if let Some(ref clip) = active_clip {
                    clip_triangles_to_vertices(&wv, uvs, &ma.triangles, &clip.triangles, color)
                } else {
                    let vc = wvl / 2;
                    let mut v = Vec::with_capacity(vc);
                    for k in 0..vc {
                        v.push(Vertex {
                            x: wv[k * 2],
                            y: wv[k * 2 + 1],
                            u: uvs.get(k * 2).copied().unwrap_or(0.0),
                            v: uvs.get(k * 2 + 1).copied().unwrap_or(0.0),
                            color,
                        });
                    }
                    (v, ma.triangles.clone())
                };

                if !vertices.is_empty() && !indices.is_empty() {
                    let placeholder = pose.resolve_placeholder_name(data, slot_idx, aref);
                    batches.push(RenderBatch {
                        page_index,
                        blend_mode: slot_data.blend_mode as i32,
                        slot_name: slot_data.name.clone(),
                        attachment_name: placeholder.to_owned(),
                        is_mesh: true,
                        vertices,
                        indices,
                    });
                }
            }
            AttachmentData::BoundingBox(_) | AttachmentData::Path(_) | AttachmentData::Point(_) => {
            }
        }

        end_clip_if_match(&mut active_clip, slot_idx);
    }

    batches
}

fn end_clip_if_match(active_clip: &mut Option<ActiveClip>, slot_idx: usize) {
    if let Some(ref clip) = active_clip {
        if clip.end_slot == Some(slot_idx) {
            *active_clip = None;
        }
    }
}

// ── Ear-Clipping Polygon Triangulation & Sutherland–Hodgman Clipping ──────────

fn signed_area(poly: &[[f32; 2]]) -> f32 {
    let n = poly.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0f32;
    for i in 0..n {
        let a = poly[i];
        let b = poly[(i + 1) % n];
        sum += a[0] * b[1] - b[0] * a[1];
    }
    sum * 0.5
}

fn cross2(a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

fn point_in_tri_ccw(p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]) -> bool {
    cross2(a, b, p) >= 0.0 && cross2(b, c, p) >= 0.0 && cross2(c, a, p) >= 0.0
}

fn triangulate_polygon_ccw(poly: &mut [[f32; 2]]) -> Vec<[[f32; 2]; 3]> {
    if poly.len() < 3 {
        return Vec::new();
    }
    if signed_area(poly) < 0.0 {
        poly.reverse();
    }
    let mut indices: Vec<usize> = (0..poly.len()).collect();
    let mut tris = Vec::with_capacity(poly.len().saturating_sub(2));
    let mut guard = poly.len() * poly.len() + 16;

    while indices.len() > 3 && guard > 0 {
        guard -= 1;
        let m = indices.len();
        let mut clipped_ear = false;
        for i in 0..m {
            let prev = poly[indices[(i + m - 1) % m]];
            let curr = poly[indices[i]];
            let next = poly[indices[(i + 1) % m]];
            if cross2(prev, curr, next) <= 1e-6 {
                continue;
            }
            let mut contains_other = false;
            for j in 0..m {
                if j == i || j == (i + m - 1) % m || j == (i + 1) % m {
                    continue;
                }
                if point_in_tri_ccw(poly[indices[j]], prev, curr, next) {
                    contains_other = true;
                    break;
                }
            }
            if !contains_other {
                tris.push([prev, curr, next]);
                indices.remove(i);
                clipped_ear = true;
                break;
            }
        }
        if !clipped_ear {
            // Degenerate fallback: peel one vertex to guarantee termination.
            let prev = poly[indices[0]];
            let curr = poly[indices[1]];
            let next = poly[indices[2]];
            if cross2(prev, curr, next) > 0.0 {
                tris.push([prev, curr, next]);
            }
            indices.remove(1);
        }
    }

    if indices.len() == 3 {
        let a = poly[indices[0]];
        let b = poly[indices[1]];
        let c = poly[indices[2]];
        if cross2(a, b, c) > 1e-6 {
            tris.push([a, b, c]);
        }
    }

    tris
}

fn clip_poly_against_edge(
    input: &[[f32; 2]],
    edge_a: [f32; 2],
    edge_b: [f32; 2],
    output: &mut Vec<[f32; 2]>,
) {
    output.clear();
    if input.is_empty() {
        return;
    }
    let mut s = *input.last().unwrap();
    let mut s_inside = cross2(edge_a, edge_b, s) >= -1e-5;
    for &e in input {
        let e_inside = cross2(edge_a, edge_b, e) >= -1e-5;
        if e_inside {
            if !s_inside {
                if let Some(pt) = intersect_segment_line(s, e, edge_a, edge_b) {
                    output.push(pt);
                }
            }
            output.push(e);
        } else if s_inside {
            if let Some(pt) = intersect_segment_line(s, e, edge_a, edge_b) {
                output.push(pt);
            }
        }
        s = e;
        s_inside = e_inside;
    }
}

fn intersect_segment_line(
    p1: [f32; 2],
    p2: [f32; 2],
    l1: [f32; 2],
    l2: [f32; 2],
) -> Option<[f32; 2]> {
    let dx1 = p2[0] - p1[0];
    let dy1 = p2[1] - p1[1];
    let dx2 = l2[0] - l1[0];
    let dy2 = l2[1] - l1[1];
    let denom = dx1 * dy2 - dy1 * dx2;
    if denom.abs() <= 1e-12 {
        return None;
    }
    let t = ((l1[0] - p1[0]) * dy2 - (l1[1] - p1[1]) * dx2) / denom;
    Some([p1[0] + t * dx1, p1[1] + t * dy1])
}

fn clip_triangles_to_vertices(
    verts: &[f32],
    uvs: &[f32],
    indices: &[u16],
    clip_tris: &[[[f32; 2]; 3]],
    color: u32,
) -> (Vec<Vertex>, Vec<u16>) {
    let mut out_verts = Vec::new();
    let mut out_indices = Vec::new();
    let mut buf_a: Vec<[f32; 2]> = Vec::with_capacity(12);
    let mut buf_b: Vec<[f32; 2]> = Vec::with_capacity(12);

    for tri in indices.as_chunks::<3>().0 {
        let (i0, i1, i2) = (
            tri[0] as usize * 2,
            tri[1] as usize * 2,
            tri[2] as usize * 2,
        );
        if i0 + 1 >= verts.len() || i1 + 1 >= verts.len() || i2 + 1 >= verts.len() {
            continue;
        }
        let x1 = verts[i0];
        let y1 = verts[i0 + 1];
        let x2 = verts[i1];
        let y2 = verts[i1 + 1];
        let x3 = verts[i2];
        let y3 = verts[i2 + 1];
        let u1 = uvs.get(i0).copied().unwrap_or(0.0);
        let v1 = uvs.get(i0 + 1).copied().unwrap_or(0.0);
        let u2 = uvs.get(i1).copied().unwrap_or(0.0);
        let v2 = uvs.get(i1 + 1).copied().unwrap_or(0.0);
        let u3 = uvs.get(i2).copied().unwrap_or(0.0);
        let v3 = uvs.get(i2 + 1).copied().unwrap_or(0.0);

        let d = (y2 - y3) * (x1 - x3) + (x3 - x2) * (y1 - y3);
        let inv_d = if d.abs() > 1e-12 { 1.0 / d } else { 0.0 };

        for ct in clip_tris {
            buf_a.clear();
            buf_a.push([x1, y1]);
            buf_a.push([x2, y2]);
            buf_a.push([x3, y3]);

            clip_poly_against_edge(&buf_a, ct[0], ct[1], &mut buf_b);
            if buf_b.len() < 3 {
                continue;
            }
            clip_poly_against_edge(&buf_b, ct[1], ct[2], &mut buf_a);
            if buf_a.len() < 3 {
                continue;
            }
            clip_poly_against_edge(&buf_a, ct[2], ct[0], &mut buf_b);
            if buf_b.len() < 3 {
                continue;
            }

            let base = out_verts.len();
            if base + buf_b.len() > u16::MAX as usize {
                break;
            }
            for &[px, py] in &buf_b {
                let (u, v) = if inv_d != 0.0 {
                    let a = ((y2 - y3) * (px - x3) + (x3 - x2) * (py - y3)) * inv_d;
                    let b = ((y3 - y1) * (px - x3) + (x1 - x3) * (py - y3)) * inv_d;
                    let c = 1.0 - a - b;
                    (u1 * a + u2 * b + u3 * c, v1 * a + v2 * b + v3 * c)
                } else {
                    (u1, v1)
                };
                out_verts.push(Vertex {
                    x: px,
                    y: py,
                    u,
                    v,
                    color,
                });
            }
            for k in 1..buf_b.len() - 1 {
                out_indices.push(base as u16);
                out_indices.push((base + k) as u16);
                out_indices.push((base + k + 1) as u16);
            }
        }
    }

    (out_verts, out_indices)
}
