/**
 * Shared WebGPU & WebGL2/WebGL Spine 2D Batch Renderer.
 * Renders Spine meshes/regions (position, UV, vertex RGBA tint, 4 blend modes)
 * plus world origin axes onto `#workspaceGpuCanvas` behind `#workspaceCanvas`.
 */
(function initSpineGpuRendererModule(global) {
  "use strict";

  const STORAGE_KEY = "spineToolkitRendererMode";
  const BYTES_PER_VERTEX = 20; // f32 x, f32 y, f32 u, f32 v, u32 rgba8
  const RING_SEGS = 14;
  const RING_COS = new Float32Array(RING_SEGS);
  const RING_SIN = new Float32Array(RING_SEGS);
  for (let i = 0; i < RING_SEGS; i += 1) {
    const a = (i / RING_SEGS) * Math.PI * 2;
    RING_COS[i] = Math.cos(a);
    RING_SIN[i] = Math.sin(a);
  }
  const SOFTWARE_GPU_RE = /swiftshader|microsoft basic render|llvmpipe|softpipe|mesa offscreen|software rasterizer|warp/i;

  function packRgbaBytes(r, g, b, aByte) {
    return (((aByte & 255) << 24) | ((b & 255) << 16) | ((g & 255) << 8) | (r & 255)) >>> 0;
  }

  function packRgbaFloat(r, g, b, aFloat) {
    const aByte = Math.max(0, Math.min(255, Math.round(aFloat * 255)));
    return packRgbaBytes(r, g, b, aByte);
  }

  function ensureStaging(staging, vertexCount, indexCount) {
    if (!staging.vBuf || staging.vCap < vertexCount) {
      const nextCap = Math.max(4096, vertexCount * 2);
      const nextBuf = new ArrayBuffer(nextCap * BYTES_PER_VERTEX);
      if (staging.vU8 && staging.vCap > 0) {
        new Uint8Array(nextBuf).set(staging.vU8);
      }
      staging.vCap = nextCap;
      staging.vBuf = nextBuf;
      staging.vF32 = new Float32Array(nextBuf);
      staging.vU32 = new Uint32Array(nextBuf);
      staging.vU8 = new Uint8Array(nextBuf);
    }
    const alignedIndices = (Math.max(4096, indexCount * 2) + 1) & ~1;
    if (!staging.iU16 || staging.iCap < indexCount) {
      const nextI = new Uint16Array(alignedIndices);
      if (staging.iU16) nextI.set(staging.iU16);
      staging.iCap = alignedIndices;
      staging.iU16 = nextI;
    }
  }

  /**
   * Append GPU-triangulated bone wedges, IK outlines, crosshairs, joint rings,
   * and mesh wireframes/vertices directly into the staging buffer (pageIndex -1).
   */
  function appendGpuOverlayGeometry(staging, drawList, vCursor, iCursor, overlaySpec, viewportTransform) {
    if (!overlaySpec || !viewportTransform || !(viewportTransform.scale > 0)) {
      return { vCursor, iCursor };
    }
    const bones = overlaySpec.bones;
    const mesh = overlaySpec.mesh;
    const hasBones = Array.isArray(bones) && bones.length > 0;
    const hasMesh = Boolean(mesh && (mesh.edges?.length || mesh.vertices?.length));
    if (!hasBones && !hasMesh) return { vCursor, iCursor };

    const invScale = 1 / Math.max(1e-5, viewportTransform.scale);
    const uiScale = overlaySpec.uiScale || 1;
    const px = uiScale * invScale;

    let cmdVertStart = vCursor;
    let cmdIdxStart = iCursor;
    let curGroupVerts = 0;

    const flushCmd = () => {
      if (iCursor > cmdIdxStart) {
        drawList.push({
          pageIndex: -1,
          blendMode: 0,
          firstVertByte: cmdVertStart * BYTES_PER_VERTEX,
          vertByteLen: curGroupVerts * BYTES_PER_VERTEX,
          firstIndex: cmdIdxStart,
          indexCount: iCursor - cmdIdxStart,
        });
      }
      cmdVertStart = vCursor;
      cmdIdxStart = iCursor;
      curGroupVerts = 0;
    };

    const reserve = (nv, ni) => {
      if (curGroupVerts + nv > 60000) flushCmd();
      if (vCursor + nv > staging.vCap || iCursor + ni > staging.iCap) {
        ensureStaging(staging, vCursor + nv + 2048, iCursor + ni + 4096);
      }
    };

    const pushSegment = (x0, y0, x1, y1, halfThick, colorU32) => {
      const dx = x1 - x0;
      const dy = y1 - y0;
      const len = Math.hypot(dx, dy);
      if (len < 1e-6) return;
      const nx = (-dy / len) * halfThick;
      const ny = (dx / len) * halfThick;
      reserve(4, 6);
      const { vF32, vU32, iU16 } = staging;
      const lb = curGroupVerts;
      let b5 = vCursor * 5;
      vF32[b5] = x0 + nx; vF32[b5 + 1] = y0 + ny; vF32[b5 + 2] = 0.5; vF32[b5 + 3] = 0.5; vU32[b5 + 4] = colorU32; b5 += 5;
      vF32[b5] = x1 + nx; vF32[b5 + 1] = y1 + ny; vF32[b5 + 2] = 0.5; vF32[b5 + 3] = 0.5; vU32[b5 + 4] = colorU32; b5 += 5;
      vF32[b5] = x1 - nx; vF32[b5 + 1] = y1 - ny; vF32[b5 + 2] = 0.5; vF32[b5 + 3] = 0.5; vU32[b5 + 4] = colorU32; b5 += 5;
      vF32[b5] = x0 - nx; vF32[b5 + 1] = y0 - ny; vF32[b5 + 2] = 0.5; vF32[b5 + 3] = 0.5; vU32[b5 + 4] = colorU32;
      vCursor += 4;
      curGroupVerts += 4;
      iU16[iCursor++] = lb; iU16[iCursor++] = lb + 1; iU16[iCursor++] = lb + 2;
      iU16[iCursor++] = lb; iU16[iCursor++] = lb + 2; iU16[iCursor++] = lb + 3;
    };

    const pushDisc = (cx, cy, radius, colorU32) => {
      if (radius <= 0) return;
      reserve(RING_SEGS + 1, RING_SEGS * 3);
      const { vF32, vU32, iU16 } = staging;
      const lb = curGroupVerts;
      let b5 = vCursor * 5;
      vF32[b5] = cx; vF32[b5 + 1] = cy; vF32[b5 + 2] = 0.5; vF32[b5 + 3] = 0.5; vU32[b5 + 4] = colorU32;
      b5 += 5;
      for (let i = 0; i < RING_SEGS; i += 1) {
        vF32[b5] = cx + RING_COS[i] * radius;
        vF32[b5 + 1] = cy + RING_SIN[i] * radius;
        vF32[b5 + 2] = 0.5;
        vF32[b5 + 3] = 0.5;
        vU32[b5 + 4] = colorU32;
        b5 += 5;
      }
      vCursor += RING_SEGS + 1;
      curGroupVerts += RING_SEGS + 1;
      for (let i = 0; i < RING_SEGS; i += 1) {
        const next = (i + 1) % RING_SEGS;
        iU16[iCursor++] = lb;
        iU16[iCursor++] = lb + 1 + i;
        iU16[iCursor++] = lb + 1 + next;
      }
    };

    const pushRing = (cx, cy, innerR, outerR, colorU32) => {
      if (outerR <= innerR) return;
      reserve(RING_SEGS * 2, RING_SEGS * 6);
      const { vF32, vU32, iU16 } = staging;
      const lb = curGroupVerts;
      let b5 = vCursor * 5;
      for (let i = 0; i < RING_SEGS; i += 1) {
        const c = RING_COS[i];
        const s = RING_SIN[i];
        vF32[b5] = cx + c * innerR; vF32[b5 + 1] = cy + s * innerR; vF32[b5 + 2] = 0.5; vF32[b5 + 3] = 0.5; vU32[b5 + 4] = colorU32; b5 += 5;
        vF32[b5] = cx + c * outerR; vF32[b5 + 1] = cy + s * outerR; vF32[b5 + 2] = 0.5; vF32[b5 + 3] = 0.5; vU32[b5 + 4] = colorU32; b5 += 5;
      }
      vCursor += RING_SEGS * 2;
      curGroupVerts += RING_SEGS * 2;
      for (let i = 0; i < RING_SEGS; i += 1) {
        const a0 = lb + i * 2;
        const a1 = a0 + 1;
        const next = ((i + 1) % RING_SEGS) * 2;
        const b0 = lb + next;
        const b1 = b0 + 1;
        iU16[iCursor++] = a0; iU16[iCursor++] = a1; iU16[iCursor++] = b1;
        iU16[iCursor++] = a0; iU16[iCursor++] = b1; iU16[iCursor++] = b0;
      }
    };

    const pushQuadPoly = (p0x, p0y, p1x, p1y, p2x, p2y, p3x, p3y, colorU32) => {
      reserve(4, 6);
      const { vF32, vU32, iU16 } = staging;
      const lb = curGroupVerts;
      let b5 = vCursor * 5;
      vF32[b5] = p0x; vF32[b5 + 1] = p0y; vF32[b5 + 2] = 0.5; vF32[b5 + 3] = 0.5; vU32[b5 + 4] = colorU32; b5 += 5;
      vF32[b5] = p1x; vF32[b5 + 1] = p1y; vF32[b5 + 2] = 0.5; vF32[b5 + 3] = 0.5; vU32[b5 + 4] = colorU32; b5 += 5;
      vF32[b5] = p2x; vF32[b5 + 1] = p2y; vF32[b5 + 2] = 0.5; vF32[b5 + 3] = 0.5; vU32[b5 + 4] = colorU32; b5 += 5;
      vF32[b5] = p3x; vF32[b5 + 1] = p3y; vF32[b5 + 2] = 0.5; vF32[b5 + 3] = 0.5; vU32[b5 + 4] = colorU32;
      vCursor += 4;
      curGroupVerts += 4;
      iU16[iCursor++] = lb; iU16[iCursor++] = lb + 1; iU16[iCursor++] = lb + 2;
      iU16[iCursor++] = lb; iU16[iCursor++] = lb + 2; iU16[iCursor++] = lb + 3;
    };

    // 1) Mesh overlay edges & vertices (rendered beneath bones, matching Spine order)
    if (hasMesh) {
      const edges = mesh.edges;
      if (Array.isArray(edges)) {
        for (let i = 0; i < edges.length; i += 1) {
          const e = edges[i];
          pushSegment(e.x0, e.y0, e.x1, e.y1, (e.width || 1.2) * 0.5 * px, e.color >>> 0);
        }
      }
      const verts = mesh.vertices;
      if (Array.isArray(verts)) {
        for (let i = 0; i < verts.length; i += 1) {
          const v = verts[i];
          if (v.haloColor) {
            pushDisc(v.x, v.y, 8.2 * px, v.haloColor >>> 0);
          }
          const r = (v.radius || 4.2) * px;
          const sw = (v.strokeWidth || 1.4) * px;
          pushDisc(v.x, v.y, r + sw * 0.5, v.strokeColor >>> 0);
          pushDisc(v.x, v.y, Math.max(0.5 * px, r - sw * 0.35), v.fillColor >>> 0);
        }
      }
    }

    // 2) Bones overlay (wedges, IK hollow frames, zero-length crosshairs, joint rings)
    if (hasBones) {
      const jointR = 5.5 * px;
      const selColor = packRgbaBytes(229, 255, 172, 255);
      for (let i = 0; i < bones.length; i += 1) {
        const b = bones[i];
        const opacity = b.selected ? Math.max(0.08, b.a) : b.a;
        if (opacity <= 0.005) continue;
        const bodyCol = packRgbaFloat(b.r, b.g, b.b, (b.selected ? 0.96 : 0.88) * opacity);
        const darkStroke = packRgbaFloat(14, 16, 20, 0.92 * opacity);
        const darkCore = packRgbaFloat(32, 34, 38, 0.92 * opacity);
        const ringR = Math.round(b.r + (255 - b.r) * 0.62);
        const ringG = Math.round(b.g + (255 - b.g) * 0.62);
        const ringB = Math.round(b.b + (255 - b.b) * 0.62);
        const ringCol = packRgbaFloat(ringR, ringG, ringB, 0.94 * opacity);
        const selCol = packRgbaFloat(229, 255, 172, opacity);

        const dx = b.endX - b.x;
        const dy = b.endY - b.y;
        const dist = Math.hypot(dx, dy);

        if (b.hasLength && dist > 2 * px) {
          const ux = dx / dist;
          const uy = dy / dist;
          const pnx = -uy;
          const pny = ux;
          const halfW = Math.min(5.5 * px, Math.max(2.2 * px, dist * 0.28));
          const baseDist = Math.min(jointR * 0.92, dist * 0.25);
          const shoulderDist = Math.min(baseDist + halfW * 1.15, baseDist + (dist - baseDist) * 0.35);

          const p0x = b.x + ux * baseDist;
          const p0y = b.y + uy * baseDist;
          const p1x = b.x + ux * shoulderDist + pnx * halfW;
          const p1y = b.y + uy * shoulderDist + pny * halfW;
          const p2x = b.endX;
          const p2y = b.endY;
          const p3x = b.x + ux * shoulderDist - pnx * halfW;
          const p3y = b.y + uy * shoulderDist - pny * halfW;

          const strokeEdges = (halfThick, col) => {
            pushSegment(p0x, p0y, p1x, p1y, halfThick, col);
            pushSegment(p1x, p1y, p2x, p2y, halfThick, col);
            pushSegment(p2x, p2y, p3x, p3y, halfThick, col);
            pushSegment(p3x, p3y, p0x, p0y, halfThick, col);
          };

          if (b.isIk) {
            if (b.selected) strokeEdges(2.0 * px, selCol);
            strokeEdges(1.45 * px, darkStroke);
            strokeEdges(0.95 * px, bodyCol);
          } else {
            if (b.selected) strokeEdges(1.6 * px, selCol);
            strokeEdges(0.75 * px, darkStroke);
            pushQuadPoly(p0x, p0y, p1x, p1y, p2x, p2y, p3x, p3y, bodyCol);
          }
        } else {
          const crossLen = 8.5 * px;
          const l1 = Math.hypot(b.ax1, b.ay1) || 1;
          const l2 = Math.hypot(b.ax2, b.ay2) || 1;
          const u1x = b.ax1 / l1;
          const u1y = b.ay1 / l1;
          const u2x = b.ax2 / l2;
          const u2y = b.ay2 / l2;
          const crossDark = packRgbaFloat(14, 16, 20, 0.85 * opacity);
          pushSegment(b.x - u1x * crossLen, b.y - u1y * crossLen, b.x + u1x * crossLen, b.y + u1y * crossLen, 1.3 * px, crossDark);
          pushSegment(b.x - u2x * crossLen, b.y - u2y * crossLen, b.x + u2x * crossLen, b.y + u2y * crossLen, 1.3 * px, crossDark);
          pushSegment(b.x - u1x * crossLen, b.y - u1y * crossLen, b.x + u1x * crossLen, b.y + u1y * crossLen, 0.65 * px, bodyCol);
          pushSegment(b.x - u2x * crossLen, b.y - u2y * crossLen, b.x + u2x * crossLen, b.y + u2y * crossLen, 0.65 * px, bodyCol);
        }

        // Joint ring at bone origin
        if (b.selected) {
          pushRing(b.x, b.y, jointR, jointR + 2.1 * px, opacity >= 0.99 ? selColor : selCol);
        }
        pushDisc(b.x, b.y, jointR + 1.5 * px, darkStroke);
        pushDisc(b.x, b.y, jointR + 0.4 * px, ringCol);
        pushDisc(b.x, b.y, Math.max(1.2 * px, jointR - 1.3 * px), darkCore);
      }
    }

    flushCmd();
    return { vCursor, iCursor };
  }

  /**
   * Build a standard RenderBatch array for native Desktop Vulkan/OpenGL GPU overlay.
   */
  function buildOverlayBatchesForDesktop(overlaySpec, viewportTransform) {
    if (!overlaySpec || !viewportTransform) return [];
    const tmpStaging = { vCap: 0, iCap: 0, vBuf: null, vF32: null, vU32: null, vU8: null, iU16: null };
    const drawList = [];
    const res = appendGpuOverlayGeometry(tmpStaging, drawList, 0, 0, overlaySpec, viewportTransform);
    if (!res.iCursor || !drawList.length) return [];
    const out = [];
    for (let c = 0; c < drawList.length; c += 1) {
      const cmd = drawList[c];
      const vStart = cmd.firstVertByte / BYTES_PER_VERTEX;
      const vCount = cmd.vertByteLen / BYTES_PER_VERTEX;
      const vertices = new Array(vCount);
      for (let i = 0; i < vCount; i += 1) {
        const b5 = (vStart + i) * 5;
        vertices[i] = {
          x: tmpStaging.vF32[b5],
          y: tmpStaging.vF32[b5 + 1],
          u: 0.5,
          v: 0.5,
          color: tmpStaging.vU32[b5 + 4],
        };
      }
      const indices = Array.from(tmpStaging.iU16.subarray(cmd.firstIndex, cmd.firstIndex + cmd.indexCount));
      out.push({
        page_index: -1,
        blend_mode: 0,
        slot_name: "",
        attachment_name: "",
        is_mesh: false,
        vertices,
        indices,
      });
    }
    return out;
  }

  /**
   * Zero-allocation-per-vertex command packer: writes directly into reusable typed
   * arrays (`staging.vF32`/`vU32`/`vU8`/`iU16`) and merges adjacent compatible runs.
   * Supports both JS batch objects and zero-copy binary batches (`_binVertBytes`/`_binIndices`).
   */
  function packRenderCommands(staging, batches, viewportTransform, showImages, showAxes, overlaySpec = null) {
    let maxVerts = 0;
    let maxIndices = 0;

    let drawXAxis = false;
    let drawYAxis = false;
    let axisMinX = 0;
    let axisMaxX = 0;
    let axisMinY = 0;
    let axisMaxY = 0;
    let axisPx = 0;
    if (showAxes && viewportTransform && viewportTransform.scale > 0) {
      const halfW = viewportTransform.width / (2 * viewportTransform.scale);
      const halfH = viewportTransform.height / (2 * viewportTransform.scale);
      axisMinX = viewportTransform.centerX - halfW;
      axisMaxX = viewportTransform.centerX + halfW;
      axisMinY = viewportTransform.centerY - halfH;
      axisMaxY = viewportTransform.centerY + halfH;
      axisPx = 0.5 / viewportTransform.scale;
      drawYAxis = axisMinX <= 0 && axisMaxX >= 0;
      drawXAxis = axisMinY <= 0 && axisMaxY >= 0;
      if (drawYAxis) {
        maxVerts += 4;
        maxIndices += 6;
      }
      if (drawXAxis) {
        maxVerts += 4;
        maxIndices += 6;
      }
    }

    if (showImages && Array.isArray(batches)) {
      for (let b = 0; b < batches.length; b += 1) {
        const batch = batches[b];
        const vLen = batch?._binVertCount ?? batch?.vertices?.length ?? 0;
        const iLen = batch?._binIndices?.length ?? batch?.indices?.length ?? 0;
        if (!vLen || !iLen) continue;
        maxVerts += vLen;
        maxIndices += iLen;
      }
    }

    const hasOverlay = Boolean(overlaySpec && (overlaySpec.bones?.length || overlaySpec.mesh));
    const drawList = [];
    if (maxIndices === 0 && !hasOverlay) {
      return { drawList, vCursor: 0, iCursor: 0 };
    }

    ensureStaging(staging, Math.max(maxVerts, 64), Math.max(maxIndices, 128));
    const { vF32, vU32, vU8, iU16 } = staging;
    let vCursor = 0;
    let iCursor = 0;

    // 1) World-origin axes rendered as 1px quads before batches
    if (drawYAxis || drawXAxis) {
      const axisColor = packRgbaBytes(18, 19, 20, 158) >>> 0;
      const firstVert = vCursor;
      const firstIndex = iCursor;
      const pushQuad = (x0, y0, x1, y1) => {
        const localBase = vCursor - firstVert;
        let base5 = vCursor * 5;
        vF32[base5] = x0; vF32[base5 + 1] = y0; vF32[base5 + 2] = 0.5; vF32[base5 + 3] = 0.5; vU32[base5 + 4] = axisColor;
        base5 += 5;
        vF32[base5] = x1; vF32[base5 + 1] = y0; vF32[base5 + 2] = 0.5; vF32[base5 + 3] = 0.5; vU32[base5 + 4] = axisColor;
        base5 += 5;
        vF32[base5] = x1; vF32[base5 + 1] = y1; vF32[base5 + 2] = 0.5; vF32[base5 + 3] = 0.5; vU32[base5 + 4] = axisColor;
        base5 += 5;
        vF32[base5] = x0; vF32[base5 + 1] = y1; vF32[base5 + 2] = 0.5; vF32[base5 + 3] = 0.5; vU32[base5 + 4] = axisColor;
        vCursor += 4;
        iU16[iCursor++] = localBase;
        iU16[iCursor++] = localBase + 1;
        iU16[iCursor++] = localBase + 2;
        iU16[iCursor++] = localBase + 2;
        iU16[iCursor++] = localBase + 3;
        iU16[iCursor++] = localBase;
      };
      if (drawYAxis) pushQuad(-axisPx, axisMinY, axisPx, axisMaxY);
      if (drawXAxis) pushQuad(axisMinX, -axisPx, axisMaxX, axisPx);
      if (iCursor > firstIndex) {
        drawList.push({
          pageIndex: -1,
          blendMode: 0,
          firstVertByte: firstVert * BYTES_PER_VERTEX,
          vertByteLen: (vCursor - firstVert) * BYTES_PER_VERTEX,
          firstIndex,
          indexCount: iCursor - firstIndex,
        });
      }
    }

    // 2) Spine batches (pack directly & merge adjacent compatible runs up to 60k vertices)
    if (showImages && Array.isArray(batches)) {
      let curCmd = null;
      let curGroupVerts = 0;

      for (let b = 0; b < batches.length; b += 1) {
        const batch = batches[b];
        const binVertBytes = batch?._binVertBytes || null;
        const binIndices = batch?._binIndices || null;
        const verts = binVertBytes ? null : batch?.vertices;
        const idxs = binIndices || batch?.indices;
        const vLen = binVertBytes ? batch._binVertCount : (verts?.length || 0);
        const iLen = idxs?.length || 0;
        if (!vLen || !iLen) continue;

        const pageIndex = typeof batch.page_index === "number" ? batch.page_index : -1;
        const blendMode = Number.isInteger(batch.blend_mode) ? (batch.blend_mode & 3) : 0;

        const canMerge =
          curCmd !== null &&
          curCmd.pageIndex === pageIndex &&
          curCmd.blendMode === blendMode &&
          curGroupVerts + vLen <= 60000;

        if (!canMerge) {
          curGroupVerts = 0;
          curCmd = {
            pageIndex,
            blendMode,
            firstVertByte: vCursor * BYTES_PER_VERTEX,
            vertByteLen: 0,
            firstIndex: iCursor,
            indexCount: 0,
          };
          drawList.push(curCmd);
        }

        const localBase = curGroupVerts;
        if (binVertBytes) {
          // Zero-parse fast memcpy directly from binary IPC ArrayBuffer into GPU staging!
          vU8.set(binVertBytes, vCursor * BYTES_PER_VERTEX);
        } else {
          for (let i = 0; i < vLen; i += 1) {
            const v = verts[i];
            const base5 = (vCursor + i) * 5;
            vF32[base5] = v.x;
            vF32[base5 + 1] = v.y;
            vF32[base5 + 2] = v.u;
            vF32[base5 + 3] = v.v;
            vU32[base5 + 4] = (v.color ?? 0xffffffff) >>> 0;
          }
        }
        vCursor += vLen;
        curGroupVerts += vLen;
        curCmd.vertByteLen = curGroupVerts * BYTES_PER_VERTEX;

        const iStart = iCursor;
        if (localBase === 0 && binIndices && (iLen % 3 === 0)) {
          iU16.set(binIndices, iCursor);
          iCursor += iLen;
        } else {
          for (let i = 0; i + 2 < iLen; i += 3) {
            const i0 = idxs[i];
            const i1 = idxs[i + 1];
            const i2 = idxs[i + 2];
            if (i0 < vLen && i1 < vLen && i2 < vLen) {
              iU16[iCursor++] = localBase + i0;
              iU16[iCursor++] = localBase + i1;
              iU16[iCursor++] = localBase + i2;
            }
          }
        }
        curCmd.indexCount += iCursor - iStart;
      }
    }

    // 3) GPU overlay geometry (bones, mesh wireframes, vertices) in the exact same GPU pass
    if (hasOverlay) {
      const after = appendGpuOverlayGeometry(staging, drawList, vCursor, iCursor, overlaySpec, viewportTransform);
      vCursor = after.vCursor;
      iCursor = after.iCursor;
    }

    return { drawList, vCursor, iCursor };
  }

  // ── WebGPU Backend ──────────────────────────────────────────────────────────

  class WebGpuBackend {
    constructor(canvas, device, context, format, adapterName = "", isHardwareGpu = true) {
      this.kind = "webgpu";
      this.adapterName = adapterName;
      this.isHardwareGpu = isHardwareGpu;
      this.canvas = canvas;
      this.device = device;
      this.context = context;
      this.format = format;
      this.staging = { vCap: 0, iCap: 0, vBuf: null, vF32: null, vU32: null, vU8: null, iU16: null };
      this.uniformF32 = new Float32Array(4);
      this.pageEntries = new Map();
      this.nextTexId = 1;
      this.imageIds = new WeakMap();
      this.vGpuBuf = null;
      this.vGpuBytes = 0;
      this.iGpuBuf = null;
      this.iGpuBytes = 0;
      this.initResources();
    }

    static async create(canvas, { requireHardware = false } = {}) {
      if (!global.navigator?.gpu) {
        throw new Error("Current browser/WebView does not support WebGPU.");
      }
      const adapter =
        (await global.navigator.gpu.requestAdapter({ powerPreference: "high-performance" })) ||
        (await global.navigator.gpu.requestAdapter({ powerPreference: "low-power" })) ||
        (await global.navigator.gpu.requestAdapter());
      if (!adapter) {
        throw new Error("No WebGPU-capable GPU adapter found.");
      }
      let adapterName = "";
      try {
        const info = adapter.info || (typeof adapter.requestAdapterInfo === "function" ? await adapter.requestAdapterInfo() : null);
        adapterName = [info?.vendor, info?.device, info?.description].filter(Boolean).join(" ").trim();
      } catch (_) {}
      const isHardwareGpu = !adapter.isFallbackAdapter && !SOFTWARE_GPU_RE.test(adapterName);
      if (requireHardware && !isHardwareGpu) {
        throw new Error(`WebGPU adapter is software fallback (${adapterName || "CPU"}).`);
      }
      const device = await adapter.requestDevice();
      const context = canvas.getContext("webgpu");
      if (!context) {
        throw new Error("Failed to initialize WebGPU canvas context.");
      }
      const format = global.navigator.gpu.getPreferredCanvasFormat();
      context.configure({
        device,
        format,
        alphaMode: "premultiplied",
      });
      return new WebGpuBackend(canvas, device, context, format, adapterName, isHardwareGpu);
    }

    initResources() {
      const wgsl = /* wgsl */ `
        struct ViewUniform {
          view: vec4<f32>, // centerX, centerY, sx, sy
        };
        @group(0) @binding(0) var<uniform> uView: ViewUniform;
        @group(1) @binding(0) var uSampler: sampler;
        @group(1) @binding(1) var uTex: texture_2d<f32>;

        struct VsOut {
          @builtin(position) pos: vec4<f32>,
          @location(0) uv: vec2<f32>,
          @location(1) color: vec4<f32>,
        };

        @vertex
        fn vsMain(
          @location(0) inPos: vec2<f32>,
          @location(1) inUv: vec2<f32>,
          @location(2) inCol: vec4<f32>,
        ) -> VsOut {
          var out: VsOut;
          let nx = (inPos.x - uView.view.x) * uView.view.z;
          let ny = (inPos.y - uView.view.y) * uView.view.w;
          out.pos = vec4<f32>(nx, ny, 0.0, 1.0);
          out.uv = inUv;
          out.color = inCol;
          return out;
        }

        @fragment
        fn fsMain(in: VsOut) -> @location(0) vec4<f32> {
          let sampled = textureSample(uTex, uSampler, in.uv);
          let c = sampled * in.color;
          return vec4<f32>(c.rgb * c.a, c.a);
        }
      `;
      const module = this.device.createShaderModule({ code: wgsl });
      const viewBgl = this.device.createBindGroupLayout({
        entries: [{
          binding: 0,
          visibility: GPUShaderStage.VERTEX,
          buffer: { type: "uniform" },
        }],
      });
      this.texBgl = this.device.createBindGroupLayout({
        entries: [
          { binding: 0, visibility: GPUShaderStage.FRAGMENT, sampler: { type: "filtering" } },
          { binding: 1, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: "float" } },
        ],
      });
      const layout = this.device.createPipelineLayout({ bindGroupLayouts: [viewBgl, this.texBgl] });

      this.uniformBuf = this.device.createBuffer({
        size: 16,
        usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
      });
      this.viewBindGroup = this.device.createBindGroup({
        layout: viewBgl,
        entries: [{ binding: 0, resource: { buffer: this.uniformBuf } }],
      });
      this.sampler = this.device.createSampler({
        magFilter: "linear",
        minFilter: "linear",
        addressModeU: "clamp-to-edge",
        addressModeV: "clamp-to-edge",
      });

      const blendDefs = [
        // 0: Normal (premultiplied)
        {
          color: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
          alpha: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
        },
        // 1: Additive
        {
          color: { srcFactor: "one", dstFactor: "one", operation: "add" },
          alpha: { srcFactor: "zero", dstFactor: "one", operation: "add" },
        },
        // 2: Multiply
        {
          color: { srcFactor: "dst", dstFactor: "one-minus-src-alpha", operation: "add" },
          alpha: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
        },
        // 3: Screen
        {
          color: { srcFactor: "one", dstFactor: "one-minus-src", operation: "add" },
          alpha: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
        },
      ];

      this.pipelines = blendDefs.map(blend =>
        this.device.createRenderPipeline({
          layout,
          vertex: {
            module,
            entryPoint: "vsMain",
            buffers: [{
              arrayStride: BYTES_PER_VERTEX,
              attributes: [
                { shaderLocation: 0, offset: 0, format: "float32x2" },
                { shaderLocation: 1, offset: 8, format: "float32x2" },
                { shaderLocation: 2, offset: 16, format: "unorm8x4" },
              ],
            }],
          },
          fragment: {
            module,
            entryPoint: "fsMain",
            targets: [{ format: this.format, blend }],
          },
          primitive: { topology: "triangle-list", cullMode: "none" },
        }),
      );

      // Solid 1x1 white fallback texture for axes / untextured triangles
      const whiteTex = this.device.createTexture({
        size: [1, 1],
        format: "rgba8unorm",
        usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT,
      });
      this.device.queue.writeTexture(
        { texture: whiteTex },
        new Uint8Array([255, 255, 255, 255]),
        { bytesPerRow: 4 },
        [1, 1],
      );
      this.whiteEntry = {
        tex: whiteTex,
        bindGroup: this.device.createBindGroup({
          layout: this.texBgl,
          entries: [
            { binding: 0, resource: this.sampler },
            { binding: 1, resource: whiteTex.createView() },
          ],
        }),
      };
    }

    ensureGpuBuffers(vBytesNeeded, iBytesNeeded) {
      const vSize = Math.max(16384, vBytesNeeded);
      const iSize = Math.max(8192, (iBytesNeeded + 3) & ~3);
      if (!this.vGpuBuf || this.vGpuBytes < vSize) {
        this.vGpuBuf?.destroy();
        this.vGpuBytes = vSize * 2;
        this.vGpuBuf = this.device.createBuffer({
          size: this.vGpuBytes,
          usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST,
        });
      }
      if (!this.iGpuBuf || this.iGpuBytes < iSize) {
        this.iGpuBuf?.destroy();
        this.iGpuBytes = iSize * 2;
        this.iGpuBuf = this.device.createBuffer({
          size: this.iGpuBytes,
          usage: GPUBufferUsage.INDEX | GPUBufferUsage.COPY_DST,
        });
      }
    }

    getImageId(img) {
      let id = this.imageIds.get(img);
      if (!id) {
        id = this.nextTexId++;
        this.imageIds.set(img, id);
      }
      return id;
    }

    setTextures(images) {
      const keepIds = new Set();
      if (Array.isArray(images)) {
        for (const img of images) {
          if (img) keepIds.add(this.getImageId(img));
        }
      }
      for (const [id, entry] of this.pageEntries.entries()) {
        if (!keepIds.has(id)) {
          entry.tex?.destroy();
          this.pageEntries.delete(id);
        }
      }
    }

    getTextureBindGroup(pageIndex, textures) {
      if (pageIndex < 0 || !textures?.[pageIndex]) return this.whiteEntry.bindGroup;
      const img = textures[pageIndex];
      if (!img.complete || !img.naturalWidth || !img.naturalHeight) {
        return this.whiteEntry.bindGroup;
      }
      const id = this.getImageId(img);
      const cached = this.pageEntries.get(id);
      if (cached) return cached.bindGroup;

      const w = img.naturalWidth;
      const h = img.naturalHeight;
      const tex = this.device.createTexture({
        size: [w, h],
        format: "rgba8unorm",
        usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST | GPUTextureUsage.RENDER_ATTACHMENT,
      });
      try {
        this.device.queue.copyExternalImageToTexture(
          { source: img, flipY: false },
          { texture: tex },
          [w, h],
        );
      } catch {
        const tmp = document.createElement("canvas");
        tmp.width = w;
        tmp.height = h;
        tmp.getContext("2d").drawImage(img, 0, 0);
        this.device.queue.copyExternalImageToTexture(
          { source: tmp, flipY: false },
          { texture: tex },
          [w, h],
        );
      }
      const bindGroup = this.device.createBindGroup({
        layout: this.texBgl,
        entries: [
          { binding: 0, resource: this.sampler },
          { binding: 1, resource: tex.createView() },
        ],
      });
      this.pageEntries.set(id, { tex, bindGroup });
      return bindGroup;
    }

    resize(width, height) {
      if (this.canvas.width !== width) this.canvas.width = width;
      if (this.canvas.height !== height) this.canvas.height = height;
      this.context.configure({
        device: this.device,
        format: this.format,
        alphaMode: "premultiplied",
      });
    }

    clear() {
      if (!this.canvas.width || !this.canvas.height) return;
      const encoder = this.device.createCommandEncoder();
      const pass = encoder.beginRenderPass({
        colorAttachments: [{
          view: this.context.getCurrentTexture().createView(),
          clearValue: { r: 0, g: 0, b: 0, a: 0 },
          loadOp: "clear",
          storeOp: "store",
        }],
      });
      pass.end();
      this.device.queue.submit([encoder.finish()]);
    }

    render(batches, textures, viewportTransform, showImages, showAxes, overlaySpec = null) {
      if (!this.canvas.width || !this.canvas.height || !viewportTransform) {
        this.clear();
        return;
      }
      const { drawList, vCursor, iCursor } = packRenderCommands(
        this.staging,
        batches,
        viewportTransform,
        showImages,
        showAxes,
        overlaySpec,
      );
      if (iCursor === 0 || drawList.length === 0) {
        this.clear();
        return;
      }

      const uniform = this.uniformF32;
      uniform[0] = viewportTransform.centerX;
      uniform[1] = viewportTransform.centerY;
      uniform[2] = (2 * viewportTransform.scale) / Math.max(1, viewportTransform.width);
      uniform[3] = (2 * viewportTransform.scale) / Math.max(1, viewportTransform.height);
      this.device.queue.writeBuffer(this.uniformBuf, 0, uniform);

      const { iU16 } = this.staging;
      const vBytesUsed = vCursor * BYTES_PER_VERTEX;
      const iBytesUsed = ((iCursor * 2) + 3) & ~3;
      if ((iCursor & 1) !== 0) iU16[iCursor] = 0;
      this.ensureGpuBuffers(vBytesUsed, iBytesUsed);
      this.device.queue.writeBuffer(this.vGpuBuf, 0, this.staging.vBuf, 0, vBytesUsed);
      this.device.queue.writeBuffer(this.iGpuBuf, 0, iU16.buffer, 0, iBytesUsed);

      const encoder = this.device.createCommandEncoder();
      const pass = encoder.beginRenderPass({
        colorAttachments: [{
          view: this.context.getCurrentTexture().createView(),
          clearValue: { r: 0, g: 0, b: 0, a: 0 },
          loadOp: "clear",
          storeOp: "store",
        }],
      });
      pass.setIndexBuffer(this.iGpuBuf, "uint16");

      let lastPipe = -1;
      let lastPage = -999;
      for (let i = 0; i < drawList.length; i += 1) {
        const cmd = drawList[i];
        if (!cmd.indexCount) continue;
        if (cmd.blendMode !== lastPipe) {
          pass.setPipeline(this.pipelines[cmd.blendMode] ?? this.pipelines[0]);
          pass.setBindGroup(0, this.viewBindGroup);
          lastPipe = cmd.blendMode;
        }
        if (cmd.pageIndex !== lastPage) {
          pass.setBindGroup(1, this.getTextureBindGroup(cmd.pageIndex, textures));
          lastPage = cmd.pageIndex;
        }
        pass.setVertexBuffer(0, this.vGpuBuf, cmd.firstVertByte, cmd.vertByteLen);
        pass.drawIndexed(cmd.indexCount, 1, cmd.firstIndex, 0, 0);
      }
      pass.end();
      this.device.queue.submit([encoder.finish()]);
    }

    destroy() {
      for (const entry of this.pageEntries.values()) entry.tex?.destroy();
      this.pageEntries.clear();
      this.whiteEntry?.tex?.destroy();
      this.vGpuBuf?.destroy();
      this.iGpuBuf?.destroy();
      this.uniformBuf?.destroy();
      try { this.device?.destroy?.(); } catch (_) {}
    }
  }

  // ── WebGL2 / WebGL1 Backend ─────────────────────────────────────────────────

  class WebGlBackend {
    constructor(canvas, gl, isWebGl2, adapterName = "", isHardwareGpu = true) {
      this.kind = isWebGl2 ? "webgl2" : "webgl";
      this.adapterName = adapterName;
      this.isHardwareGpu = isHardwareGpu;
      this.canvas = canvas;
      this.gl = gl;
      this.staging = { vCap: 0, iCap: 0, vBuf: null, vF32: null, vU32: null, vU8: null, iU16: null };
      this.pageTextures = new Map();
      this.imageIds = new WeakMap();
      this.nextTexId = 1;
      this.vboBytes = 0;
      this.iboBytes = 0;
      this.initResources();
    }

    static create(canvas, { requireHardware = false } = {}) {
      const opts = {
        alpha: true,
        premultipliedAlpha: true,
        antialias: true,
        powerPreference: "high-performance",
        failIfMajorPerformanceCaveat: Boolean(requireHardware),
      };
      let gl = canvas.getContext("webgl2", opts);
      let isWebGl2 = true;
      if (!gl) {
        isWebGl2 = false;
        gl = canvas.getContext("webgl", opts) || canvas.getContext("experimental-webgl", opts);
      }
      if (!gl) {
        throw new Error("Current browser/WebView does not support hardware WebGL.");
      }
      let adapterName = "";
      try {
        const ext = gl.getExtension("WEBGL_debug_renderer_info");
        if (ext) {
          adapterName = String(gl.getParameter(ext.UNMASKED_RENDERER_WEBGL) || "").trim();
        }
      } catch (_) {}
      const isHardwareGpu = !SOFTWARE_GPU_RE.test(adapterName);
      if (requireHardware && !isHardwareGpu) {
        throw new Error(`WebGL adapter is software rasterizer (${adapterName || "CPU"}).`);
      }
      return new WebGlBackend(canvas, gl, isWebGl2, adapterName, isHardwareGpu);
    }

    initResources() {
      const gl = this.gl;
      const vsSrc = `
        attribute vec2 aPos;
        attribute vec2 aUv;
        attribute vec4 aColor;
        uniform vec4 uView;
        varying vec2 vUv;
        varying vec4 vColor;
        void main() {
          gl_Position = vec4((aPos.x - uView.x) * uView.z, (aPos.y - uView.y) * uView.w, 0.0, 1.0);
          vUv = aUv;
          vColor = aColor;
        }
      `;
      const fsSrc = `
        precision mediump float;
        uniform sampler2D uTex;
        varying vec2 vUv;
        varying vec4 vColor;
        void main() {
          vec4 c = texture2D(uTex, vUv) * vColor;
          gl_FragColor = vec4(c.rgb * c.a, c.a);
        }
      `;
      const compile = (type, src) => {
        const shader = gl.createShader(type);
        gl.shaderSource(shader, src);
        gl.compileShader(shader);
        if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
          throw new Error(`WebGL shader error: ${gl.getShaderInfoLog(shader)}`);
        }
        return shader;
      };
      const prog = gl.createProgram();
      const vs = compile(gl.VERTEX_SHADER, vsSrc);
      const fs = compile(gl.FRAGMENT_SHADER, fsSrc);
      gl.attachShader(prog, vs);
      gl.attachShader(prog, fs);
      gl.linkProgram(prog);
      if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
        throw new Error(`WebGL link error: ${gl.getProgramInfoLog(prog)}`);
      }
      gl.deleteShader(vs);
      gl.deleteShader(fs);

      this.program = prog;
      this.locPos = gl.getAttribLocation(prog, "aPos");
      this.locUv = gl.getAttribLocation(prog, "aUv");
      this.locCol = gl.getAttribLocation(prog, "aColor");
      this.locView = gl.getUniformLocation(prog, "uView");
      this.locTex = gl.getUniformLocation(prog, "uTex");
      this.vbo = gl.createBuffer();
      this.ibo = gl.createBuffer();

      this.whiteTex = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, this.whiteTex);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([255, 255, 255, 255]));
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
    }

    getImageId(img) {
      let id = this.imageIds.get(img);
      if (!id) {
        id = this.nextTexId++;
        this.imageIds.set(img, id);
      }
      return id;
    }

    setTextures(images) {
      const keepIds = new Set();
      if (Array.isArray(images)) {
        for (const img of images) {
          if (img) keepIds.add(this.getImageId(img));
        }
      }
      for (const [id, tex] of this.pageTextures.entries()) {
        if (!keepIds.has(id)) {
          this.gl.deleteTexture(tex);
          this.pageTextures.delete(id);
        }
      }
    }

    getTexture(pageIndex, textures) {
      if (pageIndex < 0 || !textures?.[pageIndex]) return this.whiteTex;
      const img = textures[pageIndex];
      if (!img.complete || !img.naturalWidth || !img.naturalHeight) return this.whiteTex;
      const id = this.getImageId(img);
      const cached = this.pageTextures.get(id);
      if (cached) return cached;

      const gl = this.gl;
      const tex = gl.createTexture();
      gl.bindTexture(gl.TEXTURE_2D, tex);
      gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, 0);
      gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, 0);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
      gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, img);
      this.pageTextures.set(id, tex);
      return tex;
    }

    applyBlendMode(mode) {
      const gl = this.gl;
      switch (mode) {
        case 1:
          gl.blendFuncSeparate(gl.ONE, gl.ONE, gl.ZERO, gl.ONE);
          break;
        case 2:
          gl.blendFuncSeparate(gl.DST_COLOR, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
          break;
        case 3:
          gl.blendFuncSeparate(gl.ONE, gl.ONE_MINUS_SRC_COLOR, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
          break;
        default:
          gl.blendFuncSeparate(gl.ONE, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
          break;
      }
    }

    resize(width, height) {
      if (this.canvas.width !== width) this.canvas.width = width;
      if (this.canvas.height !== height) this.canvas.height = height;
      this.gl.viewport(0, 0, width, height);
    }

    clear() {
      const gl = this.gl;
      if (!this.canvas.width || !this.canvas.height) return;
      gl.viewport(0, 0, this.canvas.width, this.canvas.height);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
    }

    render(batches, textures, viewportTransform, showImages, showAxes, overlaySpec = null) {
      const gl = this.gl;
      if (!this.canvas.width || !this.canvas.height || !viewportTransform) {
        this.clear();
        return;
      }
      const { drawList, vCursor, iCursor } = packRenderCommands(
        this.staging,
        batches,
        viewportTransform,
        showImages,
        showAxes,
        overlaySpec,
      );
      gl.viewport(0, 0, this.canvas.width, this.canvas.height);
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      if (iCursor === 0 || drawList.length === 0) return;

      const { vU8, iU16 } = this.staging;
      const vBytesUsed = vCursor * BYTES_PER_VERTEX;
      const iBytesUsed = iCursor * 2;

      gl.useProgram(this.program);
      gl.uniform4f(
        this.locView,
        viewportTransform.centerX,
        viewportTransform.centerY,
        (2 * viewportTransform.scale) / Math.max(1, viewportTransform.width),
        (2 * viewportTransform.scale) / Math.max(1, viewportTransform.height),
      );
      gl.enable(gl.BLEND);
      gl.activeTexture(gl.TEXTURE0);
      gl.uniform1i(this.locTex, 0);

      gl.bindBuffer(gl.ARRAY_BUFFER, this.vbo);
      if (vBytesUsed > this.vboBytes) {
        this.vboBytes = Math.max(16384, vBytesUsed * 2);
        gl.bufferData(gl.ARRAY_BUFFER, this.vboBytes, gl.DYNAMIC_DRAW);
      }
      gl.bufferSubData(gl.ARRAY_BUFFER, 0, vU8.subarray(0, vBytesUsed));

      gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, this.ibo);
      if (iBytesUsed > this.iboBytes) {
        this.iboBytes = Math.max(8192, iBytesUsed * 2);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, this.iboBytes, gl.DYNAMIC_DRAW);
      }
      gl.bufferSubData(gl.ELEMENT_ARRAY_BUFFER, 0, iU16.subarray(0, iCursor));

      gl.enableVertexAttribArray(this.locPos);
      gl.enableVertexAttribArray(this.locUv);
      gl.enableVertexAttribArray(this.locCol);

      let lastBlend = -1;
      let lastPage = -999;
      for (let i = 0; i < drawList.length; i += 1) {
        const cmd = drawList[i];
        if (!cmd.indexCount) continue;
        if (cmd.blendMode !== lastBlend) {
          this.applyBlendMode(cmd.blendMode);
          lastBlend = cmd.blendMode;
        }
        if (cmd.pageIndex !== lastPage) {
          gl.bindTexture(gl.TEXTURE_2D, this.getTexture(cmd.pageIndex, textures));
          lastPage = cmd.pageIndex;
        }
        gl.vertexAttribPointer(this.locPos, 2, gl.FLOAT, false, BYTES_PER_VERTEX, cmd.firstVertByte);
        gl.vertexAttribPointer(this.locUv, 2, gl.FLOAT, false, BYTES_PER_VERTEX, cmd.firstVertByte + 8);
        gl.vertexAttribPointer(this.locCol, 4, gl.UNSIGNED_BYTE, true, BYTES_PER_VERTEX, cmd.firstVertByte + 16);
        gl.drawElements(gl.TRIANGLES, cmd.indexCount, gl.UNSIGNED_SHORT, cmd.firstIndex * 2);
      }
    }

    destroy() {
      const gl = this.gl;
      for (const tex of this.pageTextures.values()) gl.deleteTexture(tex);
      this.pageTextures.clear();
      if (this.whiteTex) gl.deleteTexture(this.whiteTex);
      if (this.vbo) gl.deleteBuffer(this.vbo);
      if (this.ibo) gl.deleteBuffer(this.ibo);
      if (this.program) gl.deleteProgram(this.program);
    }
  }

  // ── Unified Manager ─────────────────────────────────────────────────────────

  class SpineGpuRenderer {
    constructor() {
      this.backend = null;
      this.modePreference = this.loadSavedMode();
      this.activeBackendName = "2d";
      this.lastError = null;
      this.textures = [];
      this.width = 960;
      this.height = 540;
      this.initSeq = 0;
    }

    loadSavedMode() {
      try {
        const val = global.localStorage?.getItem(STORAGE_KEY);
        if (val === "webgpu" || val === "webgl" || val === "2d" || val === "auto") return val;
      } catch (_) {}
      return "auto";
    }

    saveMode(mode) {
      try {
        global.localStorage?.setItem(STORAGE_KEY, mode);
      } catch (_) {}
    }

    disable() {
      this.initSeq += 1;
      this.backend?.destroy();
      this.backend = null;
      this.activeBackendName = "2d";
      this.adapterName = "";
      this.isHardwareGpu = false;
      const stale = document.getElementById("workspaceGpuCanvas");
      stale?.classList.add("hidden");
    }

    recreateGpuCanvas() {
      const overlay = document.getElementById("workspaceCanvas");
      const stage = overlay?.parentElement;
      if (!stage) return null;
      const prev = document.getElementById("workspaceGpuCanvas");
      const canvas = document.createElement("canvas");
      canvas.id = "workspaceGpuCanvas";
      canvas.className = "workspace-gpu-canvas";
      canvas.width = Math.max(1, overlay.width || this.width);
      canvas.height = Math.max(1, overlay.height || this.height);
      canvas.setAttribute("aria-hidden", "true");
      if (prev) {
        prev.replaceWith(canvas);
      } else {
        stage.insertBefore(canvas, overlay);
      }
      this.width = canvas.width;
      this.height = canvas.height;
      return canvas;
    }

    async init(modePreference = this.modePreference, { persist = true, requireHardware = false } = {}) {
      const pref = modePreference === "webgpu" || modePreference === "webgl" || modePreference === "2d"
        ? modePreference
        : "auto";
      this.modePreference = pref;
      if (persist) this.saveMode(pref);
      const seq = ++this.initSeq;

      this.backend?.destroy();
      this.backend = null;
      this.lastError = null;
      this.adapterName = "";
      this.isHardwareGpu = false;

      if (pref === "2d") {
        const stale = document.getElementById("workspaceGpuCanvas");
        stale?.classList.add("hidden");
        this.activeBackendName = "2d";
        return { activeBackend: "2d", adapterName: "", isHardwareGpu: false, warning: null };
      }

      const order = pref === "webgl" ? ["webgl"] : ["webgpu", "webgl"];
      const errors = [];

      for (const candidate of order) {
        const canvas = this.recreateGpuCanvas();
        if (!canvas) break;
        try {
          let nextBackend = null;
          if (candidate === "webgpu") {
            nextBackend = await WebGpuBackend.create(canvas, { requireHardware });
          } else {
            nextBackend = WebGlBackend.create(canvas, { requireHardware });
          }
          if (seq !== this.initSeq) {
            nextBackend.destroy();
            return {
              activeBackend: this.activeBackendName,
              adapterName: this.adapterName || "",
              isHardwareGpu: Boolean(this.isHardwareGpu),
            };
          }
          this.backend = nextBackend;
          this.activeBackendName = nextBackend.kind;
          this.adapterName = nextBackend.adapterName || "";
          this.isHardwareGpu = Boolean(nextBackend.isHardwareGpu);
          if (this.textures.length) {
            this.backend.setTextures(this.textures);
          }
          canvas.classList.remove("hidden");
          if (errors.length && pref === "webgpu") {
            this.lastError = `${errors[0]} -> switched to ${nextBackend.kind.toUpperCase()}.`;
          }
          return {
            activeBackend: this.activeBackendName,
            adapterName: this.adapterName,
            isHardwareGpu: this.isHardwareGpu,
            warning: this.lastError,
          };
        } catch (err) {
          errors.push(err?.message || String(err));
        }
      }

      const stale = document.getElementById("workspaceGpuCanvas");
      stale?.classList.add("hidden");
      this.activeBackendName = "2d";
      this.lastError = errors.join(" | ") || "Canvas 2D fallback";
      return { activeBackend: "2d", adapterName: "", isHardwareGpu: false, warning: this.lastError };
    }

    isActive() {
      return Boolean(this.backend);
    }

    setTextures(images) {
      this.textures = Array.isArray(images) ? images : [];
      this.backend?.setTextures(this.textures);
    }

    resize(width, height) {
      this.width = Math.max(1, width | 0);
      this.height = Math.max(1, height | 0);
      this.backend?.resize(this.width, this.height);
    }

    clear() {
      this.backend?.clear();
    }

    render(batches, viewportTransform, showImages = true, showAxes = true, overlaySpec = null) {
      if (!this.backend) return false;
      this.backend.render(batches, this.textures, viewportTransform, showImages, showAxes, overlaySpec);
      return true;
    }

    buildOverlayBatches(overlaySpec, viewportTransform) {
      return buildOverlayBatchesForDesktop(overlaySpec, viewportTransform);
    }
  }

  global.SpineGpuRenderer = SpineGpuRenderer;
  global.spineGpuRenderer = new SpineGpuRenderer();
})(window);
