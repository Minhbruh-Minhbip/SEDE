/**
 * Pure-JS fallback Spine runtime & workspace engine for static Web builds
 * (when hosted on static web servers without `spine_toolkit_web` / `--web`).
 * Supports Spine 3.8, 4.1 & 4.3 JSON/Binary (.skel), Atlas (.atlas), PNG textures,
 * interactive editing, animation evaluation, and JSON/Binary/Atlas export.
 */
(function initSpineWebStandalone(global) {
  "use strict";

  // ── In-Memory VFS & Browser Pickers ─────────────────────────────────────────

  const vfsFolders = new Map(); // folderKey -> { name, dirHandle, files: Map<relPath, FileEntry> }
  const dirHandlesByPath = new Map(); // folderKey -> FileSystemDirectoryHandle
  const fileHandlesByPath = new Map(); // fileKey -> FileSystemFileHandle
  let activeSession = null;

  function normPath(p) {
    return String(p || "").replace(/\\/g, "/").replace(/\/+/g, "/");
  }

  function fileExt(name) {
    const idx = name.lastIndexOf(".");
    return idx >= 0 ? name.slice(idx + 1).toLowerCase() : "";
  }

  function fileStem(name) {
    const base = name.split("/").pop() || name;
    const idx = base.lastIndexOf(".");
    return idx >= 0 ? base.slice(0, idx) : base;
  }

  function parentDir(p) {
    const s = normPath(p);
    const idx = s.lastIndexOf("/");
    return idx >= 0 ? s.slice(0, idx) : "";
  }

  async function readEntryBytes(entry) {
    if (entry.bytes) return entry.bytes;
    if (entry.file) {
      const ab = await entry.file.arrayBuffer();
      entry.bytes = new Uint8Array(ab);
      return entry.bytes;
    }
    return new Uint8Array(0);
  }

  async function readEntryText(entry) {
    if (typeof entry.text === "string") return entry.text;
    const bytes = await readEntryBytes(entry);
    entry.text = new TextDecoder("utf-8").decode(bytes);
    return entry.text;
  }

  async function readEntryDataUrl(entry) {
    if (entry.dataUrl) return entry.dataUrl;
    const bytes = await readEntryBytes(entry);
    const blob = new Blob([bytes], { type: "image/png" });
    entry.dataUrl = await new Promise((resolve, reject) => {
      const reader = new FileReader();
      reader.onload = () => resolve(String(reader.result));
      reader.onerror = () => reject(new Error(`Could not read PNG ${entry.relPath}`));
      reader.readAsDataURL(blob);
    });
    return entry.dataUrl;
  }

  async function collectDirHandleFiles(dirHandle, prefix = "", depth = 0, outMap = new Map()) {
    if (depth > 4) return outMap;
    for await (const [name, handle] of dirHandle.entries()) {
      if (handle.kind === "directory") {
        if (!name.startsWith(".") && name !== "target" && name !== "node_modules") {
          await collectDirHandleFiles(handle, prefix ? `${prefix}/${name}` : name, depth + 1, outMap);
        }
      } else if (handle.kind === "file") {
        const ext = fileExt(name);
        if (ext === "json" || ext === "skel" || ext === "atlas" || ext === "png") {
          const rel = prefix ? `${prefix}/${name}` : name;
          const file = await handle.getFile();
          outMap.set(rel, { relPath: rel, depth, ext, file });
        }
      }
    }
    return outMap;
  }

  async function registerFileList(fileList, label = "spine-folder") {
    const files = new Map();
    let rootName = label;
    for (const file of fileList) {
      const rawRel = normPath(file.webkitRelativePath || file.name);
      const parts = rawRel.split("/").filter(Boolean);
      if (parts.length > 1 && rootName === label) rootName = parts[0];
      const rel = parts.length > 1 ? parts.slice(1).join("/") : parts[0];
      const ext = fileExt(rel);
      if (ext === "json" || ext === "skel" || ext === "atlas" || ext === "png") {
        const depth = Math.max(0, rel.split("/").length - 1);
        files.set(rel, { relPath: rel, depth, ext, file });
      }
    }
    if (!files.size) return null;
    const key = `mem://${rootName}`;
    vfsFolders.set(key, { name: rootName, dirHandle: null, files });
    return key;
  }

  async function readEntryRecursively(entry, prefix = "", depth = 0, outMap = new Map()) {
    if (depth > 4 || !entry) return outMap;
    if (entry.isFile) {
      const file = await new Promise((resolve, reject) => entry.file(resolve, reject));
      const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
      const ext = fileExt(rel);
      if (ext === "json" || ext === "skel" || ext === "atlas" || ext === "png") {
        outMap.set(rel, { relPath: rel, depth, ext, file });
      }
    } else if (entry.isDirectory) {
      if (entry.name.startsWith(".") || entry.name === "target" || entry.name === "node_modules") {
        return outMap;
      }
      const reader = entry.createReader();
      const children = [];
      while (true) {
        const batch = await new Promise((resolve, reject) => reader.readEntries(resolve, reject));
        if (!batch.length) break;
        children.push(...batch);
      }
      const nextPrefix = prefix ? `${prefix}/${entry.name}` : entry.name;
      for (const child of children) {
        await readEntryRecursively(child, nextPrefix, depth + 1, outMap);
      }
    }
    return outMap;
  }

  async function ingestDataTransfer(dt) {
    if (!dt) return null;
    if (dt.items?.length) {
      const files = new Map();
      let rootName = "dropped";
      for (const item of dt.items) {
        const entry = item.webkitGetAsEntry?.();
        if (entry) {
          if (entry.isDirectory) rootName = entry.name;
          await readEntryRecursively(entry, "", 0, files);
        }
      }
      if (files.size) {
        const key = `mem://${rootName}`;
        vfsFolders.set(key, { name: rootName, dirHandle: null, files });
        return key;
      }
    }
    if (dt.files?.length) {
      return registerFileList(dt.files, "dropped");
    }
    return null;
  }

  function pickFilesFallback({ directory = false, accept = "", multiple = false } = {}) {
    return new Promise(resolve => {
      const input = document.createElement("input");
      input.type = "file";
      input.style.display = "none";
      if (directory) {
        input.webkitdirectory = true;
        input.multiple = true;
      } else {
        if (accept) input.accept = accept;
        input.multiple = Boolean(multiple);
      }
      document.body.append(input);
      let settled = false;
      const done = val => {
        if (settled) return;
        settled = true;
        input.remove();
        resolve(val);
      };
      input.addEventListener("change", () => done(input.files ? [...input.files] : []));
      input.addEventListener("cancel", () => done(null));
      global.addEventListener("focus", () => setTimeout(() => done(null), 500), { once: true });
      input.click();
    });
  }

  async function dialogOpen(opts = {}) {
    if (opts.directory) {
      const isExportModalOpen = !document.getElementById("exportModal")?.classList.contains("hidden");
      if (typeof global.showDirectoryPicker === "function") {
        try {
          const handle = await global.showDirectoryPicker({
            mode: isExportModalOpen ? "readwrite" : "read",
          });
          const key = `mem://${handle.name}`;
          dirHandlesByPath.set(key, handle);
          if (!isExportModalOpen) {
            const files = await collectDirHandleFiles(handle);
            vfsFolders.set(key, { name: handle.name, dirHandle: handle, files });
          }
          return key;
        } catch (err) {
          if (err?.name === "AbortError") return null;
        }
      }
      if (isExportModalOpen) {
        return "download://export";
      }
      const picked = await pickFilesFallback({ directory: true });
      if (!picked?.length) return null;
      return registerFileList(picked, "folder");
    }

    const accept = (opts.filters || [])
      .flatMap(f => (f.extensions || []).map(e => `.${e}`))
      .join(",");
    const picked = await pickFilesFallback({ directory: false, accept, multiple: Boolean(opts.multiple) });
    if (!picked?.length) return null;
    const file = picked[0];
    const key = `preset://${file.name}`;
    vfsFolders.set(key, { name: file.name, singleText: await file.text() });
    return key;
  }

  async function dialogSave(opts = {}) {
    const rawDefault = String(opts.defaultPath || "export.json").split(/[\\/]/).pop() || "export.json";
    if (typeof global.showSaveFilePicker === "function") {
      try {
        const types = (opts.filters || []).map(f => ({
          description: f.name || "File",
          accept: { "application/octet-stream": (f.extensions || []).map(e => `.${String(e).replace(/^\./, "")}`) },
        })).filter(t => t.accept["application/octet-stream"].length > 0);
        const handle = await global.showSaveFilePicker({
          suggestedName: rawDefault,
          ...(types.length ? { types } : {}),
        });
        const key = `mem-file://${handle.name}`;
        fileHandlesByPath.set(key, handle);
        return key;
      } catch (err) {
        if (err?.name === "AbortError") return null;
      }
    }
    return `download://${rawDefault}`;
  }

  let _lastDownloadTs = 0;
  async function triggerBrowserDownloadStaggered(filename, bytes, mime = "application/octet-stream") {
    if (typeof document === "undefined") return;
    const now = Date.now();
    const wait = Math.max(0, 140 - (now - _lastDownloadTs));
    if (wait > 0) await new Promise(r => setTimeout(r, wait));
    _lastDownloadTs = Date.now();
    triggerBrowserDownload(filename, bytes, mime);
  }

  function triggerBrowserDownload(filename, bytes, mime = "application/octet-stream") {
    const blob = new Blob([bytes], { type: mime });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = filename;
    document.body.append(a);
    a.click();
    a.remove();
    setTimeout(() => URL.revokeObjectURL(url), 4000);
  }

  function findVfsEntry(pathStr) {
    const norm = normPath(pathStr);
    const slash = norm.indexOf("/", "mem://".length);
    if (norm.startsWith("mem://") && slash > 0) {
      const folderKey = norm.slice(0, slash);
      const rel = norm.slice(slash + 1);
      const folder = vfsFolders.get(folderKey);
      if (folder?.files?.has(rel)) return { folderKey, folder, entry: folder.files.get(rel) };
    }
    return null;
  }

  function resolveRelativeVfs(folderKey, baseDir, name) {
    const folder = vfsFolders.get(folderKey);
    if (!folder?.files) return null;
    const target = baseDir ? normPath(`${baseDir}/${name}`) : normPath(name);
    if (folder.files.has(target)) return folder.files.get(target);
    const tail = normPath(name).split("/").pop();
    for (const [rel, entry] of folder.files.entries()) {
      if (rel === name || rel.endsWith(`/${tail}`) || rel === tail) return entry;
    }
    return null;
  }

  // ── Atlas Parser & Renderer (3.8, 4.1 & 4.3) ─────────────────────────────────

  function detectAtlasVersion(text) {
    for (const raw of String(text || "").split(/\r?\n/)) {
      const trimmed = raw.trim();
      const colon = trimmed.indexOf(":");
      if (colon > 0) {
        const k = trimmed.slice(0, colon).trim();
        const v = trimmed.slice(colon + 1).trim().toLowerCase();
        if (k === "bounds" || k === "offsets" || k === "pma" || k === "scale") return "4.3";
        if (k === "xy" || k === "orig" || k === "offset") return "3.8";
        if (k === "rotate") {
          if (v === "90" || v === "180" || v === "270") return "4.3";
          if (v === "true" || v === "false") return "3.8";
        }
      }
    }
    return "3.8";
  }

  function parseAtlasText(text) {
    const version = detectAtlasVersion(text);
    const pages = [];
    let curPage = null;
    let curRegion = null;
    const regionMap = new Map();

    const finishRegion = () => {
      if (curPage && curRegion) {
        curPage.regions.push(curRegion);
        if (!regionMap.has(curRegion.name)) {
          regionMap.set(curRegion.name, { pageIndex: pages.length, region: curRegion });
        }
        curRegion = null;
      }
    };
    const finishPage = () => {
      finishRegion();
      if (curPage) {
        pages.push(curPage);
        curPage = null;
      }
    };

    const numList = s => s.split(",").map(v => parseInt(v.trim(), 10) || 0);

    for (const raw of String(text || "").split(/\r?\n/)) {
      const trimmed = raw.trim();
      if (!trimmed) {
        finishPage();
        continue;
      }
      const isIndented = raw.startsWith(" ") || raw.startsWith("\t");
      const colon = trimmed.indexOf(":");

      if (!curPage) {
        curPage = {
          image: trimmed,
          width: 0,
          height: 0,
          format: "RGBA8888",
          filter: ["Linear", "Linear"],
          repeat: "none",
          pma: false,
          scale: null,
          regions: [],
        };
        continue;
      }

      if (!isIndented) {
        if (colon > 0 && !curPage.regions.length && !curRegion) {
          const k = trimmed.slice(0, colon).trim();
          const v = trimmed.slice(colon + 1).trim();
          if (k === "size") {
            const [w, h] = numList(v);
            curPage.width = w;
            curPage.height = h;
          } else if (k === "format") curPage.format = v;
          else if (k === "filter") curPage.filter = v.split(",").map(s => s.trim());
          else if (k === "repeat") curPage.repeat = v;
          else if (k === "pma") curPage.pma = v.toLowerCase() === "true";
          else if (k === "scale") curPage.scale = parseFloat(v) || null;
          continue;
        }
        if (colon < 0 && !trimmed.includes(",")) {
          // New page without blank line if current line ends in .png
          if (trimmed.toLowerCase().endsWith(".png") && curPage.regions.length > 0) {
            finishPage();
            curPage = {
              image: trimmed,
              width: 0,
              height: 0,
              format: "RGBA8888",
              filter: ["Linear", "Linear"],
              repeat: "none",
              pma: false,
              scale: null,
              regions: [],
            };
          } else {
            finishRegion();
            curRegion = {
              name: trimmed,
              rotate: 0,
              x: 0,
              y: 0,
              width: 0,
              height: 0,
              origWidth: 0,
              origHeight: 0,
              offsetX: 0,
              offsetY: 0,
              index: -1,
              splits: null,
              pads: null,
            };
          }
          continue;
        }
      }

      if (curRegion && colon > 0) {
        const k = trimmed.slice(0, colon).trim();
        const v = trimmed.slice(colon + 1).trim();
        if (k === "rotate") {
          const lo = v.toLowerCase();
          curRegion.rotate = lo === "true" ? 90 : lo === "false" ? 0 : (parseInt(lo, 10) || 0);
        } else if (k === "bounds") {
          const [x, y, w, h] = numList(v);
          curRegion.x = x;
          curRegion.y = y;
          curRegion.width = w;
          curRegion.height = h;
          if (!curRegion.origWidth && !curRegion.origHeight) {
            curRegion.origWidth = w;
            curRegion.origHeight = h;
          }
        } else if (k === "offsets") {
          const [ox, oy, ow, oh] = numList(v);
          curRegion.offsetX = ox;
          curRegion.offsetY = oy;
          curRegion.origWidth = ow;
          curRegion.origHeight = oh;
        } else if (k === "xy") {
          const [x, y] = numList(v);
          curRegion.x = x;
          curRegion.y = y;
        } else if (k === "size") {
          const [w, h] = numList(v);
          curRegion.width = w;
          curRegion.height = h;
          if (!curRegion.origWidth && !curRegion.origHeight) {
            curRegion.origWidth = w;
            curRegion.origHeight = h;
          }
        } else if (k === "orig") {
          const [ow, oh] = numList(v);
          curRegion.origWidth = ow;
          curRegion.origHeight = oh;
        } else if (k === "offset") {
          const [ox, oy] = numList(v);
          curRegion.offsetX = ox;
          curRegion.offsetY = oy;
        } else if (k === "split") {
          curRegion.splits = numList(v);
        } else if (k === "pad") {
          curRegion.pads = numList(v);
        } else if (k === "index") {
          curRegion.index = parseInt(v, 10);
        }
      }
    }
    finishPage();
    return { version, pages, regionMap };
  }

  function renderAtlasText(doc, targetVer) {
    const out = [];
    for (let pi = 0; pi < doc.pages.length; pi += 1) {
      const p = doc.pages[pi];
      if (pi > 0) out.push("");
      out.push(p.image);
      out.push(`size: ${p.width}, ${p.height}`);
      out.push(`filter: ${p.filter[0] || "Linear"}, ${p.filter[1] || "Linear"}`);
      if (targetVer === "4.3" || targetVer === "4.1") {
        if (p.format && p.format !== "RGBA8888") out.push(`format: ${p.format}`);
        if (p.repeat && p.repeat !== "none") out.push(`repeat: ${p.repeat}`);
        if (p.pma) out.push("pma: true");
        if (p.scale && Math.abs(p.scale - 1) > 1e-6) out.push(`scale: ${p.scale}`);
        for (const r of p.regions) {
          out.push(r.name);
          if (r.rotate) out.push(`  rotate: ${r.rotate}`);
          out.push(`  bounds: ${r.x}, ${r.y}, ${r.width}, ${r.height}`);
          if (r.splits) out.push(`  split: ${r.splits.join(", ")}`);
          if (r.pads) out.push(`  pad: ${r.pads.join(", ")}`);
          const ow = r.origWidth || r.width;
          const oh = r.origHeight || r.height;
          if (r.offsetX || r.offsetY || ow !== r.width || oh !== r.height) {
            out.push(`  offsets: ${r.offsetX}, ${r.offsetY}, ${ow}, ${oh}`);
          }
          if (r.index >= 0) out.push(`  index: ${r.index}`);
        }
      } else {
        out.push(`format: ${p.format || "RGBA8888"}`);
        out.push(`repeat: ${p.repeat || "none"}`);
        if (p.scale && Math.abs(p.scale - 1) > 1e-6) out.push(`scale: ${p.scale}`);
        for (const r of p.regions) {
          out.push(r.name);
          const rotVal = r.rotate === 90 ? "true" : r.rotate === 0 ? "false" : String(r.rotate);
          out.push(`  rotate: ${rotVal}`);
          out.push(`  xy: ${r.x}, ${r.y}`);
          out.push(`  size: ${r.width}, ${r.height}`);
          if (r.splits) out.push(`  split: ${r.splits.join(", ")}`);
          if (r.pads) out.push(`  pad: ${r.pads.join(", ")}`);
          out.push(`  orig: ${r.origWidth || r.width}, ${r.origHeight || r.height}`);
          out.push(`  offset: ${r.offsetX}, ${r.offsetY}`);
          out.push(`  index: ${r.index}`);
        }
      }
    }
    return `${out.join("\n")}\n`;
  }

  // ── Binary .skel Reader/Writer Helpers (4.3, 4.1 & 3.8) ─────────────────────

  class BinReader {
    constructor(bytes) {
      this.b = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
      this.dv = new DataView(this.b.buffer, this.b.byteOffset, this.b.byteLength);
      this.pos = 0;
      this.strings = [];
    }
    u8() { return this.b[this.pos++]; }
    s8() { const v = this.dv.getInt8(this.pos); this.pos += 1; return v; }
    bool() { return this.u8() !== 0; }
    i16() { const v = this.dv.getInt16(this.pos, false); this.pos += 2; return v; }
    u16() { const v = this.dv.getUint16(this.pos, false); this.pos += 2; return v; }
    i32() { const v = this.dv.getInt32(this.pos, false); this.pos += 4; return v; }
    f32() { const v = this.dv.getFloat32(this.pos, false); this.pos += 4; return v; }
    bytes(n) { const s = this.b.subarray(this.pos, this.pos + n); this.pos += n; return s; }
    varint(opt = true) {
      let r = 0, shift = 0;
      for (let i = 0; i < 5; i++) {
        const b = this.u8();
        r |= (b & 0x7f) << shift;
        if ((b & 0x80) === 0) break;
        shift += 7;
      }
      return opt ? (r >>> 0) : ((r >>> 1) ^ -(r & 1));
    }
    str() {
      const len = this.varint(true);
      if (len === 0) return null;
      if (len === 1) return "";
      const sl = this.bytes(len - 1);
      return new TextDecoder("utf-8").decode(sl);
    }
    strRef() {
      const idx = this.varint(true);
      return idx === 0 ? null : (this.strings[idx - 1] ?? "");
    }
    rgbaHex() {
      const r = this.u8(), g = this.u8(), b = this.u8(), a = this.u8();
      return [r, g, b, a].map(x => x.toString(16).padStart(2, "0")).join("");
    }
    f32Array(n) {
      const out = [];
      for (let i = 0; i < n; i++) out.push(Math.round(this.f32() * 1e6) / 1e6);
      return out;
    }
    varintArray(n) {
      const out = [];
      for (let i = 0; i < n; i++) out.push(this.varint(true));
      return out;
    }
  }

  class BinWriter {
    constructor() {
      this.buf = new Uint8Array(16384);
      this.dv = new DataView(this.buf.buffer);
      this.pos = 0;
      this.strMap = new Map();
      this.strings = [];
    }
    grow(n) {
      if (this.pos + n <= this.buf.length) return;
      let next = this.buf.length * 2;
      while (next < this.pos + n) next *= 2;
      const nb = new Uint8Array(next);
      nb.set(this.buf.subarray(0, this.pos));
      this.buf = nb;
      this.dv = new DataView(this.buf.buffer);
    }
    u8(v) { this.grow(1); this.buf[this.pos++] = v & 255; }
    s8(v) { this.grow(1); this.dv.setInt8(this.pos, v); this.pos += 1; }
    bool(v) { this.u8(v ? 1 : 0); }
    i16(v) { this.grow(2); this.dv.setInt16(this.pos, v, false); this.pos += 2; }
    u16(v) { this.grow(2); this.dv.setUint16(this.pos, v, false); this.pos += 2; }
    i32(v) { this.grow(4); this.dv.setInt32(this.pos, v, false); this.pos += 4; }
    f32(v) { this.grow(4); this.dv.setFloat32(this.pos, Number(v) || 0, false); this.pos += 4; }
    raw(arr) { this.grow(arr.length); this.buf.set(arr, this.pos); this.pos += arr.length; }
    varint(val, opt = true) {
      let v = opt ? (val >>> 0) : (((val << 1) ^ (val >> 31)) >>> 0);
      while (true) {
        if ((v & ~0x7f) === 0) { this.u8(v); break; }
        this.u8((v & 0x7f) | 0x80);
        v >>>= 7;
      }
    }
    str(s) {
      if (s === null || s === undefined) { this.u8(0); return; }
      if (s === "") { this.u8(1); return; }
      const enc = new TextEncoder().encode(String(s));
      this.varint(enc.length + 1, true);
      this.raw(enc);
    }
    intern(s) {
      if (s === null || s === undefined) return 0;
      const key = String(s);
      if (this.strMap.has(key)) return this.strMap.get(key);
      const id = this.strings.length + 1;
      this.strings.push(key);
      this.strMap.set(key, id);
      return id;
    }
    strRef(s) { this.varint(s === null || s === undefined ? 0 : this.intern(s), true); }
    rgba(hex, defHex = "ffffffff") {
      const clean = (hex || defHex).replace(/^#/, "");
      const norm = clean.length === 6 ? `${clean}ff` : clean.padEnd(8, "f");
      for (let i = 0; i < 8; i += 2) this.u8(parseInt(norm.slice(i, i + 2), 16) || 0);
    }
    finish() { return this.buf.slice(0, this.pos); }
  }

  function b64ToBytes8(b64) {
    try {
      const bin = atob(String(b64 || "").replace(/-/g, "+").replace(/_/g, "/"));
      const out = new Uint8Array(8);
      for (let i = 0; i < Math.min(8, bin.length); i++) out[i] = bin.charCodeAt(i);
      return out;
    } catch (_) {
      return new Uint8Array(8);
    }
  }

  function bytes8ToB64(bytes) {
    let s = "";
    for (let i = 0; i < 8; i++) s += String.fromCharCode(bytes[i]);
    return btoa(s).replace(/=+$/, "");
  }

  function detectSkelVersionBytes(bytes) {
    if (bytes.length > 10) {
      let p = 8;
      let len = 0, shift = 0;
      for (let i = 0; i < 5 && p < bytes.length; i++) {
        const b = bytes[p++];
        len |= (b & 0x7f) << shift;
        if ((b & 0x80) === 0) break;
        shift += 7;
      }
      if (len >= 4 && len <= 20 && p + len - 1 <= bytes.length) {
        const ver = new TextDecoder("utf-8").decode(bytes.subarray(p, p + len - 1));
        if (ver === "4.1" || ver.startsWith("4.1.")) return { version: "4.1", raw: ver };
        if (ver.startsWith("4.")) return { version: "4.3", raw: ver };
      }
    }
    const r = new BinReader(bytes);
    r.str();
    const ver3 = r.str();
    if (ver3 && ver3.startsWith("3.")) return { version: "3.8", raw: ver3 };
    return { version: "3.8", raw: ver3 || "3.8.75" };
  }

  const INHERIT_NAMES = ["normal", "onlyTranslation", "noRotationOrReflection", "noScale", "noScaleOrReflection"];
  const BLEND_NAMES = ["normal", "additive", "multiply", "screen"];
  const POS_MODES = ["fixed", "percent"];
  const SPC_MODES = ["length", "fixed", "percent", "proportional"];
  const ROT_MODES = ["tangent", "chain", "chainScale"];

  function roundF(v) {
    return Math.round(v * 1e6) / 1e6;
  }

  function read43Vertices(r, weighted) {
    const vc = r.varint(true);
    if (!weighted) return { vc, verts: r.f32Array(vc * 2) };
    r.varint(true); // total bones/weights entry count
    const out = [];
    for (let vi = 0; vi < vc; vi++) {
      const bc = r.varint(true);
      out.push(bc);
      for (let i = 0; i < bc; i++) {
        out.push(r.varint(true), roundF(r.f32()), roundF(r.f32()), roundF(r.f32()));
      }
    }
    return { vc, verts: out };
  }

  function apply43Curve(r, frames, prevFrameIdx, curveDims) {
    const ctype = r.u8();
    if (ctype === 1) {
      frames[prevFrameIdx].curve = "stepped";
    } else if (ctype === 2) {
      const arr = [];
      for (let i = 0; i < 4 * curveDims; i++) arr.push(roundF(r.f32()));
      frames[prevFrameIdx].curve = arr;
    }
  }

  function read43SkelToJson(bytes) {
    const TR_PROP_NAMES = ["rotate", "x", "y", "scaleX", "scaleY", "shearY"];
    const TR_OFF_NAMES = ["rotation", "x", "y", "scaleX", "scaleY", "shearY"];
    const TR_MIX_NAMES = ["mixRotate", "mixX", "mixY", "mixScaleX", "mixScaleY", "mixShearY"];
    const PHYS_NAMES = ["x", "y", "rotate", "scaleX", "shearX", "limit"];
    const PHYS_GKEYS = ["inertiaGlobal", "strengthGlobal", "dampingGlobal", "massGlobal", "windGlobal", "gravityGlobal", "mixGlobal"];
    const PHYS_TL_NAMES = ["inertia", "strength", "damping", "mass", "wind", "gravity", "mix", "reset"];

    const r = new BinReader(bytes);
    const hash = bytes8ToB64(r.bytes(8));
    const spineVer = r.str() || "4.3.26";
    const sx = roundF(r.f32()), sy = roundF(r.f32()), sw = roundF(r.f32()), sh = roundF(r.f32()), refScale = roundF(r.f32());
    const noness = r.bool();
    const skeleton = { hash, spine: spineVer, x: sx, y: sy, width: sw, height: sh };
    if (Math.abs(refScale - 100) > 1e-4) skeleton.referenceScale = refScale;
    if (noness) {
      const fps = roundF(r.f32());
      const images = r.str();
      const audio = r.str();
      if (Math.abs(fps - 30) > 1e-4) skeleton.fps = fps;
      if (images) skeleton.images = images;
      skeleton.audio = audio ?? null;
    }

    const strCount = r.varint(true);
    r.strings = [];
    for (let i = 0; i < strCount; i++) r.strings.push(r.str() || "");

    const boneCount = r.varint(true);
    const boneNames = [];
    const bones = [];
    for (let i = 0; i < boneCount; i++) {
      const name = r.str() || "";
      const pIdx = i > 0 ? r.varint(true) : null;
      const rot = r.f32(), x = r.f32(), y = r.f32(), scx = r.f32(), scy = r.f32(), shx = r.f32(), shy = r.f32();
      const inherit = r.u8();
      const length = r.f32();
      const skin = r.bool();
      let color = null, icon = null, visible = true;
      if (noness) {
        color = r.rgbaHex();
        icon = r.str();
        r.f32(); r.f32();
        visible = r.bool();
      }
      const b = { name };
      if (pIdx !== null && boneNames[pIdx]) b.parent = boneNames[pIdx];
      if (Math.abs(length) > 1e-6) b.length = roundF(length);
      if (Math.abs(rot) > 1e-6) b.rotation = roundF(rot);
      if (Math.abs(x) > 1e-6) b.x = roundF(x);
      if (Math.abs(y) > 1e-6) b.y = roundF(y);
      if (Math.abs(scx - 1) > 1e-6) b.scaleX = roundF(scx);
      if (Math.abs(scy - 1) > 1e-6) b.scaleY = roundF(scy);
      if (Math.abs(shx) > 1e-6) b.shearX = roundF(shx);
      if (Math.abs(shy) > 1e-6) b.shearY = roundF(shy);
      if (inherit > 0 && INHERIT_NAMES[inherit]) b.inherit = INHERIT_NAMES[inherit];
      if (skin) b.skin = true;
      if (color && color !== "9b9b9bff") b.color = color;
      if (icon) b.icon = icon;
      if (!visible) b.visible = false;
      boneNames.push(name);
      bones.push(b);
    }

    const slotCount = r.varint(true);
    const slotNames = [];
    const slots = [];
    for (let i = 0; i < slotCount; i++) {
      const name = r.str() || "";
      const bi = r.varint(true);
      const col = r.rgbaHex();
      const dark = r.rgbaHex();
      const att = r.strRef();
      const blend = r.varint(true);
      const vis = noness ? r.bool() : true;
      const sl = { name, bone: boneNames[bi] || "" };
      if (col !== "ffffffff") sl.color = col;
      if (dark !== "ffffffff") sl.dark = dark.slice(0, 6);
      if (att !== null) sl.attachment = att;
      if (blend > 0 && BLEND_NAMES[blend]) sl.blend = BLEND_NAMES[blend];
      if (!vis) sl.visible = false;
      slotNames.push(name);
      slots.push(sl);
    }

    const conCount = r.varint(true);
    const conNames = [];
    const constraints = [];
    for (let i = 0; i < conCount; i++) {
      const name = r.str() || "";
      const ctype = r.u8();
      const obj = { type: ["ik", "path", "transform", "physics"][ctype] || "ik", name };
      if (ctype === 0) {
        const nb = r.varint(true);
        obj.bones = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
        obj.target = boneNames[r.varint(true)];
        const fl = r.u8();
        if (fl & 0x01) obj.skin = true;
        if (fl & 0x02) obj.uniform = true;
        if (fl & 0x04) obj.bendPositive = false;
        if (fl & 0x08) obj.compress = true;
        if (fl & 0x10) obj.stretch = true;
        const mix = (fl & 0x20) ? 1 : (fl & 0x40) ? 0 : roundF(r.f32());
        if (Math.abs(mix - 1) > 1e-6) obj.mix = mix;
        if (fl & 0x80) {
          const soft = roundF(r.f32());
          if (Math.abs(soft) > 1e-6) obj.softness = soft;
        }
      } else if (ctype === 1) {
        const nb = r.varint(true);
        obj.bones = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
        obj.slot = slotNames[r.varint(true)];
        const fl = r.u8();
        if (fl & 0x01) obj.skin = true;
        if (((fl >> 1) & 1) === 0) obj.positionMode = "fixed";
        const sm = SPC_MODES[(fl >> 2) & 3];
        if (sm && sm !== "length") obj.spacingMode = sm;
        const rm = ROT_MODES[(fl >> 4) & 3];
        if (rm && rm !== "tangent") obj.rotateMode = rm;
        if (fl & 0x40) obj.rotation = roundF(r.f32());
        const pos = roundF(r.f32()), spc = roundF(r.f32()), mrot = roundF(r.f32()), mx = roundF(r.f32()), my = roundF(r.f32());
        if (Math.abs(pos) > 1e-6) obj.position = pos;
        if (Math.abs(spc) > 1e-6) obj.spacing = spc;
        if (Math.abs(mrot - 1) > 1e-6) obj.mixRotate = mrot;
        if (Math.abs(mx - 1) > 1e-6) obj.mixX = mx;
        if (Math.abs(my - 1) > 1e-6) obj.mixY = my;
      } else if (ctype === 2) {
        const nb = r.varint(true);
        obj.bones = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
        obj.source = boneNames[r.varint(true)];
        const fl = r.u8();
        if (fl & 0x01) obj.skin = true;
        if (fl & 0x02) obj.localSource = true;
        if (fl & 0x04) obj.localTarget = true;
        if (fl & 0x08) obj.additive = true;
        if (fl & 0x10) obj.clamp = true;
        const pcount = fl >> 5;
        const props = {};
        const activeProps = [false, false, false, false, false, false];
        for (let p = 0; p < pcount; p++) {
          const fromId = r.u8();
          const fromOff = roundF(r.f32());
          const tc = r.varint(true);
          const toObj = {};
          for (let t = 0; t < tc; t++) {
            const toId = r.u8();
            const toOff = roundF(r.f32()), tmax = roundF(r.f32()), tscale = roundF(r.f32());
            const tname = TR_PROP_NAMES[toId] || "rotate";
            const oneTo = {};
            if (Math.abs(toOff) > 1e-6) oneTo.offset = toOff;
            if (Math.abs(tmax - 1) > 1e-6) oneTo.max = tmax;
            if (Math.abs(tscale - 1) > 1e-6) oneTo.scale = tscale;
            toObj[tname] = oneTo;
          }
          const fname = TR_PROP_NAMES[fromId] || "rotate";
          if (fromId < 6) activeProps[fromId] = true;
          const oneFrom = {};
          if (Math.abs(fromOff) > 1e-6) oneFrom.offset = fromOff;
          oneFrom.to = toObj;
          props[fname] = oneFrom;
        }
        const offMask = r.u8();
        for (let b = 0; b < 6; b++) {
          if (offMask & (1 << b)) {
            const v = roundF(r.f32());
            if (Math.abs(v) > 1e-6) obj[TR_OFF_NAMES[b]] = v;
          }
        }
        if (Object.keys(props).length) obj.properties = props;
        const mixMask = r.u8();
        for (let b = 0; b < 6; b++) {
          if (mixMask & (1 << b)) {
            const v = roundF(r.f32());
            if (Math.abs(v - 1) > 1e-6) obj[TR_MIX_NAMES[b]] = v;
          } else if (activeProps[b]) {
            obj[TR_MIX_NAMES[b]] = 0;
          }
        }
      } else if (ctype === 3) {
        obj.bone = boneNames[r.varint(true)];
        const fl = r.u8();
        if (fl & 0x01) obj.skin = true;
        for (let b = 0; b < PHYS_NAMES.length; b++) {
          if (fl & (1 << (b + 1))) obj[PHYS_NAMES[b]] = roundF(r.f32());
        }
        const step = r.u8();
        if (step !== 60 && step > 0) obj.fps = step;
        const inertia = roundF(r.f32()), strength = roundF(r.f32()), damping = roundF(r.f32());
        const mass = (fl & 0x80) ? roundF(r.f32()) : 1;
        const wind = roundF(r.f32()), gravity = roundF(r.f32());
        const fl2 = r.u8();
        const mix = (fl2 & 0x80) ? roundF(r.f32()) : 1;
        if (Math.abs(inertia - 0.5) > 1e-6) obj.inertia = inertia;
        if (Math.abs(strength - 100) > 1e-4) obj.strength = strength;
        if (Math.abs(damping - 0.85) > 1e-4) obj.damping = damping;
        if (Math.abs(mass - 1) > 1e-6) obj.mass = mass;
        if (Math.abs(wind) > 1e-6) obj.wind = wind;
        if (Math.abs(gravity) > 1e-6) obj.gravity = gravity;
        if (Math.abs(mix - 1) > 1e-6) obj.mix = mix;
        for (let b = 0; b < PHYS_GKEYS.length; b++) {
          if (fl2 & (1 << b)) obj[PHYS_GKEYS[b]] = true;
        }
      }
      conNames.push(name);
      constraints.push(obj);
    }

    const skinNames = ["default"];
    const readSkinAttachments = skinObj => {
      const sc = r.varint(true);
      const atts = {};
      for (let i = 0; i < sc; i++) {
        const sname = slotNames[r.varint(true)] || "";
        const ac = r.varint(true);
        const slotAtts = {};
        for (let j = 0; j < ac; j++) {
          const attKey = r.strRef() || "";
          const fl = r.u8();
          const atype = fl & 0x07;
          const attName = (fl & 0x08) ? (r.strRef() || attKey) : attKey;
          const att = {};
          if (attName !== attKey) att.name = attName;
          const weighted = (fl & 0x80) !== 0;
          if (atype === 0) {
            const path = (fl & 0x10) ? r.strRef() : null;
            if (path && path !== attName) att.path = path;
            if (fl & 0x20) { const c = r.rgbaHex(); if (c !== "ffffffff") att.color = c; }
            if (fl & 0x40) att.sequence = { count: r.varint(true), start: r.varint(true), digits: r.varint(true), setupIndex: r.varint(true) };
            const rot = (fl & 0x80) ? r.f32() : 0;
            const x = r.f32(), y = r.f32(), scx = r.f32(), scy = r.f32(), w = r.f32(), h = r.f32();
            if (Math.abs(x) > 1e-6) att.x = roundF(x);
            if (Math.abs(y) > 1e-6) att.y = roundF(y);
            if (Math.abs(scx - 1) > 1e-6) att.scaleX = roundF(scx);
            if (Math.abs(scy - 1) > 1e-6) att.scaleY = roundF(scy);
            if (Math.abs(rot) > 1e-6) att.rotation = roundF(rot);
            att.width = roundF(w);
            att.height = roundF(h);
          } else if (atype === 1) {
            att.type = "boundingbox";
            const col1 = (fl & 0x20) ? r.rgbaHex() : null;
            const { vc, verts } = read43Vertices(r, weighted);
            const col2 = (noness && !(fl & 0x20)) ? r.rgbaHex() : null;
            att.vertexCount = vc;
            att.vertices = verts;
            const c = col1 || col2;
            if (c && c !== "ffffffff" && c !== "60f000ff") att.color = c;
          } else if (atype === 2) {
            att.type = "mesh";
            if (fl & 0x10) { const p = r.strRef(); if (p && p !== attName) att.path = p; }
            if (fl & 0x20) { const c = r.rgbaHex(); if (c !== "ffffffff") att.color = c; }
            const hull = r.varint(true);
            const { vc, verts } = read43Vertices(r, weighted);
            att.uvs = r.f32Array(vc * 2);
            const tc = Math.max(0, vc * 2 - hull - 2) * 3;
            att.triangles = r.varintArray(tc);
            const seqFlag = r.u8();
            if (seqFlag) att.sequence = { count: r.varint(true), start: r.varint(true), digits: r.varint(true), setupIndex: r.varint(true) };
            const edges = r.varintArray(r.varint(true));
            att.vertices = verts;
            att.hull = hull;
            if (edges.length) att.edges = edges;
            if (noness) {
              att.width = roundF(r.f32());
              att.height = roundF(r.f32());
            }
          } else if (atype === 3) {
            att.type = "linkedmesh";
            if (fl & 0x10) { const p = r.strRef(); if (p && p !== attName) att.path = p; }
            if (fl & 0x20) { const c = r.rgbaHex(); if (c !== "ffffffff") att.color = c; }
            att.skin = skinNames[r.varint(true)] || "default";
            att.source = r.strRef() || "";
            if (!(fl & 0x80)) att.timelines = false;
            if (fl & 0x40) att.sequence = { count: r.varint(true), start: r.varint(true), digits: r.varint(true), setupIndex: r.varint(true) };
            if (noness) { att.width = roundF(r.f32()); att.height = roundF(r.f32()); }
          } else if (atype === 4) {
            att.type = "path";
            if (fl & 0x10) att.closed = true;
            if (!(fl & 0x20)) att.constantSpeed = false;
            const { vc, verts } = read43Vertices(r, weighted);
            att.lengths = r.f32Array(Math.floor(vc / 3));
            att.vertexCount = vc;
            att.vertices = verts;
            if (noness) { const c = r.rgbaHex(); if (c !== "ff7f00ff") att.color = c; }
          } else if (atype === 5) {
            att.type = "point";
            const rot = r.f32(), x = r.f32(), y = r.f32();
            if (Math.abs(x) > 1e-6) att.x = roundF(x);
            if (Math.abs(y) > 1e-6) att.y = roundF(y);
            if (Math.abs(rot) > 1e-6) att.rotation = roundF(rot);
            if (noness) { const c = r.rgbaHex(); if (c !== "f1f100ff") att.color = c; }
          } else if (atype === 6) {
            att.type = "clipping";
            att.end = slotNames[r.varint(true)];
            const { vc, verts } = read43Vertices(r, weighted);
            att.vertexCount = vc;
            att.vertices = verts;
            if (noness) att.color = r.rgbaHex();
          }
          slotAtts[attKey] = att;
        }
        atts[sname] = slotAtts;
      }
      if (Object.keys(atts).length) skinObj.attachments = atts;
    };

    const skins = [];
    const defSkin = { name: "default" };
    readSkinAttachments(defSkin);
    skins.push(defSkin);
    const extraSkinCount = r.varint(true);
    for (let i = 0; i < extraSkinCount; i++) {
      const sname = r.str() || "";
      skinNames.push(sname);
      const skObj = { name: sname };
      if (noness) {
        const col = r.rgbaHex();
        if (col !== "9b9b9bff" && col !== "fe9e4fff") skObj.color = col;
      }
      const nb = r.varint(true);
      if (nb > 0) skObj.bones = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
      const nc = r.varint(true);
      if (nc > 0) skObj.constraints = Array.from({ length: nc }, () => conNames[r.varint(true)]);
      readSkinAttachments(skObj);
      skins.push(skObj);
    }

    const evCount = r.varint(true);
    const evNames = [];
    const evHasAudio = [];
    const events = {};
    for (let i = 0; i < evCount; i++) {
      const name = r.str() || "";
      evNames.push(name);
      const ev = {};
      const iv = r.varint(false);
      const fv = r.f32();
      const sv = r.str();
      const ap = r.str();
      if (iv) ev.int = iv;
      if (Math.abs(fv) > 1e-6) ev.float = roundF(fv);
      if (sv) ev.string = sv;
      if (ap) {
        ev.audio = ap;
        ev.volume = roundF(r.f32());
        ev.balance = roundF(r.f32());
        evHasAudio.push(true);
      } else {
        evHasAudio.push(false);
      }
      events[name] = ev;
    }

    const animCount = r.varint(true);
    const animations = {};
    for (let ai = 0; ai < animCount; ai++) {
      const animName = r.str() || "";
      r.varint(true); // num_timelines
      const anim = {};

      // Slots timelines
      const slTlCount = r.varint(true);
      if (slTlCount > 0) {
        anim.slots = {};
        for (let si = 0; si < slTlCount; si++) {
          const sname = slotNames[r.varint(true)];
          const tc = r.varint(true);
          const slMap = {};
          for (let ti = 0; ti < tc; ti++) {
            const tt = r.u8();
            const fc = r.varint(true);
            const frames = [];
            if (tt === 0) {
              for (let fi = 0; fi < fc; fi++) {
                frames.push({ time: roundF(r.f32()), name: r.strRef() });
              }
              slMap.attachment = frames;
            } else if (tt === 1) {
              r.varint(true);
              for (let fi = 0; fi < fc; fi++) {
                frames.push({ time: roundF(r.f32()), color: r.rgbaHex() });
                if (fi > 0) apply43Curve(r, frames, fi - 1, 4);
              }
              slMap.rgba = frames;
            } else if (tt === 2) {
              r.varint(true);
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32());
                const rb = r.u8(), gb = r.u8(), bb = r.u8();
                frames.push({ time: t, color: [rb, gb, bb].map(x => x.toString(16).padStart(2, "0")).join("") });
                if (fi > 0) apply43Curve(r, frames, fi - 1, 3);
              }
              slMap.rgb = frames;
            } else if (tt === 3) {
              r.varint(true);
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32());
                const light = r.rgbaHex();
                const dark = [r.u8(), r.u8(), r.u8()].map(x => x.toString(16).padStart(2, "0")).join("");
                frames.push({ time: t, light, dark });
                if (fi > 0) apply43Curve(r, frames, fi - 1, 7);
              }
              slMap.rgba2 = frames;
            } else if (tt === 4) {
              r.varint(true);
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32());
                const light = [r.u8(), r.u8(), r.u8()].map(x => x.toString(16).padStart(2, "0")).join("");
                const dark = [r.u8(), r.u8(), r.u8()].map(x => x.toString(16).padStart(2, "0")).join("");
                frames.push({ time: t, light, dark });
                if (fi > 0) apply43Curve(r, frames, fi - 1, 6);
              }
              slMap.rgb2 = frames;
            } else if (tt === 5) {
              r.varint(true);
              for (let fi = 0; fi < fc; fi++) {
                frames.push({ time: roundF(r.f32()), value: roundF(r.u8() / 255) });
                if (fi > 0) apply43Curve(r, frames, fi - 1, 1);
              }
              slMap.alpha = frames;
            } else if (tt === 6) {
              const sc = r.varint(true);
              for (let fi = 0; fi < sc; fi++) {
                const t = roundF(r.f32());
                const m = r.u8();
                const fr = { time: t };
                if (m === 0) fr.mode = "stop";
                else if (m === 1) fr.mode = "start";
                else if (m === 2) fr.mode = "loop";
                else if (m === 3) fr.mode = "pingpong";
                else if (m === 4) fr.mode = "once";
                else if (m === 5) fr.mode = "loopReverse";
                else if (m === 6) fr.mode = "pingpongReverse";
                frames.push(fr);
              }
              slMap.sequence = frames;
            }
          }
          anim.slots[sname] = slMap;
        }
      }

      // Bones timelines
      const bTlCount = r.varint(true);
      if (bTlCount > 0) {
        anim.bones = {};
        for (let bi = 0; bi < bTlCount; bi++) {
          const bname = boneNames[r.varint(true)];
          const tc = r.varint(true);
          const bMap = {};
          for (let ti = 0; ti < tc; ti++) {
            const tt = r.u8();
            const fc = r.varint(true);
            const frames = [];
            if (tt === 10) {
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32()), inh = INHERIT_NAMES[r.u8()] || "normal";
                const fr = { inherit: inh };
                if (Math.abs(t) > 1e-6) fr.time = t;
                frames.push(fr);
              }
              bMap.inherit = frames;
              continue;
            }
            r.varint(true); // bezier count
            const specs = [
              ["rotate", 1, 0],
              ["translate", 2, 0],
              ["translatex", 1, 0],
              ["translatey", 1, 0],
              ["scale", 2, 1],
              ["scalex", 1, 1],
              ["scaley", 1, 1],
              ["shear", 2, 0],
              ["shearx", 1, 0],
              ["sheary", 1, 0],
            ];
            const [pname, dims, defVal] = specs[tt] || ["rotate", 1, 0];
            for (let fi = 0; fi < fc; fi++) {
              const t = roundF(r.f32());
              const fr = {};
              if (Math.abs(t) > 1e-6) fr.time = t;
              if (dims === 2) {
                const vx = roundF(r.f32()), vy = roundF(r.f32());
                if (Math.abs(vx - defVal) > 1e-6) fr.x = vx;
                if (Math.abs(vy - defVal) > 1e-6) fr.y = vy;
              } else {
                const v = roundF(r.f32());
                if (Math.abs(v - defVal) > 1e-6) fr.value = v;
              }
              if (fi > 0) apply43Curve(r, frames, fi - 1, dims);
              frames.push(fr);
            }
            bMap[pname] = frames;
          }
          anim.bones[bname] = bMap;
        }
      }

      // IK timelines
      const ikTl = r.varint(true);
      if (ikTl > 0) {
        anim.ik = {};
        for (let i = 0; i < ikTl; i++) {
          const cname = conNames[r.varint(true)];
          const fc = r.varint(true);
          r.varint(true);
          const frames = [];
          for (let fi = 0; fi < fc; fi++) {
            const fl = r.u8();
            const t = roundF(r.f32());
            const mBits = fl & 3;
            const mix = mBits === 1 ? 1 : mBits === 2 ? 0 : mBits === 3 ? roundF(r.f32()) : 1;
            const soft = (fl & 4) ? roundF(r.f32()) : 0;
            if (fi > 0) {
              const ctype = fl >> 6;
              if (ctype === 1) frames[fi - 1].curve = "stepped";
              else if (ctype === 2) frames[fi - 1].curve = r.f32Array(8);
            }
            const fr = {};
            if (Math.abs(t) > 1e-6) fr.time = t;
            if (Math.abs(mix - 1) > 1e-6) fr.mix = mix;
            if (Math.abs(soft) > 1e-6) fr.softness = soft;
            if (!(fl & 8)) fr.bendPositive = false;
            if (fl & 16) fr.compress = true;
            if (fl & 32) fr.stretch = true;
            frames.push(fr);
          }
          anim.ik[cname] = frames;
        }
      }

      // Transform timelines
      const tfTl = r.varint(true);
      if (tfTl > 0) {
        anim.transform = {};
        for (let i = 0; i < tfTl; i++) {
          const ci = r.varint(true);
          const cname = conNames[ci];
          const con = constraints[ci] || {};
          const activeProps = TR_PROP_NAMES.map(k => Boolean(con.properties?.[k]));
          const fc = r.varint(true);
          r.varint(true);
          const frames = [];
          for (let fi = 0; fi < fc; fi++) {
            const t = roundF(r.f32());
            const fr = {};
            if (Math.abs(t) > 1e-6) fr.time = t;
            for (let mi = 0; mi < 6; mi++) {
              const mv = roundF(r.f32());
              if (activeProps[mi] && Math.abs(mv - 1) > 1e-6) fr[TR_MIX_NAMES[mi]] = mv;
              else if (!activeProps[mi] && Math.abs(mv) > 1e-6) fr[TR_MIX_NAMES[mi]] = mv;
            }
            if (fi > 0) apply43Curve(r, frames, fi - 1, 6);
            frames.push(fr);
          }
          anim.transform[cname] = frames;
        }
      }

      // Path timelines (none expected in 4.3 test assets; skip count cleanly)
      const pathTl = r.varint(true);
      for (let i = 0; i < pathTl; i++) {
        r.varint(true);
        const tc = r.varint(true);
        for (let ti = 0; ti < tc; ti++) {
          const tt = r.u8(), fc = r.varint(true);
          r.varint(true);
          const dims = tt === 2 ? 3 : 1;
          for (let fi = 0; fi < fc; fi++) {
            for (let k = 0; k < dims + 1; k++) r.f32();
            if (fi > 0) { const ct = r.u8(); if (ct === 2) r.f32Array(4 * dims); }
          }
        }
      }

      // Physics timelines
      const physTl = r.varint(true);
      if (physTl > 0) {
        anim.physics = {};
        for (let i = 0; i < physTl; i++) {
          const cname = conNames[r.varint(true)];
          const tc = r.varint(true);
          const pmap = {};
          for (let ti = 0; ti < tc; ti++) {
            const tt = r.u8(), fc = r.varint(true);
            const tname = PHYS_TL_NAMES[tt] || "mix";
            const frames = [];
            if (tt === 7) {
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32());
                frames.push(Math.abs(t) > 1e-6 ? { time: t } : {});
              }
            } else {
              r.varint(true);
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32()), v = roundF(r.f32());
                const fr = { value: v };
                if (Math.abs(t) > 1e-6) fr.time = t;
                if (fi > 0) apply43Curve(r, frames, fi - 1, 1);
                frames.push(fr);
              }
            }
            pmap[tname] = frames;
          }
          anim.physics[cname] = pmap;
        }
      }

      r.varint(true); // slider timelines

      // Attachments (Deform / Sequence)
      const attTl = r.varint(true);
      if (attTl > 0) {
        anim.attachments = {};
        for (let i = 0; i < attTl; i++) {
          const skName = skinNames[r.varint(true)] || "default";
          const sc = r.varint(true);
          anim.attachments[skName] = anim.attachments[skName] || {};
          for (let j = 0; j < sc; j++) {
            const slName = slotNames[r.varint(true)];
            const tc = r.varint(true);
            anim.attachments[skName][slName] = anim.attachments[skName][slName] || {};
            for (let k = 0; k < tc; k++) {
              const attName = r.strRef() || "";
              const tt = r.u8();
              const fc = r.varint(true);
              if (tt === 0) {
                r.varint(true);
                const frames = [];
                for (let fi = 0; fi < fc; fi++) {
                  const t = roundF(r.f32());
                  if (fi > 0) apply43Curve(r, frames, fi - 1, 1);
                  const end = r.varint(true);
                  const fr = {};
                  if (Math.abs(t) > 1e-6) fr.time = t;
                  if (end > 0) {
                    const offset = r.varint(true);
                    const verts = r.f32Array(end);
                    if (offset) fr.offset = offset;
                    fr.vertices = verts;
                  }
                  frames.push(fr);
                }
                anim.attachments[skName][slName][attName] = { deform: frames };
              }
            }
          }
        }
      }

      const drawCnt = r.varint(true);
      if (drawCnt > 0) {
        anim.drawOrder = [];
        for (let di = 0; di < drawCnt; di++) {
          const t = roundF(r.f32());
          const oc = r.varint(true);
          const offsets = [];
          for (let oi = 0; oi < oc; oi++) {
            offsets.push({ slot: slotNames[r.varint(true)], offset: r.varint(true) | 0 });
          }
          const fr = {};
          if (Math.abs(t) > 1e-6) fr.time = t;
          if (offsets.length) fr.offsets = offsets;
          anim.drawOrder.push(fr);
        }
      }

      r.varint(true); // reserved count before events
      const evTl = r.varint(true);
      if (evTl > 0) {
        anim.events = [];
        for (let ei = 0; ei < evTl; ei++) {
          const t = roundF(r.f32());
          const eIdx = r.varint(true);
          const iv = r.varint(false), fv = roundF(r.f32());
          const sv = r.bool() ? r.str() : null;
          if (evHasAudio[eIdx]) { r.f32(); r.f32(); }
          const fr = { name: evNames[eIdx] };
          if (Math.abs(t) > 1e-6) fr.time = t;
          if (iv) fr.int = iv;
          if (Math.abs(fv) > 1e-6) fr.float = fv;
          if (sv !== null && sv !== undefined) fr.string = sv;
          anim.events.push(fr);
        }
      }
      r.i32(); // end sentinel -1
      animations[animName] = anim;
    }

    if (r.pos > bytes.length) {
      throw new Error(`Malformed Spine 4.3 .skel binary (read ${r.pos} bytes, file is ${bytes.length} bytes).`);
    }

    const doc = { skeleton, bones };
    if (slots.length) doc.slots = slots;
    if (constraints.length) doc.constraints = constraints;
    if (skins.length) doc.skins = skins;
    if (Object.keys(events).length) doc.events = events;
    if (Object.keys(animations).length) doc.animations = animations;
    return doc;
  }

  const SEQ_MODES_41 = ["hold", "once", "loop", "pingpong", "onceReverse", "loopReverse", "pingpongReverse"];

  function read41Vertices(r, vc) {
    if (!r.bool()) return r.f32Array(vc * 2);
    const out = [];
    for (let vi = 0; vi < vc; vi++) {
      const bc = r.varint(true);
      out.push(bc);
      for (let i = 0; i < bc; i++) {
        out.push(r.varint(true), roundF(r.f32()), roundF(r.f32()), roundF(r.f32()));
      }
    }
    return out;
  }

  function read41ShortArray(r) {
    const n = r.varint(true);
    const out = [];
    for (let i = 0; i < n; i++) out.push(r.u16());
    return out;
  }

  function read41Sequence(r) {
    if (!r.bool()) return null;
    const count = r.varint(true);
    const start = r.varint(true);
    const digits = r.varint(true);
    const setupIndex = r.varint(true);
    const seq = { count };
    if (start !== 1) seq.start = start;
    if (digits !== 0) seq.digits = digits;
    if (setupIndex !== 0) seq.setupIndex = setupIndex;
    return seq;
  }

  function apply41Curve(r, frames, prevFrameIdx, curveDims) {
    const ctype = r.s8();
    if (ctype === 1) {
      frames[prevFrameIdx].curve = "stepped";
    } else if (ctype === 2) {
      const arr = [];
      for (let i = 0; i < 4 * curveDims; i++) arr.push(roundF(r.f32()));
      frames[prevFrameIdx].curve = arr;
    }
  }

  // Read Spine 4.1 binary .skel (faithful port of spine-4.1-godot SkeletonBinary.cpp)
  function read41SkelToJson(bytes) {
    const r = new BinReader(bytes);
    const hash = bytes8ToB64(r.bytes(8));
    const spineVer = r.str() || "4.1.24";
    const sx = roundF(r.f32()), sy = roundF(r.f32()), sw = roundF(r.f32()), sh = roundF(r.f32());
    const noness = r.bool();
    const skeleton = { hash, spine: spineVer, x: sx, y: sy, width: sw, height: sh };
    if (noness) {
      skeleton.fps = roundF(r.f32());
      const img = r.str();
      if (img !== null) skeleton.images = img;
      const aud = r.str();
      if (aud !== null) skeleton.audio = aud;
    }

    const strCount = r.varint(true);
    r.strings = [];
    for (let i = 0; i < strCount; i++) r.strings.push(r.str() || "");

    const boneCount = r.varint(true);
    const boneNames = [];
    const bones = [];
    for (let i = 0; i < boneCount; i++) {
      const name = r.str() || "";
      const pIdx = i > 0 ? r.varint(true) : null;
      const rot = r.f32(), x = r.f32(), y = r.f32(), scx = r.f32(), scy = r.f32(), shx = r.f32(), shy = r.f32();
      const length = r.f32();
      const tm = r.varint(true);
      const skin = r.bool();
      const color = noness ? r.rgbaHex() : null;
      const b = { name };
      if (pIdx !== null && boneNames[pIdx]) b.parent = boneNames[pIdx];
      if (Math.abs(length) > 1e-6) b.length = roundF(length);
      if (Math.abs(rot) > 1e-6) b.rotation = roundF(rot);
      if (Math.abs(x) > 1e-6) b.x = roundF(x);
      if (Math.abs(y) > 1e-6) b.y = roundF(y);
      if (Math.abs(scx - 1) > 1e-6) b.scaleX = roundF(scx);
      if (Math.abs(scy - 1) > 1e-6) b.scaleY = roundF(scy);
      if (Math.abs(shx) > 1e-6) b.shearX = roundF(shx);
      if (Math.abs(shy) > 1e-6) b.shearY = roundF(shy);
      if (tm > 0 && INHERIT_NAMES[tm]) b.transform = INHERIT_NAMES[tm];
      if (skin) b.skin = true;
      if (color && color !== "9b9b9bff") b.color = color;
      boneNames.push(name);
      bones.push(b);
    }

    const slotCount = r.varint(true);
    const slotNames = [];
    const slots = [];
    for (let i = 0; i < slotCount; i++) {
      const name = r.str() || "";
      const bi = r.varint(true);
      const col = r.rgbaHex();
      const dark = r.rgbaHex();
      const att = r.strRef();
      const blend = r.varint(true);
      const sl = { name, bone: boneNames[bi] || "" };
      if (col !== "ffffffff") sl.color = col;
      if (dark !== "ffffffff") sl.dark = dark.slice(0, 6);
      if (att !== null) sl.attachment = att;
      if (blend > 0 && BLEND_NAMES[blend]) sl.blend = BLEND_NAMES[blend];
      slotNames.push(name);
      slots.push(sl);
    }

    const ik = [];
    const ikNames = [];
    const ikCount = r.varint(true);
    for (let i = 0; i < ikCount; i++) {
      const name = r.str() || "";
      const order = r.varint(true);
      const skin = r.bool();
      const nb = r.varint(true);
      const bs = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
      const target = boneNames[r.varint(true)];
      const mix = roundF(r.f32());
      const softness = roundF(r.f32());
      const bendDir = r.s8();
      const compress = r.bool();
      const stretch = r.bool();
      const uniform = r.bool();
      const item = { name, order, bones: bs, target };
      if (skin) item.skin = true;
      if (Math.abs(mix - 1) > 1e-6) item.mix = mix;
      if (Math.abs(softness) > 1e-6) item.softness = softness;
      if (bendDir < 0) item.bendPositive = false;
      if (compress) item.compress = true;
      if (stretch) item.stretch = true;
      if (uniform) item.uniform = true;
      ik.push(item);
      ikNames.push(name);
    }

    const tf = [];
    const tfNames = [];
    const tfCount = r.varint(true);
    for (let i = 0; i < tfCount; i++) {
      const name = r.str() || "";
      const order = r.varint(true);
      const skin = r.bool();
      const nb = r.varint(true);
      const bs = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
      const target = boneNames[r.varint(true)];
      const local = r.bool();
      const relative = r.bool();
      const offRot = roundF(r.f32()), offX = roundF(r.f32()), offY = roundF(r.f32());
      const offSx = roundF(r.f32()), offSy = roundF(r.f32()), offShY = roundF(r.f32());
      const mixRot = roundF(r.f32()), mixX = roundF(r.f32()), mixY = roundF(r.f32());
      const mixSx = roundF(r.f32()), mixSy = roundF(r.f32()), mixShY = roundF(r.f32());
      const item = { name, order, bones: bs, target };
      if (skin) item.skin = true;
      if (local) item.local = true;
      if (relative) item.relative = true;
      if (Math.abs(offRot) > 1e-6) item.rotation = offRot;
      if (Math.abs(offX) > 1e-6) item.x = offX;
      if (Math.abs(offY) > 1e-6) item.y = offY;
      if (Math.abs(offSx) > 1e-6) item.scaleX = offSx;
      if (Math.abs(offSy) > 1e-6) item.scaleY = offSy;
      if (Math.abs(offShY) > 1e-6) item.shearY = offShY;
      if (Math.abs(mixRot - 1) > 1e-6) item.mixRotate = mixRot;
      if (Math.abs(mixX - 1) > 1e-6) item.mixX = mixX;
      if (Math.abs(mixY - mixX) > 1e-6) item.mixY = mixY;
      if (Math.abs(mixSx - 1) > 1e-6) item.mixScaleX = mixSx;
      if (Math.abs(mixSy - mixSx) > 1e-6) item.mixScaleY = mixSy;
      if (Math.abs(mixShY - 1) > 1e-6) item.mixShearY = mixShY;
      tf.push(item);
      tfNames.push(name);
    }

    const pathCons = [];
    const pathNames = [];
    const pathCount = r.varint(true);
    for (let i = 0; i < pathCount; i++) {
      const name = r.str() || "";
      const order = r.varint(true);
      const skin = r.bool();
      const nb = r.varint(true);
      const bs = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
      const target = slotNames[r.varint(true)];
      const posM = POS_MODES[r.varint(true)] || "percent";
      const spcM = SPC_MODES[r.varint(true)] || "length";
      const rotM = ROT_MODES[r.varint(true)] || "tangent";
      const offRot = roundF(r.f32()), pos = roundF(r.f32()), spc = roundF(r.f32());
      const mixRot = roundF(r.f32()), mixX = roundF(r.f32()), mixY = roundF(r.f32());
      const item = { name, order, bones: bs, target };
      if (skin) item.skin = true;
      if (posM !== "percent") item.positionMode = posM;
      if (spcM !== "length") item.spacingMode = spcM;
      if (rotM !== "tangent") item.rotateMode = rotM;
      if (Math.abs(offRot) > 1e-6) item.rotation = offRot;
      if (Math.abs(pos) > 1e-6) item.position = pos;
      if (Math.abs(spc) > 1e-6) item.spacing = spc;
      if (Math.abs(mixRot - 1) > 1e-6) item.mixRotate = mixRot;
      if (Math.abs(mixX - 1) > 1e-6) item.mixX = mixX;
      if (Math.abs(mixY - mixX) > 1e-6) item.mixY = mixY;
      pathCons.push(item);
      pathNames.push(name);
    }

    const read41Skin = (isDefault) => {
      let sk;
      let sc;
      if (isDefault) {
        sc = r.varint(true);
        if (sc === 0) return null;
        sk = { name: "default", attachments: {} };
      } else {
        const skName = r.strRef() || "";
        sk = { name: skName };
        const nb = r.varint(true);
        if (nb > 0) sk.bones = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
        const nik = r.varint(true);
        if (nik > 0) sk.ik = Array.from({ length: nik }, () => ikNames[r.varint(true)]);
        const ntf = r.varint(true);
        if (ntf > 0) sk.transform = Array.from({ length: ntf }, () => tfNames[r.varint(true)]);
        const npa = r.varint(true);
        if (npa > 0) sk.path = Array.from({ length: npa }, () => pathNames[r.varint(true)]);
        sc = r.varint(true);
        sk.attachments = {};
      }
      for (let i = 0; i < sc; i++) {
        const slName = slotNames[r.varint(true)];
        const ac = r.varint(true);
        const slMap = {};
        for (let j = 0; j < ac; j++) {
          const attKey = r.strRef() || "";
          const rawName = r.strRef();
          const attName = rawName || attKey;
          const atype = r.u8();
          let att = {};
          if (attName !== attKey) att.name = attName;
          if (atype === 0) {
            const path = r.strRef();
            const rot = roundF(r.f32()), x = roundF(r.f32()), y = roundF(r.f32());
            const scx = roundF(r.f32()), scy = roundF(r.f32()), w = roundF(r.f32()), h = roundF(r.f32());
            const col = r.rgbaHex();
            const seq = read41Sequence(r);
            if (path && path !== attName) att.path = path;
            if (Math.abs(x) > 1e-6) att.x = x;
            if (Math.abs(y) > 1e-6) att.y = y;
            if (Math.abs(rot) > 1e-6) att.rotation = rot;
            if (Math.abs(scx - 1) > 1e-6) att.scaleX = scx;
            if (Math.abs(scy - 1) > 1e-6) att.scaleY = scy;
            att.width = w;
            att.height = h;
            if (col !== "ffffffff") att.color = col;
            if (seq) att.sequence = seq;
          } else if (atype === 1) {
            const vc = r.varint(true);
            const verts = read41Vertices(r, vc);
            const col = noness ? r.rgbaHex() : null;
            att.type = "boundingbox";
            att.vertexCount = vc;
            att.vertices = verts;
            if (col && col !== "60f000ff") att.color = col;
          } else if (atype === 2) {
            const path = r.strRef();
            const col = r.rgbaHex();
            const vc = r.varint(true);
            const uvs = r.f32Array(vc * 2);
            const tris = read41ShortArray(r);
            const verts = read41Vertices(r, vc);
            const hull = r.varint(true);
            const seq = read41Sequence(r);
            const edges = noness ? read41ShortArray(r) : null;
            const w = noness ? roundF(r.f32()) : null;
            const h = noness ? roundF(r.f32()) : null;
            att.type = "mesh";
            if (path && path !== attName) att.path = path;
            if (col !== "ffffffff") att.color = col;
            att.uvs = uvs;
            att.triangles = tris;
            att.vertices = verts;
            att.hull = hull;
            if (seq) att.sequence = seq;
            if (edges && edges.length) att.edges = edges;
            if (w !== null) att.width = w;
            if (h !== null) att.height = h;
          } else if (atype === 3) {
            const path = r.strRef();
            const col = r.rgbaHex();
            const lskin = r.strRef();
            const parent = r.strRef();
            const timelines = r.bool();
            const seq = read41Sequence(r);
            const w = noness ? roundF(r.f32()) : null;
            const h = noness ? roundF(r.f32()) : null;
            att.type = "linkedmesh";
            if (path && path !== attName) att.path = path;
            if (col !== "ffffffff") att.color = col;
            if (lskin) att.skin = lskin;
            if (parent) att.parent = parent;
            if (!timelines) att.timelines = false;
            if (seq) att.sequence = seq;
            if (w !== null) att.width = w;
            if (h !== null) att.height = h;
          } else if (atype === 4) {
            const closed = r.bool();
            const constantSpeed = r.bool();
            const vc = r.varint(true);
            const verts = read41Vertices(r, vc);
            const lengths = r.f32Array(Math.floor(vc / 3));
            const col = noness ? r.rgbaHex() : null;
            att.type = "path";
            if (closed) att.closed = true;
            if (!constantSpeed) att.constantSpeed = false;
            att.vertexCount = vc;
            att.vertices = verts;
            att.lengths = lengths;
            if (col && col !== "ff7f00ff") att.color = col;
          } else if (atype === 5) {
            const rot = roundF(r.f32()), x = roundF(r.f32()), y = roundF(r.f32());
            const col = noness ? r.rgbaHex() : null;
            att.type = "point";
            if (Math.abs(rot) > 1e-6) att.rotation = rot;
            if (Math.abs(x) > 1e-6) att.x = x;
            if (Math.abs(y) > 1e-6) att.y = y;
            if (col && col !== "f1f100ff") att.color = col;
          } else if (atype === 6) {
            const endIdx = r.varint(true);
            const vc = r.varint(true);
            const verts = read41Vertices(r, vc);
            const col = noness ? r.rgbaHex() : null;
            att.type = "clipping";
            if (slotNames[endIdx]) att.end = slotNames[endIdx];
            att.vertexCount = vc;
            att.vertices = verts;
            if (col && col !== "ce3a3aff") att.color = col;
          }
          slMap[attKey] = att;
        }
        sk.attachments[slName] = slMap;
      }
      return sk;
    };

    const skins = [];
    const skinNames = [];
    const defSkin = read41Skin(true);
    if (defSkin) {
      skins.push(defSkin);
      skinNames.push("default");
    }
    const extraSkinCount = r.varint(true);
    for (let i = 0; i < extraSkinCount; i++) {
      const sk = read41Skin(false);
      if (sk) {
        skins.push(sk);
        skinNames.push(sk.name);
      }
    }

    const events = {};
    const evNames = [];
    const evDefs = [];
    const evCount = r.varint(true);
    for (let i = 0; i < evCount; i++) {
      const name = r.strRef() || "";
      const iv = r.varint(false);
      const fv = roundF(r.f32());
      const sv = r.str();
      const audio = r.str();
      const ev = {};
      if (iv) ev.int = iv;
      if (Math.abs(fv) > 1e-6) ev.float = fv;
      if (sv) ev.string = sv;
      let vol = 1, bal = 0;
      if (audio) {
        ev.audio = audio;
        vol = roundF(r.f32());
        bal = roundF(r.f32());
        if (Math.abs(vol - 1) > 1e-6) ev.volume = vol;
        if (Math.abs(bal) > 1e-6) ev.balance = bal;
      }
      events[name] = ev;
      evNames.push(name);
      evDefs.push({ int: iv, float: fv, string: sv || "", audio: Boolean(audio), volume: vol, balance: bal });
    }

    const animations = {};
    const animCount = r.varint(true);
    for (let ai = 0; ai < animCount; ai++) {
      const animName = r.str() || `anim_${ai}`;
      r.varint(true); // numTimelines
      const anim = {};

      // 1. Slot timelines
      const sTlCount = r.varint(true);
      if (sTlCount > 0) {
        anim.slots = {};
        for (let si = 0; si < sTlCount; si++) {
          const sname = slotNames[r.varint(true)];
          const tc = r.varint(true);
          const slMap = {};
          for (let ti = 0; ti < tc; ti++) {
            const tt = r.u8();
            const fc = r.varint(true);
            const frames = [];
            if (tt === 0) {
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32()), an = r.strRef();
                const fr = {};
                if (Math.abs(t) > 1e-6) fr.time = t;
                if (an !== null) fr.name = an;
                frames.push(fr);
              }
              slMap.attachment = frames;
            } else if (tt === 1) {
              r.varint(true);
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32()), col = r.rgbaHex();
                const fr = { color: col };
                if (Math.abs(t) > 1e-6) fr.time = t;
                if (fi > 0) apply41Curve(r, frames, fi - 1, 4);
                frames.push(fr);
              }
              slMap.rgba = frames;
            } else if (tt === 2) {
              r.varint(true);
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32());
                const col = [r.u8(), r.u8(), r.u8()].map(x => x.toString(16).padStart(2, "0")).join("");
                const fr = { color: col };
                if (Math.abs(t) > 1e-6) fr.time = t;
                if (fi > 0) apply41Curve(r, frames, fi - 1, 3);
                frames.push(fr);
              }
              slMap.rgb = frames;
            } else if (tt === 3) {
              r.varint(true);
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32()), light = r.rgbaHex();
                const dark = [r.u8(), r.u8(), r.u8()].map(x => x.toString(16).padStart(2, "0")).join("");
                const fr = { light, dark };
                if (Math.abs(t) > 1e-6) fr.time = t;
                if (fi > 0) apply41Curve(r, frames, fi - 1, 7);
                frames.push(fr);
              }
              slMap.rgba2 = frames;
            } else if (tt === 4) {
              r.varint(true);
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32());
                const light = [r.u8(), r.u8(), r.u8()].map(x => x.toString(16).padStart(2, "0")).join("");
                const dark = [r.u8(), r.u8(), r.u8()].map(x => x.toString(16).padStart(2, "0")).join("");
                const fr = { light, dark };
                if (Math.abs(t) > 1e-6) fr.time = t;
                if (fi > 0) apply41Curve(r, frames, fi - 1, 6);
                frames.push(fr);
              }
              slMap.rgb2 = frames;
            } else if (tt === 5) {
              r.varint(true);
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32()), a = roundF(r.u8() / 255);
                const fr = { value: a };
                if (Math.abs(t) > 1e-6) fr.time = t;
                if (fi > 0) apply41Curve(r, frames, fi - 1, 1);
                frames.push(fr);
              }
              slMap.alpha = frames;
            }
          }
          anim.slots[sname] = slMap;
        }
      }

      // 2. Bone timelines
      const bTlCount = r.varint(true);
      if (bTlCount > 0) {
        anim.bones = {};
        const boneSpecs = [
          ["rotate", 1, 0],
          ["translate", 2, 0],
          ["translatex", 1, 0],
          ["translatey", 1, 0],
          ["scale", 2, 1],
          ["scalex", 1, 1],
          ["scaley", 1, 1],
          ["shear", 2, 0],
          ["shearx", 1, 0],
          ["sheary", 1, 0],
        ];
        for (let bi = 0; bi < bTlCount; bi++) {
          const bname = boneNames[r.varint(true)];
          const tc = r.varint(true);
          const bMap = {};
          for (let ti = 0; ti < tc; ti++) {
            const tt = r.u8();
            const fc = r.varint(true);
            r.varint(true); // bezierCount
            const [pname, dims, defVal] = boneSpecs[tt] || ["rotate", 1, 0];
            const frames = [];
            for (let fi = 0; fi < fc; fi++) {
              const t = roundF(r.f32());
              const fr = {};
              if (Math.abs(t) > 1e-6) fr.time = t;
              if (dims === 2) {
                const vx = roundF(r.f32()), vy = roundF(r.f32());
                if (Math.abs(vx - defVal) > 1e-6) fr.x = vx;
                if (Math.abs(vy - defVal) > 1e-6) fr.y = vy;
              } else {
                const v = roundF(r.f32());
                if (Math.abs(v - defVal) > 1e-6) fr.value = v;
              }
              if (fi > 0) apply41Curve(r, frames, fi - 1, dims);
              frames.push(fr);
            }
            bMap[pname] = frames;
          }
          anim.bones[bname] = bMap;
        }
      }

      // 3. IK constraint timelines
      const ikTl = r.varint(true);
      if (ikTl > 0) {
        anim.ik = {};
        for (let i = 0; i < ikTl; i++) {
          const cname = ikNames[r.varint(true)] || `ik_${i}`;
          const fc = r.varint(true);
          r.varint(true); // bezierCount
          const frames = [];
          if (fc > 0) {
            let t = roundF(r.f32()), mix = roundF(r.f32()), soft = roundF(r.f32());
            for (let fi = 0; fi < fc; fi++) {
              const bendDir = r.s8(), compress = r.bool(), stretch = r.bool();
              const fr = {};
              if (Math.abs(t) > 1e-6) fr.time = t;
              if (Math.abs(mix - 1) > 1e-6) fr.mix = mix;
              if (Math.abs(soft) > 1e-6) fr.softness = soft;
              if (bendDir < 0) fr.bendPositive = false;
              if (compress) fr.compress = true;
              if (stretch) fr.stretch = true;
              frames.push(fr);
              if (fi + 1 < fc) {
                t = roundF(r.f32());
                mix = roundF(r.f32());
                soft = roundF(r.f32());
                apply41Curve(r, frames, fi, 2);
              }
            }
          }
          anim.ik[cname] = frames;
        }
      }

      // 4. Transform constraint timelines
      const tfTl = r.varint(true);
      if (tfTl > 0) {
        anim.transform = {};
        for (let i = 0; i < tfTl; i++) {
          const cname = tfNames[r.varint(true)] || `tf_${i}`;
          const fc = r.varint(true);
          r.varint(true); // bezierCount
          const frames = [];
          for (let fi = 0; fi < fc; fi++) {
            const t = roundF(r.f32());
            const mRot = roundF(r.f32()), mX = roundF(r.f32()), mY = roundF(r.f32());
            const mSx = roundF(r.f32()), mSy = roundF(r.f32()), mShY = roundF(r.f32());
            const fr = {};
            if (Math.abs(t) > 1e-6) fr.time = t;
            if (Math.abs(mRot - 1) > 1e-6) fr.mixRotate = mRot;
            if (Math.abs(mX - 1) > 1e-6) fr.mixX = mX;
            if (Math.abs(mY - mX) > 1e-6) fr.mixY = mY;
            if (Math.abs(mSx - 1) > 1e-6) fr.mixScaleX = mSx;
            if (Math.abs(mSy - mSx) > 1e-6) fr.mixScaleY = mSy;
            if (Math.abs(mShY - 1) > 1e-6) fr.mixShearY = mShY;
            if (fi > 0) apply41Curve(r, frames, fi - 1, 6);
            frames.push(fr);
          }
          anim.transform[cname] = frames;
        }
      }

      // 5. Path constraint timelines
      const pathTl = r.varint(true);
      if (pathTl > 0) {
        anim.path = {};
        for (let i = 0; i < pathTl; i++) {
          const cname = pathNames[r.varint(true)] || `path_${i}`;
          const tc = r.varint(true);
          const pMap = {};
          for (let ti = 0; ti < tc; ti++) {
            const tt = r.s8();
            const fc = r.varint(true);
            r.varint(true); // bezierCount
            const frames = [];
            if (tt === 0 || tt === 1) {
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32()), v = roundF(r.f32());
                const fr = {};
                if (Math.abs(t) > 1e-6) fr.time = t;
                if (Math.abs(v) > 1e-6) fr.value = v;
                if (fi > 0) apply41Curve(r, frames, fi - 1, 1);
                frames.push(fr);
              }
              pMap[tt === 0 ? "position" : "spacing"] = frames;
            } else if (tt === 2) {
              for (let fi = 0; fi < fc; fi++) {
                const t = roundF(r.f32());
                const mRot = roundF(r.f32()), mX = roundF(r.f32()), mY = roundF(r.f32());
                const fr = {};
                if (Math.abs(t) > 1e-6) fr.time = t;
                if (Math.abs(mRot - 1) > 1e-6) fr.mixRotate = mRot;
                if (Math.abs(mX - 1) > 1e-6) fr.mixX = mX;
                if (Math.abs(mY - mX) > 1e-6) fr.mixY = mY;
                if (fi > 0) apply41Curve(r, frames, fi - 1, 3);
                frames.push(fr);
              }
              pMap.mix = frames;
            }
          }
          anim.path[cname] = pMap;
        }
      }

      // 6. Attachment timelines (Deform & Sequence)
      const attTl = r.varint(true);
      if (attTl > 0) {
        anim.attachments = {};
        for (let i = 0; i < attTl; i++) {
          const skName = skinNames[r.varint(true)] || "default";
          const sc = r.varint(true);
          anim.attachments[skName] = anim.attachments[skName] || {};
          for (let j = 0; j < sc; j++) {
            const slName = slotNames[r.varint(true)];
            const tc = r.varint(true);
            anim.attachments[skName][slName] = anim.attachments[skName][slName] || {};
            for (let k = 0; k < tc; k++) {
              const attName = r.strRef() || "";
              const tt = r.u8();
              const fc = r.varint(true);
              anim.attachments[skName][slName][attName] = anim.attachments[skName][slName][attName] || {};
              if (tt === 0) {
                r.varint(true); // bezierCount
                const frames = [];
                if (fc > 0) {
                  let t = roundF(r.f32());
                  for (let fi = 0; fi < fc; fi++) {
                    const end = r.varint(true);
                    const fr = {};
                    if (Math.abs(t) > 1e-6) fr.time = t;
                    if (end > 0) {
                      const offset = r.varint(true);
                      const verts = r.f32Array(end);
                      if (offset) fr.offset = offset;
                      fr.vertices = verts;
                    }
                    frames.push(fr);
                    if (fi + 1 < fc) {
                      t = roundF(r.f32());
                      apply41Curve(r, frames, fi, 1);
                    }
                  }
                }
                anim.attachments[skName][slName][attName].deform = frames;
              } else if (tt === 1) {
                const frames = [];
                let lastDelay = 0;
                for (let fi = 0; fi < fc; fi++) {
                  const t = roundF(r.f32());
                  const mi = r.i32();
                  const delay = roundF(r.f32());
                  const mode = SEQ_MODES_41[mi & 0xf] || "hold";
                  const idx = mi >> 4;
                  const fr = {};
                  if (Math.abs(t) > 1e-6) fr.time = t;
                  if (mode !== "hold") fr.mode = mode;
                  if (idx !== 0) fr.index = idx;
                  if (Math.abs(delay - lastDelay) > 1e-6) {
                    fr.delay = delay;
                    lastDelay = delay;
                  }
                  frames.push(fr);
                }
                anim.attachments[skName][slName][attName].sequence = frames;
              }
            }
          }
        }
      }

      // 7. Draw order timeline
      const drawCnt = r.varint(true);
      if (drawCnt > 0) {
        anim.drawOrder = [];
        for (let di = 0; di < drawCnt; di++) {
          const t = roundF(r.f32());
          const oc = r.varint(true);
          const offsets = [];
          for (let oi = 0; oi < oc; oi++) {
            offsets.push({ slot: slotNames[r.varint(true)], offset: r.varint(true) | 0 });
          }
          const fr = {};
          if (Math.abs(t) > 1e-6) fr.time = t;
          if (offsets.length) fr.offsets = offsets;
          anim.drawOrder.push(fr);
        }
      }

      // 8. Event timeline
      const evTl = r.varint(true);
      if (evTl > 0) {
        anim.events = [];
        for (let ei = 0; ei < evTl; ei++) {
          const t = roundF(r.f32());
          const eIdx = r.varint(true);
          const def = evDefs[eIdx] || { int: 0, float: 0, string: "", audio: false, volume: 1, balance: 0 };
          const iv = r.varint(false);
          const fv = roundF(r.f32());
          const hasCustomStr = r.bool();
          const sv = hasCustomStr ? (r.str() ?? "") : null;
          let vol = def.volume, bal = def.balance;
          if (def.audio) {
            vol = roundF(r.f32());
            bal = roundF(r.f32());
          }
          const fr = { name: evNames[eIdx] };
          if (Math.abs(t) > 1e-6) fr.time = t;
          if (iv !== def.int) fr.int = iv;
          if (Math.abs(fv - def.float) > 1e-6) fr.float = fv;
          if (hasCustomStr) fr.string = sv;
          if (def.audio) {
            if (Math.abs(vol - def.volume) > 1e-6) fr.volume = vol;
            if (Math.abs(bal - def.balance) > 1e-6) fr.balance = bal;
          }
          anim.events.push(fr);
        }
      }

      animations[animName] = anim;
    }

    if (r.pos > bytes.length) {
      throw new Error(`Malformed Spine 4.1 .skel binary (read ${r.pos} bytes, file is ${bytes.length} bytes).`);
    }

    const doc = { skeleton, bones };
    if (slots.length) doc.slots = slots;
    if (ik.length) doc.ik = ik;
    if (tf.length) doc.transform = tf;
    if (pathCons.length) doc.path = pathCons;
    if (skins.length) doc.skins = skins;
    if (Object.keys(events).length) doc.events = events;
    if (Object.keys(animations).length) doc.animations = animations;
    return doc;
  }

  function read38SkelToJson(bytes) {
    const r = new BinReader(bytes);
    const hash = r.str() || "";
    const ver = r.str() || "3.8.75";
    const sx = roundF(r.f32()), sy = roundF(r.f32()), sw = roundF(r.f32()), sh = roundF(r.f32());
    const noness = r.bool();
    const skeleton = { hash, spine: ver, x: sx, y: sy, width: sw, height: sh };
    if (noness) {
      skeleton.fps = roundF(r.f32());
      skeleton.images = r.str() || "";
      skeleton.audio = r.str() || "";
    }
    const strCount = r.varint(true);
    r.strings = [];
    for (let i = 0; i < strCount; i++) r.strings.push(r.str() || "");

    const TMODES = ["normal", "onlyTranslation", "noRotationOrReflection", "noScale", "noScaleOrReflection"];
    const boneCount = r.varint(true);
    const boneNames = [];
    const bones = [];
    for (let i = 0; i < boneCount; i++) {
      const name = r.str() || "";
      const pIdx = i > 0 ? r.varint(true) : null;
      const rot = r.f32(), x = r.f32(), y = r.f32(), scx = r.f32(), scy = r.f32(), shx = r.f32(), shy = r.f32();
      const length = r.f32();
      const tm = r.varint(true);
      const skin = r.bool();
      const color = noness ? r.rgbaHex() : null;
      const b = { name };
      if (pIdx !== null && boneNames[pIdx]) b.parent = boneNames[pIdx];
      if (Math.abs(length) > 1e-6) b.length = roundF(length);
      if (Math.abs(rot) > 1e-6) b.rotation = roundF(rot);
      if (Math.abs(x) > 1e-6) b.x = roundF(x);
      if (Math.abs(y) > 1e-6) b.y = roundF(y);
      if (Math.abs(scx - 1) > 1e-6) b.scaleX = roundF(scx);
      if (Math.abs(scy - 1) > 1e-6) b.scaleY = roundF(scy);
      if (Math.abs(shx) > 1e-6) b.shearX = roundF(shx);
      if (Math.abs(shy) > 1e-6) b.shearY = roundF(shy);
      if (tm > 0 && TMODES[tm]) b.transform = TMODES[tm];
      if (skin) b.skin = true;
      if (color && color !== "9b9b9bff") b.color = color;
      boneNames.push(name);
      bones.push(b);
    }

    const slotCount = r.varint(true);
    const slotNames = [];
    const slots = [];
    for (let i = 0; i < slotCount; i++) {
      const name = r.str() || "";
      const bi = r.varint(true);
      const col = r.rgbaHex();
      const dark = r.rgbaHex();
      const att = r.strRef();
      const blend = r.varint(true);
      const sl = { name, bone: boneNames[bi] || "" };
      if (col !== "ffffffff") sl.color = col;
      if (dark !== "ffffffff") sl.dark = dark.slice(0, 6);
      if (att !== null) sl.attachment = att;
      if (blend > 0 && BLEND_NAMES[blend]) sl.blend = BLEND_NAMES[blend];
      slotNames.push(name);
      slots.push(sl);
    }

    const ik = [];
    const ikCount = r.varint(true);
    for (let i = 0; i < ikCount; i++) {
      const name = r.str() || "";
      const order = r.varint(true);
      const skin = r.bool();
      const nb = r.varint(true);
      const bs = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
      const target = boneNames[r.varint(true)];
      const mix = roundF(r.f32());
      const softness = roundF(r.f32());
      const bendDir = r.s8();
      const compress = r.bool();
      const stretch = r.bool();
      const uniform = r.bool();
      const obj = { name, order, bones: bs, target };
      if (skin) obj.skin = true;
      if (Math.abs(mix - 1) > 1e-6) obj.mix = mix;
      if (Math.abs(softness) > 1e-6) obj.softness = softness;
      if (bendDir < 0) obj.bendPositive = false;
      if (compress) obj.compress = true;
      if (stretch) obj.stretch = true;
      if (uniform) obj.uniform = true;
      ik.push(obj);
    }

    const tf = [];
    const tfCount = r.varint(true);
    for (let i = 0; i < tfCount; i++) {
      const name = r.str() || "";
      const order = r.varint(true);
      const skin = r.bool();
      const nb = r.varint(true);
      const bs = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
      const target = boneNames[r.varint(true)];
      const local = r.bool(), relative = r.bool();
      const rot = r.f32(), ox = r.f32(), oy = r.f32(), sx2 = r.f32(), sy2 = r.f32(), shy2 = r.f32();
      const rMix = r.f32(), tMix = r.f32(), sMix = r.f32(), shMix = r.f32();
      const obj = { name, order, bones: bs, target };
      if (skin) obj.skin = true;
      if (local) obj.local = true;
      if (relative) obj.relative = true;
      if (Math.abs(rot) > 1e-6) obj.rotation = roundF(rot);
      if (Math.abs(ox) > 1e-6) obj.x = roundF(ox);
      if (Math.abs(oy) > 1e-6) obj.y = roundF(oy);
      if (Math.abs(sx2) > 1e-6) obj.scaleX = roundF(sx2);
      if (Math.abs(sy2) > 1e-6) obj.scaleY = roundF(sy2);
      if (Math.abs(shy2) > 1e-6) obj.shearY = roundF(shy2);
      if (Math.abs(rMix - 1) > 1e-6) obj.rotateMix = roundF(rMix);
      if (Math.abs(tMix - 1) > 1e-6) obj.translateMix = roundF(tMix);
      if (Math.abs(sMix - 1) > 1e-6) obj.scaleMix = roundF(sMix);
      if (Math.abs(shMix - 1) > 1e-6) obj.shearMix = roundF(shMix);
      tf.push(obj);
    }

    const pathCons = [];
    const pcCount = r.varint(true);
    for (let i = 0; i < pcCount; i++) {
      const name = r.str() || "";
      const order = r.varint(true);
      const skin = r.bool();
      const nb = r.varint(true);
      const bs = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
      const target = slotNames[r.varint(true)];
      const pm = POS_MODES[r.varint(true)] || "percent";
      const sm = ["length", "fixed", "percent"][r.varint(true)] || "length";
      const rm = ROT_MODES[r.varint(true)] || "tangent";
      const rot = r.f32(), pos = r.f32(), spc = r.f32(), rMix = r.f32(), tMix = r.f32();
      pathCons.push({
        name, order, bones: bs, target,
        ...(skin ? { skin: true } : {}),
        positionMode: pm, spacingMode: sm, rotateMode: rm,
        rotation: roundF(rot), position: roundF(pos), spacing: roundF(spc),
        rotateMix: roundF(rMix), translateMix: roundF(tMix),
      });
    }

    const read38Vertices = vc => {
      if (!r.bool()) return r.f32Array(vc * 2);
      const out = [];
      for (let vi = 0; vi < vc; vi++) {
        const bc = r.varint(true);
        out.push(bc);
        for (let j = 0; j < bc; j++) {
          out.push(r.varint(true), roundF(r.f32()), roundF(r.f32()), roundF(r.f32()));
        }
      }
      return out;
    };

    const read38Skin = (skinObj, isDefault) => {
      if (!isDefault) {
        skinObj.name = r.strRef() || "";
        const nb = r.varint(true);
        if (nb > 0) skinObj.bones = Array.from({ length: nb }, () => boneNames[r.varint(true)]);
        const ikN = r.varint(true);
        const tfN = r.varint(true);
        const pcN = r.varint(true);
        const cs = [];
        for (let k = 0; k < ikN; k++) cs.push(ik[r.varint(true)]?.name || `ik_${k}`);
        for (let k = 0; k < tfN; k++) cs.push(tf[r.varint(true)]?.name || `tf_${k}`);
        for (let k = 0; k < pcN; k++) cs.push(pathCons[r.varint(true)]?.name || `path_${k}`);
        if (cs.length) skinObj.constraints = cs;
      }
      const sc = r.varint(true);
      if (isDefault && sc === 0) return false;
      const atts = {};
      for (let i = 0; i < sc; i++) {
        const slName = slotNames[r.varint(true)] || "";
        const ac = r.varint(true);
        const sMap = {};
        for (let j = 0; j < ac; j++) {
          const attKey = r.strRef() || "";
          const name = r.strRef() || attKey;
          const atype = r.u8();
          const att = {};
          if (name !== attKey) att.name = name;
          if (atype === 0) {
            const p = r.strRef(); if (p && p !== name) att.path = p;
            const rot = r.f32(), x = r.f32(), y = r.f32(), scx = r.f32(), scy = r.f32(), w = r.f32(), h = r.f32();
            const col = r.rgbaHex();
            if (Math.abs(x) > 1e-6) att.x = roundF(x);
            if (Math.abs(y) > 1e-6) att.y = roundF(y);
            if (Math.abs(scx - 1) > 1e-6) att.scaleX = roundF(scx);
            if (Math.abs(scy - 1) > 1e-6) att.scaleY = roundF(scy);
            if (Math.abs(rot) > 1e-6) att.rotation = roundF(rot);
            att.width = roundF(w);
            att.height = roundF(h);
            if (col !== "ffffffff") att.color = col;
          } else if (atype === 1) {
            att.type = "boundingbox";
            const vc = r.varint(true);
            att.vertexCount = vc;
            att.vertices = read38Vertices(vc);
            if (noness) r.rgbaHex();
          } else if (atype === 2) {
            att.type = "mesh";
            const p = r.strRef(); if (p && p !== name) att.path = p;
            const col = r.rgbaHex(); if (col !== "ffffffff") att.color = col;
            const vc = r.varint(true);
            att.uvs = r.f32Array(vc * 2);
            att.triangles = Array.from({ length: r.varint(true) }, () => r.i16());
            att.vertices = read38Vertices(vc);
            att.hull = r.varint(true);
            if (noness) {
              att.edges = Array.from({ length: r.varint(true) }, () => r.i16());
              att.width = roundF(r.f32());
              att.height = roundF(r.f32());
            }
          } else if (atype === 3) {
            att.type = "linkedmesh";
            const p = r.strRef(); if (p && p !== name) att.path = p;
            const col = r.rgbaHex(); if (col !== "ffffffff") att.color = col;
            att.skin = r.strRef();
            att.parent = r.strRef();
            att.deform = r.bool();
            if (noness) { r.f32(); r.f32(); }
          } else if (atype === 4) {
            att.type = "path";
            att.closed = r.bool();
            att.constantSpeed = r.bool();
            const vc = r.varint(true);
            att.vertexCount = vc;
            att.vertices = read38Vertices(vc);
            att.lengths = r.f32Array(Math.floor(vc / 3));
            if (noness) r.rgbaHex();
          } else if (atype === 5) {
            att.type = "point";
            att.rotation = roundF(r.f32());
            att.x = roundF(r.f32());
            att.y = roundF(r.f32());
            if (noness) r.rgbaHex();
          } else if (atype === 6) {
            att.type = "clipping";
            att.end = slotNames[r.varint(true)];
            const vc = r.varint(true);
            att.vertexCount = vc;
            att.vertices = read38Vertices(vc);
            if (noness) r.rgbaHex();
          }
          sMap[attKey] = att;
        }
        atts[slName] = sMap;
      }
      if (Object.keys(atts).length) skinObj.attachments = atts;
      return true;
    };

    const skins = [];
    const defSkin = { name: "default" };
    if (r.pos < r.b.length) {
      if (read38Skin(defSkin, true)) skins.push(defSkin);
      const extraSkins = r.varint(true);
      for (let i = 0; i < extraSkins; i++) {
        const sk = { name: "" };
        read38Skin(sk, false);
        skins.push(sk);
      }
    }

    const read38Curve = fr => {
      const ct = r.u8();
      if (ct === 1) fr.curve = "stepped";
      else if (ct === 2) {
        const c1 = roundF(r.f32()), c2 = roundF(r.f32()), c3 = roundF(r.f32()), c4 = roundF(r.f32());
        fr.curve = [c1, c2, c3, c4];
      }
    };

    const evNames = [];
    const evHasAudio = [];
    const events = {};
    if (r.pos < r.b.length) {
      const evc = r.varint(true);
      for (let i = 0; i < evc; i++) {
        const name = r.strRef() || "";
        evNames.push(name);
        const iv = r.varint(false), fv = r.f32(), sv = r.str(), au = r.str();
        const ev = {};
        if (iv) ev.int = iv;
        if (Math.abs(fv) > 1e-6) ev.float = roundF(fv);
        if (sv) ev.string = sv;
        evHasAudio.push(Boolean(au));
        if (au) { ev.audio = au; ev.volume = roundF(r.f32()); ev.balance = roundF(r.f32()); }
        events[name] = ev;
      }
    }

    const animations = {};
    if (r.pos < r.b.length) {
      const ac = r.varint(true);
      for (let ai = 0; ai < ac; ai++) {
        const aname = r.str() || "";
        const anim = {};
        const slc = r.varint(true);
        if (slc > 0) {
          anim.slots = {};
          for (let i = 0; i < slc; i++) {
            const sname = slotNames[r.varint(true)];
            const tc = r.varint(true);
            anim.slots[sname] = {};
            for (let j = 0; j < tc; j++) {
              const tt = r.u8(), fc = r.varint(true), frames = [];
              if (tt === 0) {
                for (let f = 0; f < fc; f++) frames.push({ time: roundF(r.f32()), name: r.strRef() });
                anim.slots[sname].attachment = frames;
              } else if (tt === 1) {
                for (let f = 0; f < fc; f++) {
                  const fr = { time: roundF(r.f32()), color: r.rgbaHex() };
                  if (f < fc - 1) read38Curve(fr);
                  frames.push(fr);
                }
                anim.slots[sname].color = frames;
              } else if (tt === 2) {
                for (let f = 0; f < fc; f++) {
                  const fr = { time: roundF(r.f32()), light: r.rgbaHex(), dark: r.rgbaHex().slice(2, 8) };
                  if (f < fc - 1) read38Curve(fr);
                  frames.push(fr);
                }
                anim.slots[sname].twoColor = frames;
              }
            }
          }
        }
        const bc = r.varint(true);
        if (bc > 0) {
          anim.bones = {};
          for (let i = 0; i < bc; i++) {
            const bname = boneNames[r.varint(true)];
            const tc = r.varint(true);
            anim.bones[bname] = {};
            for (let j = 0; j < tc; j++) {
              const tt = r.u8(), fc = r.varint(true), frames = [];
              if (tt === 0) {
                for (let f = 0; f < fc; f++) {
                  const fr = { time: roundF(r.f32()), angle: roundF(r.f32()) };
                  if (f < fc - 1) read38Curve(fr);
                  frames.push(fr);
                }
                anim.bones[bname].rotate = frames;
              } else {
                const pname = tt === 1 ? "translate" : tt === 2 ? "scale" : "shear";
                for (let f = 0; f < fc; f++) {
                  const fr = { time: roundF(r.f32()), x: roundF(r.f32()), y: roundF(r.f32()) };
                  if (f < fc - 1) read38Curve(fr);
                  frames.push(fr);
                }
                anim.bones[bname][pname] = frames;
              }
            }
          }
        }
        const ikc = r.varint(true);
        if (ikc > 0) {
          anim.ik = {};
          for (let i = 0; i < ikc; i++) {
            const cname = ik[r.varint(true)]?.name || `ik_${i}`;
            const fc = r.varint(true), frames = [];
            for (let f = 0; f < fc; f++) {
              const fr = {
                time: roundF(r.f32()),
                mix: roundF(r.f32()),
                softness: roundF(r.f32()),
                bendPositive: r.s8() >= 0,
                compress: r.bool(),
                stretch: r.bool(),
              };
              if (f < fc - 1) read38Curve(fr);
              frames.push(fr);
            }
            anim.ik[cname] = frames;
          }
        }
        const tfc = r.varint(true);
        for (let i = 0; i < tfc; i++) {
          r.varint(true);
          const fc = r.varint(true);
          for (let f = 0; f < fc; f++) { r.f32(); r.f32(); r.f32(); r.f32(); r.f32(); if (f < fc - 1) read38Curve({}); }
        }
        const pfc = r.varint(true);
        for (let i = 0; i < pfc; i++) {
          r.varint(true);
          const tc = r.varint(true);
          for (let j = 0; j < tc; j++) {
            const tt = r.u8(), fc = r.varint(true);
            for (let f = 0; f < fc; f++) {
              r.f32(); r.f32(); if (tt === 2) r.f32();
              if (f < fc - 1) read38Curve({});
            }
          }
        }
        const dfc = r.varint(true);
        if (dfc > 0) {
          anim.deform = {};
          for (let i = 0; i < dfc; i++) {
            const sk = skins[r.varint(true)]?.name || "default";
            const sc = r.varint(true);
            anim.deform[sk] = anim.deform[sk] || {};
            for (let j = 0; j < sc; j++) {
              const sl = slotNames[r.varint(true)];
              const ac2 = r.varint(true);
              anim.deform[sk][sl] = anim.deform[sk][sl] || {};
              for (let k = 0; k < ac2; k++) {
                const an = r.strRef() || "";
                const fc = r.varint(true), frames = [];
                for (let f = 0; f < fc; f++) {
                  const t = roundF(r.f32());
                  const end = r.varint(true);
                  const fr = { time: t };
                  if (end > 0) {
                    const offset = r.varint(true);
                    const verts = r.f32Array(end);
                    if (offset) fr.offset = offset;
                    fr.vertices = verts;
                  }
                  if (f < fc - 1) read38Curve(fr);
                  frames.push(fr);
                }
                anim.deform[sk][sl][an] = frames;
              }
            }
          }
        }
        const dc = r.varint(true);
        if (dc > 0) {
          anim.drawOrder = [];
          for (let i = 0; i < dc; i++) {
            const t = roundF(r.f32()), oc = r.varint(true), offsets = [];
            for (let o = 0; o < oc; o++) offsets.push({ slot: slotNames[r.varint(true)], offset: r.varint(true) | 0 });
            anim.drawOrder.push(offsets.length ? { time: t, offsets } : { time: t });
          }
        }
        const ec = r.varint(true);
        if (ec > 0) {
          anim.events = [];
          for (let i = 0; i < ec; i++) {
            const t = roundF(r.f32()), eIdx = r.varint(true), evn = evNames[eIdx];
            const iv = r.varint(false), fv = r.f32(), sv = r.bool() ? r.str() : null;
            const fr = { time: t, name: evn };
            if (iv) fr.int = iv;
            if (Math.abs(fv) > 1e-6) fr.float = roundF(fv);
            if (sv) fr.string = sv;
            if (evHasAudio[eIdx]) {
              const vol = roundF(r.f32()), bal = roundF(r.f32());
              if (Math.abs(vol - 1) > 1e-6) fr.volume = vol;
              if (Math.abs(bal) > 1e-6) fr.balance = bal;
            }
            anim.events.push(fr);
          }
        }
        animations[aname] = anim;
      }
    }

    const doc = { skeleton, bones };
    if (slots.length) doc.slots = slots;
    if (ik.length) doc.ik = ik;
    if (tf.length) doc.transform = tf;
    if (pathCons.length) doc.path = pathCons;
    if (skins.length) doc.skins = skins;
    if (Object.keys(events).length) doc.events = events;
    if (Object.keys(animations).length) doc.animations = animations;
    return doc;
  }

  // ── 4.3 <-> 3.8 JSON Normalization & Conversion ─────────────────────────────

  function detectJsonVersion(doc) {
    const sp = doc?.skeleton?.spine;
    if (typeof sp === "string") {
      const trimmed = sp.trim();
      if (trimmed === "4.1" || trimmed.startsWith("4.1.")) return { version: "4.1", raw: trimmed };
      if (trimmed.startsWith("4.")) return { version: "4.3", raw: trimmed };
      return { version: "3.8", raw: trimmed };
    }
    if (Array.isArray(doc?.constraints)) return { version: "4.3", raw: "4.3.26" };
    return { version: "3.8", raw: "3.8.75" };
  }

  function extract38CurveArrJs(fr) {
    if (!fr || fr.curve === undefined) return null;
    if (fr.curve === "stepped") return "stepped";
    if (Array.isArray(fr.curve) && fr.curve.length >= 4) return fr.curve;
    if (typeof fr.curve === "number" && Number.isFinite(fr.curve)) {
      return [
        fr.curve,
        Number.isFinite(fr.c2) ? fr.c2 : 0,
        Number.isFinite(fr.c3) ? fr.c3 : 1,
        Number.isFinite(fr.c4) ? fr.c4 : 1,
      ];
    }
    return null;
  }

  function convertCurve43To38(fr, t0 = 0, t1 = 1, v0 = null, v1 = null) {
    if (!fr || fr.curve === undefined) return {};
    if (fr.curve === "stepped") return { curve: "stepped" };
    if (Array.isArray(fr.curve) && fr.curve.length >= 4) {
      const dt = t1 - t0;
      if (Array.isArray(v0) && Array.isArray(v1) && Math.abs(dt) > 1e-6) {
        const dims = Math.min(Math.floor(fr.curve.length / 4), v0.length, v1.length);
        let nx1 = 0, ny1 = 0, nx2 = 0, ny2 = 0, active = 0;
        for (let d = 0; d < dims; d++) {
          const base = d * 4;
          const dv = v1[d] - v0[d];
          if (Math.abs(dv) > 1e-6) {
            nx1 += (Number(fr.curve[base]) - t0) / dt;
            ny1 += (Number(fr.curve[base + 1]) - v0[d]) / dv;
            nx2 += (Number(fr.curve[base + 2]) - t0) / dt;
            ny2 += (Number(fr.curve[base + 3]) - v0[d]) / dv;
            active += 1;
          }
        }
        if (active > 0) {
          return {
            curve: roundF(Math.max(0, Math.min(1, nx1 / active))),
            c2: roundF(ny1 / active),
            c3: roundF(Math.max(0, Math.min(1, nx2 / active))),
            c4: roundF(ny2 / active),
          };
        }
        return {
          curve: roundF(Math.max(0, Math.min(1, (Number(fr.curve[0]) - t0) / dt))),
          c2: 0,
          c3: roundF(Math.max(0, Math.min(1, (Number(fr.curve[2]) - t0) / dt))),
          c4: 1,
        };
      }
      return {
        curve: roundF(Number(fr.curve[0]) || 0),
        c2: roundF(Number(fr.curve[1]) || 0),
        c3: roundF(fr.curve[2] !== undefined ? Number(fr.curve[2]) : 1),
        c4: roundF(fr.curve[3] !== undefined ? Number(fr.curve[3]) : 1),
      };
    }
    return {};
  }

  function convertCurve38ToWorldJs(fr, t0, t1, v0, v1) {
    const c = extract38CurveArrJs(fr);
    if (!c) return undefined;
    if (c === "stepped") return "stepped";
    const dt = t1 - t0;
    const cx1 = t0 + dt * (Number(c[0]) || 0);
    const cy1Norm = Number(c[1]) || 0;
    const cx2 = t0 + dt * (c[2] !== undefined ? Number(c[2]) : 1);
    const cy2Norm = c[3] !== undefined ? Number(c[3]) : 1;
    const out = [];
    for (let d = 0; d < v0.length; d++) {
      const dv = v1[d] - v0[d];
      out.push(roundF(cx1), roundF(v0[d] + dv * cy1Norm), roundF(cx2), roundF(v0[d] + dv * cy2Norm));
    }
    return out;
  }

  const TR_PROP_NAMES_43 = ["rotate", "x", "y", "scaleX", "scaleY", "shearY"];
  const TR_MIX_NAMES_43 = ["mixRotate", "mixX", "mixY", "mixScaleX", "mixScaleY", "mixShearY"];

  function transformActiveMaskJs(con) {
    const props = con?.properties || {};
    return TR_PROP_NAMES_43.map(k => Object.prototype.hasOwnProperty.call(props, k));
  }

  function bezierCubicJs(p0, p1, p2, p3, s) {
    const u = 1 - s;
    return u * u * u * p0 + 3 * u * u * s * p1 + 3 * u * s * s * p2 + s * s * s * p3;
  }

  function bezierCubicDerivJs(p0, p1, p2, p3, s) {
    const u = 1 - s;
    return 3 * u * u * (p1 - p0) + 6 * u * s * (p2 - p1) + 3 * s * s * (p3 - p2);
  }

  function solveBezierSJs(t, t0, cx1, cx2, t1) {
    if (t <= t0) return 0;
    if (t >= t1) return 1;
    let lo = 0, hi = 1;
    for (let i = 0; i < 32; i++) {
      const mid = 0.5 * (lo + hi);
      if (bezierCubicJs(t0, cx1, cx2, t1, mid) < t) lo = mid;
      else hi = mid;
    }
    return 0.5 * (lo + hi);
  }

  function evalWorldBezier1DJs(time, t0, t1, v0, v1, cx1, cy1, cx2, cy2) {
    if (Math.abs(t1 - t0) < 1e-9) return v0;
    const s = solveBezierSJs(time, t0, cx1, cx2, t1);
    return bezierCubicJs(v0, cy1, cy2, v1, s);
  }

  function subdivideWorldBezier1DJs(t0, t1, v0, v1, cx1, cy1, cx2, cy2, ta, tb) {
    const sa = solveBezierSJs(ta, t0, cx1, cx2, t1);
    const sb = solveBezierSJs(tb, t0, cx1, cx2, t1);
    if (sb - sa < 1e-9) {
      const dt = tb - ta;
      const va = bezierCubicJs(v0, cy1, cy2, v1, sa);
      const vb = bezierCubicJs(v0, cy1, cy2, v1, sb);
      return [ta + dt / 3, va + (vb - va) / 3, tb - dt / 3, va + (2 * (vb - va)) / 3];
    }
    const ds = (sb - sa) / 3;
    const xa = bezierCubicJs(t0, cx1, cx2, t1, sa);
    const ya = bezierCubicJs(v0, cy1, cy2, v1, sa);
    const xb = bezierCubicJs(t0, cx1, cx2, t1, sb);
    const yb = bezierCubicJs(v0, cy1, cy2, v1, sb);
    const dtxA = bezierCubicDerivJs(t0, cx1, cx2, t1, sa);
    const dvyA = bezierCubicDerivJs(v0, cy1, cy2, v1, sa);
    const dtxB = bezierCubicDerivJs(t0, cx1, cx2, t1, sb);
    const dvyB = bezierCubicDerivJs(v0, cy1, cy2, v1, sb);
    return [xa + dtxA * ds, ya + dvyA * ds, xb - dtxB * ds, yb - dvyB * ds];
  }

  function mergeSplitAxisTrack43Js(xf, yf, defVal) {
    if (!Array.isArray(xf) && !Array.isArray(yf)) return null;
    const xArr = Array.isArray(xf) ? xf : [];
    const yArr = Array.isArray(yf) ? yf : [];
    const sample1D = (arr, t) => {
      if (!arr.length) return defVal;
      if (t <= (Number(arr[0].time) || 0) + 1e-6) return arr[0].value ?? defVal;
      for (let i = 0; i < arr.length - 1; i++) {
        const t0 = Number(arr[i].time) || 0;
        const t1 = Number(arr[i + 1].time) || 0;
        if (t <= t1 + 1e-6) {
          const v0 = arr[i].value ?? defVal;
          const v1 = arr[i + 1].value ?? defVal;
          const c = arr[i].curve;
          if (c === "stepped" || Math.abs(t1 - t0) < 1e-6) return v0;
          if (Array.isArray(c) && c.length >= 4) {
            return evalWorldBezier1DJs(t, t0, t1, v0, v1, c[0] ?? t0, c[1] ?? v0, c[2] ?? t1, c[3] ?? v1);
          }
          const u = Math.max(0, Math.min(1, (t - t0) / (t1 - t0)));
          return v0 + (v1 - v0) * u;
        }
      }
      return arr[arr.length - 1].value ?? defVal;
    };
    const segCurve = (arr, ta, tb) => {
      const dt = tb - ta;
      const va = sample1D(arr, ta);
      const vb = sample1D(arr, tb);
      const lin = [ta + dt / 3, va + (vb - va) / 3, tb - dt / 3, va + (2 * (vb - va)) / 3];
      if (arr.length < 2) return { kind: "inactive", pts: lin };
      const firstT = Number(arr[0].time) || 0;
      const lastT = Number(arr[arr.length - 1].time) || 0;
      if (tb <= firstT + 1e-6 || ta >= lastT - 1e-6) return { kind: "inactive", pts: lin };
      for (let i = 0; i < arr.length - 1; i++) {
        const t0 = Number(arr[i].time) || 0;
        const t1 = Number(arr[i + 1].time) || 0;
        if (ta >= t0 - 1e-5 && tb <= t1 + 1e-5) {
          const v0 = arr[i].value ?? defVal;
          const v1 = arr[i + 1].value ?? defVal;
          const c = arr[i].curve;
          if (c === "stepped") {
            if (tb >= t1 - 1e-5 && Math.abs(v1 - v0) > 1e-6) {
              return { kind: "stepped", pts: [tb - dt * 0.01, va, tb, va] };
            }
            return { kind: "inactive", pts: lin };
          }
          if (Array.isArray(c) && c.length >= 4) {
            const cx1 = c[0] ?? t0, cy1 = c[1] ?? v0, cx2 = c[2] ?? t1, cy2 = c[3] ?? v1;
            const pts = (Math.abs(ta - t0) < 1e-5 && Math.abs(tb - t1) < 1e-5)
              ? [cx1, cy1, cx2, cy2]
              : subdivideWorldBezier1DJs(t0, t1, v0, v1, cx1, cy1, cx2, cy2, ta, tb);
            return { kind: "bezier", pts };
          }
          return { kind: "linear", pts: lin };
        }
      }
      return { kind: "inactive", pts: lin };
    };
    const rawTimes = [...xArr, ...yArr].map(f => Number(f.time) || 0).sort((a, b) => a - b);
    const times = [];
    for (const t of rawTimes) {
      if (!times.length || Math.abs(t - times[times.length - 1]) > 1e-5) times.push(t);
    }
    return times.map((t, idx) => {
      const f = {};
      if (Math.abs(t) > 1e-6) f.time = roundF(t);
      const vx = sample1D(xArr, t);
      const vy = sample1D(yArr, t);
      if (Math.abs(vx - defVal) > 1e-6) f.x = roundF(vx);
      if (Math.abs(vy - defVal) > 1e-6) f.y = roundF(vy);
      if (idx + 1 < times.length) {
        const tb = times[idx + 1];
        const sx = segCurve(xArr, t, tb);
        const sy = segCurve(yArr, t, tb);
        if ((sx.kind === "stepped" && (sy.kind === "stepped" || sy.kind === "inactive"))
            || (sy.kind === "stepped" && (sx.kind === "stepped" || sx.kind === "inactive"))) {
          f.curve = "stepped";
        } else if (sx.kind === "bezier" || sy.kind === "bezier" || sx.kind === "stepped" || sy.kind === "stepped") {
          f.curve = [...sx.pts, ...sy.pts];
        }
      }
      return f;
    });
  }

  function convert43To38(v43) {
    const out = structuredClone(v43);
    if (!out.skeleton) out.skeleton = {};
    out.skeleton.spine = "3.8.75";
    delete out.skeleton.referenceScale;
    if (out.skeleton.images === null) delete out.skeleton.images;
    if (out.skeleton.audio === null) delete out.skeleton.audio;

    if (Array.isArray(out.bones)) {
      for (const b of out.bones) {
        if (b.inherit) {
          b.transform = b.inherit;
          delete b.inherit;
        }
        delete b.icon;
        delete b.visible;
      }
    }
    if (Array.isArray(out.slots)) {
      for (const s of out.slots) delete s.visible;
    }
    const trActiveMasks = new Map();
    const ikDefaults = new Map();
    let nextOrder = 0;
    if (Array.isArray(out.constraints)) {
      const ik = [], tf = [], path = [];
      for (const c of out.constraints) {
        if (c.type === "ik") {
          ikDefaults.set(c.name, {
            mix: c.mix ?? 1,
            softness: c.softness ?? 0,
            bendPositive: c.bendPositive !== false,
            compress: Boolean(c.compress),
            stretch: Boolean(c.stretch),
          });
          const m = { ...c };
          delete m.type; delete m.scaleY;
          m.order = nextOrder++;
          ik.push(m);
        } else if (c.type === "transform") {
          const active = transformActiveMaskJs(c);
          trActiveMasks.set(c.name, active);
          const m = { name: c.name, order: nextOrder++, bones: c.bones, target: c.source || c.target };
          if (c.skin) m.skin = true;
          if (c.localSource || c.localTarget || c.local) m.local = true;
          if (c.additive || c.relative) m.relative = true;
          if (c.rotation !== undefined) m.offsetRotation = c.rotation;
          if (c.x !== undefined) m.offsetX = c.x;
          if (c.y !== undefined) m.offsetY = c.y;
          if (c.scaleX !== undefined) m.offsetScaleX = c.scaleX;
          if (c.scaleY !== undefined) m.offsetScaleY = c.scaleY;
          if (c.shearY !== undefined) m.offsetShearY = c.shearY;
          const mRot = c.mixRotate ?? (active[0] ? 1 : 0);
          const mX = c.mixX ?? (active[1] ? 1 : 0);
          const mY = c.mixY ?? mX;
          const mSx = c.mixScaleX ?? (active[3] ? 1 : 0);
          const mSy = c.mixScaleY ?? mSx;
          const mSh = c.mixShearY ?? (active[5] ? 1 : 0);
          const trMix = (active[1] || active[2]) ? (mX + mY) * 0.5 : 0;
          const scMix = (active[3] || active[4]) ? (mSx + mSy) * 0.5 : 0;
          if (Math.abs(mRot - 1) > 1e-6) m.rotateMix = mRot;
          if (Math.abs(trMix - 1) > 1e-6) m.translateMix = trMix;
          if (Math.abs(scMix - 1) > 1e-6) m.scaleMix = scMix;
          if (Math.abs(mSh - 1) > 1e-6) m.shearMix = mSh;
          tf.push(m);
        } else if (c.type === "path") {
          const m = { ...c };
          delete m.type;
          if (m.slot && !m.target) { m.target = m.slot; delete m.slot; }
          if (m.spacingMode === "proportional") m.spacingMode = "percent";
          if (m.rotation !== undefined) { m.offsetRotation = m.rotation; delete m.rotation; }
          if (m.mixRotate !== undefined) { m.rotateMix = m.mixRotate; delete m.mixRotate; }
          if (m.mixX !== undefined) {
            const my = m.mixY ?? m.mixX;
            m.translateMix = (m.mixX + my) * 0.5;
            delete m.mixX;
          }
          delete m.mixY;
          m.order = nextOrder++;
          path.push(m);
        }
      }
      if (ik.length) out.ik = ik;
      if (tf.length) out.transform = tf;
      if (path.length) out.path = path;
      delete out.constraints;
    }
    if (Array.isArray(out.skins)) {
      const conKind = new Map();
      for (const c of out.ik || []) conKind.set(c.name, "ik");
      for (const c of out.transform || []) conKind.set(c.name, "transform");
      for (const c of out.path || []) conKind.set(c.name, "path");
      for (const sk of out.skins) {
        delete sk.color;
        if (Array.isArray(sk.constraints)) {
          const sik = [], stf = [], spa = [];
          for (const cn of sk.constraints) {
            const kind = conKind.get(cn);
            if (kind === "ik") sik.push(cn);
            else if (kind === "transform") stf.push(cn);
            else if (kind === "path") spa.push(cn);
          }
          delete sk.constraints;
          if (sik.length) sk.ik = sik;
          if (stf.length) sk.transform = stf;
          if (spa.length) sk.path = spa;
        }
        if (sk.attachments) {
          for (const slMap of Object.values(sk.attachments)) {
            for (const [ak, att] of Object.entries(slMap || {})) {
              if (!att || typeof att !== "object") continue;
              if (att.type === "linkedmesh") {
                if (att.source !== undefined) { att.parent = att.source; delete att.source; }
                if (att.timelines !== undefined) { att.deform = att.timelines; delete att.timelines; }
              }
              if (att.sequence && typeof att.sequence === "object") {
                const start = Number.isFinite(att.sequence.start) ? att.sequence.start : 1;
                const digits = Math.max(0, Number(att.sequence.digits || 0) | 0);
                const setupIdx = Number.isFinite(att.sequence.setupIndex) ? att.sequence.setupIndex : 0;
                const frameNum = start + setupIdx;
                const basePath = att.path || att.name || ak;
                const suffix = digits > 0 ? String(frameNum).padStart(digits, "0") : String(frameNum);
                att.path = `${basePath}${suffix}`;
              }
              delete att.sequence;
              if (att.type === "point") delete slMap[ak];
            }
          }
        }
      }
    }
    if (out.animations && typeof out.animations === "object") {
      for (const anim of Object.values(out.animations)) {
        delete anim.physics;
        if (anim.bones) {
          for (const bmap of Object.values(anim.bones)) {
            if (Array.isArray(bmap.rotate)) {
              const arr = bmap.rotate;
              bmap.rotate = arr.map((f, idx) => {
                const v0 = f.value ?? f.angle ?? 0;
                const nf = {};
                if (f.time) nf.time = f.time;
                if (Math.abs(v0) > 1e-6) nf.angle = v0;
                if (idx + 1 < arr.length) {
                  const n = arr[idx + 1];
                  Object.assign(nf, convertCurve43To38(f, f.time || 0, n.time || 0, [v0], [n.value ?? n.angle ?? 0]));
                }
                return nf;
              });
            }
            for (const [p, xk, yk, defV] of [
              ["translate", "translatex", "translatey", 0],
              ["scale", "scalex", "scaley", 1],
              ["shear", "shearx", "sheary", 0],
            ]) {
              if (!Array.isArray(bmap[p]) && (Array.isArray(bmap[xk]) || Array.isArray(bmap[yk]))) {
                const merged = mergeSplitAxisTrack43Js(bmap[xk], bmap[yk], defV);
                if (merged) bmap[p] = merged;
              }
              delete bmap[xk];
              delete bmap[yk];
              if (Array.isArray(bmap[p])) {
                const arr = bmap[p];
                bmap[p] = arr.map((f, idx) => {
                  const nf = { ...f };
                  delete nf.curve; delete nf.c2; delete nf.c3; delete nf.c4;
                  if (idx + 1 < arr.length) {
                    const n = arr[idx + 1];
                    Object.assign(
                      nf,
                      convertCurve43To38(
                        f,
                        f.time || 0,
                        n.time || 0,
                        [f.x ?? defV, f.y ?? defV],
                        [n.x ?? defV, n.y ?? defV],
                      ),
                    );
                  }
                  return nf;
                });
              }
            }
            delete bmap.inherit;
          }
        }
        if (anim.slots) {
          const slotRgbMap = new Map();
          for (const sl of out.slots || []) {
            if (sl?.name && typeof sl.color === "string" && sl.color.length >= 6) {
              slotRgbMap.set(sl.name, sl.color.replace(/^#/, "").slice(0, 6));
            }
          }
          for (const [sname, smap] of Object.entries(anim.slots)) {
            if (Array.isArray(smap.rgba) || Array.isArray(smap.rgb)) {
              const src = smap.rgba || smap.rgb;
              smap.color = src.map((f, idx) => {
                const nf = {};
                if (f.time) nf.time = f.time;
                nf.color = (f.color || "ffffffff").length === 6 ? `${f.color}ff` : (f.color || "ffffffff");
                if (idx + 1 < src.length) {
                  const n = src[idx + 1];
                  const c0 = parseRgbaFloats(nf.color), c1 = parseRgbaFloats(n.color);
                  Object.assign(nf, convertCurve43To38(f, f.time || 0, n.time || 0, c0, c1));
                }
                return nf;
              });
              delete smap.rgba; delete smap.rgb;
            }
            if (!Array.isArray(smap.color) && Array.isArray(smap.alpha) && smap.alpha.length) {
              const baseRgb = slotRgbMap.get(sname) || "ffffff";
              const src = smap.alpha;
              smap.color = src.map((f, idx) => {
                const nf = {};
                if (f.time) nf.time = f.time;
                const a0 = Math.max(0, Math.min(1, Number(f.value ?? f.alpha ?? 0)));
                const aHex = Math.round(a0 * 255).toString(16).padStart(2, "0");
                nf.color = `${baseRgb}${aHex}`;
                if (idx + 1 < src.length) {
                  const n = src[idx + 1];
                  const a1 = Math.max(0, Math.min(1, Number(n.value ?? n.alpha ?? 0)));
                  Object.assign(nf, convertCurve43To38(f, f.time || 0, n.time || 0, [a0], [a1]));
                }
                return nf;
              });
            }
            delete smap.alpha;
            if (Array.isArray(smap.rgba2) || Array.isArray(smap.rgb2)) {
              const src = smap.rgba2 || smap.rgb2;
              smap.twoColor = src.map((f, idx) => {
                const nf = {};
                if (f.time) nf.time = f.time;
                nf.light = (f.light || "ffffffff").length === 6 ? `${f.light}ff` : (f.light || "ffffffff");
                nf.dark = (f.dark || "000000").slice(0, 6);
                if (idx + 1 < src.length) {
                  const n = src[idx + 1];
                  Object.assign(nf, convertCurve43To38(f, f.time || 0, n.time || 0, [0], [1]));
                }
                return nf;
              });
              delete smap.rgba2; delete smap.rgb2;
            }
            delete smap.sequence;
          }
        }
        if (anim.ik) {
          for (const [cn, arr] of Object.entries(anim.ik)) {
            if (!Array.isArray(arr)) continue;
            const def = ikDefaults.get(cn) || {
              mix: 1,
              softness: 0,
              bendPositive: true,
              compress: false,
              stretch: false,
            };
            anim.ik[cn] = arr.map((f, idx) => {
              const nf = { ...f };
              if (nf.mix === undefined && Math.abs(def.mix - 1) > 1e-6) nf.mix = def.mix;
              if (nf.softness === undefined && Math.abs(def.softness) > 1e-6) nf.softness = def.softness;
              if (nf.bendPositive === undefined && !def.bendPositive) nf.bendPositive = false;
              if (nf.compress === undefined && def.compress) nf.compress = true;
              if (nf.stretch === undefined && def.stretch) nf.stretch = true;
              delete nf.curve;
              if (idx + 1 < arr.length) {
                const n = arr[idx + 1];
                const m0 = nf.mix ?? 1, s0 = nf.softness ?? 0;
                const m1 = n.mix ?? def.mix, s1 = n.softness ?? def.softness;
                Object.assign(
                  nf,
                  convertCurve43To38(f, f.time || 0, n.time || 0, [m0, s0], [m1, s1]),
                );
              }
              return nf;
            });
          }
        }
        if (anim.transform) {
          for (const [cn, arr] of Object.entries(anim.transform)) {
            if (!Array.isArray(arr)) continue;
            const active = trActiveMasks.get(cn) || [true, true, true, true, true, true];
            const readM = v => {
              const mx = v.mixX ?? (active[1] ? 1 : 0);
              const msx = v.mixScaleX ?? (active[3] ? 1 : 0);
              return [
                v.mixRotate ?? (active[0] ? 1 : 0),
                mx,
                v.mixY ?? (active[2] ? (active[1] ? mx : 1) : 0),
                msx,
                v.mixScaleY ?? (active[4] ? (active[3] ? msx : 1) : 0),
                v.mixShearY ?? (active[5] ? 1 : 0),
              ];
            };
            anim.transform[cn] = arr.map((f, idx) => {
              const m0 = readM(f);
              const nf = {};
              if (f.time) nf.time = f.time;
              const trM0 = (active[1] || active[2]) ? (m0[1] + m0[2]) * 0.5 : 0;
              const scM0 = (active[3] || active[4]) ? (m0[3] + m0[4]) * 0.5 : 0;
              if (Math.abs(m0[0] - 1) > 1e-6) nf.rotateMix = m0[0];
              if (Math.abs(trM0 - 1) > 1e-6) nf.translateMix = trM0;
              if (Math.abs(scM0 - 1) > 1e-6) nf.scaleMix = scM0;
              if (Math.abs(m0[5] - 1) > 1e-6) nf.shearMix = m0[5];
              if (idx + 1 < arr.length) {
                const n = arr[idx + 1];
                Object.assign(nf, convertCurve43To38(f, f.time || 0, n.time || 0, m0, readM(n)));
              }
              return nf;
            });
          }
        }
        if (anim.path) {
          const path38 = {};
          for (const [cn, pObj] of Object.entries(anim.path)) {
            if (!pObj || typeof pObj !== "object") continue;
            const pm = {};
            for (const prop of ["position", "spacing"]) {
              const arr = pObj[prop];
              if (!Array.isArray(arr) || !arr.length) continue;
              pm[prop] = arr.map((f, idx) => {
                const v0 = f.value ?? f[prop] ?? 0;
                const nf = {};
                if (f.time) nf.time = f.time;
                nf[prop] = v0;
                if (idx + 1 < arr.length) {
                  const n = arr[idx + 1];
                  const v1 = n.value ?? n[prop] ?? 0;
                  Object.assign(nf, convertCurve43To38(f, f.time || 0, n.time || 0, [v0], [v1]));
                }
                return nf;
              });
            }
            if (Array.isArray(pObj.mix) && pObj.mix.length) {
              const arr = pObj.mix;
              pm.mix = arr.map((f, idx) => {
                const r0 = f.mixRotate ?? f.rotateMix ?? 1;
                const x0 = f.mixX ?? f.translateMix ?? 1;
                const y0 = f.mixY ?? x0;
                const nf = {};
                if (f.time) nf.time = f.time;
                nf.rotateMix = r0;
                nf.translateMix = (x0 + y0) * 0.5;
                if (idx + 1 < arr.length) {
                  const n = arr[idx + 1];
                  const r1 = n.mixRotate ?? n.rotateMix ?? 1;
                  const x1 = n.mixX ?? n.translateMix ?? 1;
                  const y1 = n.mixY ?? x1;
                  Object.assign(nf, convertCurve43To38(f, f.time || 0, n.time || 0, [r0, x0, y0], [r1, x1, y1]));
                }
                return nf;
              });
            }
            if (Object.keys(pm).length) path38[cn] = pm;
          }
          if (Object.keys(path38).length) anim.path = path38;
          else delete anim.path;
        }
        if (anim.attachments) {
          const def38 = {};
          for (const [skName, slObj] of Object.entries(anim.attachments)) {
            const slOut = {};
            for (const [slName, atObj] of Object.entries(slObj || {})) {
              const atOut = {};
              for (const [attName, tlObj] of Object.entries(atObj || {})) {
                const arr = tlObj?.deform;
                if (!Array.isArray(arr)) continue;
                atOut[attName] = arr.map((f, idx) => {
                  const nf = { ...f };
                  delete nf.curve;
                  if (idx + 1 < arr.length) {
                    const n = arr[idx + 1];
                    Object.assign(nf, convertCurve43To38(f, f.time || 0, n.time || 0, [0], [1]));
                  }
                  return nf;
                });
              }
              if (Object.keys(atOut).length) slOut[slName] = atOut;
            }
            if (Object.keys(slOut).length) def38[skName] = slOut;
          }
          if (Object.keys(def38).length) anim.deform = def38;
          delete anim.attachments;
        }
      }
    }
    return out;
  }

  function convert38To43(v38, baseV43, targetVer = "4.3.26") {
    const out = structuredClone(v38);
    if (!out.skeleton) out.skeleton = {};
    out.skeleton.spine = targetVer;
    if (baseV43?.skeleton) {
      if (baseV43.skeleton.hash) out.skeleton.hash = baseV43.skeleton.hash;
      if (baseV43.skeleton.referenceScale !== undefined) out.skeleton.referenceScale = baseV43.skeleton.referenceScale;
      if (out.skeleton.images === undefined && baseV43.skeleton.images !== undefined) out.skeleton.images = baseV43.skeleton.images;
      if (out.skeleton.audio === undefined && baseV43.skeleton.audio !== undefined) out.skeleton.audio = baseV43.skeleton.audio;
    }
    if (out.skeleton.audio === undefined) out.skeleton.audio = null;

    const baseBones = new Map((baseV43?.bones || []).map(b => [b.name, b]));
    const baseSlots = new Map((baseV43?.slots || []).map(s => [s.name, s]));
    const baseCons = new Map((baseV43?.constraints || []).map(c => [c.name, c]));
    const defaultTrProps = () => ({
      rotate: { to: { rotate: { max: 100 } } },
      x: { to: { x: { max: 100 } } },
      y: { to: { y: { max: 100 } } },
      scaleX: { to: { scaleX: {} } },
      scaleY: { to: { scaleY: {} } },
      shearY: { to: { shearY: { max: 100 } } },
    });

    if (Array.isArray(out.bones)) {
      for (const b of out.bones) {
        if (b.transform) {
          b.inherit = b.transform;
          delete b.transform;
        }
        const bb = baseBones.get(b.name);
        if (bb) {
          if (b.icon === undefined && bb.icon !== undefined) b.icon = bb.icon;
          if (b.visible === undefined && bb.visible !== undefined) b.visible = bb.visible;
        }
      }
    }
    if (Array.isArray(out.slots)) {
      for (const s of out.slots) {
        const bs = baseSlots.get(s.name);
        if (bs && s.visible === undefined && bs.visible !== undefined) s.visible = bs.visible;
      }
    }

    let consOrd = [];
    const INF_ORD = Number.MAX_SAFE_INTEGER;
    for (const c of out.ik || []) {
      const ord = Number.isFinite(c.order) ? c.order : INF_ORD;
      const m = { ...c, type: "ik" };
      delete m.order;
      consOrd.push({ ord, val: m });
    }
    for (const c of out.transform || []) {
      const ord = Number.isFinite(c.order) ? c.order : INF_ORD;
      const bc = baseCons.get(c.name);
      const props = bc?.properties ? structuredClone(bc.properties) : defaultTrProps();
      const active = transformActiveMaskJs({ properties: props });
      const m = {
        name: c.name,
        type: "transform",
        bones: c.bones,
        source: c.target,
        properties: props,
      };
      if (c.skin) m.skin = true;
      for (const [k38, k43] of [
        ["offsetRotation", "rotation"], ["offsetX", "x"], ["offsetY", "y"],
        ["offsetScaleX", "scaleX"], ["offsetScaleY", "scaleY"], ["offsetShearY", "shearY"],
      ]) {
        if (c[k38] !== undefined) m[k43] = c[k38];
      }
      const rMix = c.rotateMix ?? 1, tMix = c.translateMix ?? 1, scMix = c.scaleMix ?? 1, shMix = c.shearMix ?? 1;
      if (active[0] && Math.abs(rMix - 1) > 1e-6) m.mixRotate = rMix;
      if (active[1] && Math.abs(tMix - 1) > 1e-6) m.mixX = tMix;
      if (active[2] && Math.abs(tMix - 1) > 1e-6 && !active[1]) m.mixY = tMix;
      if (active[3] && Math.abs(scMix - 1) > 1e-6) m.mixScaleX = scMix;
      if (active[4] && Math.abs(scMix - 1) > 1e-6 && !active[3]) m.mixScaleY = scMix;
      if (active[5] && Math.abs(shMix - 1) > 1e-6) m.mixShearY = shMix;
      if (c.relative || bc?.additive) m.additive = true;
      if (c.local) {
        if (bc?.localSource || bc?.localTarget) {
          if (bc.localSource) m.localSource = true;
          if (bc.localTarget) m.localTarget = true;
        } else {
          m.localSource = true; m.localTarget = true;
        }
      }
      if (bc?.clamp) m.clamp = true;
      consOrd.push({ ord, val: m });
    }
    for (const c of out.path || []) {
      const ord = Number.isFinite(c.order) ? c.order : INF_ORD;
      const m = { ...c, type: "path" };
      delete m.order;
      if (m.target !== undefined) { m.slot = m.target; delete m.target; }
      if (m.offsetRotation !== undefined) { m.rotation = m.offsetRotation; delete m.offsetRotation; }
      if (m.rotateMix !== undefined) { m.mixRotate = m.rotateMix; delete m.rotateMix; }
      if (m.translateMix !== undefined) { m.mixX = m.translateMix; m.mixY = m.translateMix; delete m.translateMix; }
      consOrd.push({ ord, val: m });
    }
    consOrd.sort((a, b) => a.ord - b.ord);
    let cons = consOrd.map(e => e.val);
    if (baseV43?.constraints) {
      for (const c of baseV43.constraints) {
        if (c.type === "physics") cons.push(structuredClone(c));
      }
      const ordered = [];
      const used = new Array(cons.length).fill(false);
      for (const bc of baseV43.constraints) {
        const idx = cons.findIndex((c, i) => !used[i] && c.type === bc.type && c.name === bc.name);
        if (idx >= 0) {
          used[idx] = true;
          ordered.push(cons[idx]);
        }
      }
      for (let i = 0; i < cons.length; i++) {
        if (!used[i]) ordered.push(cons[i]);
      }
      cons = ordered;
    }
    delete out.ik; delete out.transform; delete out.path;
    if (cons.length) out.constraints = cons;

    if (Array.isArray(out.skins)) {
      const baseSkins = new Map((baseV43?.skins || []).map(s => [s.name, s]));
      for (const sk of out.skins) {
        const bsk = baseSkins.get(sk.name);
        if (bsk?.color && sk.color === undefined) sk.color = bsk.color;
        const scons = [...(sk.ik || []), ...(sk.transform || []), ...(sk.path || [])];
        delete sk.ik; delete sk.transform; delete sk.path;
        if (scons.length) sk.constraints = scons;
        if (sk.attachments) {
          for (const slMap of Object.values(sk.attachments)) {
            for (const att of Object.values(slMap || {})) {
              if (att?.type === "linkedmesh") {
                if (att.parent !== undefined) { att.source = att.parent; delete att.parent; }
                if (att.deform !== undefined) { att.timelines = att.deform; delete att.deform; }
              }
            }
          }
        }
      }
    }

    if (out.animations) {
      for (const [aname, anim] of Object.entries(out.animations)) {
        const baseAnim = baseV43?.animations?.[aname];
        if (baseAnim?.physics && !anim.physics) anim.physics = structuredClone(baseAnim.physics);
        if (anim.bones) {
          for (const bmap of Object.values(anim.bones)) {
            if (Array.isArray(bmap.rotate)) {
              const arr = bmap.rotate;
              bmap.rotate = arr.map((f, idx) => {
                const v0 = f.angle ?? f.value ?? 0;
                const nf = {};
                if (f.time) nf.time = f.time;
                if (Math.abs(v0) > 1e-6) nf.value = v0;
                if (idx + 1 < arr.length) {
                  const n = arr[idx + 1];
                  const wc = convertCurve38ToWorldJs(f, f.time || 0, n.time || 0, [v0], [n.angle ?? n.value ?? 0]);
                  if (wc !== undefined) nf.curve = wc;
                }
                return nf;
              });
            }
            for (const p of ["translate", "scale", "shear"]) {
              if (Array.isArray(bmap[p])) {
                const defV = p === "scale" ? 1 : 0;
                const arr = bmap[p];
                bmap[p] = arr.map((f, idx) => {
                  const nf = { ...f };
                  delete nf.curve; delete nf.c2; delete nf.c3; delete nf.c4;
                  if (idx + 1 < arr.length) {
                    const n = arr[idx + 1];
                    const wc = convertCurve38ToWorldJs(
                      f,
                      f.time || 0,
                      n.time || 0,
                      [f.x ?? defV, f.y ?? defV],
                      [n.x ?? defV, n.y ?? defV],
                    );
                    if (wc !== undefined) nf.curve = wc;
                  }
                  return nf;
                });
              }
            }
          }
        }
        if (anim.slots) {
          for (const smap of Object.values(anim.slots)) {
            if (Array.isArray(smap.color)) {
              const arr = smap.color;
              smap.rgba = arr.map((f, idx) => {
                const nf = {};
                if (f.time) nf.time = f.time;
                nf.color = f.color;
                if (idx + 1 < arr.length) {
                  const n = arr[idx + 1];
                  const wc = convertCurve38ToWorldJs(f, f.time || 0, n.time || 0, parseRgbaFloats(f.color), parseRgbaFloats(n.color));
                  if (wc !== undefined) nf.curve = wc;
                }
                return nf;
              });
              delete smap.color;
            }
            if (Array.isArray(smap.twoColor)) {
              smap.rgba2 = smap.twoColor;
              delete smap.twoColor;
            }
          }
        }
        if (anim.ik) {
          for (const [cn, arr] of Object.entries(anim.ik)) {
            if (!Array.isArray(arr)) continue;
            anim.ik[cn] = arr.map((f, idx) => {
              const nf = { ...f };
              delete nf.curve; delete nf.c2; delete nf.c3; delete nf.c4;
              if (idx + 1 < arr.length) {
                const n = arr[idx + 1];
                const wc = convertCurve38ToWorldJs(f, f.time || 0, n.time || 0, [f.mix ?? 1, f.softness ?? 0], [n.mix ?? 1, n.softness ?? 0]);
                if (wc !== undefined) nf.curve = wc;
              }
              return nf;
            });
          }
        }
        if (anim.transform) {
          for (const [cn, arr] of Object.entries(anim.transform)) {
            if (!Array.isArray(arr)) continue;
            const bc = baseCons.get(cn);
            const active = bc ? transformActiveMaskJs(bc) : [true, true, true, true, true, true];
            const read38 = val => {
              const rm = val.rotateMix ?? 1, tm = val.translateMix ?? 1, sm = val.scaleMix ?? 1, shm = val.shearMix ?? 1;
              return [
                active[0] ? rm : 0,
                active[1] ? tm : 0,
                active[2] ? tm : 0,
                active[3] ? sm : 0,
                active[4] ? sm : 0,
                active[5] ? shm : 0,
              ];
            };
            anim.transform[cn] = arr.map((f, idx) => {
              const m0 = read38(f);
              const nf = {};
              if (f.time) nf.time = f.time;
              TR_MIX_NAMES_43.forEach((mk, mi) => {
                if (active[mi] && Math.abs(m0[mi] - 1) > 1e-6) nf[mk] = m0[mi];
              });
              if (idx + 1 < arr.length) {
                const wc = convertCurve38ToWorldJs(f, f.time || 0, arr[idx + 1].time || 0, m0, read38(arr[idx + 1]));
                if (wc !== undefined) nf.curve = wc;
              }
              return nf;
            });
          }
        }
        if (anim.path) {
          for (const [cn, pObj] of Object.entries(anim.path)) {
            if (!pObj || typeof pObj !== "object") continue;
            for (const prop of ["position", "spacing"]) {
              const arr = pObj[prop];
              if (!Array.isArray(arr)) continue;
              pObj[prop] = arr.map((f, idx) => {
                const v0 = f.value ?? f[prop] ?? 0;
                const nf = {};
                if (f.time) nf.time = f.time;
                if (Math.abs(v0) > 1e-6) nf.value = v0;
                if (idx + 1 < arr.length) {
                  const n = arr[idx + 1];
                  const wc = convertCurve38ToWorldJs(f, f.time || 0, n.time || 0, [v0], [n.value ?? n[prop] ?? 0]);
                  if (wc !== undefined) nf.curve = wc;
                }
                return nf;
              });
            }
            if (Array.isArray(pObj.mix)) {
              const arr = pObj.mix;
              pObj.mix = arr.map((f, idx) => {
                const r0 = f.mixRotate ?? f.rotateMix ?? 1;
                const x0 = f.mixX ?? f.translateMix ?? 1;
                const y0 = f.mixY ?? x0;
                const nf = {};
                if (f.time) nf.time = f.time;
                if (Math.abs(r0 - 1) > 1e-6) nf.mixRotate = r0;
                if (Math.abs(x0 - 1) > 1e-6) nf.mixX = x0;
                if (Math.abs(y0 - x0) > 1e-6) nf.mixY = y0;
                if (idx + 1 < arr.length) {
                  const n = arr[idx + 1];
                  const r1 = n.mixRotate ?? n.rotateMix ?? 1;
                  const x1 = n.mixX ?? n.translateMix ?? 1;
                  const y1 = n.mixY ?? x1;
                  const wc = convertCurve38ToWorldJs(f, f.time || 0, n.time || 0, [r0, x0, y0], [r1, x1, y1]);
                  if (wc !== undefined) nf.curve = wc;
                }
                return nf;
              });
            }
          }
        }
        if (anim.deform) {
          const att43 = {};
          for (const [skName, slObj] of Object.entries(anim.deform)) {
            const slOut = {};
            for (const [slName, atObj] of Object.entries(slObj || {})) {
              const atOut = {};
              for (const [attName, arr] of Object.entries(atObj || {})) {
                if (!Array.isArray(arr)) continue;
                atOut[attName] = {
                  deform: arr.map((f, idx) => {
                    const nf = { ...f };
                    delete nf.curve; delete nf.c2; delete nf.c3; delete nf.c4;
                    if (idx + 1 < arr.length) {
                      const wc = convertCurve38ToWorldJs(f, f.time || 0, arr[idx + 1].time || 0, [0], [1]);
                      if (wc !== undefined) nf.curve = wc;
                    }
                    return nf;
                  }),
                };
              }
              if (Object.keys(atOut).length) slOut[slName] = atOut;
            }
            if (Object.keys(slOut).length) att43[skName] = slOut;
          }
          if (Object.keys(att43).length) anim.attachments = att43;
          delete anim.deform;
        }
      }
    }
    return out;
  }

  // ── 4.1 <-> 4.3 <-> 3.8 Cross-Version Converters (matches src/codec_v41.rs) ─

  function convert41To43(v41, targetVer = "4.3.26") {
    const out = {};
    const skel = structuredClone(v41?.skeleton || {});
    skel.spine = targetVer;
    if (skel.audio === undefined) skel.audio = null;
    out.skeleton = skel;

    if (Array.isArray(v41?.bones)) {
      out.bones = v41.bones.map(b => {
        const obj = structuredClone(b);
        if (obj.transform !== undefined) {
          obj.inherit = obj.transform;
          delete obj.transform;
        }
        return obj;
      });
    }

    if (Array.isArray(v41?.slots)) {
      out.slots = v41.slots.map(s => {
        const obj = structuredClone(s);
        if (typeof obj.dark === "string" && obj.dark.length > 6) obj.dark = obj.dark.slice(0, 6);
        return obj;
      });
    }

    const defaultTrProps = () => ({
      rotate: { to: { rotate: { max: 100 } } },
      x: { to: { x: { max: 100 } } },
      y: { to: { y: { max: 100 } } },
      scaleX: { to: { scaleX: {} } },
      scaleY: { to: { scaleY: {} } },
      shearY: { to: { shearY: { max: 100 } } },
    });

    const consOrd = [];
    let seqIdx = 0;
    for (const item of v41?.ik || []) {
      const obj = structuredClone(item);
      const ord = Number.isFinite(obj.order) ? obj.order : seqIdx;
      delete obj.order;
      obj.type = "ik";
      consOrd.push({ ord, seq: seqIdx++, val: obj });
    }
    for (const item of v41?.transform || []) {
      const ord = Number.isFinite(item.order) ? item.order : seqIdx;
      const m = {
        type: "transform",
        name: item.name,
        source: item.target || item.source,
        bones: structuredClone(item.bones || []),
        properties: defaultTrProps(),
      };
      if (item.skin) m.skin = true;
      for (const k of ["rotation", "x", "y", "scaleX", "scaleY", "shearY", "mixRotate", "mixX", "mixY", "mixScaleX", "mixScaleY", "mixShearY"]) {
        if (item[k] !== undefined) m[k] = item[k];
      }
      if (item.relative) m.additive = true;
      if (item.local) { m.localSource = true; m.localTarget = true; }
      consOrd.push({ ord, seq: seqIdx++, val: m });
    }
    for (const item of v41?.path || []) {
      const obj = structuredClone(item);
      const ord = Number.isFinite(obj.order) ? obj.order : seqIdx;
      delete obj.order;
      obj.type = "path";
      if (obj.target !== undefined) { obj.slot = obj.target; delete obj.target; }
      consOrd.push({ ord, seq: seqIdx++, val: obj });
    }
    if (consOrd.length) {
      consOrd.sort((a, b) => a.ord - b.ord || a.seq - b.seq);
      out.constraints = consOrd.map(e => e.val);
    }

    if (Array.isArray(v41?.skins)) {
      out.skins = v41.skins.map(sk => {
        const m = { name: sk.name };
        if (Array.isArray(sk.bones) && sk.bones.length) m.bones = [...sk.bones];
        const scons = [...(sk.ik || []), ...(sk.transform || []), ...(sk.path || [])];
        if (scons.length) m.constraints = scons;
        if (sk.attachments) {
          const atts = structuredClone(sk.attachments);
          for (const slMap of Object.values(atts)) {
            for (const att of Object.values(slMap || {})) {
              if (att?.type === "linkedmesh" && att.parent !== undefined && att.source === undefined) {
                att.source = att.parent;
                delete att.parent;
              }
            }
          }
          m.attachments = atts;
        }
        return m;
      });
    }

    if (v41?.events) out.events = structuredClone(v41.events);
    if (v41?.animations) out.animations = structuredClone(v41.animations);
    return out;
  }

  function convert43To41(v43, targetVer = "4.1.24") {
    const out = {};
    const skel = {};
    if (v43?.skeleton) {
      if (v43.skeleton.hash != null) skel.hash = v43.skeleton.hash;
      skel.spine = targetVer;
      for (const k of ["x", "y", "width", "height", "fps", "images", "audio"]) {
        if (v43.skeleton[k] != null) skel[k] = v43.skeleton[k];
      }
    } else {
      skel.spine = targetVer;
    }
    out.skeleton = skel;

    if (Array.isArray(v43?.bones)) {
      out.bones = v43.bones.map(b => {
        const obj = structuredClone(b);
        if (obj.inherit !== undefined) {
          obj.transform = obj.inherit;
          delete obj.inherit;
        }
        delete obj.icon;
        delete obj.visible;
        return obj;
      });
    }

    if (Array.isArray(v43?.slots)) {
      out.slots = v43.slots.map(sl => {
        const obj = structuredClone(sl);
        delete obj.visible;
        if (typeof obj.dark === "string" && obj.dark.length > 6) obj.dark = obj.dark.slice(0, 6);
        return obj;
      });
    }

    const conKindMap = new Map();
    const ikOut = [], trOut = [], pathOut = [];
    let nextOrder = 0;
    for (const c of v43?.constraints || []) {
      const cname = c.name || "";
      if (c.type === "ik") {
        conKindMap.set(cname, "ik");
        const m = structuredClone(c);
        delete m.type; delete m.scaleY;
        m.order = nextOrder++;
        ikOut.push(m);
      } else if (c.type === "transform") {
        conKindMap.set(cname, "transform");
        const active = transformActiveMaskJs(c);
        const m = { name: cname, order: nextOrder++ };
        if (c.bones) m.bones = structuredClone(c.bones);
        if (c.source || c.target) m.target = c.source || c.target;
        if (c.skin) m.skin = true;
        for (const k of ["rotation", "x", "y", "scaleX", "scaleY", "shearY"]) {
          if (c[k] !== undefined) m[k] = c[k];
        }
        const mRot = c.mixRotate ?? (active[0] ? 1 : 0);
        const mX = c.mixX ?? (active[1] ? 1 : 0);
        const mY = c.mixY ?? (active[2] ? (active[1] ? mX : 1) : 0);
        const mSx = c.mixScaleX ?? (active[3] ? 1 : 0);
        const mSy = c.mixScaleY ?? (active[4] ? (active[3] ? mSx : 1) : 0);
        const mSh = c.mixShearY ?? (active[5] ? 1 : 0);
        m.mixRotate = mRot;
        m.mixX = mX;
        m.mixY = mY;
        m.mixScaleX = mSx;
        m.mixScaleY = mSy;
        m.mixShearY = mSh;
        if (c.additive || c.relative) m.relative = true;
        if (c.localSource || c.localTarget || c.local) m.local = true;
        trOut.push(m);
      } else if (c.type === "path") {
        conKindMap.set(cname, "path");
        const m = structuredClone(c);
        delete m.type;
        if (m.slot !== undefined) { m.target = m.slot; delete m.slot; }
        m.order = nextOrder++;
        pathOut.push(m);
      }
    }
    if (ikOut.length) out.ik = ikOut;
    if (trOut.length) out.transform = trOut;
    if (pathOut.length) out.path = pathOut;

    if (Array.isArray(v43?.skins)) {
      out.skins = v43.skins.map(sk => {
        const m = { name: sk.name };
        if (Array.isArray(sk.bones) && sk.bones.length) m.bones = [...sk.bones];
        if (Array.isArray(sk.constraints)) {
          const sik = [], stf = [], spa = [];
          for (const cn of sk.constraints) {
            const k = conKindMap.get(cn);
            if (k === "ik") sik.push(cn);
            else if (k === "transform") stf.push(cn);
            else if (k === "path") spa.push(cn);
          }
          if (sik.length) m.ik = sik;
          if (stf.length) m.transform = stf;
          if (spa.length) m.path = spa;
        }
        if (sk.attachments) {
          const atts = structuredClone(sk.attachments);
          for (const slMap of Object.values(atts)) {
            for (const att of Object.values(slMap || {})) {
              if (!att || typeof att !== "object") continue;
              delete att.visible;
              if (att.type === "linkedmesh" && att.source !== undefined) {
                att.parent = att.source;
                delete att.source;
              }
            }
          }
          m.attachments = atts;
        }
        return m;
      });
    }

    if (v43?.events) out.events = structuredClone(v43.events);

    if (v43?.animations && typeof v43.animations === "object") {
      const cleanAnims = {};
      const validSlotTls = new Set(["attachment", "rgba", "rgb", "rgba2", "rgb2", "alpha"]);
      const validBoneTls = new Set(["rotate", "translate", "translatex", "translatey", "scale", "scalex", "scaley", "shear", "shearx", "sheary"]);
      for (const [aname, anim] of Object.entries(v43.animations)) {
        const outA = {};
        if (anim?.slots) {
          const cs = {};
          for (const [sn, sv] of Object.entries(anim.slots)) {
            const sm = {};
            for (const [tk, tv] of Object.entries(sv || {})) {
              if (validSlotTls.has(tk)) sm[tk] = structuredClone(tv);
            }
            if (Object.keys(sm).length) cs[sn] = sm;
          }
          if (Object.keys(cs).length) outA.slots = cs;
        }
        if (anim?.bones) {
          const cb = {};
          for (const [bn, bv] of Object.entries(anim.bones)) {
            const bm = {};
            for (const [tk, tv] of Object.entries(bv || {})) {
              if (validBoneTls.has(tk)) bm[tk] = structuredClone(tv);
            }
            if (Object.keys(bm).length) cb[bn] = bm;
          }
          if (Object.keys(cb).length) outA.bones = cb;
        }
        if (anim?.ik) {
          const ci = {};
          for (const [k, v] of Object.entries(anim.ik)) if (conKindMap.get(k) === "ik") ci[k] = structuredClone(v);
          if (Object.keys(ci).length) outA.ik = ci;
        }
        if (anim?.transform) {
          const ct = {};
          for (const [k, v] of Object.entries(anim.transform)) if (conKindMap.get(k) === "transform") ct[k] = structuredClone(v);
          if (Object.keys(ct).length) outA.transform = ct;
        }
        if (anim?.path) {
          const cp = {};
          for (const [k, v] of Object.entries(anim.path)) if (conKindMap.get(k) === "path") cp[k] = structuredClone(v);
          if (Object.keys(cp).length) outA.path = cp;
        }
        if (anim?.attachments) outA.attachments = structuredClone(anim.attachments);
        if (anim?.drawOrder) outA.drawOrder = structuredClone(anim.drawOrder);
        if (anim?.events) outA.events = structuredClone(anim.events);
        cleanAnims[aname] = outA;
      }
      out.animations = cleanAnims;
    }
    return out;
  }

  function convert41To38(v41) {
    return convert43To38(convert41To43(v41, "4.3.26"));
  }

  function convert38To41(v38, targetVer = "4.1.24") {
    return convert43To41(convert38To43(v38, null, "4.3.26"), targetVer);
  }

  // Write Spine 4.3 binary .skel from parsed JSON document
  function encode43SkelFromJson(doc, noness = true) {
    const TR_PROP_NAMES = ["rotate", "x", "y", "scaleX", "scaleY", "shearY"];
    const TR_OFF_NAMES = ["rotation", "x", "y", "scaleX", "scaleY", "shearY"];
    const TR_MIX_NAMES = ["mixRotate", "mixX", "mixY", "mixScaleX", "mixScaleY", "mixShearY"];
    const PHYS_NAMES = ["x", "y", "rotate", "scaleX", "shearX", "limit"];
    const PHYS_GKEYS = ["inertiaGlobal", "strengthGlobal", "dampingGlobal", "massGlobal", "windGlobal", "gravityGlobal", "mixGlobal"];
    const PHYS_TL_NAMES = ["inertia", "strength", "damping", "mass", "wind", "gravity", "mix", "reset"];

    const hdr = new BinWriter();
    const skel = doc.skeleton || {};
    hdr.raw(b64ToBytes8(skel.hash));
    hdr.str(skel.spine || "4.3.26");
    hdr.f32(skel.x || 0);
    hdr.f32(skel.y || 0);
    hdr.f32(skel.width || 0);
    hdr.f32(skel.height || 0);
    hdr.f32(skel.referenceScale ?? 100);
    hdr.bool(Boolean(noness));
    if (noness) {
      hdr.f32(skel.fps ?? 30);
      hdr.str(skel.images ?? null);
      hdr.str(skel.audio ?? null);
    }

    const body = new BinWriter();
    const bones = doc.bones || [];
    const boneIdx = new Map(bones.map((b, i) => [b.name, i]));
    body.varint(bones.length, true);
    for (let i = 0; i < bones.length; i++) {
      const b = bones[i];
      body.str(b.name);
      if (i > 0) body.varint(boneIdx.get(b.parent) ?? 0, true);
      body.f32(b.rotation || 0);
      body.f32(b.x || 0);
      body.f32(b.y || 0);
      body.f32(b.scaleX ?? 1);
      body.f32(b.scaleY ?? 1);
      body.f32(b.shearX || 0);
      body.f32(b.shearY || 0);
      const inh = INHERIT_NAMES.indexOf(b.inherit || b.transform || "normal");
      body.u8(inh >= 0 ? inh : 0);
      body.f32(b.length || 0);
      body.bool(Boolean(b.skin));
      if (noness) {
        body.rgba(b.color, "9b9b9bff");
        body.str(b.icon ?? null);
        body.f32(1); body.f32(0);
        body.bool(b.visible !== false);
      }
    }

    const slots = doc.slots || [];
    const slotIdx = new Map(slots.map((s, i) => [s.name, i]));
    body.varint(slots.length, true);
    for (const sl of slots) {
      body.str(sl.name);
      body.varint(boneIdx.get(sl.bone) ?? 0, true);
      body.rgba(sl.color, "ffffffff");
      body.rgba(sl.dark, "ffffffff");
      body.strRef(sl.attachment ?? null);
      const bi = BLEND_NAMES.indexOf(sl.blend || "normal");
      body.varint(bi >= 0 ? bi : 0, true);
      if (noness) body.bool(sl.visible !== false);
    }

    const cons = doc.constraints || [];
    const conIdx = new Map(cons.map((c, i) => [c.name, i]));
    body.varint(cons.length, true);
    for (const c of cons) {
      body.str(c.name);
      const ctype = ["ik", "path", "transform", "physics"].indexOf(c.type || "ik");
      body.u8(ctype >= 0 ? ctype : 0);
      if (ctype === 0) {
        const bs = c.bones || [];
        body.varint(bs.length, true);
        for (const b of bs) body.varint(boneIdx.get(b) ?? 0, true);
        body.varint(boneIdx.get(c.target) ?? 0, true);
        const mix = c.mix ?? 1, soft = c.softness ?? 0;
        let fl = (c.skin ? 0x01 : 0) | (c.uniform ? 0x02 : 0) |
          (c.bendPositive === false ? 0x04 : 0) | (c.compress ? 0x08 : 0) | (c.stretch ? 0x10 : 0);
        let customMix = false;
        if (Math.abs(mix - 1) < 1e-6) fl |= 0x20;
        else if (Math.abs(mix) < 1e-6) fl |= 0x40;
        else customMix = true;
        if (Math.abs(soft) > 1e-6) fl |= 0x80;
        body.u8(fl);
        if (customMix) body.f32(mix);
        if (Math.abs(soft) > 1e-6) body.f32(soft);
      } else if (ctype === 1) {
        const bs = c.bones || [];
        body.varint(bs.length, true);
        for (const b of bs) body.varint(boneIdx.get(b) ?? 0, true);
        body.varint(slotIdx.get(c.slot || c.target) ?? 0, true);
        const posM = c.positionMode === "fixed" ? 0 : 1;
        const spcM = Math.max(0, SPC_MODES.indexOf(c.spacingMode || "length"));
        const rotM = Math.max(0, ROT_MODES.indexOf(c.rotateMode || "tangent"));
        let fl = (c.skin ? 1 : 0) | (posM << 1) | (spcM << 2) | (rotM << 4);
        if (c.rotation !== undefined) fl |= 0x40;
        body.u8(fl);
        if (fl & 0x40) body.f32(c.rotation || 0);
        body.f32(c.position || 0); body.f32(c.spacing || 0);
        body.f32(c.mixRotate ?? 1); body.f32(c.mixX ?? 1); body.f32(c.mixY ?? c.mixX ?? 1);
      } else if (ctype === 2) {
        const bs = c.bones || [];
        body.varint(bs.length, true);
        for (const b of bs) body.varint(boneIdx.get(b) ?? 0, true);
        body.varint(boneIdx.get(c.source || c.target) ?? 0, true);
        const props = c.properties || {};
        const ordered = TR_PROP_NAMES.filter(k => props[k]);
        let fl = (c.skin ? 0x01 : 0) | (c.localSource ? 0x02 : 0) | (c.localTarget ? 0x04 : 0) |
          (c.additive ? 0x08 : 0) | (c.clamp ? 0x10 : 0) | (Math.min(7, ordered.length) << 5);
        body.u8(fl);
        const active = [false, false, false, false, false, false];
        for (const fk of ordered) {
          const fid = TR_PROP_NAMES.indexOf(fk);
          if (fid >= 0 && fid < 6) active[fid] = true;
          const fobj = props[fk];
          body.u8(Math.max(0, fid));
          body.f32(fobj.offset || 0);
          const toMap = fobj.to || {};
          const toKeys = TR_PROP_NAMES.filter(k => toMap[k] !== undefined);
          body.varint(toKeys.length, true);
          for (const tk of toKeys) {
            const tv = toMap[tk] || {};
            body.u8(Math.max(0, TR_PROP_NAMES.indexOf(tk)));
            body.f32(tv.offset || 0);
            const defMax = (tk === "scaleX" || tk === "scaleY") ? 1 : 100;
            body.f32(tv.max ?? defMax);
            body.f32(tv.scale ?? 1);
          }
        }
        let offMask = 0; const offVals = [];
        TR_OFF_NAMES.forEach((k, bit) => {
          const v = c[k] || 0;
          if (Math.abs(v) > 1e-6) { offMask |= 1 << bit; offVals.push(v); }
        });
        body.u8(offMask);
        for (const v of offVals) body.f32(v);
        let mixMask = 0; const mixVals = [];
        TR_MIX_NAMES.forEach((k, bit) => {
          let eff = c[k];
          if (eff === undefined) {
            if (bit === 2 && active[2]) eff = c.mixX ?? 1;
            else if (bit === 4 && active[4]) eff = c.mixScaleX ?? 1;
            else eff = active[bit] ? 1 : 0;
          }
          if (Math.abs(eff) > 1e-6) { mixMask |= 1 << bit; mixVals.push(eff); }
        });
        body.u8(mixMask);
        for (const v of mixVals) body.f32(v);
      } else if (ctype === 3) {
        body.varint(boneIdx.get(c.bone) ?? 0, true);
        let fl = c.skin ? 1 : 0;
        const optVals = [];
        PHYS_NAMES.forEach((k, idx) => {
          if (c[k] !== undefined) { fl |= 1 << (idx + 1); optVals.push(c[k]); }
        });
        const mass = c.mass ?? 1;
        if (Math.abs(mass - 1) > 1e-6) fl |= 0x80;
        body.u8(fl);
        for (const v of optVals) body.f32(v);
        body.u8(Math.max(1, Math.min(255, Math.round(c.fps ?? (1 / (c.step || (1 / 60)))))));
        body.f32(c.inertia ?? 0.5); body.f32(c.strength ?? 100); body.f32(c.damping ?? 0.85);
        if (fl & 0x80) body.f32(mass);
        body.f32(c.wind || 0); body.f32(c.gravity || 0);
        let fl2 = 0;
        PHYS_GKEYS.forEach((k, bit) => { if (c[k]) fl2 |= 1 << bit; });
        const mix = c.mix ?? 1;
        if (Math.abs(mix - 1) > 1e-6) fl2 |= 0x80;
        body.u8(fl2);
        if (fl2 & 0x80) body.f32(mix);
      }
    }

    const writeVertices43 = (verts, vc, weighted) => {
      body.varint(vc, true);
      if (!weighted) {
        for (let i = 0; i < vc * 2; i++) body.f32(verts[i] ?? 0);
        return;
      }
      let p = 0, totalBonesLen = 0;
      for (let vi = 0; vi < vc; vi++) {
        const bc = Math.round(verts[p] || 0);
        totalBonesLen += 1 + bc;
        p += 1 + bc * 4;
      }
      body.varint(totalBonesLen, true);
      p = 0;
      for (let vi = 0; vi < vc; vi++) {
        const bc = Math.round(verts[p++] || 0);
        body.varint(bc, true);
        for (let j = 0; j < bc; j++) {
          body.varint(Math.round(verts[p++] || 0), true);
          body.f32(verts[p++] || 0); body.f32(verts[p++] || 0); body.f32(verts[p++] || 0);
        }
      }
    };

    const rawSkins = Array.isArray(doc.skins) ? doc.skins : [];
    const defSkin = rawSkins.find(s => s.name === "default") || { name: "default", attachments: {} };
    const extraSkins = rawSkins.filter(s => s.name !== "default");
    const skinOrder = [defSkin, ...extraSkins];
    const skinIdx = new Map(skinOrder.map((s, i) => [s.name, i]));

    const writeSkinAttachments = sk => {
      const entries = Object.entries(sk?.attachments || {}).filter(([, m]) => m && Object.keys(m).length > 0);
      body.varint(entries.length, true);
      for (const [slName, slMap] of entries) {
        body.varint(slotIdx.get(slName) ?? 0, true);
        const attEntries = Object.entries(slMap || {});
        body.varint(attEntries.length, true);
        for (const [attKey, att] of attEntries) {
          body.strRef(attKey);
          const atype = Math.max(0, ["region", "boundingbox", "mesh", "linkedmesh", "path", "point", "clipping"].indexOf(att.type || "region"));
          const explicitName = (att.name && att.name !== attKey) ? att.name : null;
          let fl = atype | (explicitName ? 0x08 : 0);
          if (atype === 0) {
            const path = att.path || null;
            const col = att.color && att.color.toLowerCase() !== "ffffffff" ? att.color : null;
            const rot = att.rotation || 0;
            if (path) fl |= 0x10;
            if (col) fl |= 0x20;
            if (att.sequence) fl |= 0x40;
            if (Math.abs(rot) > 1e-6) fl |= 0x80;
            body.u8(fl);
            if (explicitName) body.strRef(explicitName);
            if (path) body.strRef(path);
            if (col) body.rgba(col);
            if (att.sequence) {
              body.varint(att.sequence.count || 0, true); body.varint(att.sequence.start || 0, true);
              body.varint(att.sequence.digits || 0, true); body.varint(att.sequence.setupIndex || 0, true);
            }
            if (fl & 0x80) body.f32(rot);
            body.f32(att.x || 0); body.f32(att.y || 0);
            body.f32(att.scaleX ?? 1); body.f32(att.scaleY ?? 1);
            body.f32(att.width ?? 32); body.f32(att.height ?? 32);
          } else if (atype === 1) {
            const verts = att.vertices || [];
            const vc = att.vertexCount ?? Math.floor(verts.length / 2);
            const weighted = verts.length > vc * 2;
            if (weighted) fl |= 0x80;
            body.u8(fl);
            if (explicitName) body.strRef(explicitName);
            writeVertices43(verts, vc, weighted);
            if (noness) body.rgba(att.color, "60f000ff");
          } else if (atype === 2) {
            const path = att.path || null;
            const col = att.color && att.color.toLowerCase() !== "ffffffff" ? att.color : null;
            const uvs = att.uvs || [], verts = att.vertices || [], tris = att.triangles || [];
            const vc = Math.floor(uvs.length / 2);
            const weighted = verts.length > vc * 2;
            if (path) fl |= 0x10;
            if (col) fl |= 0x20;
            if (weighted) fl |= 0x80;
            body.u8(fl);
            if (explicitName) body.strRef(explicitName);
            if (path) body.strRef(path);
            if (col) body.rgba(col);
            const rawHull = att.hull || 0;
            const expectedTris = Math.max(0, 2 * vc - (rawHull + 2)) * 3;
            const hull = expectedTris === tris.length ? rawHull : (tris.length % 3 === 0 ? Math.max(0, 2 * vc - 2 - tris.length / 3) : rawHull);
            body.varint(hull, true);
            writeVertices43(verts, vc, weighted);
            for (let i = 0; i < vc * 2; i++) body.f32(uvs[i] ?? 0);
            for (const t of tris) body.varint(t, true);
            if (att.sequence) {
              body.u8(1);
              body.varint(att.sequence.count || 0, true); body.varint(att.sequence.start || 0, true);
              body.varint(att.sequence.digits || 0, true); body.varint(att.sequence.setupIndex || 0, true);
            } else {
              body.u8(0);
            }
            const edges = att.edges || [];
            body.varint(edges.length, true);
            for (const e of edges) body.varint(e, true);
            if (noness) { body.f32(att.width ?? 32); body.f32(att.height ?? 32); }
          } else if (atype === 3) {
            const path = att.path || null;
            const col = att.color && att.color.toLowerCase() !== "ffffffff" ? att.color : null;
            const tl = att.timelines ?? true;
            if (path) fl |= 0x10;
            if (col) fl |= 0x20;
            if (att.sequence) fl |= 0x40;
            if (tl) fl |= 0x80;
            body.u8(fl);
            if (explicitName) body.strRef(explicitName);
            if (path) body.strRef(path);
            if (col) body.rgba(col);
            body.varint(skinIdx.get(att.skin || "default") ?? 0, true);
            body.strRef(att.source || att.parent || "");
            if (att.sequence) {
              body.varint(att.sequence.count || 0, true); body.varint(att.sequence.start || 0, true);
              body.varint(att.sequence.digits || 0, true); body.varint(att.sequence.setupIndex || 0, true);
            }
            if (noness) { body.f32(att.width ?? 32); body.f32(att.height ?? 32); }
          } else if (atype === 4) {
            const verts = att.vertices || [], vc = att.vertexCount ?? Math.floor(verts.length / 2);
            const weighted = verts.length > vc * 2;
            if (att.closed) fl |= 0x10;
            if (att.constantSpeed !== false) fl |= 0x20;
            if (weighted) fl |= 0x80;
            body.u8(fl);
            if (explicitName) body.strRef(explicitName);
            writeVertices43(verts, vc, weighted);
            const ls = att.lengths || [];
            for (let i = 0; i < Math.floor(vc / 3); i++) body.f32(ls[i] || 0);
            if (noness) body.rgba(att.color, "ff7f00ff");
          } else if (atype === 5) {
            body.u8(fl);
            if (explicitName) body.strRef(explicitName);
            body.f32(att.rotation || 0); body.f32(att.x || 0); body.f32(att.y || 0);
            if (noness) body.rgba(att.color, "f1f100ff");
          } else if (atype === 6) {
            const verts = att.vertices || [], vc = att.vertexCount ?? Math.floor(verts.length / 2);
            const weighted = verts.length > vc * 2;
            if (weighted) fl |= 0x80;
            body.u8(fl);
            if (explicitName) body.strRef(explicitName);
            body.varint(slotIdx.get(att.end) ?? 0, true);
            writeVertices43(verts, vc, weighted);
            if (noness) body.rgba(att.color, "ce3a3aff");
          }
        }
      }
    };

    writeSkinAttachments(defSkin);
    body.varint(extraSkins.length, true);
    for (const sk of extraSkins) {
      body.str(sk.name);
      if (noness) body.rgba(sk.color, "fe9e4fff");
      const bs = sk.bones || [];
      body.varint(bs.length, true);
      for (const b of bs) body.varint(boneIdx.get(b) ?? 0, true);
      const cs = sk.constraints || [];
      body.varint(cs.length, true);
      for (const c of cs) body.varint(conIdx.get(c) ?? 0, true);
      writeSkinAttachments(sk);
    }

    const evEntries = Object.entries(doc.events || {});
    const evIdx = new Map(evEntries.map(([n], i) => [n, i]));
    body.varint(evEntries.length, true);
    for (const [name, ev] of evEntries) {
      body.str(name);
      body.varint(ev.int || 0, false);
      body.f32(ev.float || 0);
      body.str(ev.string ?? null);
      body.str(ev.audio ?? null);
      if (ev.audio) { body.f32(ev.volume ?? 1); body.f32(ev.balance || 0); }
    }

    const writeCurve = (fr, dims) => {
      if (fr.curve === "stepped") { body.u8(1); return; }
      if (Array.isArray(fr.curve) && fr.curve.length >= 4) {
        body.u8(2);
        for (let d = 0; d < dims; d++) {
          const base = Math.min(d * 4, fr.curve.length - 4);
          for (let k = 0; k < 4; k++) body.f32(fr.curve[base + k] ?? 0);
        }
        return;
      }
      body.u8(0);
    };

    const countBezier = (frames, dims) => {
      let c = 0;
      for (let i = 0; i + 1 < frames.length; i++) if (Array.isArray(frames[i]?.curve)) c++;
      return Math.max(c * dims, c);
    };

    const animEntries = Object.entries(doc.animations || {});
    body.varint(animEntries.length, true);
    for (const [animName, anim] of animEntries) {
      const slotTls = Object.entries(anim.slots || {});
      const boneTls = Object.entries(anim.bones || {});
      const ikTls = Object.entries(anim.ik || {});
      const tfTls = Object.entries(anim.transform || {});
      const physTls = Object.entries(anim.physics || {});
      const attTls = Object.entries(anim.attachments || {});
      const drawFrames = anim.drawOrder || [];
      const evFrames = anim.events || [];

      let totalTl = 0;
      for (const [, m] of slotTls) totalTl += Object.keys(m || {}).length;
      for (const [, m] of boneTls) totalTl += Object.keys(m || {}).length;
      totalTl += ikTls.length + tfTls.length;
      for (const [, m] of physTls) totalTl += Object.keys(m || {}).length;
      for (const [, sm] of attTls) for (const [, am] of Object.entries(sm || {})) totalTl += Object.keys(am || {}).length;
      if (drawFrames.length) totalTl += 1;
      if (evFrames.length) totalTl += 1;

      body.str(animName);
      body.varint(totalTl, true);

      body.varint(slotTls.length, true);
      for (const [sName, sMap] of slotTls) {
        body.varint(slotIdx.get(sName) ?? 0, true);
        const tracks = Object.entries(sMap || {});
        body.varint(tracks.length, true);
        for (const [tName, frames] of tracks) {
          const fc = (frames || []).length;
          if (tName === "attachment") {
            body.u8(0); body.varint(fc, true);
            for (const fr of frames) { body.f32(fr.time || 0); body.strRef(fr.name ?? null); }
          } else if (tName === "rgba" || tName === "color") {
            body.u8(1); body.varint(fc, true); body.varint(countBezier(frames, 4), true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0); body.rgba(frames[fi].color, "ffffffff");
              if (fi > 0) writeCurve(frames[fi - 1], 4);
            }
          } else if (tName === "rgb") {
            body.u8(2); body.varint(fc, true); body.varint(countBezier(frames, 3), true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              const col = String(frames[fi].color || "ffffff").replace("#", "").padEnd(6, "f");
              body.u8(parseInt(col.slice(0, 2), 16) || 0); body.u8(parseInt(col.slice(2, 4), 16) || 0); body.u8(parseInt(col.slice(4, 6), 16) || 0);
              if (fi > 0) writeCurve(frames[fi - 1], 3);
            }
          } else if (tName === "rgba2") {
            body.u8(3); body.varint(fc, true); body.varint(countBezier(frames, 7), true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              body.rgba(frames[fi].light, "ffffffff");
              const dk = String(frames[fi].dark || "ffffff").replace("#", "").padEnd(6, "f");
              body.u8(parseInt(dk.slice(0, 2), 16) || 0); body.u8(parseInt(dk.slice(2, 4), 16) || 0); body.u8(parseInt(dk.slice(4, 6), 16) || 0);
              if (fi > 0) writeCurve(frames[fi - 1], 7);
            }
          } else if (tName === "rgb2") {
            body.u8(4); body.varint(fc, true); body.varint(countBezier(frames, 6), true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              const lt = String(frames[fi].light || "ffffff").replace("#", "").padEnd(6, "f");
              const dk = String(frames[fi].dark || "ffffff").replace("#", "").padEnd(6, "f");
              body.u8(parseInt(lt.slice(0, 2), 16) || 0); body.u8(parseInt(lt.slice(2, 4), 16) || 0); body.u8(parseInt(lt.slice(4, 6), 16) || 0);
              body.u8(parseInt(dk.slice(0, 2), 16) || 0); body.u8(parseInt(dk.slice(2, 4), 16) || 0); body.u8(parseInt(dk.slice(4, 6), 16) || 0);
              if (fi > 0) writeCurve(frames[fi - 1], 6);
            }
          } else {
            body.u8(5); body.varint(fc, true); body.varint(countBezier(frames, 1), true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              body.u8(Math.round((frames[fi].alpha ?? frames[fi].value ?? 1) * 255));
              if (fi > 0) writeCurve(frames[fi - 1], 1);
            }
          }
        }
      }

      body.varint(boneTls.length, true);
      for (const [bName, bMap] of boneTls) {
        body.varint(boneIdx.get(bName) ?? 0, true);
        const tracks = Object.entries(bMap || {});
        body.varint(tracks.length, true);
        for (const [tName, frames] of tracks) {
          const fc = (frames || []).length;
          if (tName === "inherit") {
            body.u8(10); body.varint(fc, true);
            for (const fr of frames) { body.f32(fr.time || 0); body.u8(Math.max(0, INHERIT_NAMES.indexOf(fr.inherit || "normal"))); }
            continue;
          }
          const table = {
            rotate: [0, 1, 0], translate: [1, 2, 0], translatex: [2, 1, 0], translatey: [3, 1, 0],
            scale: [4, 2, 1], scalex: [5, 1, 1], scaley: [6, 1, 1],
            shear: [7, 2, 0], shearx: [8, 1, 0], sheary: [9, 1, 0],
          };
          const [code, dims, defVal] = table[tName] || [0, 1, 0];
          body.u8(code); body.varint(fc, true); body.varint(countBezier(frames, dims), true);
          for (let fi = 0; fi < fc; fi++) {
            const fr = frames[fi];
            body.f32(fr.time || 0);
            if (dims === 2) {
              body.f32(fr.x ?? defVal); body.f32(fr.y ?? defVal);
            } else {
              body.f32(fr.value ?? fr.angle ?? defVal);
            }
            if (fi > 0) writeCurve(frames[fi - 1], dims);
          }
        }
      }

      body.varint(ikTls.length, true);
      for (const [cName, frames] of ikTls) {
        const ci = conIdx.get(cName) ?? 0;
        const defBend = cons[ci]?.bendPositive ?? true;
        body.varint(ci, true);
        const fc = (frames || []).length;
        body.varint(fc, true); body.varint(countBezier(frames, 2), true);
        for (let fi = 0; fi < fc; fi++) {
          const fr = frames[fi];
          const mix = fr.mix ?? 1, soft = fr.softness ?? 0;
          const prev = fi > 0 ? frames[fi - 1] : null;
          const ctype = prev?.curve === "stepped" ? 1 : Array.isArray(prev?.curve) ? 2 : 0;
          let fl = Math.abs(mix - 1) < 1e-6 ? 1 : Math.abs(mix) < 1e-6 ? 2 : 3;
          fl |= (ctype << 6) | (Math.abs(soft) > 1e-6 ? 4 : 0) | ((fr.bendPositive ?? defBend) ? 8 : 0) |
            (fr.compress ? 16 : 0) | (fr.stretch ? 32 : 0);
          body.u8(fl);
          body.f32(fr.time || 0);
          if ((fl & 3) === 3) body.f32(mix);
          if (fl & 4) body.f32(soft);
          if (ctype === 2) for (let c = 0; c < 8; c++) body.f32(prev.curve[c] ?? 0);
        }
      }

      body.varint(tfTls.length, true);
      for (const [cName, frames] of tfTls) {
        const ci = conIdx.get(cName) ?? 0;
        const con = cons[ci] || {};
        const active = TR_PROP_NAMES.map(k => Boolean(con.properties?.[k]));
        body.varint(ci, true);
        const fc = (frames || []).length;
        body.varint(fc, true); body.varint(countBezier(frames, 6), true);
        for (let fi = 0; fi < fc; fi++) {
          const fr = frames[fi];
          body.f32(fr.time || 0);
          for (let mi = 0; mi < 6; mi++) {
            const rawV = fr[TR_MIX_NAMES[mi]];
            const v = rawV !== undefined
              ? rawV
              : (mi === 2 && active[2])
                ? (fr.mixX ?? 1)
                : (mi === 4 && active[4])
                  ? (fr.mixScaleX ?? 1)
                  : (active[mi] ? 1 : 0);
            body.f32(v);
          }
          if (fi > 0) writeCurve(frames[fi - 1], 6);
        }
      }

      body.varint(0, true); // path

      body.varint(physTls.length, true);
      for (const [cName, pmap] of physTls) {
        body.varint(conIdx.get(cName) ?? 0, true);
        const tracks = Object.entries(pmap || {});
        body.varint(tracks.length, true);
        for (const [tName, frames] of tracks) {
          const tt = Math.max(0, PHYS_TL_NAMES.indexOf(tName));
          const fc = (frames || []).length;
          body.u8(tt); body.varint(fc, true);
          if (tt === 7) {
            for (const fr of frames) body.f32(fr.time || 0);
          } else {
            body.varint(countBezier(frames, 1), true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0); body.f32(frames[fi].value ?? 0);
              if (fi > 0) writeCurve(frames[fi - 1], 1);
            }
          }
        }
      }

      body.varint(0, true); // slider

      body.varint(attTls.length, true);
      for (const [skName, slMap] of attTls) {
        body.varint(skinIdx.get(skName) ?? 0, true);
        const sEntries = Object.entries(slMap || {});
        body.varint(sEntries.length, true);
        for (const [slName, aMap] of sEntries) {
          body.varint(slotIdx.get(slName) ?? 0, true);
          const aEntries = Object.entries(aMap || {});
          body.varint(aEntries.length, true);
          for (const [attName, attTl] of aEntries) {
            const frames = Array.isArray(attTl) ? attTl : (attTl?.deform || []);
            body.strRef(attName); body.u8(0);
            const fc = frames.length;
            body.varint(fc, true); body.varint(countBezier(frames, 1), true);
            for (let fi = 0; fi < fc; fi++) {
              const fr = frames[fi];
              body.f32(fr.time || 0);
              if (fi > 0) writeCurve(frames[fi - 1], 1);
              const vs = fr.vertices || [];
              body.varint(vs.length, true);
              if (vs.length > 0) {
                body.varint(fr.offset || 0, true);
                for (const v of vs) body.f32(v);
              }
            }
          }
        }
      }

      body.varint(drawFrames.length, true);
      for (const fr of drawFrames) {
        body.f32(fr.time || 0);
        const offs = fr.offsets || [];
        body.varint(offs.length, true);
        for (const o of offs) {
          body.varint(slotIdx.get(o.slot) ?? 0, true);
          body.varint(o.offset | 0, true);
        }
      }

      body.varint(0, true);
      body.varint(evFrames.length, true);
      for (const fr of evFrames) {
        body.f32(fr.time || 0);
        const ei = evIdx.get(fr.name) ?? 0;
        const defEv = evEntries[ei]?.[1];
        body.varint(ei, true);
        body.varint((fr.int ?? defEv?.int) || 0, false);
        body.f32((fr.float ?? defEv?.float) || 0);
        if (fr.string !== undefined) { body.bool(true); body.str(fr.string); } else body.bool(false);
        if (defEv?.audio) {
          body.f32(fr.volume ?? defEv.volume ?? 1);
          body.f32(fr.balance ?? defEv.balance ?? 0);
        }
      }
      body.i32(-1);
    }

    const strTbl = new BinWriter();
    strTbl.varint(body.strings.length, true);
    for (const s of body.strings) strTbl.str(s);

    const p1 = hdr.finish();
    const p2 = strTbl.finish();
    const p3 = body.finish();
    const combined = new Uint8Array(p1.length + p2.length + p3.length);
    combined.set(p1, 0);
    combined.set(p2, p1.length);
    combined.set(p3, p1.length + p2.length);
    return combined;
  }

  // Write Spine 4.1 binary .skel from parsed JSON document (faithful to spine-4.1-godot SkeletonBinary.cpp)
  function encode41SkelFromJson(doc, noness = true) {
    const hdr = new BinWriter();
    const skel = doc.skeleton || {};
    hdr.raw(b64ToBytes8(skel.hash));
    hdr.str(skel.spine || "4.1.24");
    hdr.f32(skel.x || 0);
    hdr.f32(skel.y || 0);
    hdr.f32(skel.width || 0);
    hdr.f32(skel.height || 0);
    hdr.bool(Boolean(noness));
    if (noness) {
      hdr.f32(skel.fps ?? 30);
      hdr.str(skel.images ?? null);
      hdr.str(skel.audio ?? null);
    }

    const body = new BinWriter();
    const bones = doc.bones || [];
    const boneIdx = new Map(bones.map((b, i) => [b.name, i]));
    body.varint(bones.length, true);
    for (let i = 0; i < bones.length; i++) {
      const b = bones[i];
      body.str(b.name);
      if (i > 0) body.varint(boneIdx.get(b.parent) ?? 0, true);
      body.f32(b.rotation || 0);
      body.f32(b.x || 0);
      body.f32(b.y || 0);
      body.f32(b.scaleX ?? 1);
      body.f32(b.scaleY ?? 1);
      body.f32(b.shearX || 0);
      body.f32(b.shearY || 0);
      body.f32(b.length || 0);
      const tm = INHERIT_NAMES.indexOf(b.transform || b.inherit || "normal");
      body.varint(tm >= 0 ? tm : 0, true);
      body.bool(Boolean(b.skin));
      if (noness) body.rgba(b.color, "9b9b9bff");
    }

    const slots = doc.slots || [];
    const slotIdx = new Map(slots.map((s, i) => [s.name, i]));
    body.varint(slots.length, true);
    for (const sl of slots) {
      body.str(sl.name);
      body.varint(boneIdx.get(sl.bone) ?? 0, true);
      body.rgba(sl.color, "ffffffff");
      if (sl.dark) {
        const dk = String(sl.dark).replace(/^#/, "").padEnd(6, "0");
        body.u8(parseInt(dk.slice(0, 2), 16) || 0);
        body.u8(parseInt(dk.slice(2, 4), 16) || 0);
        body.u8(parseInt(dk.slice(4, 6), 16) || 0);
        body.u8(0);
      } else {
        body.u8(0xff); body.u8(0xff); body.u8(0xff); body.u8(0xff);
      }
      body.strRef(sl.attachment ?? null);
      const bi = BLEND_NAMES.indexOf(sl.blend || "normal");
      body.varint(bi >= 0 ? bi : 0, true);
    }

    const iks = doc.ik || [];
    const ikIdx = new Map(iks.map((c, i) => [c.name, i]));
    body.varint(iks.length, true);
    for (const c of iks) {
      body.str(c.name);
      body.varint(c.order ?? 0, true);
      body.bool(Boolean(c.skin));
      const bs = c.bones || [];
      body.varint(bs.length, true);
      for (const b of bs) body.varint(boneIdx.get(b) ?? 0, true);
      body.varint(boneIdx.get(c.target) ?? 0, true);
      body.f32(c.mix ?? 1);
      body.f32(c.softness ?? 0);
      body.s8(c.bendPositive === false ? -1 : 1);
      body.bool(Boolean(c.compress));
      body.bool(Boolean(c.stretch));
      body.bool(Boolean(c.uniform));
    }

    const tfs = doc.transform || [];
    const tfIdx = new Map(tfs.map((c, i) => [c.name, i]));
    body.varint(tfs.length, true);
    for (const c of tfs) {
      body.str(c.name);
      body.varint(c.order ?? 0, true);
      body.bool(Boolean(c.skin));
      const bs = c.bones || [];
      body.varint(bs.length, true);
      for (const b of bs) body.varint(boneIdx.get(b) ?? 0, true);
      body.varint(boneIdx.get(c.target || c.source) ?? 0, true);
      body.bool(Boolean(c.local));
      body.bool(Boolean(c.relative));
      body.f32(c.rotation ?? c.offsetRotation ?? 0);
      body.f32(c.x ?? c.offsetX ?? 0);
      body.f32(c.y ?? c.offsetY ?? 0);
      body.f32(c.scaleX ?? c.offsetScaleX ?? 0);
      body.f32(c.scaleY ?? c.offsetScaleY ?? 0);
      body.f32(c.shearY ?? c.offsetShearY ?? 0);
      const mRot = c.mixRotate ?? 1;
      const mX = c.mixX ?? 1;
      const mY = c.mixY ?? mX;
      const mSx = c.mixScaleX ?? 1;
      const mSy = c.mixScaleY ?? mSx;
      const mShY = c.mixShearY ?? 1;
      body.f32(mRot); body.f32(mX); body.f32(mY);
      body.f32(mSx); body.f32(mSy); body.f32(mShY);
    }

    const paths = doc.path || [];
    const pathIdx = new Map(paths.map((c, i) => [c.name, i]));
    body.varint(paths.length, true);
    for (const c of paths) {
      body.str(c.name);
      body.varint(c.order ?? 0, true);
      body.bool(Boolean(c.skin));
      const bs = c.bones || [];
      body.varint(bs.length, true);
      for (const b of bs) body.varint(boneIdx.get(b) ?? 0, true);
      body.varint(slotIdx.get(c.target || c.slot) ?? 0, true);
      body.varint(Math.max(0, POS_MODES.indexOf(c.positionMode || "percent")), true);
      body.varint(Math.max(0, SPC_MODES.indexOf(c.spacingMode || "length")), true);
      body.varint(Math.max(0, ROT_MODES.indexOf(c.rotateMode || "tangent")), true);
      body.f32(c.rotation ?? c.offsetRotation ?? 0);
      body.f32(c.position || 0);
      body.f32(c.spacing || 0);
      const mRot = c.mixRotate ?? 1;
      const mX = c.mixX ?? 1;
      const mY = c.mixY ?? mX;
      body.f32(mRot); body.f32(mX); body.f32(mY);
    }

    const writeVertices41 = (verts, vc) => {
      const weighted = verts.length > vc * 2;
      body.bool(weighted);
      if (!weighted) {
        for (let i = 0; i < vc * 2; i++) body.f32(verts[i] ?? 0);
        return;
      }
      let p = 0;
      for (let vi = 0; vi < vc; vi++) {
        const bc = Math.round(verts[p++] || 0);
        body.varint(bc, true);
        for (let j = 0; j < bc; j++) {
          body.varint(Math.round(verts[p++] || 0), true);
          body.f32(verts[p++] || 0);
          body.f32(verts[p++] || 0);
          body.f32(verts[p++] || 0);
        }
      }
    };

    const writeShortArray41 = (arr) => {
      const a = arr || [];
      body.varint(a.length, true);
      for (let i = 0; i < a.length; i++) body.u16(a[i] & 0xffff);
    };

    const writeSequence41 = (seq) => {
      if (!seq) { body.bool(false); return; }
      body.bool(true);
      body.varint(seq.count || 0, true);
      body.varint(seq.start ?? 1, true);
      body.varint(seq.digits || 0, true);
      body.varint(seq.setupIndex || 0, true);
    };

    let rawSkins = [];
    if (Array.isArray(doc.skins)) {
      rawSkins = doc.skins;
    } else if (doc.skins && typeof doc.skins === "object") {
      rawSkins = Object.entries(doc.skins).map(([name, attachments]) => ({ name, attachments }));
    }
    const defSkin = rawSkins.find(s => s.name === "default") || { name: "default", attachments: {} };
    const extraSkins = rawSkins.filter(s => s.name !== "default");

    const skinSlotBuckets = sk => Object.entries(sk?.attachments || {})
      .filter(([slName, m]) => slotIdx.has(slName) && m && Object.keys(m).length > 0);

    const defBuckets = skinSlotBuckets(defSkin);
    const skinIdx = new Map();
    let nextSkinIdx = 0;
    if (defBuckets.length > 0) skinIdx.set("default", nextSkinIdx++);
    for (const sk of extraSkins) skinIdx.set(sk.name, nextSkinIdx++);

    const writeSkinAttachments41 = (buckets) => {
      body.varint(buckets.length, true);
      for (const [slName, slMap] of buckets) {
        body.varint(slotIdx.get(slName) ?? 0, true);
        const attEntries = Object.entries(slMap || {});
        body.varint(attEntries.length, true);
        for (const [attKey, att] of attEntries) {
          body.strRef(attKey);
          const effName = att.name || attKey;
          const explicitName = (att.name && att.name !== attKey) ? att.name : null;
          body.strRef(explicitName);
          const atype = Math.max(0, ["region", "boundingbox", "mesh", "linkedmesh", "path", "point", "clipping"].indexOf(att.type || "region"));
          body.u8(atype);
          if (atype === 0) {
            const path = (att.path && att.path !== effName) ? att.path : null;
            body.strRef(path);
            body.f32(att.rotation || 0);
            body.f32(att.x || 0);
            body.f32(att.y || 0);
            body.f32(att.scaleX ?? 1);
            body.f32(att.scaleY ?? 1);
            body.f32(att.width ?? 32);
            body.f32(att.height ?? 32);
            body.rgba(att.color, "ffffffff");
            writeSequence41(att.sequence);
          } else if (atype === 1) {
            const verts = att.vertices || [];
            const vc = att.vertexCount ?? Math.floor(verts.length / 2);
            body.varint(vc, true);
            writeVertices41(verts, vc);
            if (noness) body.rgba(att.color, "60f000ff");
          } else if (atype === 2) {
            const path = (att.path && att.path !== effName) ? att.path : null;
            body.strRef(path);
            body.rgba(att.color, "ffffffff");
            const uvs = att.uvs || [], verts = att.vertices || [], tris = att.triangles || [];
            const vc = Math.floor(uvs.length / 2);
            body.varint(vc, true);
            for (let i = 0; i < vc * 2; i++) body.f32(uvs[i] ?? 0);
            writeShortArray41(tris);
            writeVertices41(verts, vc);
            body.varint(att.hull || 0, true);
            writeSequence41(att.sequence);
            if (noness) {
              writeShortArray41(att.edges || []);
              body.f32(att.width ?? 32);
              body.f32(att.height ?? 32);
            }
          } else if (atype === 3) {
            const path = (att.path && att.path !== effName) ? att.path : null;
            body.strRef(path);
            body.rgba(att.color, "ffffffff");
            body.strRef(att.skin || null);
            body.strRef(att.parent || att.source || "");
            body.bool(att.timelines !== false && att.deform !== false);
            writeSequence41(att.sequence);
            if (noness) {
              body.f32(att.width ?? 32);
              body.f32(att.height ?? 32);
            }
          } else if (atype === 4) {
            const verts = att.vertices || [];
            const vc = att.vertexCount ?? Math.floor(verts.length / 2);
            body.bool(Boolean(att.closed));
            body.bool(att.constantSpeed !== false);
            body.varint(vc, true);
            writeVertices41(verts, vc);
            const ls = att.lengths || [];
            for (let i = 0; i < Math.floor(vc / 3); i++) body.f32(ls[i] || 0);
            if (noness) body.rgba(att.color, "ff7f00ff");
          } else if (atype === 5) {
            body.f32(att.rotation || 0);
            body.f32(att.x || 0);
            body.f32(att.y || 0);
            if (noness) body.rgba(att.color, "f1f100ff");
          } else if (atype === 6) {
            const verts = att.vertices || [];
            const vc = att.vertexCount ?? Math.floor(verts.length / 2);
            body.varint(slotIdx.get(att.end) ?? 0, true);
            body.varint(vc, true);
            writeVertices41(verts, vc);
            if (noness) body.rgba(att.color, "ce3a3aff");
          }
        }
      }
    };

    writeSkinAttachments41(defBuckets);
    body.varint(extraSkins.length, true);
    for (const sk of extraSkins) {
      body.strRef(sk.name);
      const bs = (sk.bones || []).filter(b => boneIdx.has(b));
      body.varint(bs.length, true);
      for (const b of bs) body.varint(boneIdx.get(b), true);
      const sik = (sk.ik || []).filter(c => ikIdx.has(c));
      body.varint(sik.length, true);
      for (const c of sik) body.varint(ikIdx.get(c), true);
      const stf = (sk.transform || []).filter(c => tfIdx.has(c));
      body.varint(stf.length, true);
      for (const c of stf) body.varint(tfIdx.get(c), true);
      const spa = (sk.path || []).filter(c => pathIdx.has(c));
      body.varint(spa.length, true);
      for (const c of spa) body.varint(pathIdx.get(c), true);
      writeSkinAttachments41(skinSlotBuckets(sk));
    }

    const evEntries = Object.entries(doc.events || {});
    const evIdx = new Map(evEntries.map(([n], i) => [n, i]));
    body.varint(evEntries.length, true);
    for (const [name, ev] of evEntries) {
      body.strRef(name);
      body.varint(ev.int || 0, false);
      body.f32(ev.float || 0);
      body.str(ev.string ?? null);
      body.str(ev.audio ?? null);
      if (ev.audio) { body.f32(ev.volume ?? 1); body.f32(ev.balance || 0); }
    }

    const writeCurve41 = (fr, dims) => {
      if (fr.curve === "stepped") { body.s8(1); return; }
      if (Array.isArray(fr.curve) && fr.curve.length >= 4) {
        body.s8(2);
        for (let d = 0; d < dims; d++) {
          const base = Math.min(d * 4, fr.curve.length - 4);
          for (let k = 0; k < 4; k++) body.f32(fr.curve[base + k] ?? 0);
        }
        return;
      }
      body.s8(0);
    };

    const countBezier41 = (frames, dims) => {
      let c = 0;
      for (let i = 0; i + 1 < frames.length; i++) {
        if (Array.isArray(frames[i]?.curve) && frames[i].curve.length >= 4) c += dims;
      }
      return c;
    };

    const animEntries = Object.entries(doc.animations || {});
    body.varint(animEntries.length, true);
    for (const [animName, anim] of animEntries) {
      const slotTls = Object.entries(anim.slots || {})
        .filter(([sName]) => slotIdx.has(sName))
        .map(([sName, sMap]) => [sName, Object.entries(sMap || {}).filter(([, fr]) => Array.isArray(fr) && fr.length > 0)])
        .filter(([, tracks]) => tracks.length > 0);
      const boneTls = Object.entries(anim.bones || {})
        .filter(([bName]) => boneIdx.has(bName))
        .map(([bName, bMap]) => [bName, Object.entries(bMap || {}).filter(([tName, fr]) => tName !== "inherit" && Array.isArray(fr) && fr.length > 0)])
        .filter(([, tracks]) => tracks.length > 0);
      const ikTls = Object.entries(anim.ik || {})
        .filter(([cName, fr]) => ikIdx.has(cName) && Array.isArray(fr) && fr.length > 0);
      const tfTls = Object.entries(anim.transform || {})
        .filter(([cName, fr]) => tfIdx.has(cName) && Array.isArray(fr) && fr.length > 0);
      const pathTls = Object.entries(anim.path || {})
        .filter(([cName]) => pathIdx.has(cName))
        .map(([cName, pMap]) => [cName, Object.entries(pMap || {}).filter(([tName, fr]) => (tName === "position" || tName === "spacing" || tName === "mix") && Array.isArray(fr) && fr.length > 0)])
        .filter(([, tracks]) => tracks.length > 0);

      const attTls = [];
      for (const [skName, slObj] of Object.entries(anim.attachments || {})) {
        if (!skinIdx.has(skName)) continue;
        const slotGroups = [];
        for (const [slName, attObj] of Object.entries(slObj || {})) {
          if (!slotIdx.has(slName)) continue;
          const items = [];
          for (const [attName, tlObj] of Object.entries(attObj || {})) {
            if (Array.isArray(tlObj)) {
              if (tlObj.length > 0) items.push({ attName, kind: 0, frames: tlObj });
            } else if (tlObj && typeof tlObj === "object") {
              if (Array.isArray(tlObj.deform) && tlObj.deform.length > 0) items.push({ attName, kind: 0, frames: tlObj.deform });
              if (Array.isArray(tlObj.sequence) && tlObj.sequence.length > 0) items.push({ attName, kind: 1, frames: tlObj.sequence });
            }
          }
          if (items.length > 0) slotGroups.push([slName, items]);
        }
        if (slotGroups.length > 0) attTls.push([skName, slotGroups]);
      }

      const drawFrames = Array.isArray(anim.drawOrder) ? anim.drawOrder : [];
      const evFrames = (Array.isArray(anim.events) ? anim.events : []).filter(fr => evIdx.has(fr.name));

      let totalTl = 0;
      for (const [, tracks] of slotTls) totalTl += tracks.length;
      for (const [, tracks] of boneTls) totalTl += tracks.length;
      totalTl += ikTls.length + tfTls.length;
      for (const [, tracks] of pathTls) totalTl += tracks.length;
      for (const [, slotGroups] of attTls) for (const [, items] of slotGroups) totalTl += items.length;
      if (drawFrames.length) totalTl += 1;
      if (evFrames.length) totalTl += 1;

      body.str(animName);
      body.varint(totalTl, true);

      // 1. Slots
      body.varint(slotTls.length, true);
      for (const [sName, tracks] of slotTls) {
        body.varint(slotIdx.get(sName), true);
        body.varint(tracks.length, true);
        for (const [tName, frames] of tracks) {
          const fc = frames.length;
          if (tName === "attachment") {
            body.u8(0); body.varint(fc, true);
            for (const fr of frames) { body.f32(fr.time || 0); body.strRef(fr.name ?? null); }
          } else if (tName === "rgba" || tName === "color") {
            body.u8(1); body.varint(fc, true); body.varint(countBezier41(frames, 4), true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0); body.rgba(frames[fi].color, "ffffffff");
              if (fi > 0) writeCurve41(frames[fi - 1], 4);
            }
          } else if (tName === "rgb") {
            body.u8(2); body.varint(fc, true); body.varint(countBezier41(frames, 3), true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              const col = String(frames[fi].color || "ffffff").replace(/^#/, "").padEnd(6, "f");
              body.u8(parseInt(col.slice(0, 2), 16) || 0);
              body.u8(parseInt(col.slice(2, 4), 16) || 0);
              body.u8(parseInt(col.slice(4, 6), 16) || 0);
              if (fi > 0) writeCurve41(frames[fi - 1], 3);
            }
          } else if (tName === "rgba2" || tName === "twoColor") {
            body.u8(3); body.varint(fc, true); body.varint(countBezier41(frames, 7), true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              body.rgba(frames[fi].light, "ffffffff");
              const dk = String(frames[fi].dark || "000000").replace(/^#/, "").padEnd(6, "0");
              body.u8(parseInt(dk.slice(0, 2), 16) || 0);
              body.u8(parseInt(dk.slice(2, 4), 16) || 0);
              body.u8(parseInt(dk.slice(4, 6), 16) || 0);
              if (fi > 0) writeCurve41(frames[fi - 1], 7);
            }
          } else if (tName === "rgb2") {
            body.u8(4); body.varint(fc, true); body.varint(countBezier41(frames, 6), true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              const lt = String(frames[fi].light || "ffffff").replace(/^#/, "").padEnd(6, "f");
              const dk = String(frames[fi].dark || "000000").replace(/^#/, "").padEnd(6, "0");
              body.u8(parseInt(lt.slice(0, 2), 16) || 0);
              body.u8(parseInt(lt.slice(2, 4), 16) || 0);
              body.u8(parseInt(lt.slice(4, 6), 16) || 0);
              body.u8(parseInt(dk.slice(0, 2), 16) || 0);
              body.u8(parseInt(dk.slice(2, 4), 16) || 0);
              body.u8(parseInt(dk.slice(4, 6), 16) || 0);
              if (fi > 0) writeCurve41(frames[fi - 1], 6);
            }
          } else {
            body.u8(5); body.varint(fc, true); body.varint(countBezier41(frames, 1), true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              const aVal = Math.max(0, Math.min(1, Number(frames[fi].value ?? frames[fi].alpha ?? 0)));
              body.u8(Math.round(aVal * 255));
              if (fi > 0) writeCurve41(frames[fi - 1], 1);
            }
          }
        }
      }

      // 2. Bones
      const boneTable = {
        rotate: [0, 1, 0], translate: [1, 2, 0], translatex: [2, 1, 0], translatey: [3, 1, 0],
        scale: [4, 2, 1], scalex: [5, 1, 1], scaley: [6, 1, 1],
        shear: [7, 2, 0], shearx: [8, 1, 0], sheary: [9, 1, 0],
      };
      body.varint(boneTls.length, true);
      for (const [bName, tracks] of boneTls) {
        body.varint(boneIdx.get(bName), true);
        body.varint(tracks.length, true);
        for (const [tName, frames] of tracks) {
          const [code, dims, defVal] = boneTable[tName] || [0, 1, 0];
          const fc = frames.length;
          body.u8(code); body.varint(fc, true); body.varint(countBezier41(frames, dims), true);
          for (let fi = 0; fi < fc; fi++) {
            const fr = frames[fi];
            body.f32(fr.time || 0);
            if (dims === 2) {
              body.f32(fr.x ?? defVal); body.f32(fr.y ?? defVal);
            } else {
              body.f32(fr.value ?? fr.angle ?? defVal);
            }
            if (fi > 0) writeCurve41(frames[fi - 1], dims);
          }
        }
      }

      // 3. IK
      body.varint(ikTls.length, true);
      for (const [cName, frames] of ikTls) {
        body.varint(ikIdx.get(cName), true);
        const fc = frames.length;
        body.varint(fc, true); body.varint(countBezier41(frames, 2), true);
        body.f32(frames[0].time || 0);
        body.f32(frames[0].mix ?? 1);
        body.f32(frames[0].softness ?? 0);
        for (let fi = 0; fi < fc; fi++) {
          const fr = frames[fi];
          body.s8(fr.bendPositive === false ? -1 : 1);
          body.bool(Boolean(fr.compress));
          body.bool(Boolean(fr.stretch));
          if (fi + 1 < fc) {
            const nx = frames[fi + 1];
            body.f32(nx.time || 0);
            body.f32(nx.mix ?? 1);
            body.f32(nx.softness ?? 0);
            writeCurve41(fr, 2);
          }
        }
      }

      // 4. Transform
      body.varint(tfTls.length, true);
      for (const [cName, frames] of tfTls) {
        body.varint(tfIdx.get(cName), true);
        const fc = frames.length;
        body.varint(fc, true); body.varint(countBezier41(frames, 6), true);
        for (let fi = 0; fi < fc; fi++) {
          const fr = frames[fi];
          const mRot = fr.mixRotate ?? 1;
          const mX = fr.mixX ?? 1;
          const mY = fr.mixY ?? mX;
          const mSx = fr.mixScaleX ?? 1;
          const mSy = fr.mixScaleY ?? mSx;
          const mShY = fr.mixShearY ?? 1;
          body.f32(fr.time || 0);
          body.f32(mRot); body.f32(mX); body.f32(mY);
          body.f32(mSx); body.f32(mSy); body.f32(mShY);
          if (fi > 0) writeCurve41(frames[fi - 1], 6);
        }
      }

      // 5. Path
      body.varint(pathTls.length, true);
      for (const [cName, tracks] of pathTls) {
        body.varint(pathIdx.get(cName), true);
        body.varint(tracks.length, true);
        for (const [tName, frames] of tracks) {
          const fc = frames.length;
          if (tName === "position" || tName === "spacing") {
            body.s8(tName === "position" ? 0 : 1);
            body.varint(fc, true); body.varint(countBezier41(frames, 1), true);
            for (let fi = 0; fi < fc; fi++) {
              const fr = frames[fi];
              body.f32(fr.time || 0);
              body.f32(fr.value ?? fr[tName] ?? 0);
              if (fi > 0) writeCurve41(frames[fi - 1], 1);
            }
          } else {
            body.s8(2);
            body.varint(fc, true); body.varint(countBezier41(frames, 3), true);
            for (let fi = 0; fi < fc; fi++) {
              const fr = frames[fi];
              const mRot = fr.mixRotate ?? fr.rotateMix ?? 1;
              const mX = fr.mixX ?? fr.translateMix ?? 1;
              const mY = fr.mixY ?? mX;
              body.f32(fr.time || 0);
              body.f32(mRot); body.f32(mX); body.f32(mY);
              if (fi > 0) writeCurve41(frames[fi - 1], 3);
            }
          }
        }
      }

      // 6. Attachments (Deform & Sequence)
      body.varint(attTls.length, true);
      for (const [skName, slotGroups] of attTls) {
        body.varint(skinIdx.get(skName), true);
        body.varint(slotGroups.length, true);
        for (const [slName, items] of slotGroups) {
          body.varint(slotIdx.get(slName), true);
          body.varint(items.length, true);
          for (const it of items) {
            body.strRef(it.attName);
            body.u8(it.kind);
            const frames = it.frames;
            const fc = frames.length;
            body.varint(fc, true);
            if (it.kind === 0) {
              body.varint(countBezier41(frames, 1), true);
              body.f32(frames[0].time || 0);
              for (let fi = 0; fi < fc; fi++) {
                const fr = frames[fi];
                const vs = fr.vertices || [];
                body.varint(vs.length, true);
                if (vs.length > 0) {
                  body.varint(fr.offset || 0, true);
                  for (let vi = 0; vi < vs.length; vi++) body.f32(vs[vi]);
                }
                if (fi + 1 < fc) {
                  body.f32(frames[fi + 1].time || 0);
                  writeCurve41(fr, 1);
                }
              }
            } else {
              let lastDelay = 0;
              for (let fi = 0; fi < fc; fi++) {
                const fr = frames[fi];
                body.f32(fr.time || 0);
                const modeCode = Math.max(0, SEQ_MODES_41.indexOf(fr.mode || "hold"));
                const idx = fr.index | 0;
                body.i32((modeCode & 0xf) | (idx << 4));
                const delay = fr.delay !== undefined ? fr.delay : lastDelay;
                lastDelay = delay;
                body.f32(delay);
              }
            }
          }
        }
      }

      // 7. Draw order
      body.varint(drawFrames.length, true);
      for (const fr of drawFrames) {
        body.f32(fr.time || 0);
        const offs = (fr.offsets || []).filter(o => slotIdx.has(o.slot));
        body.varint(offs.length, true);
        for (const o of offs) {
          body.varint(slotIdx.get(o.slot), true);
          body.varint(o.offset | 0, true);
        }
      }

      // 8. Events
      body.varint(evFrames.length, true);
      for (const fr of evFrames) {
        body.f32(fr.time || 0);
        const ei = evIdx.get(fr.name);
        const defEv = evEntries[ei]?.[1];
        body.varint(ei, true);
        body.varint((fr.int ?? defEv?.int) || 0, false);
        body.f32((fr.float ?? defEv?.float) || 0);
        const customStr = fr.string !== undefined && fr.string !== (defEv?.string ?? "");
        body.bool(customStr);
        if (customStr) body.str(fr.string);
        if (defEv?.audio) {
          body.f32(fr.volume ?? defEv.volume ?? 1);
          body.f32(fr.balance ?? defEv.balance ?? 0);
        }
      }
    }

    const strTbl = new BinWriter();
    strTbl.varint(body.strings.length, true);
    for (const s of body.strings) strTbl.str(s);

    const p1 = hdr.finish();
    const p2 = strTbl.finish();
    const p3 = body.finish();
    const combined = new Uint8Array(p1.length + p2.length + p3.length);
    combined.set(p1, 0);
    combined.set(p2, p1.length);
    combined.set(p3, p1.length + p2.length);
    return combined;
  }

  // Write Spine 3.8 binary .skel from parsed JSON document (faithful to SpineBinaryWriter in src/spine_wrapper.cpp)
  function encode38SkelFromJson(doc, noness = true) {
    const body = new BinWriter();
    const bones = doc.bones || [];
    const boneIdx = new Map(bones.map((b, i) => [b.name, i]));
    body.varint(bones.length, true);
    for (let i = 0; i < bones.length; i++) {
      const b = bones[i];
      body.str(b.name || "");
      if (i > 0) body.varint(boneIdx.get(b.parent) ?? 0, true);
      body.f32(b.rotation || 0);
      body.f32(b.x || 0);
      body.f32(b.y || 0);
      body.f32(b.scaleX ?? 1);
      body.f32(b.scaleY ?? 1);
      body.f32(b.shearX || 0);
      body.f32(b.shearY || 0);
      body.f32(b.length || 0);
      const tm = INHERIT_NAMES.indexOf(b.transform || b.inherit || "normal");
      body.varint(tm >= 0 ? tm : 0, true);
      body.bool(Boolean(b.skin));
      if (noness) body.rgba(b.color, "9b9b9bff");
    }

    const slots = doc.slots || [];
    const slotIdx = new Map(slots.map((s, i) => [s.name, i]));
    body.varint(slots.length, true);
    for (const sl of slots) {
      body.str(sl.name || "");
      body.varint(boneIdx.get(sl.bone) ?? 0, true);
      body.rgba(sl.color, "ffffffff");
      if (sl.dark) {
        const dk = String(sl.dark).replace(/^#/, "").padEnd(6, "0");
        body.u8(parseInt(dk.slice(0, 2), 16) || 0);
        body.u8(parseInt(dk.slice(2, 4), 16) || 0);
        body.u8(parseInt(dk.slice(4, 6), 16) || 0);
        body.u8(0);
      } else {
        body.u8(0xff); body.u8(0xff); body.u8(0xff); body.u8(0xff);
      }
      body.strRef(sl.attachment ?? null);
      const bi = BLEND_NAMES.indexOf(sl.blend || "normal");
      body.varint(bi >= 0 ? bi : 0, true);
    }

    const iks = doc.ik || [];
    const ikIdx = new Map(iks.map((c, i) => [c.name, i]));
    body.varint(iks.length, true);
    for (const c of iks) {
      body.str(c.name || "");
      body.varint(c.order ?? 0, true);
      body.bool(Boolean(c.skin));
      const bs = c.bones || [];
      body.varint(bs.length, true);
      for (const b of bs) body.varint(boneIdx.get(b) ?? 0, true);
      body.varint(boneIdx.get(c.target) ?? 0, true);
      body.f32(c.mix ?? 1);
      body.f32(c.softness ?? 0);
      body.s8(c.bendPositive === false ? -1 : 1);
      body.bool(Boolean(c.compress));
      body.bool(Boolean(c.stretch));
      body.bool(Boolean(c.uniform));
    }

    const tfs = doc.transform || [];
    const tfIdx = new Map(tfs.map((c, i) => [c.name, i]));
    body.varint(tfs.length, true);
    for (const c of tfs) {
      body.str(c.name || "");
      body.varint(c.order ?? 0, true);
      body.bool(Boolean(c.skin));
      const bs = c.bones || [];
      body.varint(bs.length, true);
      for (const b of bs) body.varint(boneIdx.get(b) ?? 0, true);
      body.varint(boneIdx.get(c.target || c.source) ?? 0, true);
      body.bool(Boolean(c.local));
      body.bool(Boolean(c.relative));
      body.f32(c.offsetRotation ?? c.rotation ?? 0);
      body.f32(c.offsetX ?? c.x ?? 0);
      body.f32(c.offsetY ?? c.y ?? 0);
      body.f32(c.offsetScaleX ?? c.scaleX ?? 0);
      body.f32(c.offsetScaleY ?? c.scaleY ?? 0);
      body.f32(c.offsetShearY ?? c.shearY ?? 0);
      body.f32(c.rotateMix ?? c.mixRotate ?? 1);
      body.f32(c.translateMix ?? c.mixX ?? 1);
      body.f32(c.scaleMix ?? c.mixScaleX ?? 1);
      body.f32(c.shearMix ?? c.mixShearY ?? 1);
    }

    const paths = doc.path || [];
    const pathIdx = new Map(paths.map((c, i) => [c.name, i]));
    body.varint(paths.length, true);
    for (const c of paths) {
      body.str(c.name || "");
      body.varint(c.order ?? 0, true);
      body.bool(Boolean(c.skin));
      const bs = c.bones || [];
      body.varint(bs.length, true);
      for (const b of bs) body.varint(boneIdx.get(b) ?? 0, true);
      body.varint(slotIdx.get(c.target || c.slot) ?? 0, true);
      body.varint(Math.max(0, POS_MODES.indexOf(c.positionMode || "percent")), true);
      const spcName = c.spacingMode === "proportional" ? "percent" : (c.spacingMode || "length");
      body.varint(Math.max(0, ["length", "fixed", "percent"].indexOf(spcName)), true);
      body.varint(Math.max(0, ROT_MODES.indexOf(c.rotateMode || "tangent")), true);
      body.f32(c.offsetRotation ?? c.rotation ?? 0);
      body.f32(c.position || 0);
      body.f32(c.spacing || 0);
      body.f32(c.rotateMix ?? c.mixRotate ?? 1);
      body.f32(c.translateMix ?? c.mixX ?? 1);
    }

    const writeVertices38 = (verts, vc) => {
      const weighted = verts.length > vc * 2;
      body.bool(weighted);
      if (!weighted) {
        for (let i = 0; i < vc * 2; i++) body.f32(verts[i] ?? 0);
        return;
      }
      let p = 0;
      for (let vi = 0; vi < vc; vi++) {
        const bc = Math.round(verts[p++] || 0);
        body.varint(bc, true);
        for (let j = 0; j < bc; j++) {
          body.varint(Math.round(verts[p++] || 0), true);
          body.f32(verts[p++] || 0);
          body.f32(verts[p++] || 0);
          body.f32(verts[p++] || 0);
        }
      }
    };

    const writeShortArray38 = (arr) => {
      const a = arr || [];
      body.varint(a.length, true);
      for (let i = 0; i < a.length; i++) body.u16(a[i] & 0xffff);
    };

    let rawSkins = [];
    if (Array.isArray(doc.skins)) {
      rawSkins = doc.skins;
    } else if (doc.skins && typeof doc.skins === "object") {
      rawSkins = Object.entries(doc.skins).map(([name, attachments]) => ({ name, attachments }));
    }
    const defSkin = rawSkins.find(s => s.name === "default") || { name: "default", attachments: {} };
    const extraSkins = rawSkins.filter(s => s.name !== "default");

    const skinSlotBuckets = sk => Object.entries(sk?.attachments || {})
      .filter(([slName, m]) => slotIdx.has(slName) && m && Object.keys(m).length > 0);

    const defBuckets = skinSlotBuckets(defSkin);
    const skinIdx = new Map();
    let nextSkinIdx = 0;
    if (defBuckets.length > 0) skinIdx.set("default", nextSkinIdx++);
    for (const sk of extraSkins) skinIdx.set(sk.name, nextSkinIdx++);

    const writeSkinAttachments38 = (buckets) => {
      body.varint(buckets.length, true);
      for (const [slName, slMap] of buckets) {
        body.varint(slotIdx.get(slName) ?? 0, true);
        const attEntries = Object.entries(slMap || {});
        body.varint(attEntries.length, true);
        for (const [attKey, att] of attEntries) {
          body.strRef(attKey);
          const effName = att.name || attKey;
          const explicitName = (att.name && att.name !== attKey) ? att.name : null;
          body.strRef(explicitName);
          const atype = Math.max(0, ["region", "boundingbox", "mesh", "linkedmesh", "path", "point", "clipping"].indexOf(att.type || "region"));
          body.u8(atype);
          if (atype === 0) {
            const path = (att.path && att.path !== effName) ? att.path : null;
            body.strRef(path);
            body.f32(att.rotation || 0);
            body.f32(att.x || 0);
            body.f32(att.y || 0);
            body.f32(att.scaleX ?? 1);
            body.f32(att.scaleY ?? 1);
            body.f32(att.width ?? 32);
            body.f32(att.height ?? 32);
            body.rgba(att.color, "ffffffff");
          } else if (atype === 1) {
            const verts = att.vertices || [];
            const vc = att.vertexCount ?? Math.floor(verts.length / 2);
            body.varint(vc, true);
            writeVertices38(verts, vc);
            if (noness) body.rgba(att.color, "ffffffff");
          } else if (atype === 2) {
            const path = (att.path && att.path !== effName) ? att.path : null;
            body.strRef(path);
            body.rgba(att.color, "ffffffff");
            const uvs = att.uvs || [], verts = att.vertices || [], tris = att.triangles || [];
            const vc = Math.floor(uvs.length / 2);
            body.varint(vc, true);
            for (let i = 0; i < vc * 2; i++) body.f32(uvs[i] ?? 0);
            writeShortArray38(tris);
            writeVertices38(verts, vc);
            const hull = att.hull || 0;
            body.varint(hull, true);
            if (noness) {
              let edges = att.edges || [];
              if (!edges.length && hull >= 2 && hull <= vc) {
                edges = [0, (hull - 1) * 2];
                for (let hi = 0; hi + 1 < hull; hi++) edges.push(hi * 2, (hi + 1) * 2);
              }
              writeShortArray38(edges);
              body.f32(att.width ?? 32);
              body.f32(att.height ?? 32);
            }
          } else if (atype === 3) {
            const path = (att.path && att.path !== effName) ? att.path : null;
            body.strRef(path);
            body.rgba(att.color, "ffffffff");
            body.strRef(att.skin || null);
            body.strRef(att.parent || att.source || "");
            body.bool(att.deform !== false && att.timelines !== false);
            if (noness) {
              body.f32(att.width ?? 32);
              body.f32(att.height ?? 32);
            }
          } else if (atype === 4) {
            const verts = att.vertices || [];
            const vc = att.vertexCount ?? Math.floor(verts.length / 2);
            body.bool(Boolean(att.closed));
            body.bool(att.constantSpeed !== false);
            body.varint(vc, true);
            writeVertices38(verts, vc);
            const ls = att.lengths || [];
            for (let i = 0; i < Math.floor(vc / 3); i++) body.f32(ls[i] || 0);
            if (noness) body.rgba(att.color, "ffffffff");
          } else if (atype === 5) {
            body.f32(att.rotation || 0);
            body.f32(att.x || 0);
            body.f32(att.y || 0);
            if (noness) body.rgba(att.color, "ffffffff");
          } else if (atype === 6) {
            const verts = att.vertices || [];
            const vc = att.vertexCount ?? Math.floor(verts.length / 2);
            body.varint(slotIdx.get(att.end) ?? 0, true);
            body.varint(vc, true);
            writeVertices38(verts, vc);
            if (noness) body.rgba(att.color, "ffffffff");
          }
        }
      }
    };

    writeSkinAttachments38(defBuckets);
    body.varint(extraSkins.length, true);
    for (const sk of extraSkins) {
      body.strRef(sk.name);
      const bs = (sk.bones || []).filter(b => boneIdx.has(b));
      body.varint(bs.length, true);
      for (const b of bs) body.varint(boneIdx.get(b), true);
      const sik = (sk.ik || []).filter(c => ikIdx.has(c));
      body.varint(sik.length, true);
      for (const c of sik) body.varint(ikIdx.get(c), true);
      const stf = (sk.transform || []).filter(c => tfIdx.has(c));
      body.varint(stf.length, true);
      for (const c of stf) body.varint(tfIdx.get(c), true);
      const spa = (sk.path || []).filter(c => pathIdx.has(c));
      body.varint(spa.length, true);
      for (const c of spa) body.varint(pathIdx.get(c), true);
      writeSkinAttachments38(skinSlotBuckets(sk));
    }

    const evEntries = Object.entries(doc.events || {});
    const evIdx = new Map(evEntries.map(([n], i) => [n, i]));
    body.varint(evEntries.length, true);
    for (const [name, ev] of evEntries) {
      body.strRef(name);
      body.varint(ev.int || 0, false);
      body.f32(ev.float || 0);
      body.str(ev.string ?? "");
      body.str(ev.audio ?? null);
      if (ev.audio) { body.f32(ev.volume ?? 1); body.f32(ev.balance || 0); }
    }

    const writeCurve38 = (fr) => {
      if (fr.curve === "stepped") { body.u8(1); return; }
      let cx1, cy1, cx2, cy2;
      if (typeof fr.curve === "number") {
        cx1 = fr.curve; cy1 = fr.c2 ?? 0; cx2 = fr.c3 ?? 1; cy2 = fr.c4 ?? 1;
      } else if (Array.isArray(fr.curve) && fr.curve.length >= 4) {
        [cx1, cy1, cx2, cy2] = fr.curve;
      } else {
        body.u8(0);
        return;
      }
      if (!Number.isFinite(cx1) || !Number.isFinite(cy1) || !Number.isFinite(cx2) || !Number.isFinite(cy2)) {
        body.u8(0);
        return;
      }
      body.u8(2);
      body.f32(Math.max(0, Math.min(1, cx1)));
      body.f32(cy1);
      body.f32(Math.max(0, Math.min(1, cx2)));
      body.f32(cy2);
    };

    const animEntries = Object.entries(doc.animations || {});
    body.varint(animEntries.length, true);
    for (const [animName, anim] of animEntries) {
      body.str(animName);

      // 1. Slot timelines
      const slotTls = Object.entries(anim.slots || {})
        .filter(([sName]) => slotIdx.has(sName))
        .map(([sName, sMap]) => [
          sName,
          Object.entries(sMap || {}).filter(([tk, fr]) => (tk === "attachment" || tk === "color" || tk === "twoColor") && Array.isArray(fr) && fr.length > 0),
        ])
        .filter(([, tracks]) => tracks.length > 0);
      body.varint(slotTls.length, true);
      for (const [sName, tracks] of slotTls) {
        body.varint(slotIdx.get(sName), true);
        body.varint(tracks.length, true);
        for (const [tName, frames] of tracks) {
          const fc = frames.length;
          if (tName === "attachment") {
            body.u8(0); body.varint(fc, true);
            for (const fr of frames) { body.f32(fr.time || 0); body.strRef(fr.name ?? null); }
          } else if (tName === "color") {
            body.u8(1); body.varint(fc, true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              body.rgba(frames[fi].color, "ffffffff");
              if (fi + 1 < fc) writeCurve38(frames[fi]);
            }
          } else {
            body.u8(2); body.varint(fc, true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              body.rgba(frames[fi].light, "ffffffff");
              const dk = String(frames[fi].dark || "000000").replace(/^#/, "").padEnd(6, "0");
              body.u8(0);
              body.u8(parseInt(dk.slice(0, 2), 16) || 0);
              body.u8(parseInt(dk.slice(2, 4), 16) || 0);
              body.u8(parseInt(dk.slice(4, 6), 16) || 0);
              if (fi + 1 < fc) writeCurve38(frames[fi]);
            }
          }
        }
      }

      // 2. Bone timelines
      const boneTls = Object.entries(anim.bones || {})
        .filter(([bName]) => boneIdx.has(bName))
        .map(([bName, bMap]) => [
          bName,
          Object.entries(bMap || {}).filter(([tk, fr]) => (tk === "rotate" || tk === "translate" || tk === "scale" || tk === "shear") && Array.isArray(fr) && fr.length > 0),
        ])
        .filter(([, tracks]) => tracks.length > 0);
      body.varint(boneTls.length, true);
      for (const [bName, tracks] of boneTls) {
        body.varint(boneIdx.get(bName), true);
        body.varint(tracks.length, true);
        for (const [tName, frames] of tracks) {
          const fc = frames.length;
          if (tName === "rotate") {
            body.u8(0); body.varint(fc, true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              body.f32(frames[fi].angle ?? frames[fi].value ?? 0);
              if (fi + 1 < fc) writeCurve38(frames[fi]);
            }
          } else {
            const code = tName === "translate" ? 1 : tName === "scale" ? 2 : 3;
            const defV = tName === "scale" ? 1 : 0;
            body.u8(code); body.varint(fc, true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              body.f32(frames[fi].x ?? defV);
              body.f32(frames[fi].y ?? defV);
              if (fi + 1 < fc) writeCurve38(frames[fi]);
            }
          }
        }
      }

      // 3. IK timelines
      const ikTls = Object.entries(anim.ik || {})
        .filter(([cName, fr]) => ikIdx.has(cName) && Array.isArray(fr) && fr.length > 0);
      body.varint(ikTls.length, true);
      for (const [cName, frames] of ikTls) {
        body.varint(ikIdx.get(cName), true);
        const fc = frames.length;
        body.varint(fc, true);
        for (let fi = 0; fi < fc; fi++) {
          const fr = frames[fi];
          body.f32(fr.time || 0);
          body.f32(fr.mix ?? 1);
          body.f32(fr.softness ?? 0);
          body.s8(fr.bendPositive === false ? -1 : 1);
          body.bool(Boolean(fr.compress));
          body.bool(Boolean(fr.stretch));
          if (fi + 1 < fc) writeCurve38(fr);
        }
      }

      // 4. Transform timelines
      const tfTls = Object.entries(anim.transform || {})
        .filter(([cName, fr]) => tfIdx.has(cName) && Array.isArray(fr) && fr.length > 0);
      body.varint(tfTls.length, true);
      for (const [cName, frames] of tfTls) {
        body.varint(tfIdx.get(cName), true);
        const fc = frames.length;
        body.varint(fc, true);
        for (let fi = 0; fi < fc; fi++) {
          const fr = frames[fi];
          body.f32(fr.time || 0);
          body.f32(fr.rotateMix ?? fr.mixRotate ?? 1);
          body.f32(fr.translateMix ?? fr.mixX ?? 1);
          body.f32(fr.scaleMix ?? fr.mixScaleX ?? 1);
          body.f32(fr.shearMix ?? fr.mixShearY ?? 1);
          if (fi + 1 < fc) writeCurve38(fr);
        }
      }

      // 5. Path timelines
      const pathTls = Object.entries(anim.path || anim.paths || {})
        .filter(([cName]) => pathIdx.has(cName))
        .map(([cName, pMap]) => [
          cName,
          Object.entries(pMap || {}).filter(([tk, fr]) => (tk === "position" || tk === "spacing" || tk === "mix") && Array.isArray(fr) && fr.length > 0),
        ])
        .filter(([, tracks]) => tracks.length > 0);
      body.varint(pathTls.length, true);
      for (const [cName, tracks] of pathTls) {
        body.varint(pathIdx.get(cName), true);
        body.varint(tracks.length, true);
        for (const [tName, frames] of tracks) {
          const fc = frames.length;
          if (tName === "mix") {
            body.s8(2); body.varint(fc, true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              body.f32(frames[fi].rotateMix ?? frames[fi].mixRotate ?? 1);
              body.f32(frames[fi].translateMix ?? frames[fi].mixX ?? 1);
              if (fi + 1 < fc) writeCurve38(frames[fi]);
            }
          } else {
            body.s8(tName === "position" ? 0 : 1); body.varint(fc, true);
            for (let fi = 0; fi < fc; fi++) {
              body.f32(frames[fi].time || 0);
              body.f32(frames[fi][tName] ?? frames[fi].value ?? 0);
              if (fi + 1 < fc) writeCurve38(frames[fi]);
            }
          }
        }
      }

      // 6. Deform timelines
      const defTls = [];
      for (const [skName, slObj] of Object.entries(anim.deform || {})) {
        if (!skinIdx.has(skName)) continue;
        const slotGroups = [];
        for (const [slName, attObj] of Object.entries(slObj || {})) {
          if (!slotIdx.has(slName)) continue;
          const items = Object.entries(attObj || {}).filter(([, fr]) => Array.isArray(fr) && fr.length > 0);
          if (items.length > 0) slotGroups.push([slName, items]);
        }
        if (slotGroups.length > 0) defTls.push([skName, slotGroups]);
      }
      body.varint(defTls.length, true);
      for (const [skName, slotGroups] of defTls) {
        body.varint(skinIdx.get(skName), true);
        body.varint(slotGroups.length, true);
        for (const [slName, items] of slotGroups) {
          body.varint(slotIdx.get(slName), true);
          body.varint(items.length, true);
          for (const [attName, frames] of items) {
            body.strRef(attName);
            const fc = frames.length;
            body.varint(fc, true);
            for (let fi = 0; fi < fc; fi++) {
              const fr = frames[fi];
              body.f32(fr.time || 0);
              const vs = fr.vertices || [];
              body.varint(vs.length, true);
              if (vs.length > 0) {
                body.varint(fr.offset || 0, true);
                for (let vi = 0; vi < vs.length; vi++) body.f32(vs[vi]);
              }
              if (fi + 1 < fc) writeCurve38(fr);
            }
          }
        }
      }

      // 7. DrawOrder
      const drawFrames = Array.isArray(anim.drawOrder) ? anim.drawOrder : [];
      body.varint(drawFrames.length, true);
      for (const fr of drawFrames) {
        body.f32(fr.time || 0);
        const offs = (fr.offsets || []).filter(o => slotIdx.has(o.slot));
        body.varint(offs.length, true);
        for (const o of offs) {
          body.varint(slotIdx.get(o.slot), true);
          body.varint(o.offset | 0, true);
        }
      }

      // 8. Events
      const evFrames = (Array.isArray(anim.events) ? anim.events : []).filter(fr => evIdx.has(fr.name));
      body.varint(evFrames.length, true);
      for (const fr of evFrames) {
        body.f32(fr.time || 0);
        const ei = evIdx.get(fr.name);
        const defEv = evEntries[ei]?.[1];
        body.varint(ei, true);
        body.varint((fr.int ?? defEv?.int) || 0, false);
        body.f32((fr.float ?? defEv?.float) || 0);
        const customStr = fr.string !== undefined && fr.string !== (defEv?.string ?? "");
        body.bool(customStr);
        if (customStr) body.str(fr.string);
        if (defEv?.audio) {
          body.f32(fr.volume ?? defEv.volume ?? 1);
          body.f32(fr.balance ?? defEv.balance ?? 0);
        }
      }
    }

    const skel = doc.skeleton || {};
    const hdr = new BinWriter();
    hdr.str(skel.hash || "spine38web");
    hdr.str(skel.spine || "3.8.75");
    hdr.f32(skel.x || 0);
    hdr.f32(skel.y || 0);
    hdr.f32(skel.width || 0);
    hdr.f32(skel.height || 0);
    hdr.bool(Boolean(noness));
    if (noness) {
      hdr.f32(skel.fps ?? 30);
      hdr.str(skel.images ?? "");
      hdr.str(skel.audio ?? "");
    }

    const strTbl = new BinWriter();
    strTbl.varint(body.strings.length, true);
    for (const s of body.strings) strTbl.str(s);

    const p1 = hdr.finish();
    const p2 = strTbl.finish();
    const p3 = body.finish();
    const combined = new Uint8Array(p1.length + p2.length + p3.length);
    combined.set(p1, 0);
    combined.set(p2, p1.length);
    combined.set(p3, p1.length + p2.length);
    return combined;
  }

  // ── Pure-JS Spine Evaluator (Pose, IK, Skins, Batches) ──────────────────────

  function parseRgbaFloats(hex, def = [1, 1, 1, 1]) {
    if (!hex || typeof hex !== "string") return def;
    const c = hex.replace(/^#/, "");
    if (c.length < 6) return def;
    const r = parseInt(c.slice(0, 2), 16) / 255;
    const g = parseInt(c.slice(2, 4), 16) / 255;
    const b = parseInt(c.slice(4, 6), 16) / 255;
    const a = c.length >= 8 ? parseInt(c.slice(6, 8), 16) / 255 : 1;
    return [r, g, b, a];
  }

  function packColorLe(r, g, b, a) {
    const rb = Math.max(0, Math.min(255, Math.round(r * 255)));
    const gb = Math.max(0, Math.min(255, Math.round(g * 255)));
    const bb = Math.max(0, Math.min(255, Math.round(b * 255)));
    const ab = Math.max(0, Math.min(255, Math.round(a * 255)));
    return (((ab << 24) | (bb << 16) | (gb << 8) | rb) >>> 0);
  }

  function evalBezierT(x1, y1, x2, y2, u) {
    if (u <= 0) return 0;
    if (u >= 1) return 1;
    let lo = 0, hi = 1;
    for (let i = 0; i < 12; i++) {
      const t = (lo + hi) * 0.5;
      const omt = 1 - t;
      const x = 3 * omt * omt * t * x1 + 3 * omt * t * t * x2 + t * t * t;
      if (x < u) lo = t; else hi = t;
    }
    const t = (lo + hi) * 0.5;
    const omt = 1 - t;
    return 3 * omt * omt * t * y1 + 3 * omt * t * t * y2 + t * t * t;
  }

  function evalCurveProgress(f0, f1, time, dimIdx = 0) {
    const t0 = f0.time || 0;
    const t1 = f1.time || 0;
    if (t1 <= t0) return 0;
    if (f0.curve === "stepped") return 0;
    const percent = Math.max(0, Math.min(1, (time - t0) / (t1 - t0)));
    if (Array.isArray(f0.curve) && f0.curve.length >= 4) {
      if (f0.curve.length >= 4 * (dimIdx + 1) && f0.curve.length > 4) {
        const cx1 = f0.curve[dimIdx * 4], cy1 = f0.curve[dimIdx * 4 + 1];
        const cx2 = f0.curve[dimIdx * 4 + 2], cy2 = f0.curve[dimIdx * 4 + 3];
        const u = evalBezierT((cx1 - t0) / (t1 - t0), cy1, (cx2 - t0) / (t1 - t0), cy2, percent);
        return u;
      }
      return evalBezierT(f0.curve[0], f0.curve[1], f0.curve[2], f0.curve[3], percent);
    }
    if (typeof f0.curve === "number" && Number.isFinite(f0.curve)) {
      const c1 = f0.curve;
      const c2 = Number.isFinite(f0.c2) ? f0.c2 : 0;
      const c3 = Number.isFinite(f0.c3) ? f0.c3 : 1;
      const c4 = Number.isFinite(f0.c4) ? f0.c4 : 1;
      return evalBezierT(c1, c2, c3, c4, percent);
    }
    return percent;
  }

  function sampleTrack1D(frames, time, key, fallback) {
    if (!frames?.length) return fallback;
    if (time <= (frames[0].time || 0)) return frames[0][key] ?? fallback;
    const last = frames[frames.length - 1];
    if (time >= (last.time || 0)) return last[key] ?? fallback;
    for (let i = 0; i < frames.length - 1; i++) {
      const f0 = frames[i], f1 = frames[i + 1];
      if (time < (f1.time || 0)) {
        const p = evalCurveProgress(f0, f1, time);
        const v0 = f0[key] ?? fallback;
        const v1 = f1[key] ?? fallback;
        return v0 + (v1 - v0) * p;
      }
    }
    return last[key] ?? fallback;
  }

  function sampleRotateTrack(frames, time, setupRot) {
    if (!frames?.length) return setupRot;
    const val = f => f.angle ?? f.value ?? 0;
    if (time <= (frames[0].time || 0)) return setupRot + val(frames[0]);
    const last = frames[frames.length - 1];
    if (time >= (last.time || 0)) return setupRot + val(last);
    for (let i = 0; i < frames.length - 1; i++) {
      const f0 = frames[i], f1 = frames[i + 1];
      if (time < (f1.time || 0)) {
        const p = evalCurveProgress(f0, f1, time);
        const r0 = val(f0), r1 = val(f1);
        const diff = ((((r1 - r0) % 360) + 540) % 360) - 180;
        return setupRot + r0 + diff * p;
      }
    }
    return setupRot + val(last);
  }

  function sampleTrack2D(frames, time, setupX, setupY, multiplicative = false) {
    if (!frames?.length) return [setupX, setupY];
    const getXY = f => [f.x ?? (multiplicative ? 1 : 0), f.y ?? (multiplicative ? 1 : 0)];
    let rx, ry;
    if (time <= (frames[0].time || 0)) [rx, ry] = getXY(frames[0]);
    else {
      const last = frames[frames.length - 1];
      if (time >= (last.time || 0)) [rx, ry] = getXY(last);
      else {
        [rx, ry] = getXY(last);
        for (let i = 0; i < frames.length - 1; i++) {
          const f0 = frames[i], f1 = frames[i + 1];
          if (time < (f1.time || 0)) {
            const p = evalCurveProgress(f0, f1, time);
            const [x0, y0] = getXY(f0), [x1, y1] = getXY(f1);
            rx = x0 + (x1 - x0) * p;
            ry = y0 + (y1 - y0) * p;
            break;
          }
        }
      }
    }
    return multiplicative ? [setupX * rx, setupY * ry] : [setupX + rx, setupY + ry];
  }

  function updateBoneWorld(b, parent) {
    const rad = ((b.rotation + b.shearX) * Math.PI) / 180;
    const rad2 = ((b.rotation + 90 + b.shearY) * Math.PI) / 180;
    const la = Math.cos(rad) * b.scaleX;
    const lc = Math.sin(rad) * b.scaleX;
    const lb = Math.cos(rad2) * b.scaleY;
    const ld = Math.sin(rad2) * b.scaleY;
    if (!parent) {
      b.worldX = b.x; b.worldY = b.y;
      b.a = la; b.b = lb; b.c = lc; b.d = ld;
      return;
    }
    const mode = b.transform || b.inherit || "normal";
    if (mode === "normal") {
      b.worldX = parent.worldX + parent.a * b.x + parent.b * b.y;
      b.worldY = parent.worldY + parent.c * b.x + parent.d * b.y;
      b.a = parent.a * la + parent.b * lc;
      b.b = parent.a * lb + parent.b * ld;
      b.c = parent.c * la + parent.d * lc;
      b.d = parent.c * lb + parent.d * ld;
    } else if (mode === "onlyTranslation") {
      b.worldX = parent.worldX + parent.a * b.x + parent.b * b.y;
      b.worldY = parent.worldY + parent.c * b.x + parent.d * b.y;
      b.a = la; b.b = lb; b.c = lc; b.d = ld;
    } else {
      b.worldX = parent.worldX + parent.a * b.x + parent.b * b.y;
      b.worldY = parent.worldY + parent.c * b.x + parent.d * b.y;
      const ps = Math.hypot(parent.a, parent.c) || 1;
      const pa = parent.a / ps, pc = parent.c / ps;
      b.a = pa * la - pc * lc;
      b.b = pa * lb - pc * ld;
      b.c = pc * la + pa * lc;
      b.d = pc * lb + pa * ld;
    }
  }

  function applyIk1(bone, target, mix, bonesByIndex) {
    const parent = bone.parent_index !== null ? bonesByIndex[bone.parent_index] : null;
    const pa = parent ? parent.a : 1, pb = parent ? parent.b : 0;
    const pc = parent ? parent.c : 0, pd = parent ? parent.d : 1;
    const targetRot = Math.atan2(target.worldY - bone.worldY, target.worldX - bone.worldX);
    const curRot = Math.atan2(bone.c, bone.a);
    let diff = ((((targetRot - curRot) * 180 / Math.PI) % 360) + 540) % 360 - 180;
    bone.rotation += diff * mix;
    updateBoneWorld(bone, parent);
    void pa; void pb; void pc; void pd;
  }

  function applyIk2(parentB, childB, target, mix, bendDir, bonesByIndex) {
    if (mix === 0) return;
    const px = parentB.worldX, py = parentB.worldY;
    const l1 = Math.max(0.001, parentB.length * Math.hypot(parentB.a, parentB.c));
    const l2 = Math.max(0.001, childB.length * Math.hypot(childB.a, childB.c));
    const tx = target.worldX - px, ty = target.worldY - py;
    const dd = tx * tx + ty * ty;
    const baseAngle = Math.atan2(ty, tx);
    let cosAngle2 = (dd - l1 * l1 - l2 * l2) / (2 * l1 * l2);
    cosAngle2 = Math.max(-1, Math.min(1, cosAngle2));
    const a2 = Math.acos(cosAngle2) * (bendDir >= 0 ? 1 : -1);
    const adj1 = Math.atan2(l2 * Math.sin(a2), l1 + l2 * Math.cos(a2));
    const a1World = baseAngle - adj1;

    const pParent = parentB.parent_index !== null ? bonesByIndex[parentB.parent_index] : null;
    const curA1 = Math.atan2(parentB.c, parentB.a);
    const d1 = ((((a1World - curA1) * 180 / Math.PI) % 360) + 540) % 360 - 180;
    parentB.rotation += d1 * mix;
    updateBoneWorld(parentB, pParent);
    updateBoneWorld(childB, parentB);

    const curA2World = Math.atan2(childB.c, childB.a);
    const targetA2World = a1World + a2;
    const d2 = ((((targetA2World - curA2World) * 180 / Math.PI) % 360) + 540) % 360 - 180;
    childB.rotation += d2 * mix;
    updateBoneWorld(childB, parentB);
  }

  function evaluateSessionPose(session, animName = null, time = 0, overrides = null) {
    const doc = session.sourceJson;
    const jsonBones = doc?.bones || [];
    const boneIdx = new Map(jsonBones.map((b, i) => [b.name, i]));
    const bones = jsonBones.map((b, i) => ({
      name: b.name,
      parent_index: b.parent && boneIdx.has(b.parent) ? boneIdx.get(b.parent) : null,
      length: Number(b.length || 0),
      x: Number(b.x || 0),
      y: Number(b.y || 0),
      rotation: Number(b.rotation || 0),
      scale_x: b.scaleX !== undefined ? Number(b.scaleX) : 1,
      scale_y: b.scaleY !== undefined ? Number(b.scaleY) : 1,
      scaleX: b.scaleX !== undefined ? Number(b.scaleX) : 1,
      scaleY: b.scaleY !== undefined ? Number(b.scaleY) : 1,
      shearX: Number(b.shearX || 0),
      shearY: Number(b.shearY || 0),
      transform: b.transform || b.inherit || "normal",
      color: b.color || null,
      ik: false,
      worldX: 0, worldY: 0, a: 1, b: 0, c: 0, d: 1,
    }));

    const anim = animName && doc?.animations?.[animName] ? doc.animations[animName] : null;
    if (anim?.bones) {
      for (const [bname, tracks] of Object.entries(anim.bones)) {
        const idx = boneIdx.get(bname);
        if (idx === undefined) continue;
        const b = bones[idx];
        const sb = jsonBones[idx];
        if (tracks.rotate) b.rotation = sampleRotateTrack(tracks.rotate, time, Number(sb.rotation || 0));
        if (tracks.translate) {
          const [nx, ny] = sampleTrack2D(tracks.translate, time, Number(sb.x || 0), Number(sb.y || 0), false);
          b.x = nx; b.y = ny;
        } else {
          if (tracks.translatex) b.x = Number(sb.x || 0) + sampleTrack1D(tracks.translatex, time, "value", 0);
          if (tracks.translatey) b.y = Number(sb.y || 0) + sampleTrack1D(tracks.translatey, time, "value", 0);
        }
        if (tracks.scale) {
          const [sx, sy] = sampleTrack2D(tracks.scale, time, Number(sb.scaleX ?? 1), Number(sb.scaleY ?? 1), true);
          b.scaleX = sx; b.scaleY = sy; b.scale_x = sx; b.scale_y = sy;
        } else {
          if (tracks.scalex) {
            const sx = Number(sb.scaleX ?? 1) * sampleTrack1D(tracks.scalex, time, "value", 1);
            b.scaleX = sx; b.scale_x = sx;
          }
          if (tracks.scaley) {
            const sy = Number(sb.scaleY ?? 1) * sampleTrack1D(tracks.scaley, time, "value", 1);
            b.scaleY = sy; b.scale_y = sy;
          }
        }
        if (tracks.shear) {
          const [hx, hy] = sampleTrack2D(tracks.shear, time, Number(sb.shearX || 0), Number(sb.shearY || 0), false);
          b.shearX = hx; b.shearY = hy;
        } else {
          if (tracks.shearx) b.shearX = Number(sb.shearX || 0) + sampleTrack1D(tracks.shearx, time, "value", 0);
          if (tracks.sheary) b.shearY = Number(sb.shearY || 0) + sampleTrack1D(tracks.sheary, time, "value", 0);
        }
      }
    }

    if (overrides) {
      for (const ov of overrides) {
        const idx = boneIdx.get(ov.bone);
        if (idx === undefined) continue;
        const b = bones[idx];
        b.x = ov.x; b.y = ov.y; b.rotation = ov.rotation;
        b.scaleX = ov.scale_x; b.scaleY = ov.scale_y;
        b.scale_x = ov.scale_x; b.scale_y = ov.scale_y;
      }
    }

    for (let i = 0; i < bones.length; i++) {
      const p = bones[i].parent_index !== null ? bones[bones[i].parent_index] : null;
      updateBoneWorld(bones[i], p);
    }

    const updateDescendantsWorld = () => {
      for (let i = 0; i < bones.length; i++) {
        const p = bones[i].parent_index !== null ? bones[bones[i].parent_index] : null;
        updateBoneWorld(bones[i], p);
      }
    };
    const sampleStepBool = (frames, fallback) => {
      if (!Array.isArray(frames) || !frames.length) return fallback;
      if (time <= (frames[0].time || 0) + 1e-6) return frames[0].bendPositive ?? fallback;
      let val = frames[0].bendPositive ?? fallback;
      for (let i = 1; i < frames.length; i++) {
        if (time + 1e-6 >= (frames[i].time || 0)) val = frames[i].bendPositive ?? val;
        else break;
      }
      return val;
    };
    const sampleTfMix = (frames, key, defVal) => {
      if (!Array.isArray(frames) || !frames.length) return defVal;
      if (time <= (frames[0].time || 0) + 1e-6) return frames[0][key] ?? 1;
      for (let i = 0; i < frames.length - 1; i++) {
        const f0 = frames[i], f1 = frames[i + 1];
        if (time <= (f1.time || 0) + 1e-6) {
          const p = evalCurveProgress(f0, f1, time);
          const v0 = f0[key] ?? 1, v1 = f1[key] ?? 1;
          return v0 + (v1 - v0) * p;
        }
      }
      return frames[frames.length - 1][key] ?? 1;
    };
    const orderedConstraints = [];
    (doc?.ik || []).forEach((c, idx) => {
      orderedConstraints.push({ kind: "ik", ord: Number.isFinite(c.order) ? c.order : idx, c });
    });
    const ikCount = (doc?.ik || []).length;
    (doc?.transform || []).forEach((c, idx) => {
      orderedConstraints.push({ kind: "transform", ord: Number.isFinite(c.order) ? c.order : (ikCount + idx), c });
    });
    orderedConstraints.sort((a, b) => a.ord - b.ord);
    for (const entry of orderedConstraints) {
      const c = entry.c;
      if (entry.kind === "ik") {
        const target = bones[boneIdx.get(c.target)];
        const cb = (c.bones || []).map(n => bones[boneIdx.get(n)]).filter(Boolean);
        if (!target || !cb.length) continue;
        for (const b of cb) b.ik = true;
        const ikFrames = anim?.ik?.[c.name];
        const mix = ikFrames ? sampleTrack1D(ikFrames, time, "mix", c.mix ?? 1) : (c.mix ?? 1);
        const bendPos = ikFrames ? sampleStepBool(ikFrames, c.bendPositive !== false) : (c.bendPositive !== false);
        if (cb.length === 1) applyIk1(cb[0], target, mix, bones);
        else if (cb.length >= 2) applyIk2(cb[0], cb[1], target, mix, bendPos ? 1 : -1, bones);
        updateDescendantsWorld();
        continue;
      }
      const target = bones[boneIdx.get(c.target)];
      const cb = (c.bones || []).map(n => bones[boneIdx.get(n)]).filter(Boolean);
      if (!target || !cb.length) continue;
      const tfFrames = anim?.transform?.[c.name];
      const rMix = tfFrames ? sampleTfMix(tfFrames, "rotateMix", c.rotateMix ?? 1) : (c.rotateMix ?? 1);
      const tMix = tfFrames ? sampleTfMix(tfFrames, "translateMix", c.translateMix ?? 1) : (c.translateMix ?? 1);
      const sMix = tfFrames ? sampleTfMix(tfFrames, "scaleMix", c.scaleMix ?? 1) : (c.scaleMix ?? 1);
      if (Math.abs(rMix) < 1e-6 && Math.abs(tMix) < 1e-6 && Math.abs(sMix) < 1e-6) continue;
      const ta = target.a, tb = target.b, tc = target.c, td = target.d;
      const offRot = ((c.offsetRotation || 0) * Math.PI) / 180;
      const offX = c.offsetX || 0, offY = c.offsetY || 0;
      for (const bone of cb) {
        if (rMix > 1e-6) {
          const rr = Math.atan2(tc, ta) + offRot;
          const rCur = Math.atan2(bone.c, bone.a);
          const diff = Math.atan2(Math.sin(rr - rCur), Math.cos(rr - rCur)) * rMix;
          const cos = Math.cos(diff), sin = Math.sin(diff);
          const a = bone.a, b = bone.b, c0 = bone.c, d = bone.d;
          bone.a = a * cos - c0 * sin;
          bone.b = b * cos - d * sin;
          bone.c = a * sin + c0 * cos;
          bone.d = b * sin + d * cos;
        }
        if (tMix > 1e-6) {
          const tx = target.worldX + ta * offX + tb * offY;
          const ty = target.worldY + tc * offX + td * offY;
          bone.worldX += (tx - bone.worldX) * tMix;
          bone.worldY += (ty - bone.worldY) * tMix;
        }
      }
      updateDescendantsWorld();
    }

    // Build active skin attachment resolver
    const skinsArr = Array.isArray(doc?.skins)
      ? doc.skins
      : Object.entries(doc?.skins || {}).map(([name, attachments]) => ({ name, attachments }));
    const skinMap = new Map(skinsArr.map(s => [s.name, s.attachments || {}]));
    const searchSkins = [...session.activeSkins.filter(n => n !== "default"), "default"];

    const findAttachment = (slotName, attName) => {
      for (const sk of searchSkins) {
        const atts = skinMap.get(sk)?.[slotName];
        if (atts && atts[attName]) return { skin: sk, att: atts[attName] };
      }
      return null;
    };

    const slots = doc?.slots || [];
    let drawSlots = slots.map((s, i) => ({ ...s, _idx: i }));
    const rawDrawOrderTl = anim?.drawOrder || anim?.draworder;
    if (rawDrawOrderTl?.length) {
      let activeFrame = null;
      for (const fr of rawDrawOrderTl) {
        if ((fr.time || 0) <= time + 1e-5) activeFrame = fr;
      }
      if (activeFrame?.offsets?.length) {
        const setupNames = slots.map(s => s.name);
        const orderIdx = applyDrawOrderOffsetsJs(setupNames, activeFrame.offsets);
        drawSlots = orderIdx.map(i => slots[i]).filter(Boolean);
      }
    }

    const batches = [];
    for (const sl of drawSlots) {
      let attName = sl.attachment ?? null;
      const slTracks = anim?.slots?.[sl.name];
      if (slTracks?.attachment?.length) {
        attName = sl.attachment ?? null;
        for (const fr of slTracks.attachment) {
          if ((fr.time || 0) <= time + 1e-5) attName = fr.name ?? null;
        }
      }
      if (!attName) continue;
      let col = parseRgbaFloats(sl.color, [1, 1, 1, 1]);
      if (slTracks?.color?.length) {
        const frames = slTracks.color;
        if (time <= (frames[0].time || 0)) col = parseRgbaFloats(frames[0].color);
        else if (time >= (frames[frames.length - 1].time || 0)) col = parseRgbaFloats(frames[frames.length - 1].color);
        else {
          for (let i = 0; i < frames.length - 1; i++) {
            const f0 = frames[i], f1 = frames[i + 1];
            if (time < (f1.time || 0)) {
              const p = evalCurveProgress(f0, f1, time);
              const c0 = parseRgbaFloats(f0.color), c1 = parseRgbaFloats(f1.color);
              col = c0.map((v, k) => v + (c1[k] - v) * p);
              break;
            }
          }
        }
      }

      const found = findAttachment(sl.name, attName);
      if (!found) continue;
      let att = found.att;
      let attType = att.type || "region";
      let deformOwnerSkin = found.skin;
      let deformOwnerAtt = attName;
      if (attType === "linkedmesh") {
        const parentSkin = att.skin || "default";
        const parentName = att.parent || att.source;
        const parentAtt = parentName ? skinMap.get(parentSkin)?.[sl.name]?.[parentName] : null;
        if (att.deform !== false && att.timelines !== false && parentName) {
          deformOwnerSkin = parentSkin;
          deformOwnerAtt = parentName;
        }
        if (parentAtt) att = { ...parentAtt, ...att, uvs: parentAtt.uvs, triangles: parentAtt.triangles, vertices: parentAtt.vertices, hull: parentAtt.hull, type: "mesh" };
        attType = "mesh";
      }

      const bone = bones[boneIdx.get(sl.bone)];
      if (!bone) continue;

      const regKey = att.path || att.name || attName;
      const regMap = session.atlasDoc?.regionMap;
      const regHit = regMap?.get(regKey) || (regKey.toLowerCase().endsWith(".png") ? regMap?.get(regKey.slice(0, -4)) : null);
      const pageIndex = regHit ? regHit.pageIndex : 0;
      const reg = regHit?.region;
      const page = regHit ? session.atlasDoc.pages[pageIndex] : null;
      const pw = page?.width || 1, ph = page?.height || 1;
      const rot90 = reg ? (reg.rotate === 90) : false;
      const u = reg ? reg.x / pw : 0;
      const v = reg ? reg.y / ph : 0;
      const u2 = reg ? (reg.x + (rot90 ? reg.height : reg.width)) / pw : 1;
      const v2 = reg ? (reg.y + (rot90 ? reg.width : reg.height)) / ph : 1;

      const attCol = parseRgbaFloats(att.color, [1, 1, 1, 1]);
      const packed = packColorLe(col[0] * attCol[0], col[1] * attCol[1], col[2] * attCol[2], col[3] * attCol[3]);
      const blendMode = Math.max(0, BLEND_NAMES.indexOf(sl.blend || "normal"));

      if (attType === "region") {
        const w = Number(att.width || reg?.origWidth || reg?.width || 32);
        const h = Number(att.height || reg?.origHeight || reg?.height || 32);
        const rw = reg ? reg.width : w;
        const rh = reg ? reg.height : h;
        const ow = reg ? (reg.origWidth || rw) : w;
        const oh = reg ? (reg.origHeight || rh) : h;
        const ox = reg ? reg.offsetX : 0;
        const oy = reg ? reg.offsetY : 0;
        const sx = (att.scaleX ?? 1) * (w / ow);
        const sy = (att.scaleY ?? 1) * (h / oh);
        const lx = (-w / 2) * (att.scaleX ?? 1) + ox * sx;
        const ly = (-h / 2) * (att.scaleY ?? 1) + oy * sy;
        const lx2 = lx + rw * sx;
        const ly2 = ly + rh * sy;
        const rad = ((att.rotation || 0) * Math.PI) / 180;
        const cosR = Math.cos(rad), sinR = Math.sin(rad);
        const ax = att.x || 0, ay = att.y || 0;

        const blx = lx * cosR - ly * sinR + ax, bly = lx * sinR + ly * cosR + ay;
        const ulx = lx * cosR - ly2 * sinR + ax, uly = lx * sinR + ly2 * cosR + ay;
        const urx = lx2 * cosR - ly2 * sinR + ax, ury = lx2 * sinR + ly2 * cosR + ay;
        const brx = lx2 * cosR - ly * sinR + ax, bry = lx2 * sinR + ly * cosR + ay;

        const toWorld = (px, py) => ({
          x: bone.worldX + bone.a * px + bone.b * py,
          y: bone.worldY + bone.c * px + bone.d * py,
        });
        const pBR = toWorld(brx, bry);
        const pBL = toWorld(blx, bly);
        const pUL = toWorld(ulx, uly);
        const pUR = toWorld(urx, ury);

        // Match spine-cpp RegionAttachment::computeWorldVertices & setUVs index-for-index
        const uvs = rot90
          ? [[u2, v], [u2, v2], [u, v2], [u, v]]
          : [[u2, v2], [u, v2], [u, v], [u2, v]];

        batches.push({
          page_index: pageIndex,
          blend_mode: blendMode,
          slot_name: sl.name,
          attachment_name: attName,
          is_mesh: false,
          vertices: [
            { x: pBR.x, y: pBR.y, u: uvs[0][0], v: uvs[0][1], color: packed },
            { x: pBL.x, y: pBL.y, u: uvs[1][0], v: uvs[1][1], color: packed },
            { x: pUL.x, y: pUL.y, u: uvs[2][0], v: uvs[2][1], color: packed },
            { x: pUR.x, y: pUR.y, u: uvs[3][0], v: uvs[3][1], color: packed },
          ],
          indices: [0, 1, 2, 2, 3, 0],
        });
      } else if (attType === "mesh" && Array.isArray(att.uvs) && Array.isArray(att.triangles)) {
        const vc = Math.floor(att.uvs.length / 2);
        const vertsRaw = att.vertices || [];
        const weighted = vertsRaw.length > vc * 2;
        const deformFrames = anim?.deform?.[found.skin]?.[sl.name]?.[attName]
          || anim?.deform?.[deformOwnerSkin]?.[sl.name]?.[deformOwnerAtt];
        let deformDelta = null;
        if (Array.isArray(deformFrames) && deformFrames.length) {
          let defLen = vc * 2;
          if (weighted) {
            let dp = 0, inf = 0;
            while (dp < vertsRaw.length) {
              const c = vertsRaw[dp] | 0;
              inf += c;
              dp += 1 + c * 4;
            }
            defLen = inf * 2;
          }
          const evalDeformAt = (fr) => {
            const arr = new Float32Array(defLen);
            const vs = fr?.vertices;
            if (Array.isArray(vs) && vs.length) {
              const off = fr.offset | 0;
              for (let k = 0; k < vs.length && (off + k) < arr.length; k++) arr[off + k] = vs[k];
            }
            return arr;
          };
          if (time <= (deformFrames[0].time || 0)) deformDelta = evalDeformAt(deformFrames[0]);
          else if (time >= (deformFrames[deformFrames.length - 1].time || 0)) deformDelta = evalDeformAt(deformFrames[deformFrames.length - 1]);
          else {
            for (let di = 0; di < deformFrames.length - 1; di++) {
              const f0 = deformFrames[di], f1 = deformFrames[di + 1];
              if (time < (f1.time || 0)) {
                const p = evalCurveProgress(f0, f1, time);
                const d0 = evalDeformAt(f0), d1 = evalDeformAt(f1);
                deformDelta = new Float32Array(d0.length);
                for (let k = 0; k < d0.length; k++) deformDelta[k] = d0[k] + (d1[k] - d0[k]) * p;
                break;
              }
            }
          }
        }
        const deg = reg?.rotate || 0;
        const rU = u, rV = v, rU2 = u2, rV2 = v2;
        const rw = reg ? reg.width : 1, rh = reg ? reg.height : 1;
        const ow = reg ? (reg.origWidth || rw) : rw, oh = reg ? (reg.origHeight || rh) : rh;
        const ox = reg ? reg.offsetX : 0, oy = reg ? reg.offsetY : 0;

        const outVerts = [];
        let p = 0;
        let defCursor = 0;
        for (let k = 0; k < vc; k++) {
          let wx = 0, wy = 0;
          if (!weighted) {
            const lx = (vertsRaw[k * 2] || 0) + (deformDelta ? deformDelta[k * 2] || 0 : 0);
            const ly = (vertsRaw[k * 2 + 1] || 0) + (deformDelta ? deformDelta[k * 2 + 1] || 0 : 0);
            wx = bone.worldX + bone.a * lx + bone.b * ly;
            wy = bone.worldY + bone.c * lx + bone.d * ly;
          } else {
            const bc = vertsRaw[p++] | 0;
            for (let j = 0; j < bc; j++) {
              const bi = vertsRaw[p++] | 0;
              const bx = (vertsRaw[p++] || 0) + (deformDelta ? deformDelta[defCursor] || 0 : 0);
              const by = (vertsRaw[p++] || 0) + (deformDelta ? deformDelta[defCursor + 1] || 0 : 0);
              const w = vertsRaw[p++] || 0;
              defCursor += 2;
              const bb = bones[bi] || bone;
              wx += (bb.worldX + bb.a * bx + bb.b * by) * w;
              wy += (bb.worldY + bb.c * bx + bb.d * by) * w;
            }
          }
          const ru = att.uvs[k * 2] || 0, rv = att.uvs[k * 2 + 1] || 0;
          let tu = ru, tv = rv;
          if (reg) {
            if (deg === 90) {
              const tw = rh / Math.max(1e-6, rU2 - rU), th = rw / Math.max(1e-6, rV2 - rV);
              const bu = rU - (oh - oy - rh) / tw, bv = rV - (ow - ox - rw) / th;
              tu = bu + rv * (oh / tw);
              tv = bv + (1 - ru) * (ow / th);
            } else if (deg === 180) {
              const tw = rw / Math.max(1e-6, rU2 - rU), th = rh / Math.max(1e-6, rV2 - rV);
              const bu = rU - (ow - ox - rw) / tw, bv = rV - oy / th;
              tu = bu + (1 - ru) * (ow / tw);
              tv = bv + (1 - rv) * (oh / th);
            } else if (deg === 270) {
              const tw = rw / Math.max(1e-6, rU2 - rU), th = rh / Math.max(1e-6, rV2 - rV);
              const bu = rU - oy / tw, bv = rV - ox / th;
              tu = bu + (1 - rv) * (oh / tw);
              tv = bv + ru * (ow / th);
            } else {
              const tw = rw / Math.max(1e-6, rU2 - rU), th = rh / Math.max(1e-6, rV2 - rV);
              const bu = rU - ox / tw, bv = rV - (oh - oy - rh) / th;
              tu = bu + ru * (ow / tw);
              tv = bv + rv * (oh / th);
            }
          }
          outVerts.push({ x: wx, y: wy, u: tu, v: tv, color: packed });
        }
        batches.push({
          page_index: pageIndex,
          blend_mode: blendMode,
          slot_name: sl.name,
          attachment_name: attName,
          is_mesh: true,
          vertices: outVerts,
          indices: att.triangles,
        });
      }
    }

    const boneInfos = bones.map(b => ({
      name: b.name,
      parent_index: b.parent_index,
      length: b.length,
      x: b.x,
      y: b.y,
      rotation: b.rotation,
      scale_x: b.scaleX,
      scale_y: b.scaleY,
      world_x: b.worldX,
      world_y: b.worldY,
      a: b.a,
      b: b.b,
      c: b.c,
      d: b.d,
      color: b.color,
      ik: b.ik,
    }));

    return { batches, bones: boneInfos };
  }

  // ── Session Summary & JSON Editors ──────────────────────────────────────────

  function computeAnimDuration(anim) {
    let maxT = 0;
    const scan = node => {
      if (Array.isArray(node)) {
        for (const item of node) {
          if (item && typeof item === "object" && typeof item.time === "number") {
            maxT = Math.max(maxT, item.time);
          }
        }
      } else if (node && typeof node === "object") {
        for (const v of Object.values(node)) scan(v);
      }
    };
    scan(anim);
    return maxT;
  }

  function activeNativeDocJs(session) {
    if (session?.sourceVersion === "4.3" && session?.sourceV43Json) return session.sourceV43Json;
    if (session?.sourceVersion === "4.1" && session?.sourceV41Json) return session.sourceV41Json;
    return session?.sourceJson;
  }

  function effectiveAttNameJs(attKey, att) {
    const raw = typeof att?.name === "string" ? att.name.trim() : "";
    return raw || attKey;
  }

  function effectiveRegionNameJs(attKey, att) {
    const raw = typeof att?.path === "string" ? att.path.trim() : "";
    return raw || effectiveAttNameJs(attKey, att);
  }

  function isWeightedMeshObjJs(att) {
    if (!att || typeof att !== "object") return false;
    if (Array.isArray(att.bones) && att.bones.length > 0) return true;
    const vertLen = Array.isArray(att.vertices) ? att.vertices.length : 0;
    const uvLen = Array.isArray(att.uvs) ? att.uvs.length : 0;
    return (uvLen > 0 && vertLen !== uvLen) || vertLen % 2 !== 0;
  }

  function isWeightedVerticesForObjJs(att) {
    if (!att || typeof att !== "object") return false;
    const kind = att.type || (Array.isArray(att.triangles) ? "mesh" : "region");
    if (kind === "mesh") return isWeightedMeshObjJs(att);
    if (kind === "boundingbox" || kind === "path" || kind === "clipping") {
      if (Array.isArray(att.bones) && att.bones.length > 0) return true;
      const vertLen = Array.isArray(att.vertices) ? att.vertices.length : 0;
      const vc = Number(att.vertexCount ?? Math.floor(vertLen / 2));
      return vertLen > vc * 2;
    }
    return false;
  }

  function buildSummary(session) {
    const doc = session.sourceJson;
    const nativeDoc = activeNativeDocJs(session) || doc;
    const pose = evaluateSessionPose(session);
    const setupPose = evaluateSessionPose({ ...session, activeSkins: [] });
    const boneTransforms = {};
    for (const b of nativeDoc.bones || []) {
      boneTransforms[b.name] = b.inherit || b.transform || "normal";
    }
    const slots = (doc.slots || []).map(sl => {
      const c = parseRgbaFloats(sl.color, [1, 1, 1, 1]);
      return {
        name: sl.name,
        bone_name: sl.bone || "",
        attachment_name: sl.attachment ?? null,
        color: { r: c[0], g: c[1], b: c[2], a: c[3] },
      };
    });

    const skinsRaw = Array.isArray(nativeDoc.skins)
      ? nativeDoc.skins
      : Object.entries(nativeDoc.skins || {}).map(([name, attachments]) => ({ name, attachments }));
    const skinAttachments = [];
    const attachmentDetails = [];
    const meshes = [];
    const skins = skinsRaw.map(sk => {
      const attsMap = sk.attachments || {};
      const slotList = Object.keys(attsMap).sort().map(slotName => {
        const attNames = Object.keys(attsMap[slotName] || {}).sort();
        for (const attName of attNames) {
          const att = attsMap[slotName][attName] || {};
          const kind = att.type || "region";
          const actualName = typeof att.name === "string" && att.name.trim() ? att.name.trim() : null;
          const resolvedPath = effectiveRegionNameJs(attName, att);
          const weighted = isWeightedVerticesForObjJs(att);
          skinAttachments.push({
            skin_name: sk.name,
            slot_name: slotName,
            attachment_name: attName,
            attachment_type: kind,
          });
          attachmentDetails.push({
            skin: sk.name,
            slot: slotName,
            name: attName,
            actual_name: actualName,
            resolved_path: resolvedPath,
            weighted,
            kind,
            path: att.path ?? null,
            color: att.color ?? null,
            export: att.export !== false,
            x: Number(att.x || 0),
            y: Number(att.y || 0),
            rotation: Number(att.rotation || 0),
            scale_x: att.scaleX !== undefined ? Number(att.scaleX) : 1,
            scale_y: att.scaleY !== undefined ? Number(att.scaleY) : 1,
          });
          if (kind === "mesh" || kind === "linkedmesh") {
            const isLinked = kind === "linkedmesh";
            const vc = Array.isArray(att.uvs) ? Math.floor(att.uvs.length / 2) : Math.floor((att.vertices?.length || 0) / 2);
            const raw = att.vertices || [];
            const weightedMesh = !isLinked && isWeightedMeshObjJs(att);
            const editable = !isLinked && !weightedMesh && raw.length > 0 && raw.length === vc * 2;
            const pairs = [];
            if (editable) {
              for (let i = 0; i + 1 < raw.length; i += 2) pairs.push([raw[i], raw[i + 1]]);
            }
            const uvPairs = [];
            if (Array.isArray(att.uvs)) {
              for (let i = 0; i + 1 < att.uvs.length; i += 2) uvPairs.push([att.uvs[i], att.uvs[i + 1]]);
            }
            const hull = Math.min(Number(att.hull) || vc, vc);
            const userEdges = [];
            if (Array.isArray(att.edges)) {
              const seenE = new Set();
              for (let i = 0; i + 1 < att.edges.length; i += 2) {
                const a = Math.floor(Number(att.edges[i]) / 2);
                const b = Math.floor(Number(att.edges[i + 1]) / 2);
                const isHull = hull >= 3 && a < hull && b < hull && ((a + 1) % hull === b || (b + 1) % hull === a);
                if (a < vc && b < vc && a !== b && !isHull) {
                  const u = Math.min(a, b);
                  const v = Math.max(a, b);
                  const k = `${u}:${v}`;
                  if (!seenE.has(k)) {
                    seenE.add(k);
                    userEdges.push([u, v]);
                  }
                }
              }
            }
            meshes.push({
              id: `${sk.name}::${slotName}::${attName}`,
              skin: sk.name,
              slot: slotName,
              name: attName,
              vertex_count: vc,
              editable,
              vertices: pairs,
              uvs: uvPairs,
              triangles: Array.isArray(att.triangles) ? att.triangles.map(Number) : [],
              hull,
              edges: userEdges,
              width: Number(att.width || 0),
              height: Number(att.height || 0),
              is_linked: isLinked,
              parent_mesh: isLinked ? (att.parent || null) : null,
              weighted: weightedMesh,
              x: Number(att.x || 0),
              y: Number(att.y || 0),
              rotation: Number(att.rotation || 0),
              scale_x: att.scaleX !== undefined ? Number(att.scaleX) : 1,
              scale_y: att.scaleY !== undefined ? Number(att.scaleY) : 1,
            });
          }
        }
        return { name: slotName, attachments: attNames };
      });
      return {
        name: sk.name,
        slots: slotList,
        attachment_count: slotList.reduce((acc, s) => acc + s.attachments.length, 0),
        attachments_available: true,
      };
    });

    const animations = Object.entries(doc.animations || {}).map(([name, anim]) => ({
      name,
      duration: computeAnimDuration(anim),
    }));

    const constraints = [];
    if (Array.isArray(nativeDoc?.constraints)) {
      for (const c of nativeDoc.constraints) {
        const kind = c?.type;
        if (!kind || !c?.name) continue;
        const target = kind === "transform"
          ? (c.source ?? c.target ?? null)
          : kind === "path"
            ? (c.slot ?? c.target ?? null)
            : kind === "ik"
              ? (c.target ?? null)
              : null;
        const bonesList = Array.isArray(c.bones)
          ? [...c.bones]
          : (kind === "physics" && c.bone ? [c.bone] : []);
        const fields = Object.entries(c)
          .filter(([k]) => !["type", "name", "target", "source", "slot", "bones", "properties", "bone"].includes(k))
          .map(([name, value]) => ({ name, value }));
        constraints.push({
          id: `${kind}:${c.name}`,
          kind,
          name: c.name,
          target,
          bones: bonesList,
          fields,
        });
      }
    } else {
      for (const kind of ["ik", "transform", "path"]) {
        for (const c of nativeDoc[kind] || doc[kind] || []) {
          const fields = Object.entries(c)
            .filter(([k]) => !["name", "target", "bones", "order"].includes(k))
            .map(([name, value]) => ({ name, value }));
          constraints.push({
            id: `${kind}:${c.name}`,
            kind,
            name: c.name,
            target: c.target ?? null,
            bones: Array.isArray(c.bones) ? [...c.bones] : [],
            fields,
          });
        }
      }
    }

    const timelines = [];
    const walkTl = (val, animName, path) => {
      if (Array.isArray(val)) {
        if (val.length && val.every(x => x && typeof x === "object" && !Array.isArray(x))) {
          timelines.push({
            id: `timeline-${timelines.length}`,
            animation: animName,
            path: [...path],
            label: path.join(" / "),
            keyframe_count: val.length,
            frames: val,
          });
        }
        return;
      }
      if (val && typeof val === "object") {
        for (const [k, child] of Object.entries(val)) {
          walkTl(child, animName, [...path, k]);
        }
      }
    };
    for (const [animName, anim] of Object.entries(nativeDoc.animations || {})) {
      walkTl(anim, animName, []);
    }

    const events = Object.entries(nativeDoc.events || doc.events || {})
      .map(([name, ev]) => ({
        name,
        int_val: ev?.int !== undefined ? Number(ev.int) : undefined,
        float_val: ev?.float !== undefined ? Number(ev.float) : undefined,
        string_val: ev?.string !== undefined ? String(ev.string) : undefined,
      }))
      .sort((a, b) => a.name.localeCompare(b.name));
    const skelStem = String(session.inputPath || "skeleton")
      .split(/[\\/]/)
      .pop()
      .replace(/\.[^.]+$/, "") || "skeleton";
    const imagesPath = nativeDoc?.skeleton?.images || doc?.skeleton?.images || null;

    return {
      source: session.inputPath,
      skeleton_name: skelStem,
      spine_version: session.rawSpineVersion || (session.sourceVersion === "4.3" ? "4.3.26" : session.sourceVersion === "4.1" ? "4.1.24" : "3.8.75"),
      atlas_version: session.atlasVersion || detectAtlasVersion(session.atlasText),
      export_version: session.sourceVersion === "4.3" ? "4.3.26" : session.sourceVersion === "4.1" ? "4.1.24" : "3.8.75",
      editable: true,
      bone_count: pose.bones.length,
      slot_count: slots.length,
      skin_count: skins.length,
      animation_count: animations.length,
      bones: pose.bones,
      setup_bones: setupPose.bones,
      bone_transforms: boneTransforms,
      slots,
      skins,
      skin_attachments: skinAttachments,
      attachment_details: attachmentDetails,
      animations,
      constraints,
      events,
      images_path: imagesPath,
      meshes,
      timelines,
      textures: session.textures.map(t => t.name),
      can_undo: session.undoStack.length > 0,
      can_redo: session.redoStack.length > 0,
    };
  }

  function applyDrawOrderOffsetsJs(setupNames, offsets) {
    const n = setupNames.length;
    if (!n || !offsets || !offsets.length) return Array.from({ length: n }, (_, i) => i);
    const idxByName = new Map(setupNames.map((name, i) => [name, i]));
    const drawOrder = new Array(n).fill(-1);
    const unchanged = [];
    const sorted = [];
    const seenSlot = new Set();
    for (const o of offsets) {
      const si = idxByName.get(o.slot);
      if (si === undefined || seenSlot.has(si)) continue;
      seenSlot.add(si);
      sorted.push([si, Number(o.offset || 0) | 0]);
    }
    sorted.sort((a, b) => a[0] - b[0]);
    let orig = 0;
    for (const [si, off] of sorted) {
      while (orig < si) unchanged.push(orig++);
      const target = Math.max(0, Math.min(n - 1, si + off));
      drawOrder[target] = si;
      orig++;
    }
    while (orig < n) unchanged.push(orig++);
    for (let i = n - 1; i >= 0; i--) {
      if (drawOrder[i] === -1 && unchanged.length) drawOrder[i] = unchanged.pop();
    }
    const out = drawOrder.filter(i => i >= 0);
    if (out.length !== n) {
      const used = new Set(out);
      for (let i = 0; i < n; i++) if (!used.has(i)) out.push(i);
    }
    return out;
  }

  function computeDrawOrderOffsetsJs(slotCount, targetOrder) {
    if (!slotCount || targetOrder.length !== slotCount) return [];
    const pos = new Array(slotCount).fill(0);
    for (let p = 0; p < slotCount; p++) pos[targetOrder[p]] = p;
    const lisLen = new Array(slotCount).fill(1);
    const lisPrev = new Array(slotCount).fill(-1);
    let bestLen = 0, bestEnd = -1;
    for (let p = 0; p < slotCount; p++) {
      for (let q = 0; q < p; q++) {
        if (targetOrder[q] < targetOrder[p] && lisLen[q] + 1 > lisLen[p]) {
          lisLen[p] = lisLen[q] + 1;
          lisPrev[p] = q;
        }
      }
      if (lisLen[p] > bestLen) {
        bestLen = lisLen[p];
        bestEnd = p;
      }
    }
    const unchanged = new Array(slotCount).fill(false);
    for (let cur = bestEnd; cur !== -1; cur = lisPrev[cur]) {
      unchanged[targetOrder[cur]] = true;
    }
    const offsets = [];
    for (let s = 0; s < slotCount; s++) {
      if (!unchanged[s]) offsets.push([s, pos[s] - s]);
    }
    return offsets;
  }

  function visitAllAttachmentsJs(doc, fn) {
    const skinsRaw = Array.isArray(doc?.skins)
      ? doc.skins
      : Object.entries(doc?.skins || {}).map(([name, attachments]) => ({ name, attachments }));
    for (const sk of skinsRaw) {
      const skinName = sk?.name || "default";
      const attsMap = sk?.attachments || {};
      for (const [slotName, slotObj] of Object.entries(attsMap)) {
        if (!slotObj || typeof slotObj !== "object") continue;
        for (const [attKey, attObj] of Object.entries(slotObj)) {
          if (attObj && typeof attObj === "object") fn(skinName, slotName, attKey, attObj);
        }
      }
    }
  }

  function findWeightedBoneUsagesJs(doc, boneIdx) {
    const hits = [];
    visitAllAttachmentsJs(doc, (skinName, slotName, attKey, obj) => {
      if (!isWeightedVerticesForObjJs(obj)) return;
      let used = Array.isArray(obj.bones) && obj.bones.some(bi => Number(bi) === boneIdx);
      if (!used && Array.isArray(obj.vertices)) {
        let cursor = 0;
        const verts = obj.vertices;
        while (cursor < verts.length) {
          const bc = Math.round(Number(verts[cursor] || 0));
          cursor += 1;
          if (bc <= 0 || cursor + bc * 4 > verts.length) break;
          for (let k = 0; k < bc; k++) {
            if (Math.round(Number(verts[cursor])) === boneIdx) {
              used = true;
              break;
            }
            cursor += 4;
          }
          if (used) break;
        }
      }
      if (used) hits.push(`${skinName}/${slotName}/${attKey}`);
    });
    return hits;
  }

  function remapWeightedVertexBonesJs(doc, oldToNew) {
    visitAllAttachmentsJs(doc, (skinName, slotName, attKey, obj) => {
      if (!isWeightedVerticesForObjJs(obj)) return;
      if (Array.isArray(obj.bones)) {
        const nextBones = [];
        for (const bi of obj.bones) {
          const mapped = oldToNew[Number(bi)];
          if (mapped === null || mapped === undefined) {
            throw new Error(`Weighted mesh ${skinName}/${slotName}/${attKey} references a deleted bone.`);
          }
          nextBones.push(mapped);
        }
        obj.bones = nextBones;
      }
      if (Array.isArray(obj.vertices)) {
        const verts = obj.vertices;
        let cursor = 0;
        while (cursor < verts.length) {
          const bc = Math.round(Number(verts[cursor] || 0));
          cursor += 1;
          if (bc <= 0 || cursor + bc * 4 > verts.length) break;
          for (let k = 0; k < bc; k++) {
            const oldBi = Math.round(Number(verts[cursor] ?? -1));
            if (oldBi >= 0 && oldBi < oldToNew.length) {
              const mapped = oldToNew[oldBi];
              if (mapped === null || mapped === undefined) {
                throw new Error(`Weighted mesh ${skinName}/${slotName}/${attKey} references deleted bone index ${oldBi}.`);
              }
              verts[cursor] = mapped;
            }
            cursor += 4;
          }
        }
      }
    });
  }

  function reorderBonesTopologicallyJs(doc) {
    const bones = doc.bones || [];
    const n = bones.length;
    if (n <= 1) return;
    const nameToOld = new Map();
    bones.forEach((b, idx) => nameToOld.set(b.name, idx));
    const indeg = new Array(n).fill(0);
    const children = Array.from({ length: n }, () => []);
    for (let i = 0; i < n; i++) {
      const pName = bones[i].parent;
      if (pName) {
        if (!nameToOld.has(pName)) throw new Error(`Parent bone "${pName}" not found.`);
        const pidx = nameToOld.get(pName);
        if (pidx === i) throw new Error("A bone cannot be its own parent.");
        children[pidx].push(i);
        indeg[i]++;
      }
    }
    const ready = [];
    for (let i = 0; i < n; i++) if (indeg[i] === 0) ready.push(i);
    const order = [];
    while (ready.length > 0) {
      ready.sort((a, b) => a - b);
      const cur = ready.shift();
      order.push(cur);
      for (const ch of children[cur]) {
        indeg[ch]--;
        if (indeg[ch] === 0) ready.push(ch);
      }
    }
    if (order.length !== n) throw new Error("Cannot set parent because it creates a hierarchy cycle.");
    if (order.every((oldIdx, newIdx) => oldIdx === newIdx)) return;
    const oldToNew = new Array(n);
    doc.bones = order.map((oldIdx, newIdx) => {
      oldToNew[oldIdx] = newIdx;
      return bones[oldIdx];
    });
    remapWeightedVertexBonesJs(doc, oldToNew);
  }

  function findDependentLinkedMeshesJs(doc, skinName, slotName, targetKey) {
    const deps = [];
    visitAllAttachmentsJs(doc, (curSkin, curSlot, curKey, obj) => {
      if (obj.type !== "linkedmesh" || curSlot !== slotName) return;
      const targetRef = obj.source ?? obj.parent;
      if (targetRef !== targetKey) return;
      const refSkin = (typeof obj.skin === "string" && obj.skin) ? obj.skin : "default";
      if (refSkin === skinName && !(curSkin === skinName && curKey === targetKey)) {
        deps.push(`${curSkin}/${curSlot}/${curKey}`);
      }
    });
    return deps;
  }

  function updateLinkedMeshesOnRenameJs(doc, skinName, slotName, oldKey, newKey) {
    visitAllAttachmentsJs(doc, (_curSkin, curSlot, _curKey, obj) => {
      if (obj.type !== "linkedmesh" || curSlot !== slotName) return;
      const refSkin = (typeof obj.skin === "string" && obj.skin) ? obj.skin : "default";
      if (refSkin !== skinName) return;
      if (obj.source === oldKey) obj.source = newKey;
      if (obj.parent === oldKey) obj.parent = newKey;
    });
  }

  function pruneDeformTimelinesJs(doc, skinName, slotName, attName, ver) {
    for (const anim of Object.values(doc.animations || {})) {
      if (anim.deform?.[skinName]?.[slotName]?.[attName]) {
        delete anim.deform[skinName][slotName][attName];
        if (!Object.keys(anim.deform[skinName][slotName]).length) delete anim.deform[skinName][slotName];
        if (!Object.keys(anim.deform[skinName]).length) delete anim.deform[skinName];
        if (!Object.keys(anim.deform).length) delete anim.deform;
      }
      if ((ver === "4.3" || ver === "4.1") && anim.attachments?.[skinName]?.[slotName]?.[attName]) {
        delete anim.attachments[skinName][slotName][attName].deform;
        if (!Object.keys(anim.attachments[skinName][slotName][attName]).length) {
          delete anim.attachments[skinName][slotName][attName];
        }
        if (!Object.keys(anim.attachments[skinName][slotName]).length) delete anim.attachments[skinName][slotName];
        if (!Object.keys(anim.attachments[skinName]).length) delete anim.attachments[skinName];
        if (!Object.keys(anim.attachments).length) delete anim.attachments;
      }
    }
  }

  function renameDeformTimelinesJs(anim, skinName, slotName, oldName, newName) {
    if (anim?.deform?.[skinName]?.[slotName]?.[oldName]) {
      anim.deform[skinName][slotName][newName] = anim.deform[skinName][slotName][oldName];
      delete anim.deform[skinName][slotName][oldName];
    }
    if (anim?.attachments?.[skinName]?.[slotName]?.[oldName]) {
      anim.attachments[skinName][slotName][newName] = anim.attachments[skinName][slotName][oldName];
      delete anim.attachments[skinName][slotName][oldName];
    }
  }

  function renameBoneInVersionConstraintsJs(doc, oldName, newName, ver) {
    for (const kind of ["ik", "transform", "path"]) {
      for (const c of doc[kind] || []) {
        if (c.target === oldName) c.target = newName;
        if (Array.isArray(c.bones)) c.bones = c.bones.map(bn => (bn === oldName ? newName : bn));
      }
    }
    if (ver === "4.3" || Array.isArray(doc.constraints)) {
      for (const c of doc.constraints || []) {
        if (c.bone === oldName) c.bone = newName;
        if (c.target === oldName) c.target = newName;
        if (c.source === oldName) c.source = newName;
        if (Array.isArray(c.bones)) c.bones = c.bones.map(bn => (bn === oldName ? newName : bn));
      }
    }
  }

  function resolveTimelinePathJs(anim, path, ver) {
    if (!anim || !path?.length) return null;
    let cur = anim;
    let ok = true;
    for (const seg of path) {
      cur = cur?.[seg];
      if (cur === undefined) { ok = false; break; }
    }
    if (ok && Array.isArray(cur)) return path;
    if ((ver === "4.3" || ver === "4.1") && path.length === 4 && path[0] === "deform") {
      const mapped = ["attachments", path[1], path[2], path[3], "deform"];
      let alt = anim;
      for (const seg of mapped) alt = alt?.[seg];
      if (Array.isArray(alt)) return mapped;
    }
    return null;
  }

  function timelineFrameValsJs(prop, fr) {
    if (prop === "rotate") return [Number(fr?.value ?? fr?.angle ?? 0)];
    if (prop === "translate" || prop === "shear") return [Number(fr?.x ?? 0), Number(fr?.y ?? 0)];
    if (prop === "scale") return [Number(fr?.x ?? 1), Number(fr?.y ?? 1)];
    if (prop === "scalex" || prop === "scaley") return [Number(fr?.value ?? 1)];
    if (prop === "translatex" || prop === "translatey" || prop === "shearx" || prop === "sheary") return [Number(fr?.value ?? 0)];
    return [0];
  }

  function pushUndo(session) {
    const snap = activeNativeDocJs(session);
    if (!snap) return;
    session.undoStack.push(structuredClone(snap));
    if (session.undoStack.length > 50) session.undoStack.shift();
    session.redoStack = [];
    session.sourceEdited = true;
  }

  function findSkinAttachments(doc, skinName) {
    if (Array.isArray(doc.skins)) {
      const sk = doc.skins.find(s => s.name === skinName);
      if (!sk) throw new Error(`Skin "${skinName}" not found.`);
      sk.attachments = sk.attachments || {};
      return sk.attachments;
    }
    doc.skins = doc.skins || {};
    if (!doc.skins[skinName]) throw new Error(`Skin "${skinName}" not found.`);
    return doc.skins[skinName];
  }

  function roundCurveCoordJs(v) {
    return Math.round(v * 1e4) / 1e4;
  }

  function write38CurveToFrameJs(frameObj, spec) {
    delete frameObj.curve;
    delete frameObj.c2;
    delete frameObj.c3;
    delete frameObj.c4;
    const ct = String(spec?.curveType || spec?.curve_type || "linear").trim().toLowerCase();
    if (!ct || ct === "linear") return;
    if (ct === "stepped") {
      frameObj.curve = "stepped";
      return;
    }
    if (ct === "bezier") {
      const c1 = Math.max(0, Math.min(1, Number.isFinite(Number(spec.c1)) ? Number(spec.c1) : 0.25));
      const c2 = Math.max(-10, Math.min(10, Number.isFinite(Number(spec.c2)) ? Number(spec.c2) : 0));
      const c3 = Math.max(0, Math.min(1, Number.isFinite(Number(spec.c3)) ? Number(spec.c3) : 0.75));
      const c4 = Math.max(-10, Math.min(10, Number.isFinite(Number(spec.c4)) ? Number(spec.c4) : 1));
      frameObj.curve = roundCurveCoordJs(c1);
      frameObj.c2 = roundCurveCoordJs(c2);
      frameObj.c3 = roundCurveCoordJs(c3);
      frameObj.c4 = roundCurveCoordJs(c4);
      return;
    }
    throw new Error(`Invalid curve type: ${ct}`);
  }

  function writeVersionedCurveToFramesJs(frames, fi, prop, spec, ver) {
    if (ver !== "4.3" && ver !== "4.1") {
      write38CurveToFrameJs(frames[fi], spec);
      return;
    }
    if (fi + 1 >= frames.length) return;
    const fr = frames[fi];
    delete fr.curve;
    delete fr.c2;
    delete fr.c3;
    delete fr.c4;
    const ct = String(spec?.curveType || spec?.curve_type || "linear").trim().toLowerCase();
    if (!ct || ct === "linear") return;
    if (ct === "stepped") {
      fr.curve = "stepped";
      return;
    }
    const tmp = {};
    write38CurveToFrameJs(tmp, spec);
    const t0 = Number(fr.time || 0);
    const t1 = Number(frames[fi + 1].time || 0);
    const v0 = timelineFrameValsJs(prop, fr);
    const v1 = timelineFrameValsJs(prop, frames[fi + 1]);
    const worldCurve = convertCurve38ToWorldJs(tmp, t0, t1, v0, v1);
    if (worldCurve !== undefined) fr.curve = worldCurve;
  }

  function applyKeyframesCurveToDoc(doc, animation, items, ver = "3.8") {
    const anim = doc.animations?.[animation];
    if (!anim) throw new Error(`Animation "${animation}" not found.`);
    const list = items || [];
    for (const item of list) {
      const realPath = resolveTimelinePathJs(anim, item.path || [], ver);
      if (!realPath) throw new Error(`Timeline ${(item.path || []).join(" / ")} not found.`);
      let cur = anim;
      for (const seg of realPath) cur = cur?.[seg];
      if (!Array.isArray(cur)) throw new Error(`Timeline ${(item.path || []).join(" / ")} not found.`);
      const fi = Number(item.frameIndex ?? item.frame_index ?? -1);
      const fr = cur[fi];
      if (!fr) throw new Error(`Keyframe index ${fi} does not exist.`);
      if (fi + 1 >= cur.length) {
        if (list.length === 1) throw new Error("The last keyframe has no following segment to edit a curve.");
        continue;
      }
      const prop = realPath[realPath.length - 1] || "";
      writeVersionedCurveToFramesJs(cur, fi, prop, item, ver);
    }
  }

  function mutateSource(session, fn) {
    const ver = session.sourceVersion === "4.3" && session.sourceV43Json
      ? "4.3"
      : (session.sourceVersion === "4.1" && session.sourceV41Json ? "4.1" : "3.8");
    const baseDoc = ver === "4.3"
      ? session.sourceV43Json
      : (ver === "4.1" ? session.sourceV41Json : session.sourceJson);
    const next = structuredClone(baseDoc);
    const ret = fn(next, ver);
    pushUndo(session);
    if (ver === "4.3") {
      session.sourceV43Json = next;
      session.sourceV41Json = null;
      session.sourceJson = convert43To38(next);
    } else if (ver === "4.1") {
      session.sourceV41Json = next;
      session.sourceV43Json = null;
      session.sourceJson = convert41To38(next);
    } else {
      session.sourceJson = next;
      session.sourceV43Json = null;
      session.sourceV41Json = null;
    }
    return ret;
  }

  // ── Pure-JS Media Export: Rasterizer, Image Codecs & ZIP Bundler ────────────

  const CRC32_TABLE = (() => {
    const t = new Uint32Array(256);
    for (let i = 0; i < 256; i++) {
      let c = i;
      for (let k = 0; k < 8; k++) c = (c & 1) ? (0xedb88320 ^ (c >>> 1)) : (c >>> 1);
      t[i] = c >>> 0;
    }
    return t;
  })();

  function crc32Bytes(u8) {
    let c = 0xffffffff;
    for (let i = 0; i < u8.length; i++) c = CRC32_TABLE[(c ^ u8[i]) & 0xff] ^ (c >>> 8);
    return (c ^ 0xffffffff) >>> 0;
  }

  function adler32Bytes(u8) {
    let a = 1, b = 0;
    for (let i = 0; i < u8.length; i++) {
      a = (a + u8[i]) % 65521;
      b = (b + a) % 65521;
    }
    return ((b << 16) | a) >>> 0;
  }

  function concatU8(chunks) {
    let total = 0;
    for (const c of chunks) total += c.length;
    const out = new Uint8Array(total);
    let pos = 0;
    for (const c of chunks) {
      out.set(c, pos);
      pos += c.length;
    }
    return out;
  }

  async function zlibCompress(raw) {
    if (typeof CompressionStream !== "undefined") {
      try {
        const cs = new CompressionStream("deflate");
        const writer = cs.writable.getWriter();
        const writeDone = writer.write(raw).then(() => writer.close());
        const reader = cs.readable.getReader();
        const chunks = [];
        while (true) {
          const { value, done } = await reader.read();
          if (done) break;
          if (value) chunks.push(value);
        }
        await writeDone;
        return concatU8(chunks);
      } catch (_) {}
    }
    // Uncompressed zlib store-block fallback (100% spec-compliant RFC 1950)
    const maxBlock = 65535;
    const blocks = Math.max(1, Math.ceil(raw.length / maxBlock));
    const out = new Uint8Array(2 + blocks * 5 + raw.length + 4);
    out[0] = 0x78;
    out[1] = 0x01;
    let p = 2;
    let off = 0;
    for (let bi = 0; bi < blocks; bi++) {
      const len = Math.min(maxBlock, raw.length - off);
      const isLast = bi === blocks - 1 ? 1 : 0;
      out[p++] = isLast;
      out[p++] = len & 0xff;
      out[p++] = (len >>> 8) & 0xff;
      const nlen = (~len) & 0xffff;
      out[p++] = nlen & 0xff;
      out[p++] = (nlen >>> 8) & 0xff;
      out.set(raw.subarray(off, off + len), p);
      p += len;
      off += len;
    }
    const adler = adler32Bytes(raw);
    out[p++] = (adler >>> 24) & 0xff;
    out[p++] = (adler >>> 16) & 0xff;
    out[p++] = (adler >>> 8) & 0xff;
    out[p++] = adler & 0xff;
    return out;
  }

  async function zlibDecompress(data) {
    if (typeof DecompressionStream !== "undefined") {
      const ds = new DecompressionStream("deflate");
      const writer = ds.writable.getWriter();
      const writeDone = writer.write(data).then(() => writer.close());
      const reader = ds.readable.getReader();
      const chunks = [];
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        if (value) chunks.push(value);
      }
      await writeDone;
      return concatU8(chunks);
    }
    throw new Error("DecompressionStream is not available in this runtime.");
  }

  function makePngChunk(type4, data) {
    const out = new Uint8Array(12 + data.length);
    const dv = new DataView(out.buffer);
    dv.setUint32(0, data.length, false);
    for (let i = 0; i < 4; i++) out[4 + i] = type4.charCodeAt(i);
    out.set(data, 8);
    const crc = crc32Bytes(out.subarray(4, 8 + data.length));
    dv.setUint32(8 + data.length, crc, false);
    return out;
  }

  async function encodePngBytes(rgba, width, height, transparent = true) {
    const bpp = transparent ? 4 : 3;
    const stride = width * bpp;
    const raw = new Uint8Array((stride + 1) * height);
    for (let y = 0; y < height; y++) {
      const rowStart = y * (stride + 1);
      raw[rowStart] = 1; // Sub filter
      const srcRow = y * width * 4;
      for (let x = 0; x < width; x++) {
        const si = srcRow + x * 4;
        const di = rowStart + 1 + x * bpp;
        if (x === 0) {
          raw[di] = rgba[si];
          raw[di + 1] = rgba[si + 1];
          raw[di + 2] = rgba[si + 2];
          if (transparent) raw[di + 3] = rgba[si + 3];
        } else {
          const psi = si - 4;
          raw[di] = (rgba[si] - rgba[psi]) & 0xff;
          raw[di + 1] = (rgba[si + 1] - rgba[psi + 1]) & 0xff;
          raw[di + 2] = (rgba[si + 2] - rgba[psi + 2]) & 0xff;
          if (transparent) raw[di + 3] = (rgba[si + 3] - rgba[psi + 3]) & 0xff;
        }
      }
    }
    const zdata = await zlibCompress(raw);
    const ihdr = new Uint8Array(13);
    const idv = new DataView(ihdr.buffer);
    idv.setUint32(0, width, false);
    idv.setUint32(4, height, false);
    ihdr[8] = 8; // bit depth
    ihdr[9] = transparent ? 6 : 2; // RGBA or RGB
    ihdr[10] = 0;
    ihdr[11] = 0;
    ihdr[12] = 0;
    const sig = new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]);
    return concatU8([
      sig,
      makePngChunk("IHDR", ihdr),
      makePngChunk("IDAT", zdata),
      makePngChunk("IEND", new Uint8Array(0)),
    ]);
  }

  async function decodePngBytesHeadless(bytes) {
    const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    if (bytes.length < 8 || bytes[0] !== 137 || bytes[1] !== 80 || bytes[2] !== 78 || bytes[3] !== 71) {
      throw new Error("Invalid PNG signature.");
    }
    let pos = 8, width = 0, height = 0, bitDepth = 8, colorType = 6;
    const idatChunks = [];
    let plte = null, trns = null;
    while (pos + 12 <= bytes.length) {
      const len = dv.getUint32(pos, false);
      const type = String.fromCharCode(bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]);
      const data = bytes.subarray(pos + 8, pos + 8 + len);
      if (type === "IHDR") {
        width = dv.getUint32(pos + 8, false);
        height = dv.getUint32(pos + 12, false);
        bitDepth = bytes[pos + 16];
        colorType = bytes[pos + 17];
      } else if (type === "PLTE") {
        plte = data;
      } else if (type === "tRNS") {
        trns = data;
      } else if (type === "IDAT") {
        idatChunks.push(data);
      } else if (type === "IEND") {
        break;
      }
      pos += 12 + len;
    }
    if (!width || !height || bitDepth !== 8) {
      throw new Error(`Unsupported PNG format (${width}x${height}, bitDepth=${bitDepth}).`);
    }
    const raw = await zlibDecompress(concatU8(idatChunks));
    const channels = colorType === 6 ? 4 : colorType === 2 ? 3 : colorType === 4 ? 2 : 1;
    const stride = width * channels;
    const prev = new Uint8Array(stride);
    const cur = new Uint8Array(stride);
    const rgba = new Uint8Array(width * height * 4);
    const paeth = (a, b, c) => {
      const p = a + b - c;
      const pa = Math.abs(p - a), pb = Math.abs(p - b), pc = Math.abs(p - c);
      return pa <= pb && pa <= pc ? a : pb <= pc ? b : c;
    };
    let rp = 0;
    for (let y = 0; y < height; y++) {
      const filter = raw[rp++];
      for (let i = 0; i < stride; i++) {
        const x = raw[rp++];
        const a = i >= channels ? cur[i - channels] : 0;
        const b = prev[i];
        const c = i >= channels ? prev[i - channels] : 0;
        if (filter === 0) cur[i] = x;
        else if (filter === 1) cur[i] = (x + a) & 0xff;
        else if (filter === 2) cur[i] = (x + b) & 0xff;
        else if (filter === 3) cur[i] = (x + ((a + b) >> 1)) & 0xff;
        else cur[i] = (x + paeth(a, b, c)) & 0xff;
      }
      const dstRow = y * width * 4;
      for (let x = 0; x < width; x++) {
        const di = dstRow + x * 4;
        if (colorType === 6) {
          const si = x * 4;
          rgba[di] = cur[si]; rgba[di + 1] = cur[si + 1]; rgba[di + 2] = cur[si + 2]; rgba[di + 3] = cur[si + 3];
        } else if (colorType === 2) {
          const si = x * 3;
          rgba[di] = cur[si]; rgba[di + 1] = cur[si + 1]; rgba[di + 2] = cur[si + 2]; rgba[di + 3] = 255;
        } else if (colorType === 3 && plte) {
          const idx = cur[x];
          rgba[di] = plte[idx * 3] ?? 0;
          rgba[di + 1] = plte[idx * 3 + 1] ?? 0;
          rgba[di + 2] = plte[idx * 3 + 2] ?? 0;
          rgba[di + 3] = trns && idx < trns.length ? trns[idx] : 255;
        } else if (colorType === 4) {
          const g = cur[x * 2];
          rgba[di] = g; rgba[di + 1] = g; rgba[di + 2] = g; rgba[di + 3] = cur[x * 2 + 1];
        } else {
          const g = cur[x];
          rgba[di] = g; rgba[di + 1] = g; rgba[di + 2] = g; rgba[di + 3] = 255;
        }
      }
      prev.set(cur);
    }
    return { width, height, rgba };
  }

  async function loadSessionTexturesRgba(session) {
    const out = [];
    for (const tex of session.textures || []) {
      if (tex._decodedRgba) {
        out.push(tex._decodedRgba);
        continue;
      }
      let decoded = null;
      if (typeof createImageBitmap === "function" && tex.bytes) {
        try {
          const bmp = await createImageBitmap(new Blob([tex.bytes], { type: "image/png" }));
          let ctx;
          if (typeof OffscreenCanvas !== "undefined") {
            const c = new OffscreenCanvas(bmp.width, bmp.height);
            ctx = c.getContext("2d");
          } else if (typeof document !== "undefined") {
            const c = document.createElement("canvas");
            c.width = bmp.width; c.height = bmp.height;
            ctx = c.getContext("2d");
          }
          if (ctx) {
            ctx.drawImage(bmp, 0, 0);
            const id = ctx.getImageData(0, 0, bmp.width, bmp.height);
            decoded = { width: bmp.width, height: bmp.height, rgba: new Uint8Array(id.data.buffer, id.data.byteOffset, id.data.byteLength) };
          }
          bmp.close?.();
        } catch (_) {}
      }
      if (!decoded && typeof Image !== "undefined" && typeof document !== "undefined" && tex.data_url) {
        try {
          const img = await new Promise((resolve, reject) => {
            const im = new Image();
            im.onload = () => resolve(im);
            im.onerror = () => reject(new Error("Image load failed"));
            im.src = tex.data_url;
          });
          const c = document.createElement("canvas");
          c.width = img.naturalWidth || 1;
          c.height = img.naturalHeight || 1;
          const ctx = c.getContext("2d");
          ctx.drawImage(img, 0, 0);
          const id = ctx.getImageData(0, 0, c.width, c.height);
          decoded = { width: c.width, height: c.height, rgba: new Uint8Array(id.data.buffer, id.data.byteOffset, id.data.byteLength) };
        } catch (_) {}
      }
      if (!decoded && tex.bytes?.length) {
        decoded = await decodePngBytesHeadless(tex.bytes);
      }
      if (!decoded) decoded = { width: 1, height: 1, rgba: new Uint8Array([255, 255, 255, 255]) };
      tex._decodedRgba = decoded;
      out.push(decoded);
    }
    return out;
  }

  // Compact pure-JS Baseline DCT JPEG encoder (fallback when browser Canvas is unavailable)
  const JPEG_STD = (() => {
    const zigzag = [
      0, 1, 5, 6, 14, 15, 27, 28, 2, 4, 7, 13, 16, 26, 29, 42,
      3, 8, 12, 17, 25, 30, 41, 43, 9, 11, 18, 24, 31, 40, 44, 53,
      10, 19, 23, 32, 39, 45, 52, 54, 20, 22, 33, 38, 46, 51, 55, 60,
      21, 34, 37, 47, 50, 56, 59, 61, 35, 36, 48, 49, 57, 58, 62, 63,
    ];
    const qY = [
      16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55,
      14, 13, 16, 24, 40, 57, 69, 56, 14, 17, 22, 29, 51, 87, 80, 62,
      18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113, 92,
      49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
    ];
    const qC = [
      17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99,
      24, 26, 56, 99, 99, 99, 99, 99, 47, 66, 99, 99, 99, 99, 99, 99,
      99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
      99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    ];
    const dcYBits = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
    const dcYVals = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    const dcCBits = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
    const dcCVals = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
    const acYBits = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
    const acYVals = [
      0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
      0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
      0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
      0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
      0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
      0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
      0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
      0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
      0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
      0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
      0xf9, 0xfa,
    ];
    const acCBits = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
    const acCVals = [
      0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
      0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
      0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
      0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
      0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
      0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
      0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
      0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
      0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
      0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
      0xf9, 0xfa,
    ];
    const buildHuff = (bits, vals) => {
      const codes = new Int32Array(256);
      const lens = new Uint8Array(256);
      let code = 0, p = 0;
      for (let len = 1; len <= 16; len++) {
        for (let j = 0; j < bits[len - 1]; j++) {
          const sym = vals[p++];
          codes[sym] = code++;
          lens[sym] = len;
        }
        code <<= 1;
      }
      return { codes, lens };
    };
    const cosT = new Float64Array(64);
    for (let u = 0; u < 8; u++) {
      const au = u === 0 ? Math.SQRT1_2 : 1;
      for (let x = 0; x < 8; x++) cosT[u * 8 + x] = 0.5 * au * Math.cos(((2 * x + 1) * u * Math.PI) / 16);
    }
    return {
      zigzag, qY, qC, cosT,
      dcYBits, dcYVals, dcCBits, dcCVals, acYBits, acYVals, acCBits, acCVals,
      hDcY: buildHuff(dcYBits, dcYVals),
      hDcC: buildHuff(dcCBits, dcCVals),
      hAcY: buildHuff(acYBits, acYVals),
      hAcC: buildHuff(acCBits, acCVals),
    };
  })();

  function encodeJpegPureJs(rgba, width, height, quality = 90) {
    const q = Math.max(1, Math.min(100, Math.round(quality || 90)));
    const scale = q < 50 ? Math.floor(5000 / q) : 200 - q * 2;
    const makeQt = base => {
      const qt = new Uint8Array(64);
      for (let i = 0; i < 64; i++) {
        const v = Math.floor((base[i] * scale + 50) / 100);
        qt[JPEG_STD.zigzag[i]] = Math.max(1, Math.min(255, v));
      }
      return qt;
    };
    const qtY = makeQt(JPEG_STD.qY);
    const qtC = makeQt(JPEG_STD.qC);
    const qtYNatural = new Float64Array(64);
    const qtCNatural = new Float64Array(64);
    for (let i = 0; i < 64; i++) {
      qtYNatural[i] = qtY[JPEG_STD.zigzag[i]];
      qtCNatural[i] = qtC[JPEG_STD.zigzag[i]];
    }

    const out = [];
    const pushU16 = v => { out.push((v >>> 8) & 0xff, v & 0xff); };
    // SOI + APP0 (JFIF)
    out.push(0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0x00, 0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00);
    // DQT
    out.push(0xff, 0xdb, 0x00, 67, 0x00); for (let i = 0; i < 64; i++) out.push(qtY[i]);
    out.push(0xff, 0xdb, 0x00, 67, 0x01); for (let i = 0; i < 64; i++) out.push(qtC[i]);
    // SOF0 (4:4:4)
    out.push(0xff, 0xc0, 0x00, 17, 8);
    pushU16(height); pushU16(width);
    out.push(3, 1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1);
    // DHT
    const writeDht = (info, bits, vals) => {
      out.push(0xff, 0xc4);
      pushU16(2 + 1 + 16 + vals.length);
      out.push(info);
      for (const b of bits) out.push(b);
      for (const v of vals) out.push(v);
    };
    writeDht(0x00, JPEG_STD.dcYBits, JPEG_STD.dcYVals);
    writeDht(0x10, JPEG_STD.acYBits, JPEG_STD.acYVals);
    writeDht(0x01, JPEG_STD.dcCBits, JPEG_STD.dcCVals);
    writeDht(0x11, JPEG_STD.acCBits, JPEG_STD.acCVals);
    // SOS
    out.push(0xff, 0xda, 0x00, 12, 3, 1, 0x00, 2, 0x11, 3, 0x11, 0x00, 0x3f, 0x00);

    let bitBuf = 0, bitCnt = 0;
    const putBits = (val, len) => {
      for (let i = len - 1; i >= 0; i--) {
        bitBuf = (bitBuf << 1) | ((val >>> i) & 1);
        bitCnt++;
        if (bitCnt === 8) {
          out.push(bitBuf);
          if (bitBuf === 0xff) out.push(0x00);
          bitBuf = 0;
          bitCnt = 0;
        }
      }
    };
    const encodeVal = v => {
      let a = v < 0 ? -v : v;
      let nbits = 0;
      while (a > 0) { nbits++; a >>= 1; }
      return [nbits, v < 0 ? v + ((1 << nbits) - 1) : v];
    };

    const blkY = new Float64Array(64), blkCb = new Float64Array(64), blkCr = new Float64Array(64);
    const tmp = new Float64Array(64), zz = new Int32Array(64);
    const cosT = JPEG_STD.cosT;
    const processDU = (blk, qtNat, prevDc, hDc, hAc) => {
      // 2D separable DCT
      for (let y = 0; y < 8; y++) {
        const ro = y * 8;
        for (let u = 0; u < 8; u++) {
          let s = 0;
          const co = u * 8;
          for (let x = 0; x < 8; x++) s += blk[ro + x] * cosT[co + x];
          tmp[ro + u] = s;
        }
      }
      for (let u = 0; u < 8; u++) {
        for (let v = 0; v < 8; v++) {
          let s = 0;
          const co = v * 8;
          for (let y = 0; y < 8; y++) s += tmp[y * 8 + u] * cosT[co + y];
          const idx = v * 8 + u;
          zz[JPEG_STD.zigzag[idx]] = Math.round(s / qtNat[idx]);
        }
      }
      const dc = zz[0];
      const diff = dc - prevDc;
      if (diff === 0) {
        putBits(hDc.codes[0], hDc.lens[0]);
      } else {
        const [nb, bits] = encodeVal(diff);
        putBits(hDc.codes[nb], hDc.lens[nb]);
        putBits(bits, nb);
      }
      let endPos = 63;
      while (endPos > 0 && zz[endPos] === 0) endPos--;
      if (endPos === 0) {
        putBits(hAc.codes[0x00], hAc.lens[0x00]);
        return dc;
      }
      let i = 1;
      while (i <= endPos) {
        let zrun = 0;
        while (zz[i] === 0 && i <= endPos) { zrun++; i++; }
        while (zrun >= 16) {
          putBits(hAc.codes[0xf0], hAc.lens[0xf0]);
          zrun -= 16;
        }
        const [nb, bits] = encodeVal(zz[i]);
        const sym = (zrun << 4) | nb;
        putBits(hAc.codes[sym], hAc.lens[sym]);
        putBits(bits, nb);
        i++;
      }
      if (endPos < 63) putBits(hAc.codes[0x00], hAc.lens[0x00]);
      return dc;
    };

    let dcY = 0, dcCb = 0, dcCr = 0;
    for (let by = 0; by < height; by += 8) {
      for (let bx = 0; bx < width; bx += 8) {
        for (let y = 0; y < 8; y++) {
          const sy = Math.min(height - 1, by + y);
          for (let x = 0; x < 8; x++) {
            const sx = Math.min(width - 1, bx + x);
            const si = (sy * width + sx) * 4;
            const r = rgba[si], g = rgba[si + 1], b = rgba[si + 2];
            const k = y * 8 + x;
            blkY[k] = 0.299 * r + 0.587 * g + 0.114 * b - 128;
            blkCb[k] = -0.168736 * r - 0.331264 * g + 0.5 * b;
            blkCr[k] = 0.5 * r - 0.418688 * g - 0.081312 * b;
          }
        }
        dcY = processDU(blkY, qtYNatural, dcY, JPEG_STD.hDcY, JPEG_STD.hAcY);
        dcCb = processDU(blkCb, qtCNatural, dcCb, JPEG_STD.hDcC, JPEG_STD.hAcC);
        dcCr = processDU(blkCr, qtCNatural, dcCr, JPEG_STD.hDcC, JPEG_STD.hAcC);
      }
    }
    if (bitCnt > 0) {
      bitBuf = (bitBuf << (8 - bitCnt)) | ((1 << (8 - bitCnt)) - 1);
      out.push(bitBuf);
      if (bitBuf === 0xff) out.push(0x00);
    }
    out.push(0xff, 0xd9); // EOI
    return new Uint8Array(out);
  }

  async function encodeJpegBytes(rgba, width, height, quality = 90) {
    const q = Math.max(0.01, Math.min(1, Number(quality || 90) / 100));
    if (typeof OffscreenCanvas !== "undefined" && typeof ImageData !== "undefined") {
      try {
        const c = new OffscreenCanvas(width, height);
        const ctx = c.getContext("2d");
        const clamped = new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength);
        ctx.putImageData(new ImageData(clamped, width, height), 0, 0);
        const blob = await c.convertToBlob({ type: "image/jpeg", quality: q });
        return new Uint8Array(await blob.arrayBuffer());
      } catch (_) {}
    }
    if (typeof document !== "undefined") {
      try {
        const c = document.createElement("canvas");
        c.width = width; c.height = height;
        const ctx = c.getContext("2d");
        const id = ctx.createImageData(width, height);
        id.data.set(rgba);
        ctx.putImageData(id, 0, 0);
        const blob = await new Promise(res => c.toBlob(res, "image/jpeg", q));
        if (blob) return new Uint8Array(await blob.arrayBuffer());
      } catch (_) {}
    }
    return encodeJpegPureJs(rgba, width, height, quality);
  }

  // PKZIP store archive builder for bundling multi-file image sequences in browser downloads
  function buildZipArchive(entries) {
    const enc = new TextEncoder();
    const localParts = [];
    const centralParts = [];
    let offset = 0;
    for (const item of entries) {
      const nameBytes = enc.encode(item.name.replace(/\\/g, "/"));
      const data = item.bytes;
      const crc = crc32Bytes(data);
      const lfh = new Uint8Array(30 + nameBytes.length);
      const ldv = new DataView(lfh.buffer);
      ldv.setUint32(0, 0x04034b50, true);
      ldv.setUint16(4, 20, true); // version needed
      ldv.setUint16(8, 0, true);  // store
      ldv.setUint32(14, crc, true);
      ldv.setUint32(18, data.length, true);
      ldv.setUint32(22, data.length, true);
      ldv.setUint16(26, nameBytes.length, true);
      lfh.set(nameBytes, 30);
      localParts.push(lfh, data);

      const cdh = new Uint8Array(46 + nameBytes.length);
      const cdv = new DataView(cdh.buffer);
      cdv.setUint32(0, 0x02014b50, true);
      cdv.setUint16(4, 20, true);
      cdv.setUint16(6, 20, true);
      cdv.setUint16(10, 0, true);
      cdv.setUint32(16, crc, true);
      cdv.setUint32(20, data.length, true);
      cdv.setUint32(24, data.length, true);
      cdv.setUint16(28, nameBytes.length, true);
      cdv.setUint32(42, offset, true);
      cdh.set(nameBytes, 46);
      centralParts.push(cdh);

      offset += lfh.length + data.length;
    }
    const cdStart = offset;
    const cdBytes = concatU8(centralParts);
    const eocd = new Uint8Array(22);
    const edv = new DataView(eocd.buffer);
    edv.setUint32(0, 0x06054b50, true);
    edv.setUint16(8, entries.length, true);
    edv.setUint16(10, entries.length, true);
    edv.setUint32(12, cdBytes.length, true);
    edv.setUint32(16, cdStart, true);
    return concatU8([...localParts, cdBytes, eocd]);
  }

  // ── Software Spine Triangle Rasterizer & Overlay Renderer ───────────────────

  function parseHexRgbArr(hex) {
    const clean = String(hex || "#19e09b").trim().replace(/^#/, "");
    if (clean.length >= 6) {
      const r = parseInt(clean.slice(0, 2), 16);
      const g = parseInt(clean.slice(2, 4), 16);
      const b = parseInt(clean.slice(4, 6), 16);
      if (Number.isFinite(r) && Number.isFinite(g) && Number.isFinite(b)) return [r, g, b];
    }
    return [25, 224, 155];
  }

  function parseBoneHexRgbaArr(hex) {
    if (!hex || typeof hex !== "string") return [0.76, 0.80, 0.88, 0.92];
    const clean = hex.trim().replace(/^#/, "");
    if (clean.length < 6) return [0.76, 0.80, 0.88, 0.92];
    const r = (parseInt(clean.slice(0, 2), 16) || 0) / 255;
    const g = (parseInt(clean.slice(2, 4), 16) || 0) / 255;
    const b = (parseInt(clean.slice(4, 6), 16) || 0) / 255;
    const a = clean.length >= 8 ? Math.max(0.35, (parseInt(clean.slice(6, 8), 16) || 235) / 255) : 0.92;
    return [r, g, b, a];
  }

  function resolveSsaa(outW, outH, msaa) {
    let ss = msaa === 2 ? 2 : msaa === 4 ? 3 : msaa === 8 ? 4 : 1;
    while (ss > 1 && (outW * ss > 2048 || outH * ss > 2048 || outW * ss * outH * ss > 4194304)) {
      ss -= 1;
    }
    return ss;
  }

  function blendPremulPixelFlat(buf, p4, srIn, sgIn, sbIn, sa, mode) {
    const sr = srIn * sa, sg = sgIn * sa, sb = sbIn * sa;
    const invSa = 1 - sa;
    if (mode === 1) {
      buf[p4] = Math.min(1, buf[p4] + sr);
      buf[p4 + 1] = Math.min(1, buf[p4 + 1] + sg);
      buf[p4 + 2] = Math.min(1, buf[p4 + 2] + sb);
    } else if (mode === 2) {
      buf[p4] = Math.max(0, Math.min(1, sr * buf[p4] + buf[p4] * invSa));
      buf[p4 + 1] = Math.max(0, Math.min(1, sg * buf[p4 + 1] + buf[p4 + 1] * invSa));
      buf[p4 + 2] = Math.max(0, Math.min(1, sb * buf[p4 + 2] + buf[p4 + 2] * invSa));
      buf[p4 + 3] = Math.max(0, Math.min(1, sa + buf[p4 + 3] * invSa));
    } else if (mode === 3) {
      buf[p4] = Math.max(0, Math.min(1, sr + buf[p4] * (1 - sr)));
      buf[p4 + 1] = Math.max(0, Math.min(1, sg + buf[p4 + 1] * (1 - sg)));
      buf[p4 + 2] = Math.max(0, Math.min(1, sb + buf[p4 + 2] * (1 - sb)));
      buf[p4 + 3] = Math.max(0, Math.min(1, sa + buf[p4 + 3] * invSa));
    } else {
      buf[p4] = sr + buf[p4] * invSa;
      buf[p4 + 1] = sg + buf[p4 + 1] * invSa;
      buf[p4 + 2] = sb + buf[p4 + 2] * invSa;
      buf[p4 + 3] = sa + buf[p4 + 3] * invSa;
    }
  }

  function rasterizeTexturedTriangleFlat(buf, rw, rh, tex, linear, blendMode, p0x, p0y, p1x, p1y, p2x, p2y, u0, v0, u1, v1, u2, v2, c0, c1, c2) {
    const area = (p1x - p0x) * (p2y - p0y) - (p1y - p0y) * (p2x - p0x);
    if (Math.abs(area) < 1e-6) return;
    const invArea = 1 / area;
    const minX = Math.max(0, Math.floor(Math.min(p0x, p1x, p2x)));
    const maxX = Math.min(rw - 1, Math.ceil(Math.max(p0x, p1x, p2x)));
    const minY = Math.max(0, Math.floor(Math.min(p0y, p1y, p2y)));
    const maxY = Math.min(rh - 1, Math.ceil(Math.max(p0y, p1y, p2y)));
    if (minX > maxX || minY > maxY) return;

    const uniform =
      Math.abs(c0[0] - c1[0]) < 1e-4 && Math.abs(c0[1] - c1[1]) < 1e-4 &&
      Math.abs(c0[2] - c1[2]) < 1e-4 && Math.abs(c0[3] - c1[3]) < 1e-4 &&
      Math.abs(c0[0] - c2[0]) < 1e-4 && Math.abs(c0[1] - c2[1]) < 1e-4 &&
      Math.abs(c0[2] - c2[2]) < 1e-4 && Math.abs(c0[3] - c2[3]) < 1e-4;
    const tw = tex ? tex.width : 0;
    const th = tex ? tex.height : 0;
    const trgb = tex ? tex.rgba : null;
    const inv255 = 1 / 255;

    for (let py = minY; py <= maxY; py++) {
      const fy = py + 0.5;
      const rowOff = py * rw;
      for (let px = minX; px <= maxX; px++) {
        const fx = px + 0.5;
        const w0 = ((p1x - fx) * (p2y - fy) - (p1y - fy) * (p2x - fx)) * invArea;
        const w1 = ((p2x - fx) * (p0y - fy) - (p2y - fy) * (p0x - fx)) * invArea;
        const w2 = 1 - w0 - w1;
        if (w0 < -1e-4 || w1 < -1e-4 || w2 < -1e-4) continue;

        let tr = 1, tg = 1, tb = 1, ta = 1;
        if (trgb) {
          const u = w0 * u0 + w1 * u1 + w2 * u2;
          const v = w0 * v0 + w1 * v1 + w2 * v2;
          if (linear) {
            const txF = Math.max(0, Math.min(tw - 1, u * tw - 0.5));
            const tyF = Math.max(0, Math.min(th - 1, v * th - 0.5));
            const x0 = txF | 0, y0 = tyF | 0;
            const x1 = Math.min(tw - 1, x0 + 1), y1 = Math.min(th - 1, y0 + 1);
            const dx = txF - x0, dy = tyF - y0;
            const ix = 1 - dx, iy = 1 - dy;
            const w00 = ix * iy, w10 = dx * iy, w01 = ix * dy, w11 = dx * dy;
            const i00 = (y0 * tw + x0) * 4, i10 = (y0 * tw + x1) * 4;
            const i01 = (y1 * tw + x0) * 4, i11 = (y1 * tw + x1) * 4;
            tr = (trgb[i00] * w00 + trgb[i10] * w10 + trgb[i01] * w01 + trgb[i11] * w11) * inv255;
            tg = (trgb[i00 + 1] * w00 + trgb[i10 + 1] * w10 + trgb[i01 + 1] * w01 + trgb[i11 + 1] * w11) * inv255;
            tb = (trgb[i00 + 2] * w00 + trgb[i10 + 2] * w10 + trgb[i01 + 2] * w01 + trgb[i11 + 2] * w11) * inv255;
            ta = (trgb[i00 + 3] * w00 + trgb[i10 + 3] * w10 + trgb[i01 + 3] * w01 + trgb[i11 + 3] * w11) * inv255;
          } else {
            const tx = Math.max(0, Math.min(tw - 1, Math.floor(u * tw)));
            const ty = Math.max(0, Math.min(th - 1, Math.floor(v * th)));
            const ti = (ty * tw + tx) * 4;
            tr = trgb[ti] * inv255; tg = trgb[ti + 1] * inv255; tb = trgb[ti + 2] * inv255; ta = trgb[ti + 3] * inv255;
          }
        }
        const cr = uniform ? c0[0] : (w0 * c0[0] + w1 * c1[0] + w2 * c2[0]);
        const cg = uniform ? c0[1] : (w0 * c0[1] + w1 * c1[1] + w2 * c2[1]);
        const cb = uniform ? c0[2] : (w0 * c0[2] + w1 * c1[2] + w2 * c2[2]);
        const ca = uniform ? c0[3] : (w0 * c0[3] + w1 * c1[3] + w2 * c2[3]);
        const sa = ta * ca;
        if (sa <= 1e-4) continue;
        blendPremulPixelFlat(buf, (rowOff + px) * 4, tr * cr, tg * cg, tb * cb, sa, blendMode);
      }
    }
  }

  function unpackVertexColorArr(c) {
    const inv = 1 / 255;
    return [(c & 0xff) * inv, ((c >>> 8) & 0xff) * inv, ((c >>> 16) & 0xff) * inv, ((c >>> 24) & 0xff) * inv];
  }

  function fillSolidTriFlat(buf, rw, rh, p0x, p0y, p1x, p1y, p2x, p2y, col) {
    rasterizeTexturedTriangleFlat(buf, rw, rh, null, false, 0, p0x, p0y, p1x, p1y, p2x, p2y, 0, 0, 0, 0, 0, 0, col, col, col);
  }

  function drawThickLineFlat(buf, rw, rh, x0, y0, x1, y1, halfW, col) {
    const dx = x1 - x0, dy = y1 - y0;
    const len = Math.hypot(dx, dy);
    if (len < 1e-4) return;
    const nx = (-dy / len) * halfW, ny = (dx / len) * halfW;
    fillSolidTriFlat(buf, rw, rh, x0 + nx, y0 + ny, x1 + nx, y1 + ny, x1 - nx, y1 - ny, col);
    fillSolidTriFlat(buf, rw, rh, x0 + nx, y0 + ny, x1 - nx, y1 - ny, x0 - nx, y0 - ny, col);
  }

  function drawDiscFlat(buf, rw, rh, cx, cy, radius, col) {
    const r2 = radius * radius;
    const minX = Math.max(0, Math.floor(cx - radius - 1));
    const maxX = Math.min(rw - 1, Math.ceil(cx + radius + 1));
    const minY = Math.max(0, Math.floor(cy - radius - 1));
    const maxY = Math.min(rh - 1, Math.ceil(cy + radius + 1));
    for (let py = minY; py <= maxY; py++) {
      const dy = py + 0.5 - cy;
      const row = py * rw;
      for (let px = minX; px <= maxX; px++) {
        const dx = px + 0.5 - cx;
        if (dx * dx + dy * dy <= r2) {
          blendPremulPixelFlat(buf, (row + px) * 4, col[0], col[1], col[2], col[3], 0);
        }
      }
    }
  }

  function drawOthersOverlayFlat(buf, rw, rh, vp, ss) {
    const sx = rw / vp.width, sy = rh / vp.height;
    const ox = (0 - vp.minX) * sx;
    const oy = (vp.minY + vp.height) * sy;
    const axisCol = [0.08, 0.09, 0.10, 0.55];
    if (ox >= 0 && ox <= rw) drawThickLineFlat(buf, rw, rh, ox, 0, ox, rh, 0.55 * ss, axisCol);
    if (oy >= 0 && oy <= rh) drawThickLineFlat(buf, rw, rh, 0, oy, rw, oy, 0.55 * ss, axisCol);
  }

  function drawBonesOverlayFlat(buf, rw, rh, bones, vp, ss) {
    const sx = rw / vp.width, sy = rh / vp.height;
    const topY = vp.minY + vp.height;
    const outline = [0.06, 0.07, 0.09, 0.90];
    const jointBg = [0.08, 0.09, 0.11, 0.92];
    for (const b of bones || []) {
      const x0 = (b.world_x - vp.minX) * sx, y0 = (topY - b.world_y) * sy;
      const x1 = (b.world_x + b.a * b.length - vp.minX) * sx;
      const y1 = (topY - (b.world_y + b.c * b.length)) * sy;
      const col = parseBoneHexRgbaArr(b.color);
      const dx = x1 - x0, dy = y1 - y0;
      const dist = Math.hypot(dx, dy);
      const jointR = 3.2 * ss;
      if (b.length > 0.5 && dist > 2 * ss) {
        const ux = dx / dist, uy = dy / dist;
        const px = -uy, py = ux;
        const halfW = Math.max(1.8 * ss, Math.min(4.5 * ss, dist * 0.2));
        const baseD = Math.min(jointR * 0.85, dist * 0.25);
        const shD = Math.min(baseD + halfW * 1.1, baseD + (dist - baseD) * 0.35);
        const bx = x0 + ux * baseD, by = y0 + uy * baseD;
        const lx = x0 + ux * shD + px * halfW, ly = y0 + uy * shD + py * halfW;
        const rx = x0 + ux * shD - px * halfW, ry = y0 + uy * shD - py * halfW;
        drawThickLineFlat(buf, rw, rh, bx, by, lx, ly, 0.9 * ss, outline);
        drawThickLineFlat(buf, rw, rh, lx, ly, x1, y1, 0.9 * ss, outline);
        drawThickLineFlat(buf, rw, rh, x1, y1, rx, ry, 0.9 * ss, outline);
        drawThickLineFlat(buf, rw, rh, rx, ry, bx, by, 0.9 * ss, outline);
        if (!b.ik) {
          fillSolidTriFlat(buf, rw, rh, bx, by, lx, ly, x1, y1, col);
          fillSolidTriFlat(buf, rw, rh, bx, by, x1, y1, rx, ry, col);
        } else {
          drawThickLineFlat(buf, rw, rh, bx, by, lx, ly, 0.7 * ss, col);
          drawThickLineFlat(buf, rw, rh, lx, ly, x1, y1, 0.7 * ss, col);
          drawThickLineFlat(buf, rw, rh, x1, y1, rx, ry, 0.7 * ss, col);
          drawThickLineFlat(buf, rw, rh, rx, ry, bx, by, 0.7 * ss, col);
        }
      } else {
        const cross = 5.5 * ss;
        drawThickLineFlat(buf, rw, rh, x0 - cross, y0, x0 + cross, y0, 0.8 * ss, col);
        drawThickLineFlat(buf, rw, rh, x0, y0 - cross, x0, y0 + cross, 0.8 * ss, col);
      }
      drawDiscFlat(buf, rw, rh, x0, y0, jointR, jointBg);
      drawDiscFlat(buf, rw, rh, x0, y0, jointR * 0.65, col);
    }
  }

  function rasterizeBatchIntoFlat(buf, rw, rh, batch, textures, vp, linear, forceNormal) {
    const verts = batch.vertices || [];
    const inds = batch.indices || [];
    if (!verts.length || inds.length < 3) return;
    const sx = rw / vp.width, sy = rh / vp.height;
    const topY = vp.minY + vp.height;
    const tex = batch.page_index >= 0 ? textures[batch.page_index] || null : null;
    const mode = forceNormal ? 0 : Math.max(0, Math.min(3, batch.blend_mode || 0));
    for (let i = 0; i + 2 < inds.length; i += 3) {
      const v0 = verts[inds[i]], v1 = verts[inds[i + 1]], v2 = verts[inds[i + 2]];
      if (!v0 || !v1 || !v2) continue;
      rasterizeTexturedTriangleFlat(
        buf, rw, rh, tex, linear, mode,
        (v0.x - vp.minX) * sx, (topY - v0.y) * sy,
        (v1.x - vp.minX) * sx, (topY - v1.y) * sy,
        (v2.x - vp.minX) * sx, (topY - v2.y) * sy,
        v0.u, v0.v, v1.u, v1.v, v2.u, v2.v,
        unpackVertexColorArr(v0.color), unpackVertexColorArr(v1.color), unpackVertexColorArr(v2.color),
      );
    }
  }

  function downsamplePremulFlat(buf, outW, outH, ss, transparentBg, bgRgb, zeroEmptyRgb) {
    const rw = outW * ss;
    const invSamples = 1 / (ss * ss);
    const bgR = bgRgb[0] / 255, bgG = bgRgb[1] / 255, bgB = bgRgb[2] / 255;
    const out = new Uint8Array(outW * outH * 4);
    for (let y = 0; y < outH; y++) {
      for (let x = 0; x < outW; x++) {
        let pr = 0, pg = 0, pb = 0, pa = 0;
        if (ss === 1) {
          const idx = (y * rw + x) * 4;
          pr = buf[idx]; pg = buf[idx + 1]; pb = buf[idx + 2]; pa = buf[idx + 3];
        } else {
          const by = y * ss, bx = x * ss;
          for (let sy = 0; sy < ss; sy++) {
            const row = (by + sy) * rw + bx;
            for (let sx = 0; sx < ss; sx++) {
              const idx = (row + sx) * 4;
              pr += buf[idx]; pg += buf[idx + 1]; pb += buf[idx + 2]; pa += buf[idx + 3];
            }
          }
          pr *= invSamples; pg *= invSamples; pb *= invSamples; pa *= invSamples;
        }
        const dst = (y * outW + x) * 4;
        if (transparentBg) {
          const a = Math.max(0, Math.min(1, pa));
          if (a > 1e-5) {
            const invA = 1 / a;
            out[dst] = Math.round(Math.max(0, Math.min(1, pr * invA)) * 255);
            out[dst + 1] = Math.round(Math.max(0, Math.min(1, pg * invA)) * 255);
            out[dst + 2] = Math.round(Math.max(0, Math.min(1, pb * invA)) * 255);
            out[dst + 3] = Math.round(a * 255);
          } else if (zeroEmptyRgb) {
            out[dst] = 0; out[dst + 1] = 0; out[dst + 2] = 0; out[dst + 3] = 0;
          } else {
            out[dst] = bgRgb[0]; out[dst + 1] = bgRgb[1]; out[dst + 2] = bgRgb[2]; out[dst + 3] = 0;
          }
        } else {
          const invA = Math.max(0, Math.min(1, 1 - pa));
          out[dst] = Math.round(Math.max(0, Math.min(1, pr + bgR * invA)) * 255);
          out[dst + 1] = Math.round(Math.max(0, Math.min(1, pg + bgG * invA)) * 255);
          out[dst + 2] = Math.round(Math.max(0, Math.min(1, pb + bgB * invA)) * 255);
          out[dst + 3] = 255;
        }
      }
    }
    return out;
  }

  function renderStepRgbaModeJs(step, textures, vp, outW, outH, opts, bgRgb, transparentBg, zeroEmptyRgb) {
    const ss = resolveSsaa(outW, outH, Number(opts.multisampleAa || 1));
    const rw = outW * ss, rh = outH * ss;
    const buf = new Float32Array(rw * rh * 4);
    if (opts.renderOthers) drawOthersOverlayFlat(buf, rw, rh, vp, ss);
    if (opts.renderImages !== false) {
      const linear = opts.linearFiltering !== false;
      for (const batch of step.batches || []) {
        rasterizeBatchIntoFlat(buf, rw, rh, batch, textures, vp, linear, false);
      }
    }
    if (opts.renderBones && step.bones?.length) drawBonesOverlayFlat(buf, rw, rh, step.bones, vp, ss);
    return downsamplePremulFlat(buf, outW, outH, ss, transparentBg, bgRgb, zeroEmptyRgb);
  }

  function makeTrimmedPsdLayerJs(name, blendMode, frameRgba, fw, fh) {
    let minX = fw, minY = fh, maxX = 0, maxY = 0, any = false;
    for (let y = 0; y < fh; y++) {
      const row = y * fw;
      for (let x = 0; x < fw; x++) {
        if (frameRgba[(row + x) * 4 + 3] > 0) {
          any = true;
          if (x < minX) minX = x;
          if (x > maxX) maxX = x;
          if (y < minY) minY = y;
          if (y > maxY) maxY = y;
        }
      }
    }
    if (!any) return null;
    const lw = maxX - minX + 1, lh = maxY - minY + 1;
    const rgba = new Uint8Array(lw * lh * 4);
    for (let y = minY; y <= maxY; y++) {
      const srcOff = (y * fw + minX) * 4;
      rgba.set(frameRgba.subarray(srcOff, srcOff + lw * 4), (y - minY) * lw * 4);
    }
    return { name, blendMode, left: minX, top: minY, width: lw, height: lh, rgba };
  }

  function renderPsdLayersForStepJs(step, textures, vp, outW, outH, opts, bgRgb, compositeRgba) {
    if (opts.psdLayered === false) {
      return [{ name: "Composite", blendMode: 0, left: 0, top: 0, width: outW, height: outH, rgba: compositeRgba }];
    }
    const ss = resolveSsaa(outW, outH, Number(opts.multisampleAa || 1));
    const rw = outW * ss, rh = outH * ss;
    const buf = new Float32Array(rw * rh * 4);
    const layers = [];
    if (!opts.transparentBg) {
      const bg = new Uint8Array(outW * outH * 4);
      for (let i = 0; i < bg.length; i += 4) { bg[i] = bgRgb[0]; bg[i + 1] = bgRgb[1]; bg[i + 2] = bgRgb[2]; bg[i + 3] = 255; }
      layers.push({ name: "Background", blendMode: 0, left: 0, top: 0, width: outW, height: outH, rgba: bg });
    }
    if (opts.renderOthers) {
      buf.fill(0);
      drawOthersOverlayFlat(buf, rw, rh, vp, ss);
      const rgba = downsamplePremulFlat(buf, outW, outH, ss, true, bgRgb, true);
      const layer = makeTrimmedPsdLayerJs("Others", 0, rgba, outW, outH);
      if (layer) layers.push(layer);
    }
    if (opts.renderImages !== false) {
      const linear = opts.linearFiltering !== false;
      (step.batches || []).forEach((batch, idx) => {
        if (!batch.vertices?.length || (batch.indices?.length || 0) < 3) return;
        buf.fill(0);
        rasterizeBatchIntoFlat(buf, rw, rh, batch, textures, vp, linear, true);
        const rgba = downsamplePremulFlat(buf, outW, outH, ss, true, bgRgb, true);
        const name = batch.slot_name || batch.attachment_name || `Slot ${idx + 1}`;
        const layer = makeTrimmedPsdLayerJs(name, Math.max(0, Math.min(3, batch.blend_mode || 0)), rgba, outW, outH);
        if (layer) layers.push(layer);
      });
    }
    if (opts.renderBones && step.bones?.length) {
      buf.fill(0);
      drawBonesOverlayFlat(buf, rw, rh, step.bones, vp, ss);
      const rgba = downsamplePremulFlat(buf, outW, outH, ss, true, bgRgb, true);
      const layer = makeTrimmedPsdLayerJs("Bones", 0, rgba, outW, outH);
      if (layer) layers.push(layer);
    }
    if (!layers.length) {
      layers.push({ name: "Layer 1", blendMode: 0, left: 0, top: 0, width: outW, height: outH, rgba: compositeRgba });
    }
    return layers;
  }

  // ── Pure-JS GIF89a, APNG, PSD, AVI, MOV & MP4 Encoders ──────────────────────

  const BAYER_4X4_JS = [
    [-0.46875, 0.03125, -0.34375, 0.15625],
    [0.28125, -0.21875, 0.40625, -0.09375],
    [-0.28125, 0.21875, -0.40625, 0.09375],
    [0.46875, -0.03125, 0.34375, -0.15625],
  ];

  function colorDistSqJs(r1, g1, b1, r2, g2, b2) {
    const rm = (r1 + r2) >> 1;
    const dr = r1 - r2, dg = g1 - g2, db = b1 - b2;
    return (((512 + rm) * dr * dr) >> 8) + 4 * dg * dg + (((767 - rm) * db * db) >> 8);
  }

  function buildGifPaletteJs(framesRgba, maxColors, transparentBg, alphaThreshold, quality) {
    const clampedMax = Math.max(2, Math.min(256, maxColors | 0));
    const targetOpaque = transparentBg ? clampedMax - 1 : clampedMax;
    const shift = quality >= 5 ? 2 : 3;
    const stridePx = quality <= 1 ? 8 : quality === 2 ? 4 : quality <= 4 ? 2 : 1;
    const aMin = Math.max(1, alphaThreshold | 0);

    const hist = new Map();
    for (const rgba of framesRgba) {
      const len = rgba.length;
      for (let i = 0; i + 3 < len; i += 4 * stridePx) {
        if (!transparentBg || rgba[i + 3] >= aMin) {
          const r = rgba[i], g = rgba[i + 1], b = rgba[i + 2];
          const key = ((r >> shift) << 16) | ((g >> shift) << 8) | (b >> shift);
          let entry = hist.get(key);
          if (!entry) { entry = [0, 0, 0, 0]; hist.set(key, entry); }
          entry[0] += r; entry[1] += g; entry[2] += b; entry[3] += 1;
        }
      }
    }

    const samples = [];
    for (const e of hist.values()) {
      if (e[3] > 0) {
        samples.push([Math.round(e[0] / e[3]), Math.round(e[1] / e[3]), Math.round(e[2] / e[3]), e[3]]);
      }
    }
    if (!samples.length) {
      return transparentBg ? { palette: [[0, 0, 0], [0, 0, 0]], transIdx: 1 } : { palette: [[0, 0, 0], [255, 255, 255]], transIdx: null };
    }

    let palette;
    if (samples.length <= targetOpaque) {
      palette = samples.map(s => [s[0], s[1], s[2]]);
    } else {
      const boxes = [samples];
      while (boxes.length < targetOpaque) {
        let bestIdx = -1, bestScore = 0, bestCh = 0;
        for (let bi = 0; bi < boxes.length; bi++) {
          const bx = boxes[bi];
          if (bx.length <= 1) continue;
          let r0 = 255, g0 = 255, b0 = 255, r1 = 0, g1 = 0, b1 = 0, tw = 0;
          for (let k = 0; k < bx.length; k++) {
            const s = bx[k];
            if (s[0] < r0) r0 = s[0]; if (s[0] > r1) r1 = s[0];
            if (s[1] < g0) g0 = s[1]; if (s[1] > g1) g1 = s[1];
            if (s[2] < b0) b0 = s[2]; if (s[2] > b1) b1 = s[2];
            tw += s[3];
          }
          const rr = (r1 - r0) * 1.414, rg = (g1 - g0) * 2.0, rb = (b1 - b0);
          let ch = 2, span = rb;
          if (rg >= rr && rg >= rb) { ch = 1; span = rg; }
          else if (rr >= rb) { ch = 0; span = rr; }
          if (span <= 0) continue;
          const score = span * Math.pow(tw, 0.45);
          if (score > bestScore) { bestScore = score; bestIdx = bi; bestCh = ch; }
        }
        if (bestIdx < 0) break;
        const bx = boxes.splice(bestIdx, 1)[0];
        bx.sort((a, b) => a[bestCh] - b[bestCh]);
        let tw = 0;
        for (let k = 0; k < bx.length; k++) tw += bx[k][3];
        const half = tw / 2;
        let acc = 0, splitAt = 1;
        for (let k = 0; k < bx.length; k++) {
          acc += bx[k][3];
          if (acc >= half) { splitAt = Math.max(1, Math.min(bx.length - 1, k + 1)); break; }
        }
        boxes.push(bx.slice(0, splitAt), bx.slice(splitAt));
      }
      palette = boxes.map(bx => {
        let sr = 0, sg = 0, sb = 0, sw = 0;
        for (const s of bx) { sr += s[0] * s[3]; sg += s[1] * s[3]; sb += s[2] * s[3]; sw += s[3]; }
        return sw > 0 ? [Math.round(sr / sw), Math.round(sg / sw), Math.round(sb / sw)] : [0, 0, 0];
      });

      const refineIters = quality <= 3 ? 0 : quality <= 6 ? 1 : quality <= 8 ? 2 : 3;
      if (refineIters > 0 && samples.length <= 16384) {
        const kLen = palette.length;
        const sums = Array.from({ length: kLen }, () => [0, 0, 0, 0]);
        for (let it = 0; it < refineIters; it++) {
          for (const s of sums) { s[0] = 0; s[1] = 0; s[2] = 0; s[3] = 0; }
          for (let si = 0; si < samples.length; si++) {
            const s = samples[si];
            let best = 0, bestD = 0x7fffffff;
            for (let pi = 0; pi < kLen; pi++) {
              const p = palette[pi];
              const d = colorDistSqJs(s[0], s[1], s[2], p[0], p[1], p[2]);
              if (d < bestD) { bestD = d; best = pi; if (d === 0) break; }
            }
            const dst = sums[best];
            dst[0] += s[0] * s[3]; dst[1] += s[1] * s[3]; dst[2] += s[2] * s[3]; dst[3] += s[3];
          }
          for (let pi = 0; pi < kLen; pi++) {
            const s = sums[pi];
            if (s[3] > 0) palette[pi] = [Math.round(s[0] / s[3]), Math.round(s[1] / s[3]), Math.round(s[2] / s[3])];
          }
        }
      }
    }

    let transIdx = null;
    if (transparentBg) {
      transIdx = Math.min(255, palette.length);
      if (palette.length < 256) palette.push([0, 0, 0]);
      else palette[255] = [0, 0, 0];
    } else if (palette.length < 2) {
      palette.push([0, 0, 0]);
    }
    return { palette, transIdx };
  }

  class PaletteLookupJs {
    constructor(palette, transIdx) {
      this.palette = palette;
      this.opaqueLen = Math.max(1, Math.min(palette.length, transIdx !== null ? transIdx : palette.length));
      this.lut = new Uint8Array(32 * 32 * 32);
      this.lut.fill(255);
    }
    nearest(r, g, b) {
      const key = ((r >> 3) << 10) | ((g >> 3) << 5) | (b >> 3);
      const cached = this.lut[key];
      if (cached !== 255) return cached;
      let best = 0, bestD = 0x7fffffff;
      for (let i = 0; i < this.opaqueLen; i++) {
        const p = this.palette[i];
        const d = colorDistSqJs(r, g, b, p[0], p[1], p[2]);
        if (d < bestD) { bestD = d; best = i; if (d === 0) break; }
      }
      if (best !== 255) this.lut[key] = best;
      return best;
    }
  }

  function mapFrameToIndicesJs(rgba, width, height, lookup, transIdx, opts) {
    const indices = new Uint8Array(width * height);
    const ditherStr = Math.max(0, Math.min(100, Number(opts.colorDither ?? 50))) * 0.01;
    const alphaThresh = Math.max(0, Math.min(255, Number(opts.alphaThreshold ?? 8)));
    const alphaDitherAmp = Math.max(0, Math.min(100, Number(opts.alphaDither ?? 40))) * 0.01 * 255;

    if (ditherStr <= 0.001) {
      for (let y = 0; y < height; y++) {
        for (let x = 0; x < width; x++) {
          const p = y * width + x, off = p * 4;
          if (transIdx !== null) {
            const a = rgba[off + 3];
            const effA = (alphaDitherAmp > 0.5 && a > 0 && a < 255) ? (a + BAYER_4X4_JS[y & 3][x & 3] * alphaDitherAmp) : a;
            if (effA < alphaThresh) { indices[p] = transIdx; continue; }
          }
          indices[p] = lookup.nearest(rgba[off], rgba[off + 1], rgba[off + 2]);
        }
      }
      return indices;
    }

    let errCur = new Float32Array((width + 2) * 3);
    let errNxt = new Float32Array((width + 2) * 3);
    for (let y = 0; y < height; y++) {
      errNxt.fill(0);
      for (let x = 0; x < width; x++) {
        const p = y * width + x, off = p * 4;
        if (transIdx !== null) {
          const a = rgba[off + 3];
          const effA = (alphaDitherAmp > 0.5 && a > 0 && a < 255) ? (a + BAYER_4X4_JS[y & 3][x & 3] * alphaDitherAmp) : a;
          if (effA < alphaThresh) { indices[p] = transIdx; continue; }
        }
        const eOff = (x + 1) * 3;
        const r = Math.max(0, Math.min(255, rgba[off] + errCur[eOff]));
        const g = Math.max(0, Math.min(255, rgba[off + 1] + errCur[eOff + 1]));
        const b = Math.max(0, Math.min(255, rgba[off + 2] + errCur[eOff + 2]));
        const idx = lookup.nearest(Math.round(r), Math.round(g), Math.round(b));
        indices[p] = idx;
        const chosen = lookup.palette[idx];
        const dr = (r - chosen[0]) * ditherStr;
        const dg = (g - chosen[1]) * ditherStr;
        const db = (b - chosen[2]) * ditherStr;
        const w7 = 7 / 16, w3 = 3 / 16, w5 = 5 / 16, w1 = 1 / 16;
        const rOff = (x + 2) * 3;
        errCur[rOff] += dr * w7; errCur[rOff + 1] += dg * w7; errCur[rOff + 2] += db * w7;
        const dlOff = x * 3;
        errNxt[dlOff] += dr * w3; errNxt[dlOff + 1] += dg * w3; errNxt[dlOff + 2] += db * w3;
        errNxt[eOff] += dr * w5; errNxt[eOff + 1] += dg * w5; errNxt[eOff + 2] += db * w5;
        errNxt[rOff] += dr * w1; errNxt[rOff + 1] += dg * w1; errNxt[rOff + 2] += db * w1;
      }
      const swap = errCur; errCur = errNxt; errNxt = swap;
    }
    return indices;
  }

  function encodeLzwFrameJs(out, indices, minCodeSize, table) {
    const minCs = Math.max(2, Math.min(8, minCodeSize | 0));
    out.push(minCs);
    const clearCode = 1 << minCs;
    const eoiCode = clearCode + 1;
    const sub = new Uint8Array(255);
    let subLen = 0, bitBuf = 0, bitCnt = 0;
    const flushSub = () => {
      if (subLen > 0) {
        out.push(subLen);
        for (let i = 0; i < subLen; i++) out.push(sub[i]);
        subLen = 0;
      }
    };
    const writeCode = (code, bits) => {
      bitBuf |= code << bitCnt;
      bitCnt += bits;
      while (bitCnt >= 8) {
        sub[subLen++] = bitBuf & 0xff;
        if (subLen === 255) flushSub();
        bitBuf >>>= 8;
        bitCnt -= 8;
      }
    };
    const clearTable = () => {
      table.gen = (table.gen + 1) >>> 0;
      if (table.gen === 0) { table.gens.fill(0); table.gen = 1; }
    };
    clearTable();
    let codeSize = minCs + 1;
    let nextCode = eoiCode + 1;
    writeCode(clearCode, codeSize);
    if (!indices.length) {
      writeCode(eoiCode, codeSize);
      if (bitCnt > 0) sub[subLen++] = bitBuf & 0xff;
      flushSub(); out.push(0);
      return;
    }
    const maskVal = (1 << minCs) - 1;
    let prefix = indices[0] & maskVal;
    const keys = table.keys, codes = table.codes, gens = table.gens;
    for (let i = 1; i < indices.length; i++) {
      const k = indices[i] & maskVal;
      const key = (prefix << 8) | k;
      let slot = (Math.imul(key, 2654435761) >>> 19) & 8191;
      let found = -1;
      while (true) {
        if (gens[slot] !== table.gen) {
          if (nextCode < 4096) { gens[slot] = table.gen; keys[slot] = key; codes[slot] = nextCode; }
          break;
        }
        if (keys[slot] === key) { found = codes[slot]; break; }
        slot = (slot + 1) & 8191;
      }
      if (found >= 0) {
        prefix = found;
      } else {
        writeCode(prefix, codeSize);
        if (nextCode < 4096) {
          const inserted = nextCode++;
          if (inserted === (1 << codeSize) && codeSize < 12) codeSize++;
        } else {
          writeCode(clearCode, codeSize);
          clearTable();
          codeSize = minCs + 1;
          nextCode = eoiCode + 1;
        }
        prefix = k;
      }
    }
    writeCode(prefix, codeSize);
    writeCode(eoiCode, codeSize);
    if (bitCnt > 0) sub[subLen++] = bitBuf & 0xff;
    flushSub();
    out.push(0);
  }

  function encodeGif89aJs(width, height, palette, transIdx, forever, frames) {
    const colorCount = Math.max(2, Math.min(256, palette.length));
    let gctBits = 1;
    while ((1 << gctBits) < colorCount && gctBits < 8) gctBits++;
    const gctEntries = 1 << gctBits;
    const minCodeSize = Math.max(2, gctBits);

    const out = [0x47, 0x49, 0x46, 0x38, 0x39, 0x61]; // GIF89a
    out.push(width & 0xff, (width >>> 8) & 0xff, height & 0xff, (height >>> 8) & 0xff);
    out.push(0x80 | (0x07 << 4) | ((gctBits - 1) & 0x07), transIdx ?? 0, 0);
    for (let i = 0; i < gctEntries; i++) {
      const c = palette[i] || [0, 0, 0];
      out.push(c[0], c[1], c[2]);
    }
    if (forever && frames.length > 1) {
      out.push(0x21, 0xff, 0x0b, 0x4e, 0x45, 0x54, 0x53, 0x43, 0x41, 0x50, 0x45, 0x32, 0x2e, 0x30, 0x03, 0x01, 0x00, 0x00, 0x00);
    }
    const table = { keys: new Uint32Array(8192), codes: new Uint16Array(8192), gens: new Uint32Array(8192), gen: 1 };
    const disposalBits = transIdx !== null ? (2 << 2) : (1 << 2);
    for (const [indices, delayCs] of frames) {
      out.push(0x21, 0xf9, 0x04, disposalBits | (transIdx !== null ? 1 : 0), delayCs & 0xff, (delayCs >>> 8) & 0xff, transIdx ?? 0, 0);
      out.push(0x2c, 0, 0, 0, 0, width & 0xff, (width >>> 8) & 0xff, height & 0xff, (height >>> 8) & 0xff, 0);
      encodeLzwFrameJs(out, indices, minCodeSize, table);
    }
    out.push(0x3b);
    return new Uint8Array(out);
  }

  function extractPngIhdrIdat(pngBytes) {
    const dv = new DataView(pngBytes.buffer, pngBytes.byteOffset, pngBytes.byteLength);
    let pos = 8, ihdr = null;
    const idats = [];
    while (pos + 12 <= pngBytes.length) {
      const len = dv.getUint32(pos, false);
      const type = String.fromCharCode(pngBytes[pos + 4], pngBytes[pos + 5], pngBytes[pos + 6], pngBytes[pos + 7]);
      const data = pngBytes.subarray(pos + 8, pos + 8 + len);
      if (type === "IHDR") ihdr = data;
      else if (type === "IDAT") idats.push(data);
      else if (type === "IEND") break;
      pos += 12 + len;
    }
    if (!ihdr) throw new Error("Missing IHDR while building APNG.");
    return { ihdr, idat: concatU8(idats) };
  }

  async function encodeApngBytes(frames, width, height, transparent, forever) {
    if (!frames.length) throw new Error("APNG export requires at least one frame.");
    if (frames.length === 1) return encodePngBytes(frames[0].rgba, width, height, transparent);
    const firstPng = await encodePngBytes(frames[0].rgba, width, height, transparent);
    const { ihdr, idat: firstIdat } = extractPngIhdrIdat(firstPng);
    const parts = [new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10]), makePngChunk("IHDR", ihdr)];
    const actl = new Uint8Array(8);
    const adv = new DataView(actl.buffer);
    adv.setUint32(0, frames.length, false);
    adv.setUint32(4, forever ? 0 : 1, false);
    parts.push(makePngChunk("acTL", actl));
    let seq = 0;
    const makeFctl = (dNum, dDen) => {
      const f = new Uint8Array(26);
      const fdv = new DataView(f.buffer);
      fdv.setUint32(0, seq++, false);
      fdv.setUint32(4, width, false);
      fdv.setUint32(8, height, false);
      fdv.setUint16(20, dNum, false);
      fdv.setUint16(22, dDen, false);
      f[24] = 1; f[25] = 0;
      return makePngChunk("fcTL", f);
    };
    parts.push(makeFctl(frames[0].delayNum, frames[0].delayDen));
    parts.push(makePngChunk("IDAT", firstIdat));
    for (let i = 1; i < frames.length; i++) {
      const png = await encodePngBytes(frames[i].rgba, width, height, transparent);
      const { idat } = extractPngIhdrIdat(png);
      parts.push(makeFctl(frames[i].delayNum, frames[i].delayDen));
      const fdat = new Uint8Array(4 + idat.length);
      new DataView(fdat.buffer).setUint32(0, seq++, false);
      fdat.set(idat, 4);
      parts.push(makePngChunk("fdAT", fdat));
    }
    parts.push(makePngChunk("IEND", new Uint8Array(0)));
    return concatU8(parts);
  }

  function packbitsEncodeRowJs(src, start, len, dst) {
    let i = 0;
    while (i < len) {
      let run = 1;
      while (i + run < len && run < 128 && src[start + i + run] === src[start + i]) run++;
      if (run >= 3) {
        dst.push((257 - run) & 0xff, src[start + i]);
        i += run;
        continue;
      }
      const litStart = i;
      let lit = 0;
      while (i < len && lit < 128) {
        let nr = 1;
        while (i + nr < len && nr < 3 && src[start + i + nr] === src[start + i]) nr++;
        if (nr >= 3 && lit > 0) break;
        i++; lit++;
      }
      dst.push(lit - 1);
      for (let k = 0; k < lit; k++) dst.push(src[start + litStart + k]);
    }
  }

  function encodePsdChannelRleJs(plane, w, h) {
    if (!w || !h) return new Uint8Array([0, 0]);
    const rows = [];
    const counts = new Uint16Array(h);
    for (let y = 0; y < h; y++) {
      const before = rows.length;
      packbitsEncodeRowJs(plane, y * w, w, rows);
      const rl = rows.length - before;
      if (rl > 65535) {
        const raw = new Uint8Array(2 + plane.length);
        raw.set(plane, 2);
        return raw;
      }
      counts[y] = rl;
    }
    const out = new Uint8Array(2 + h * 2 + rows.length);
    const dv = new DataView(out.buffer);
    dv.setUint16(0, 1, false);
    for (let y = 0; y < h; y++) dv.setUint16(2 + y * 2, counts[y], false);
    for (let i = 0; i < rows.length; i++) out[2 + h * 2 + i] = rows[i];
    return out;
  }

  function encodePsdBytes(width, height, layers, compositeRgba) {
    const blendKeys = ["norm", "lddg", "mul ", "scrn"];
    const wAscii = (bw, s) => { for (let i = 0; i < s.length; i++) bw.u8(s.charCodeAt(i)); };

    const hdr = new BinWriter();
    wAscii(hdr, "8BPS");
    hdr.u16(1);
    for (let i = 0; i < 6; i++) hdr.u8(0);
    hdr.u16(4); // RGBA
    hdr.i32(height); hdr.i32(width);
    hdr.u16(8); hdr.u16(3); // 8-bit RGB
    hdr.i32(0); // Color Mode Data
    hdr.i32(0); // Image Resources

    const li = new BinWriter();
    const lc = Math.min(32767, layers.length);
    li.i16(-lc);
    const encChannels = [];
    for (let i = 0; i < lc; i++) {
      const l = layers[i];
      const lw = l.width, lh = l.height, px = lw * lh;
      const rp = new Uint8Array(px), gp = new Uint8Array(px), bp = new Uint8Array(px), ap = new Uint8Array(px);
      for (let p = 0; p < px; p++) {
        rp[p] = l.rgba[p * 4]; gp[p] = l.rgba[p * 4 + 1]; bp[p] = l.rgba[p * 4 + 2]; ap[p] = l.rgba[p * 4 + 3];
      }
      const ec = {
        alpha: encodePsdChannelRleJs(ap, lw, lh),
        r: encodePsdChannelRleJs(rp, lw, lh),
        g: encodePsdChannelRleJs(gp, lw, lh),
        b: encodePsdChannelRleJs(bp, lw, lh),
      };
      li.i32(l.top); li.i32(l.left); li.i32(l.top + lh); li.i32(l.left + lw);
      li.u16(4);
      for (const [cid, data] of [[-1, ec.alpha], [0, ec.r], [1, ec.g], [2, ec.b]]) {
        li.i16(cid); li.i32(data.length);
      }
      wAscii(li, "8BIM");
      wAscii(li, blendKeys[l.blendMode] || "norm");
      li.u8(255); li.u8(0); li.u8(0x08); li.u8(0);

      const extra = new BinWriter();
      extra.i32(0); extra.i32(0);
      const nameStr = String(l.name || "Layer");
      const ascii = [];
      for (let k = 0; k < Math.min(255, nameStr.length); k++) {
        const ch = nameStr.charCodeAt(k);
        ascii.push(ch >= 32 && ch < 127 ? ch : 95);
      }
      extra.u8(ascii.length);
      for (const b of ascii) extra.u8(b);
      while ((extra.pos - 8) % 4 !== 0) extra.u8(0);

      // Unicode layer name ('luni')
      const luni = new BinWriter();
      luni.i32(nameStr.length);
      for (let k = 0; k < nameStr.length; k++) luni.u16(nameStr.charCodeAt(k));
      while (luni.pos % 4 !== 0) luni.u8(0);
      const luniBytes = luni.finish();
      wAscii(extra, "8BIMluni");
      extra.i32(luniBytes.length);
      extra.raw(luniBytes);

      const extraBytes = extra.finish();
      li.i32(extraBytes.length);
      li.raw(extraBytes);
      encChannels.push(ec);
    }
    for (const ec of encChannels) {
      li.raw(ec.alpha); li.raw(ec.r); li.raw(ec.g); li.raw(ec.b);
    }
    if (li.pos % 2 !== 0) li.u8(0);
    const liBytes = li.finish();

    const lm = new BinWriter();
    lm.i32(liBytes.length);
    lm.raw(liBytes);
    lm.i32(0); // global layer mask info
    const lmBytes = lm.finish();

    // Merged composite image data
    const px = width * height;
    const planes = [new Uint8Array(px), new Uint8Array(px), new Uint8Array(px), new Uint8Array(px)];
    for (let p = 0; p < px; p++) {
      planes[0][p] = compositeRgba[p * 4];
      planes[1][p] = compositeRgba[p * 4 + 1];
      planes[2][p] = compositeRgba[p * 4 + 2];
      planes[3][p] = compositeRgba[p * 4 + 3];
    }
    const compRows = [];
    const compCounts = new Uint16Array(4 * height);
    let useRle = true;
    for (let ci = 0; ci < 4 && useRle; ci++) {
      for (let y = 0; y < height; y++) {
        const before = compRows.length;
        packbitsEncodeRowJs(planes[ci], y * width, width, compRows);
        const rl = compRows.length - before;
        if (rl > 65535) { useRle = false; break; }
        compCounts[ci * height + y] = rl;
      }
    }
    const imgSec = new BinWriter();
    if (useRle) {
      imgSec.u16(1);
      for (let i = 0; i < compCounts.length; i++) imgSec.u16(compCounts[i]);
      imgSec.raw(new Uint8Array(compRows));
    } else {
      imgSec.u16(0);
      for (const pl of planes) imgSec.raw(pl);
    }

    const lmLenBuf = new Uint8Array(4);
    new DataView(lmLenBuf.buffer).setUint32(0, lmBytes.length, false);
    return concatU8([hdr.finish(), lmLenBuf, lmBytes, imgSec.finish()]);
  }

  function encodeAviRawDibJs(rgba, width, height, transparent) {
    if (transparent) {
      const out = new Uint8Array(width * height * 4);
      let p = 0;
      for (let y = height - 1; y >= 0; y--) {
        const row = y * width * 4;
        for (let x = 0; x < width; x++) {
          const si = row + x * 4;
          out[p++] = rgba[si + 2]; out[p++] = rgba[si + 1]; out[p++] = rgba[si]; out[p++] = rgba[si + 3];
        }
      }
      return out;
    }
    const rowBytes = width * 3;
    const stride = (rowBytes + 3) & ~3;
    const out = new Uint8Array(stride * height);
    for (let y = 0; y < height; y++) {
      const srcRow = (height - 1 - y) * width * 4;
      const dstRow = y * stride;
      for (let x = 0; x < width; x++) {
        const si = srcRow + x * 4, di = dstRow + x * 3;
        out[di] = rgba[si + 2]; out[di + 1] = rgba[si + 1]; out[di + 2] = rgba[si];
      }
    }
    return out;
  }

  async function encodeAviBytes(framesRgba, width, height, fps, encodingStr, transparent, quality) {
    if (!framesRgba.length) throw new Error("AVI export requires at least one frame.");
    const encLow = String(encodingStr || "png").trim().toLowerCase();
    const encKind = (encLow === "jpeg" || encLow === "mjpeg" || encLow === "jpg") ? "jpeg"
      : (encLow === "raw" || encLow === "uncompressed" || encLow === "dib") ? "raw" : "png";
    const effFps = Math.max(1, fps | 0);
    const payloads = [];
    let maxFrame = 0;
    for (const rgba of framesRgba) {
      const p = encKind === "jpeg" ? await encodeJpegBytes(rgba, width, height, quality)
        : encKind === "raw" ? encodeAviRawDibJs(rgba, width, height, transparent)
          : await encodePngBytes(rgba, width, height, transparent);
      if (p.length > maxFrame) maxFrame = p.length;
      payloads.push(p);
    }

    const fccBytes = s => new Uint8Array([s.charCodeAt(0), s.charCodeAt(1), s.charCodeAt(2), s.charCodeAt(3)]);
    const u32Le = v => { const b = new Uint8Array(4); new DataView(b.buffer).setUint32(0, v >>> 0, true); return b; };
    const makeChunk = (fcc, data) => {
      const pad = data.length & 1 ? new Uint8Array([0]) : new Uint8Array(0);
      return concatU8([fccBytes(fcc), u32Le(data.length), data, pad]);
    };
    const makeList = (type4, body) => concatU8([fccBytes("LIST"), u32Le(4 + body.length), fccBytes(type4), body]);

    const handler = encKind === "jpeg" ? "MJPG" : encKind === "raw" ? "DIB " : "MPNG";
    const biComp = encKind === "raw" ? 0 : new DataView(fccBytes(handler).buffer).getUint32(0, true);
    const bitCount = encKind === "jpeg" ? 24 : (transparent ? 32 : 24);
    const chunkId = encKind === "raw" ? "00db" : "00dc";
    const fc = payloads.length;
    const usPerFrame = Math.max(1, Math.floor(1000000 / effFps));

    const avih = new Uint8Array(56);
    const adv = new DataView(avih.buffer);
    adv.setUint32(0, usPerFrame, true);
    adv.setUint32(4, maxFrame * effFps, true);
    adv.setUint32(12, 0x110, true);
    adv.setUint32(16, fc, true);
    adv.setUint32(24, 1, true);
    adv.setUint32(28, maxFrame, true);
    adv.setUint32(32, width, true);
    adv.setUint32(36, height, true);

    const strh = new Uint8Array(56);
    strh.set(fccBytes("vids"), 0);
    strh.set(fccBytes(handler), 4);
    const sdv = new DataView(strh.buffer);
    sdv.setUint32(20, 1, true);
    sdv.setUint32(24, effFps, true);
    sdv.setUint32(32, fc, true);
    sdv.setUint32(36, maxFrame, true);
    sdv.setUint32(40, 10000, true);
    sdv.setInt16(52, Math.min(32767, width), true);
    sdv.setInt16(54, Math.min(32767, height), true);

    const strf = new Uint8Array(40);
    const fdv = new DataView(strf.buffer);
    fdv.setUint32(0, 40, true);
    fdv.setInt32(4, width, true);
    fdv.setInt32(8, height, true);
    fdv.setUint16(12, 1, true);
    fdv.setUint16(14, bitCount, true);
    fdv.setUint32(16, biComp, true);
    fdv.setUint32(20, encKind === "raw" ? maxFrame : width * height * (bitCount / 8), true);

    const hdrl = makeList("hdrl", concatU8([makeChunk("avih", avih), makeList("strl", concatU8([makeChunk("strh", strh), makeChunk("strf", strf)]))]));
    const moviParts = [];
    const idx1 = new Uint8Array(fc * 16);
    const idv = new DataView(idx1.buffer);
    let moviPos = 0;
    const cidBytes = fccBytes(chunkId);
    for (let i = 0; i < fc; i++) {
      const p = payloads[i];
      const off = 4 + moviPos;
      const pad = p.length & 1;
      moviParts.push(cidBytes, u32Le(p.length), p);
      if (pad) moviParts.push(new Uint8Array([0]));
      moviPos += 8 + p.length + pad;
      idx1.set(cidBytes, i * 16);
      idv.setUint32(i * 16 + 4, 0x10, true);
      idv.setUint32(i * 16 + 8, off, true);
      idv.setUint32(i * 16 + 12, p.length, true);
    }
    const movi = makeList("movi", concatU8(moviParts));
    const idx1Chunk = makeChunk("idx1", idx1);
    const riffLen = 4 + hdrl.length + movi.length + idx1Chunk.length;
    return concatU8([fccBytes("RIFF"), u32Le(riffLen), fccBytes("AVI "), hdrl, movi, idx1Chunk]);
  }

  function qtBoxJs(fcc, payload) {
    const out = new Uint8Array(8 + payload.length);
    new DataView(out.buffer).setUint32(0, out.length, false);
    for (let i = 0; i < 4; i++) out[4 + i] = fcc.charCodeAt(i);
    out.set(payload, 8);
    return out;
  }

  function qtFullBoxJs(fcc, version, flags, payload) {
    const body = new Uint8Array(4 + payload.length);
    body[0] = version;
    body[1] = (flags >>> 16) & 0xff;
    body[2] = (flags >>> 8) & 0xff;
    body[3] = flags & 0xff;
    body.set(payload, 4);
    return qtBoxJs(fcc, body);
  }

  function buildVideoSampleEntryJs(fcc, width, height, compName, depth, extraBox) {
    const extra = extraBox || new Uint8Array(0);
    const body = new Uint8Array(78 + extra.length);
    const dv = new DataView(body.buffer);
    dv.setUint16(6, 1, false);
    dv.setUint16(24, Math.min(65535, width), false);
    dv.setUint16(26, Math.min(65535, height), false);
    dv.setUint32(28, 0x00480000, false);
    dv.setUint32(32, 0x00480000, false);
    dv.setUint16(40, 1, false);
    const nlen = Math.min(31, compName.length);
    body[42] = nlen;
    for (let i = 0; i < nlen; i++) body[43 + i] = compName.charCodeAt(i);
    dv.setUint16(74, depth, false);
    dv.setInt16(76, -1, false);
    body.set(extra, 78);
    return qtBoxJs(fcc, body);
  }

  function buildIsoBmffVideoJs(ftypPayload, isQt, width, height, fps, sampleEntry, samples) {
    const effFps = Math.max(1, fps | 0);
    const timescale = effFps * 100;
    const sampleDelta = 100;
    const totalSamples = samples.length;
    const duration = totalSamples * sampleDelta;
    const ftyp = qtBoxJs("ftyp", ftypPayload);
    const unityMat = [0x00010000, 0, 0, 0, 0x00010000, 0, 0, 0, 0x40000000];

    const buildMoov = (mdatOff) => {
      const mvhdP = new Uint8Array(96);
      const mdv = new DataView(mvhdP.buffer);
      mdv.setUint32(8, timescale, false);
      mdv.setUint32(12, duration, false);
      mdv.setUint32(16, 0x00010000, false);
      mdv.setUint16(20, 0x0100, false);
      unityMat.forEach((v, idx) => mdv.setUint32(32 + idx * 4, v, false));
      mdv.setUint32(92, 2, false);
      const mvhd = qtFullBoxJs("mvhd", 0, 0, mvhdP);

      const tkhdP = new Uint8Array(80);
      const tdv = new DataView(tkhdP.buffer);
      tdv.setUint32(8, 1, false);
      tdv.setUint32(16, duration, false);
      unityMat.forEach((v, idx) => tdv.setUint32(36 + idx * 4, v, false));
      tdv.setUint32(72, (width << 16) >>> 0, false);
      tdv.setUint32(76, (height << 16) >>> 0, false);
      const tkhd = qtFullBoxJs("tkhd", 0, 3, tkhdP);

      const mdhdP = new Uint8Array(20);
      const mddv = new DataView(mdhdP.buffer);
      mddv.setUint32(8, timescale, false);
      mddv.setUint32(12, duration, false);
      mddv.setUint16(16, 0x55c4, false);
      const mdhd = qtFullBoxJs("mdhd", 0, 0, mdhdP);

      const hdlrName = "VideoHandler";
      const hdlrP = new Uint8Array(20 + 1 + hdlrName.length);
      if (isQt) { for (let i = 0; i < 4; i++) hdlrP[i] = "mhlr".charCodeAt(i); }
      for (let i = 0; i < 4; i++) hdlrP[4 + i] = "vide".charCodeAt(i);
      if (isQt) {
        hdlrP[20] = hdlrName.length;
        for (let i = 0; i < hdlrName.length; i++) hdlrP[21 + i] = hdlrName.charCodeAt(i);
      } else {
        for (let i = 0; i < hdlrName.length; i++) hdlrP[20 + i] = hdlrName.charCodeAt(i);
        hdlrP[20 + hdlrName.length] = 0;
      }
      const hdlr = qtFullBoxJs("hdlr", 0, 0, hdlrP);
      const vmhd = qtFullBoxJs("vmhd", 0, 1, new Uint8Array(8));

      const refEntry = qtFullBoxJs(isQt ? "alis" : "url ", 0, 1, new Uint8Array(0));
      const drefP = new Uint8Array(4 + refEntry.length);
      new DataView(drefP.buffer).setUint32(0, 1, false);
      drefP.set(refEntry, 4);
      const dinf = qtBoxJs("dinf", qtFullBoxJs("dref", 0, 0, drefP));

      const stsdP = new Uint8Array(4 + sampleEntry.length);
      new DataView(stsdP.buffer).setUint32(0, 1, false);
      stsdP.set(sampleEntry, 4);
      const stsd = qtFullBoxJs("stsd", 0, 0, stsdP);

      const sttsP = new Uint8Array(12);
      const sttsDv = new DataView(sttsP.buffer);
      sttsDv.setUint32(0, 1, false); sttsDv.setUint32(4, totalSamples, false); sttsDv.setUint32(8, sampleDelta, false);
      const stts = qtFullBoxJs("stts", 0, 0, sttsP);

      const stssP = new Uint8Array(4 + totalSamples * 4);
      const stssDv = new DataView(stssP.buffer);
      stssDv.setUint32(0, totalSamples, false);
      for (let i = 1; i <= totalSamples; i++) stssDv.setUint32(i * 4, i, false);
      const stss = qtFullBoxJs("stss", 0, 0, stssP);

      const stscP = new Uint8Array(16);
      const stscDv = new DataView(stscP.buffer);
      stscDv.setUint32(0, 1, false); stscDv.setUint32(4, 1, false); stscDv.setUint32(8, totalSamples, false); stscDv.setUint32(12, 1, false);
      const stsc = qtFullBoxJs("stsc", 0, 0, stscP);

      const stszP = new Uint8Array(8 + totalSamples * 4);
      const stszDv = new DataView(stszP.buffer);
      stszDv.setUint32(4, totalSamples, false);
      for (let i = 0; i < totalSamples; i++) stszDv.setUint32(8 + i * 4, samples[i].length, false);
      const stsz = qtFullBoxJs("stsz", 0, 0, stszP);

      const stcoP = new Uint8Array(8);
      const stcoDv = new DataView(stcoP.buffer);
      stcoDv.setUint32(0, 1, false); stcoDv.setUint32(4, mdatOff >>> 0, false);
      const stco = qtFullBoxJs("stco", 0, 0, stcoP);

      const stbl = qtBoxJs("stbl", concatU8([stsd, stts, stss, stsc, stsz, stco]));
      const minf = qtBoxJs("minf", concatU8([vmhd, dinf, stbl]));
      const mdia = qtBoxJs("mdia", concatU8([mdhd, hdlr, minf]));
      const trak = qtBoxJs("trak", concatU8([tkhd, mdia]));
      return qtBoxJs("moov", concatU8([mvhd, trak]));
    };

    const probeMoov = buildMoov(0);
    const mdatDataOff = ftyp.length + probeMoov.length + 8;
    const finalMoov = buildMoov(mdatDataOff);
    let mdatPayloadLen = 0;
    for (const s of samples) mdatPayloadLen += s.length;
    const mdatHdr = new Uint8Array(8);
    new DataView(mdatHdr.buffer).setUint32(0, mdatPayloadLen + 8, false);
    for (let i = 0; i < 4; i++) mdatHdr[4 + i] = "mdat".charCodeAt(i);
    return concatU8([ftyp, finalMoov, mdatHdr, ...samples]);
  }

  async function encodeMovBytes(framesRgba, width, height, fps, encodingStr, transparent, quality) {
    if (!framesRgba.length) throw new Error("MOV export requires at least one frame.");
    const encLow = String(encodingStr || "png").trim().toLowerCase();
    const encKind = (encLow === "jpeg" || encLow === "mjpeg" || encLow === "jpg" || encLow === "photo-jpeg") ? "jpeg"
      : (encLow === "raw" || encLow === "uncompressed") ? "raw" : "png";
    const samples = [];
    for (const rgba of framesRgba) {
      if (encKind === "jpeg") {
        samples.push(await encodeJpegBytes(rgba, width, height, quality));
      } else if (encKind === "raw") {
        if (transparent) {
          const out = new Uint8Array(rgba.length);
          for (let i = 0; i < rgba.length; i += 4) {
            out[i] = rgba[i + 3]; out[i + 1] = rgba[i]; out[i + 2] = rgba[i + 1]; out[i + 3] = rgba[i + 2];
          }
          samples.push(out);
        } else {
          const px = rgba.length / 4;
          const out = new Uint8Array(px * 3);
          for (let p = 0; p < px; p++) {
            out[p * 3] = rgba[p * 4]; out[p * 3 + 1] = rgba[p * 4 + 1]; out[p * 3 + 2] = rgba[p * 4 + 2];
          }
          samples.push(out);
        }
      } else {
        samples.push(await encodePngBytes(rgba, width, height, transparent));
      }
    }
    const fcc = encKind === "jpeg" ? "jpeg" : encKind === "raw" ? "raw " : "png ";
    const compName = encKind === "jpeg" ? "Photo - JPEG" : encKind === "raw" ? "None" : "PNG";
    const depth = encKind === "jpeg" ? 24 : (transparent ? 32 : 24);
    const sampleEntry = buildVideoSampleEntryJs(fcc, width, height, compName, depth);
    const ftypP = new Uint8Array([0x71, 0x74, 0x20, 0x20, 0x00, 0x00, 0x02, 0x00, 0x71, 0x74, 0x20, 0x20]);
    return buildIsoBmffVideoJs(ftypP, true, width, height, fps, sampleEntry, samples);
  }

  class H264BitWriterJs {
    constructor() { this.bytes = []; this.cur = 0; this.bitsUsed = 0; }
    writeBit(bit) {
      this.cur = (this.cur << 1) | (bit & 1);
      this.bitsUsed++;
      if (this.bitsUsed === 8) { this.bytes.push(this.cur); this.cur = 0; this.bitsUsed = 0; }
    }
    writeBits(val, cnt) { for (let i = cnt - 1; i >= 0; i--) this.writeBit((val >>> i) & 1); }
    writeUe(val) {
      const cn = (val >>> 0) + 1;
      const bits = 32 - Math.clz32(cn);
      for (let i = 0; i < bits - 1; i++) this.writeBit(0);
      this.writeBits(cn, bits);
    }
    writeSe(val) { this.writeUe(val <= 0 ? -val * 2 : val * 2 - 1); }
    byteAlignZeros() {
      if (this.bitsUsed > 0) { this.bytes.push((this.cur << (8 - this.bitsUsed)) & 0xff); this.cur = 0; this.bitsUsed = 0; }
    }
    writeRawBytesAligned(u8) {
      this.byteAlignZeros();
      for (let i = 0; i < u8.length; i++) this.bytes.push(u8[i]);
    }
    writeRbspTrailing() { this.writeBit(1); this.byteAlignZeros(); }
    intoNalWithEpb(nalHeader) {
      const nal = [nalHeader];
      let z = 0;
      for (let i = 0; i < this.bytes.length; i++) {
        const b = this.bytes[i];
        if (z >= 2 && b <= 3) { nal.push(0x03); z = 0; }
        nal.push(b);
        z = b === 0 ? z + 1 : 0;
      }
      return new Uint8Array(nal);
    }
  }

  function buildH264SpsJs(evenW, evenH) {
    const mbW = Math.ceil(evenW / 16), mbH = Math.ceil(evenH / 16);
    const cropR = (mbW * 16 - evenW) >> 1, cropB = (mbH * 16 - evenH) >> 1;
    const bw = new H264BitWriterJs();
    bw.writeBits(66, 8); bw.writeBits(0xc0, 8); bw.writeBits(mbW * mbH > 8192 ? 51 : 41, 8);
    bw.writeUe(0); bw.writeUe(0); bw.writeUe(2); bw.writeUe(1); bw.writeBit(0);
    bw.writeUe(mbW - 1); bw.writeUe(mbH - 1);
    bw.writeBit(1); bw.writeBit(1);
    if (cropR > 0 || cropB > 0) {
      bw.writeBit(1); bw.writeUe(0); bw.writeUe(cropR); bw.writeUe(0); bw.writeUe(cropB);
    } else {
      bw.writeBit(0);
    }
    bw.writeBit(0);
    bw.writeRbspTrailing();
    return bw.intoNalWithEpb(0x67);
  }

  function buildH264PpsJs() {
    const bw = new H264BitWriterJs();
    bw.writeUe(0); bw.writeUe(0); bw.writeBit(0); bw.writeBit(0);
    bw.writeUe(0); bw.writeUe(0); bw.writeUe(0);
    bw.writeBit(0); bw.writeBits(0, 2);
    bw.writeSe(0); bw.writeSe(0); bw.writeSe(0);
    bw.writeBit(0); bw.writeBit(0); bw.writeBit(0);
    bw.writeRbspTrailing();
    return bw.intoNalWithEpb(0x68);
  }

  function encodeH264IpcmIdrAvccJs(rgba, srcW, srcH, evenW, evenH, frameIdx) {
    const mbW = Math.ceil(evenW / 16), mbH = Math.ceil(evenH / 16);
    const padW = mbW * 16, padH = mbH * 16;
    const uvW = padW >> 1, uvH = padH >> 1;
    const yPlane = new Uint8Array(padW * padH);
    const cbPlane = new Uint8Array(uvW * uvH);
    const crPlane = new Uint8Array(uvW * uvH);
    const maxSx = Math.max(0, srcW - 1), maxSy = Math.max(0, srcH - 1);

    for (let y = 0; y < padH; y++) {
      const sy = y < maxSy ? y : maxSy;
      const dstRow = y * padW, srcRow = sy * srcW;
      for (let x = 0; x < padW; x++) {
        const sx = x < maxSx ? x : maxSx;
        const si = (srcRow + sx) * 4;
        const yv = ((66 * rgba[si] + 129 * rgba[si + 1] + 25 * rgba[si + 2] + 128) >> 8) + 16;
        yPlane[dstRow + x] = yv < 16 ? 16 : yv > 235 ? 235 : yv;
      }
    }
    for (let cy = 0; cy < uvH; cy++) {
      const sy0 = Math.min(maxSy, cy * 2), sy1 = Math.min(maxSy, cy * 2 + 1);
      const crow = cy * uvW;
      for (let cx = 0; cx < uvW; cx++) {
        const sx0 = Math.min(maxSx, cx * 2), sx1 = Math.min(maxSx, cx * 2 + 1);
        const i00 = (sy0 * srcW + sx0) * 4, i10 = (sy0 * srcW + sx1) * 4;
        const i01 = (sy1 * srcW + sx0) * 4, i11 = (sy1 * srcW + sx1) * 4;
        const r = (rgba[i00] + rgba[i10] + rgba[i01] + rgba[i11] + 2) >> 2;
        const g = (rgba[i00 + 1] + rgba[i10 + 1] + rgba[i01 + 1] + rgba[i11 + 1] + 2) >> 2;
        const b = (rgba[i00 + 2] + rgba[i10 + 2] + rgba[i01 + 2] + rgba[i11 + 2] + 2) >> 2;
        const cb = ((-38 * r - 74 * g + 112 * b + 128) >> 8) + 128;
        const cr = ((112 * r - 94 * g - 18 * b + 128) >> 8) + 128;
        cbPlane[crow + cx] = cb < 16 ? 16 : cb > 240 ? 240 : cb;
        crPlane[crow + cx] = cr < 16 ? 16 : cr > 240 ? 240 : cr;
      }
    }

    const bw = new H264BitWriterJs();
    bw.writeUe(0); bw.writeUe(7); bw.writeUe(0);
    bw.writeBits(0, 4);
    bw.writeUe(frameIdx & 1);
    bw.writeBit(0); bw.writeBit(0); bw.writeSe(0);
    const mbBuf = new Uint8Array(384);
    for (let mby = 0; mby < mbH; mby++) {
      for (let mbx = 0; mbx < mbW; mbx++) {
        bw.writeUe(25); // I_PCM
        let k = 0;
        for (let r = 0; r < 16; r++) {
          const s = (mby * 16 + r) * padW + mbx * 16;
          mbBuf.set(yPlane.subarray(s, s + 16), k); k += 16;
        }
        for (let r = 0; r < 8; r++) {
          const s = (mby * 8 + r) * uvW + mbx * 8;
          mbBuf.set(cbPlane.subarray(s, s + 8), k); k += 8;
        }
        for (let r = 0; r < 8; r++) {
          const s = (mby * 8 + r) * uvW + mbx * 8;
          mbBuf.set(crPlane.subarray(s, s + 8), k); k += 8;
        }
        bw.writeRawBytesAligned(mbBuf);
      }
    }
    bw.writeRbspTrailing();
    const nal = bw.intoNalWithEpb(0x65);
    const sample = new Uint8Array(4 + nal.length);
    new DataView(sample.buffer).setUint32(0, nal.length, false);
    sample.set(nal, 4);
    return sample;
  }

  async function encodeMp4Bytes(framesRgba, width, height, fps, encodingStr, quality) {
    if (!framesRgba.length) throw new Error("MP4 export requires at least one frame.");
    const encLow = String(encodingStr || "h264").trim().toLowerCase();
    const isMjpeg = encLow === "mjpeg" || encLow === "jpeg" || encLow === "jpg";
    const effFps = Math.max(1, fps | 0);
    const asciiU8 = s => new Uint8Array([...s].map(c => c.charCodeAt(0)));

    if (!isMjpeg) {
      const evenW = (width + 1) & ~1, evenH = (height + 1) & ~1;
      const sps = buildH264SpsJs(evenW, evenH);
      const pps = buildH264PpsJs();
      const samples = framesRgba.map((rgba, idx) => encodeH264IpcmIdrAvccJs(rgba, width, height, evenW, evenH, idx));
      const avccP = new Uint8Array(11 + sps.length + pps.length);
      const dv = new DataView(avccP.buffer);
      avccP[0] = 1; avccP[1] = sps[1]; avccP[2] = sps[2]; avccP[3] = sps[3]; avccP[4] = 0xff; avccP[5] = 0xe1;
      dv.setUint16(6, sps.length, false);
      avccP.set(sps, 8);
      avccP[8 + sps.length] = 1;
      dv.setUint16(9 + sps.length, pps.length, false);
      avccP.set(pps, 11 + sps.length);
      const sampleEntry = buildVideoSampleEntryJs("avc1", evenW, evenH, "AVC Coding", 24, qtBoxJs("avcC", avccP));
      const ftypP = concatU8([asciiU8("isom"), new Uint8Array([0, 0, 2, 0]), asciiU8("isomiso2avc1mp41")]);
      return buildIsoBmffVideoJs(ftypP, false, evenW, evenH, effFps, sampleEntry, samples);
    }

    const samples = [];
    let maxSz = 0, sumSz = 0;
    for (const rgba of framesRgba) {
      const jpg = await encodeJpegBytes(rgba, width, height, quality);
      if (jpg.length > maxSz) maxSz = jpg.length;
      sumSz += jpg.length;
      samples.push(jpg);
    }
    const avgBitrate = Math.floor((sumSz * 8 * effFps) / Math.max(1, samples.length)) >>> 0;
    const maxBitrate = (maxSz * 8 * effFps) >>> 0;
    const esdsP = new Uint8Array(25);
    const edv = new DataView(esdsP.buffer);
    esdsP[0] = 0x03; esdsP[1] = 23; edv.setUint16(2, 1, false); esdsP[4] = 0;
    esdsP[5] = 0x04; esdsP[6] = 15; esdsP[7] = 0x6c; esdsP[8] = 0x11;
    edv.setUint32(12, maxBitrate, false); edv.setUint32(16, avgBitrate, false);
    esdsP[20] = 0x06; esdsP[21] = 1; esdsP[22] = 0x02;
    const sampleEntry = buildVideoSampleEntryJs("mp4v", width, height, "Motion JPEG", 24, qtFullBoxJs("esds", 0, 0, esdsP.subarray(0, 23)));
    const ftypP = concatU8([asciiU8("isom"), new Uint8Array([0, 0, 2, 0]), asciiU8("isomiso2mp41")]);
    return buildIsoBmffVideoJs(ftypP, false, width, height, effFps, sampleEntry, samples);
  }

  // ── Command Dispatcher ──────────────────────────────────────────────────────

  function requireSession() {
    if (!activeSession) throw new Error("No Spine data loaded.");
    return activeSession;
  }

  function checkVersionPairMatchJs(skelName, skelFamily, skelRaw, atlasName, atlasVersion) {
    if ((skelFamily === "3.8") === (atlasVersion === "3.8")) return null;
    const skelDesc = skelRaw && skelRaw !== skelFamily ? `${skelRaw} (${skelFamily} series)` : skelFamily;
    return `Spine version mismatch: ${skelName} (Spine ${skelDesc}) and ${atlasName} (Spine ${atlasVersion}). Please use matching .skel/.json and .atlas versions.`;
  }

  async function scanVfsFolderCandidates(folderKey) {
    const folder = vfsFolders.get(folderKey);
    if (!folder?.files) {
      return {
        folder: folderKey,
        canImport: false,
        versionMatch: false,
        error: `Folder is invalid or not selected in the browser: ${folderKey}`,
        pngCount: 0,
        selectedSkeleton: null,
        selectedAtlas: null,
        skeletons: [],
        atlases: [],
        chosenSkel: null,
        chosenAtlas: null,
      };
    }
    const skels = [];
    const atlases = [];
    let pngCount = 0;

    for (const entry of folder.files.values()) {
      if (entry.ext === "skel") {
        skels.push({ depth: entry.depth, isJson: false, entry });
      } else if (entry.ext === "json") {
        try {
          const parsed = JSON.parse(await readEntryText(entry));
          if (parsed && typeof parsed === "object" && (parsed.bones || parsed.skeleton || parsed.slots || parsed.skins || parsed.animations)) {
            skels.push({ depth: entry.depth, isJson: true, entry, parsed });
          }
        } catch (_) {}
      } else if (entry.ext === "atlas") {
        atlases.push({ depth: entry.depth, entry });
      } else if (entry.ext === "png") {
        pngCount += 1;
      }
    }

    let best = null;
    for (const s of skels) {
      const sStem = fileStem(s.entry.relPath).toLowerCase();
      const sDir = parentDir(s.entry.relPath);
      for (const a of atlases) {
        const aStem = fileStem(a.entry.relPath).toLowerCase();
        const aDir = parentDir(a.entry.relPath);
        const score = [
          !(sStem === aStem && sDir === aDir) ? 1 : 0,
          s.depth + a.depth,
          s.isJson ? 0 : 1,
          s.entry.relPath,
        ];
        let better = !best;
        if (best) {
          for (let k = 0; k < score.length; k++) {
            if (score[k] < best.score[k]) { better = true; break; }
            if (score[k] > best.score[k]) break;
          }
        }
        if (better) best = { score, s, a };
      }
    }

    const chosenSkel = best ? best.s : (skels[0] || null);
    const chosenAtlas = best ? best.a : (atlases[0] || null);

    const skelInfos = [];
    for (const s of skels) {
      let det = null;
      if (s.isJson) {
        try {
          const doc = s.parsed || JSON.parse(await readEntryText(s.entry));
          s.parsed = doc;
          det = detectJsonVersion(doc);
        } catch (_) {}
      } else {
        try {
          const bytes = await readEntryBytes(s.entry);
          s._bytes = bytes;
          det = detectSkelVersionBytes(bytes);
        } catch (_) {}
      }
      const isSelected = chosenSkel === s;
      s._det = det;
      skelInfos.push({
        name: s.entry.relPath,
        path: `${folderKey}/${s.entry.relPath}`,
        kind: s.isJson ? "json" : "skel",
        version: det ? (det.raw || `${det.version} (default)`) : "unreadable",
        versionFamily: det ? det.version : "unknown",
        isSelected,
      });
    }

    const atlasInfos = [];
    for (const a of atlases) {
      let ver = "unknown";
      try {
        const text = await readEntryText(a.entry);
        a._text = text;
        ver = detectAtlasVersion(text);
      } catch (_) {}
      const isSelected = chosenAtlas === a;
      a._version = ver;
      atlasInfos.push({
        name: a.entry.relPath,
        path: `${folderKey}/${a.entry.relPath}`,
        kind: "atlas",
        version: ver,
        versionFamily: ver,
        isSelected,
      });
    }

    skelInfos.sort((a, b) => (b.isSelected ? 1 : 0) - (a.isSelected ? 1 : 0) || a.name.localeCompare(b.name));
    atlasInfos.sort((a, b) => (b.isSelected ? 1 : 0) - (a.isSelected ? 1 : 0) || a.name.localeCompare(b.name));

    const missing = [];
    if (!skels.length) missing.push(".skel/.json");
    if (!atlases.length) missing.push(".atlas");
    if (!pngCount) missing.push(".png");

    let canImport = false;
    let versionMatch = false;
    let error = null;
    if (missing.length) {
      error = `Folder must contain .skel/.json, .atlas, and .png files. Missing: ${missing.join(", ")}.`;
    } else if (chosenSkel?._det && chosenAtlas?._version && chosenAtlas._version !== "unknown") {
      const mismatchErr = checkVersionPairMatchJs(
        chosenSkel.entry.relPath,
        chosenSkel._det.version,
        chosenSkel._det.raw,
        chosenAtlas.entry.relPath,
        chosenAtlas._version
      );
      if (mismatchErr) {
        error = mismatchErr;
      } else {
        canImport = true;
        versionMatch = true;
      }
    } else {
      error = "Could not detect the Spine version of .skel/.json or .atlas in this folder.";
    }

    return {
      folder: folderKey,
      canImport,
      versionMatch,
      error,
      pngCount,
      selectedSkeleton: skelInfos.find(x => x.isSelected) || null,
      selectedAtlas: atlasInfos.find(x => x.isSelected) || null,
      skeletons: skelInfos,
      atlases: atlasInfos,
      chosenSkel,
      chosenAtlas,
    };
  }

  async function inspectFolderVfs(folderKey) {
    const res = await scanVfsFolderCandidates(folderKey);
    return {
      folder: res.folder,
      canImport: res.canImport,
      versionMatch: res.versionMatch,
      error: res.error,
      pngCount: res.pngCount,
      selectedSkeleton: res.selectedSkeleton,
      selectedAtlas: res.selectedAtlas,
      skeletons: res.skeletons,
      atlases: res.atlases,
    };
  }

  async function loadFolderSession(folderKey) {
    const scan = await scanVfsFolderCandidates(folderKey);
    if (!scan.canImport) {
      throw new Error(scan.error || "Failed to import folder.");
    }
    const chosenSkel = scan.chosenSkel;
    const chosenAtlas = scan.chosenAtlas;
    const atlasText = chosenAtlas._text ?? await readEntryText(chosenAtlas.entry);
    const atlasVersion = chosenAtlas._version || detectAtlasVersion(atlasText);
    const atlasDoc = parseAtlasText(atlasText);
    const atlasDir = parentDir(chosenAtlas.entry.relPath);
    const textures = [];
    for (const page of atlasDoc.pages) {
      const pngEntry = resolveRelativeVfs(folderKey, atlasDir, page.image);
      if (!pngEntry) throw new Error(`PNG image "${page.image}" not found in folder.`);
      const dataUrl = await readEntryDataUrl(pngEntry);
      if ((!page.width || !page.height) && typeof Image !== "undefined") {
        await new Promise(res => {
          const im = new Image();
          im.onload = () => { page.width = im.naturalWidth; page.height = im.naturalHeight; res(); };
          im.onerror = res;
          im.src = dataUrl;
        });
      }
      textures.push({ name: page.image, data_url: dataUrl, bytes: await readEntryBytes(pngEntry) });
    }

    let sourceVersion = "3.8", rawSpineVersion = "3.8.75", sourceV43Json = null, sourceV41Json = null, sourceJson = null;
    if (chosenSkel.isJson) {
      const doc = chosenSkel.parsed || JSON.parse(await readEntryText(chosenSkel.entry));
      const det = chosenSkel._det || detectJsonVersion(doc);
      sourceVersion = det.version;
      rawSpineVersion = det.raw;
      if (sourceVersion === "4.3") {
        sourceV43Json = doc;
        sourceJson = convert43To38(doc);
      } else if (sourceVersion === "4.1") {
        sourceV41Json = doc;
        sourceJson = convert41To38(doc);
      } else {
        sourceJson = doc;
      }
    } else {
      const bytes = chosenSkel._bytes || await readEntryBytes(chosenSkel.entry);
      const det = chosenSkel._det || detectSkelVersionBytes(bytes);
      sourceVersion = det.version;
      rawSpineVersion = det.raw;
      if (sourceVersion === "4.3") {
        sourceV43Json = read43SkelToJson(bytes);
        sourceJson = convert43To38(sourceV43Json);
      } else if (sourceVersion === "4.1") {
        sourceV41Json = read41SkelToJson(bytes);
        sourceJson = convert41To38(sourceV41Json);
      } else {
        sourceJson = read38SkelToJson(bytes);
      }
    }

    const inputPath = `${folderKey}/${chosenSkel.entry.relPath}`;
    const atlasPath = `${folderKey}/${chosenAtlas.entry.relPath}`;
    activeSession = {
      folderKey,
      inputPath,
      atlasPath,
      atlasText,
      atlasVersion,
      atlasDoc,
      textures,
      sourceVersion,
      rawSpineVersion,
      sourceV43Json,
      sourceV41Json,
      sourceJson,
      sourceEdited: false,
      activeSkins: [],
      undoStack: [],
      redoStack: [],
      previewState: { anim: null, looping: false, time: 0 },
    };
    return {
      input: inputPath,
      atlas: atlasPath,
      png_count: scan.pngCount,
      summary: buildSummary(activeSession),
    };
  }

  function formatJsonMinimalOrJs(val, fmt, pretty, depth = 0) {
    if (val === null || val === undefined) return "null";
    if (typeof val === "boolean" || typeof val === "number") return String(val);
    if (typeof val === "string") {
      if (fmt === "minimal" && !["true", "false", "null"].includes(val) && val &&
          !/^[0-9.+-]/.test(val) && !/[\s:{}\[\],"\\]/.test(val)) {
        return val;
      }
      return JSON.stringify(val);
    }
    if (Array.isArray(val)) {
      if (!val.length) return "[]";
      const allPrim = val.every(v => v === null || typeof v !== "object");
      const pad = "  ".repeat(depth + 1);
      const padEnd = "  ".repeat(depth);
      const items = val.map(v => formatJsonMinimalOrJs(v, fmt, pretty, depth + 1));
      if (!pretty) return `[${items.join(",")}]`;
      if (allPrim) return `[${items.join(", ")}]`;
      return `[\n${items.map(s => `${pad}${s}`).join(",\n")}\n${padEnd}]`;
    }
    const entries = Object.entries(val);
    if (!entries.length) return "{}";
    const pad = "  ".repeat(depth + 1);
    const padEnd = "  ".repeat(depth);
    const lines = entries.map(([k, v]) => {
      const bare = fmt === "javascript"
        ? /^[a-zA-Z_$][a-zA-Z0-9_$]*$/.test(k)
        : (k && !["true", "false", "null"].includes(k) && !/^[0-9.+-]/.test(k) && !/[\s:{}\[\],"\\]/.test(k));
      const keyStr = bare ? k : JSON.stringify(k);
      const vStr = formatJsonMinimalOrJs(v, fmt, pretty, depth + 1);
      return `${pretty ? pad : ""}${keyStr}${pretty ? ": " : ":"}${vStr}`;
    });
    return pretty ? `{\n${lines.join(",\n")}\n${padEnd}}` : `{${lines.join(",")}}`;
  }

  function prepareExportJsonDoc(raw, nonessential, animCleanup, warnings) {
    const doc = structuredClone(raw);
    let excluded = 0;
    const skins = Array.isArray(doc.skins) ? doc.skins : Object.values(doc.skins || {});
    for (const sk of skins) {
      if (!nonessential && Array.isArray(doc.skins)) delete sk.color;
      const atts = Array.isArray(doc.skins) ? sk.attachments : sk;
      for (const slotMap of Object.values(atts || {})) {
        for (const [k, att] of Object.entries(slotMap || {})) {
          if (att?.export === false) {
            delete slotMap[k];
            excluded++;
          } else if (att && typeof att === "object") {
            delete att.export;
            if (!nonessential && (att.type === "mesh" || att.type === "linkedmesh")) {
              delete att.edges; delete att.width; delete att.height;
            }
          }
        }
      }
    }
    if (excluded > 0) warnings.push(`Skipped ${excluded} attachment(s) with Export = false.`);
    if (!nonessential) {
      if (doc.skeleton) { delete doc.skeleton.images; delete doc.skeleton.audio; delete doc.skeleton.fps; }
      for (const b of doc.bones || []) { delete b.color; delete b.icon; delete b.visible; }
      for (const s of doc.slots || []) delete s.visible;
    }
    if (animCleanup && doc.animations) {
      let cleaned = 0;
      for (const anim of Object.values(doc.animations)) {
        if (!anim.bones) continue;
        for (const [bKey, tracks] of Object.entries(anim.bones)) {
          for (const [pKey, frames] of Object.entries(tracks)) {
            if (!Array.isArray(frames) || !frames.length || frames.every(f => {
              if (pKey === "rotate") return Math.abs(f.value ?? f.angle ?? 0) < 1e-4;
              if (pKey === "translate" || pKey === "shear") return Math.abs(f.x || 0) < 1e-4 && Math.abs(f.y || 0) < 1e-4;
              if (pKey === "scale") return Math.abs((f.x ?? 1) - 1) < 1e-4 && Math.abs((f.y ?? 1) - 1) < 1e-4;
              return false;
            })) {
              delete tracks[pKey];
              cleaned++;
            }
          }
          if (!Object.keys(tracks).length) delete anim.bones[bKey];
        }
        if (!Object.keys(anim.bones).length) delete anim.bones;
      }
      if (cleaned > 0) warnings.push(`Animation clean up: removed ${cleaned} default track(s).`);
    }
    return doc;
  }

  function resolveDirHandleForOutput(outputPath) {
    const norm = normPath(String(outputPath || "").trim()).replace(/\/+$/, "");
    if (!norm) return null;
    if (dirHandlesByPath.has(norm)) return { dirKey: norm, handle: dirHandlesByPath.get(norm), subPath: "" };
    for (const [k, h] of dirHandlesByPath.entries()) {
      if (norm.startsWith(`${k}/`)) {
        return { dirKey: k, handle: h, subPath: norm.slice(k.length + 1) };
      }
    }
    return null;
  }

  async function writeNestedDirHandleFile(rootHandle, relPath, bytes) {
    const parts = normPath(relPath).split("/").filter(Boolean);
    if (!parts.length) throw new Error("Invalid output filename.");
    let dir = rootHandle;
    for (let i = 0; i < parts.length - 1; i++) {
      dir = await dir.getDirectoryHandle(parts[i], { create: true });
    }
    const fh = await dir.getFileHandle(parts[parts.length - 1], { create: true });
    const w = await fh.createWritable();
    await w.write(bytes);
    await w.close();
  }

  async function writeExportOutput(outputDir, filename, bytes, mime = "application/octet-stream") {
    const cleanName = normPath(filename).replace(/^\/+/, "");
    const directFile = fileHandlesByPath.get(normPath(outputDir));
    if (directFile) {
      const w = await directFile.createWritable();
      await w.write(bytes);
      await w.close();
      return normPath(outputDir);
    }
    const resolvedDir = resolveDirHandleForOutput(outputDir);
    if (resolvedDir) {
      const targetRel = resolvedDir.subPath && !/\.[a-z0-9]{1,5}$/i.test(resolvedDir.subPath)
        ? `${resolvedDir.subPath}/${cleanName}`
        : cleanName;
      await writeNestedDirHandleFile(resolvedDir.handle, targetRel, bytes);
      return `${resolvedDir.dirKey}/${targetRel}`;
    }
    const flatName = cleanName.split("/").pop() || "export.bin";
    await triggerBrowserDownloadStaggered(flatName, bytes, mime);
    return `download://${flatName}`;
  }

  // ── Web Media Export Job Manager (GIF, PNG, APNG, PSD, JPEG, AVI, MOV, MP4) ─

  const webMediaJobs = new Map();
  let webMediaJobSeq = 1;

  function sanitizeExportNameJs(name) {
    const out = String(name || "").trim().replace(/[^a-zA-Z0-9._-]/g, "_").replace(/^_+|_+$/g, "");
    return out || "export";
  }

  function mediaFormatMetaJs(rawFmt) {
    const f = String(rawFmt || "gif").trim().toLowerCase();
    if (f === "png") return { id: "png", name: "PNG", ext: "png", mime: "image/png", sequence: true, minFps: 1, maxFps: 120 };
    if (f === "apng") return { id: "apng", name: "APNG", ext: "apng", mime: "image/apng", sequence: false, minFps: 1, maxFps: 120 };
    if (f === "psd") return { id: "psd", name: "PSD", ext: "psd", mime: "image/vnd.adobe.photoshop", sequence: true, minFps: 1, maxFps: 120 };
    if (f === "jpeg" || f === "jpg") return { id: "jpeg", name: "JPEG", ext: "jpg", mime: "image/jpeg", sequence: true, minFps: 1, maxFps: 120 };
    if (f === "avi") return { id: "avi", name: "AVI", ext: "avi", mime: "video/x-msvideo", sequence: false, minFps: 1, maxFps: 120 };
    if (f === "mov" || f === "quicktime") return { id: "mov", name: "MOV", ext: "mov", mime: "video/quicktime", sequence: false, minFps: 1, maxFps: 120 };
    if (f === "mp4" || f === "h264") return { id: "mp4", name: "MP4", ext: "mp4", mime: "video/mp4", sequence: false, minFps: 1, maxFps: 120 };
    return { id: "gif", name: "GIF", ext: "gif", mime: "image/gif", sequence: false, minFps: 24, maxFps: 90 };
  }

  function mediaSupportsTransparencyJs(fmtId, videoEncoding) {
    if (fmtId === "gif" || fmtId === "png" || fmtId === "apng" || fmtId === "psd") return true;
    if (fmtId === "jpeg" || fmtId === "mp4") return false;
    const enc = String(videoEncoding || "").trim().toLowerCase();
    return enc !== "jpeg" && enc !== "jpg" && enc !== "mjpeg";
  }

  function resolveMediaAnimationsJs(session, opts) {
    const animObj = session.sourceJson?.animations || {};
    const names = Object.keys(animObj).sort();
    const mode = String(opts.animationsMode || "current").toLowerCase();
    const pick = n => [n, n && animObj[n] ? computeAnimDuration(animObj[n]) : 0];
    if (mode === "all") {
      return names.length ? names.map(pick) : [["", 0]];
    }
    if (mode === "single" && opts.animationName && animObj[opts.animationName]) {
      return [pick(opts.animationName)];
    }
    const cur = opts.currentAnimation && animObj[opts.currentAnimation]
      ? opts.currentAnimation
      : (names[0] || "");
    return [pick(cur)];
  }

  function resolveMediaSkinsJs(session, opts) {
    const allNames = (session.sourceJson?.skins || [])
      .map(sk => sk.name)
      .filter(n => n && n !== "default");
    const mode = String(opts.skinsMode || "current").toLowerCase();
    if (mode === "single") {
      const sn = String(opts.skinName || "");
      if (!sn || sn === "<none>" || sn === "default") return [{ label: "default", skins: [] }];
      return [{ label: sn, skins: [sn] }];
    }
    if (mode === "all") {
      if (!allNames.length) return [{ label: "default", skins: [] }];
      return allNames.map(n => ({ label: n, skins: [n] }));
    }
    if (mode === "all_plus_none") {
      return [{ label: "default", skins: [] }, ...allNames.map(n => ({ label: n, skins: [n] }))];
    }
    const cur = Array.isArray(opts.currentSkins) && opts.currentSkins.length
      ? opts.currentSkins.filter(n => n && n !== "default")
      : (session.activeSkins || []);
    return [{ label: cur.length ? cur.join("_") : "default", skins: [...cur] }];
  }

  function sampleMediaSequenceJs(session, animName, duration, skinSel, opts, fps) {
    const prevSkins = [...(session.activeSkins || [])];
    session.activeSkins = [...skinSel.skins];
    const rawFrames = duration > 1e-5 ? Math.max(1, Math.round(duration * fps)) : 0;
    const startFrame = opts.rangeEnabled ? Math.max(0, Math.round(Number(opts.rangeStart) || 0)) : 0;
    const endFrame = opts.rangeEnabled
      ? Math.max(startFrame, Math.round(Number(opts.rangeEnd) || 0))
      : (rawFrames === 0 ? 0 : (opts.includeLastFrame ? rawFrames : Math.max(0, rawFrames - 1)));
    const repeat = Math.max(1, Math.min(10, Math.round(Number(opts.animationRepeat) || 1)));
    const pauseAfter = Math.max(0, Math.min(10, Number(opts.pauseAfter) || 0));
    const baseDelayCs = Math.max(1, Math.round(100 / fps));
    const steps = [];
    const baseCount = Math.min(600, endFrame - startFrame + 1);
    const baseSteps = [];
    for (let i = 0; i < baseCount; i++) {
      const fi = startFrame + i;
      const t = duration > 1e-5 ? Math.min(duration, fi / fps) : 0;
      const pose = evaluateSessionPose(session, animName || null, t);
      baseSteps.push({ time: t, delayCs: baseDelayCs, batches: pose.batches, bones: pose.bones });
    }
    session.activeSkins = prevSkins;
    for (let r = 0; r < repeat; r++) {
      for (const st of baseSteps) {
        steps.push({ time: st.time, delayCs: st.delayCs, batches: st.batches, bones: st.bones });
      }
    }
    if (steps.length && pauseAfter > 1e-4) {
      steps[steps.length - 1].delayCs = Math.min(65535, steps[steps.length - 1].delayCs + Math.round(pauseAfter * 100));
    }
    return steps;
  }

  function computeMediaViewportJs(steps, opts) {
    if (opts.cropEnabled && Number(opts.cropWidth) > 0.5 && Number(opts.cropHeight) > 0.5) {
      return {
        minX: Number(opts.cropX) || 0,
        minY: Number(opts.cropY) || 0,
        width: Number(opts.cropWidth),
        height: Number(opts.cropHeight),
      };
    }
    let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
    for (const st of steps) {
      if (opts.renderImages !== false) {
        for (const b of st.batches || []) {
          for (const v of b.vertices || []) {
            if (v.x < minX) minX = v.x;
            if (v.x > maxX) maxX = v.x;
            if (v.y < minY) minY = v.y;
            if (v.y > maxY) maxY = v.y;
          }
        }
      }
      if (opts.renderBones) {
        for (const bn of st.bones || []) {
          const ex = bn.world_x + bn.a * bn.length;
          const ey = bn.world_y + bn.c * bn.length;
          minX = Math.min(minX, bn.world_x, ex);
          maxX = Math.max(maxX, bn.world_x, ex);
          minY = Math.min(minY, bn.world_y, ey);
          maxY = Math.max(maxY, bn.world_y, ey);
        }
      }
    }
    if (!Number.isFinite(minX)) { minX = -64; maxX = 64; minY = -64; maxY = 64; }
    const pad = 4;
    return {
      minX: minX - pad,
      minY: minY - pad,
      width: Math.max(1, maxX - minX) + pad * 2,
      height: Math.max(1, maxY - minY) + pad * 2,
    };
  }

  function computeMediaOutputDimsJs(vp, opts) {
    const sizeVal = Number(opts.sizeValue) > 0 ? Number(opts.sizeValue) : 100;
    const sizeMode = String(opts.sizeMode || "scale").toLowerCase();
    let ow = vp.width, oh = vp.height;
    if (sizeMode === "width") { ow = sizeVal; oh = ow * (vp.height / Math.max(1e-4, vp.width)); }
    else if (sizeMode === "height") { oh = sizeVal; ow = oh * (vp.width / Math.max(1e-4, vp.height)); }
    else if (sizeMode === "fit") {
      const sc = Math.min(sizeVal / Math.max(1e-4, vp.width), sizeVal / Math.max(1e-4, vp.height));
      ow = vp.width * sc; oh = vp.height * sc;
    } else {
      const pct = Math.max(0.05, Math.min(8, sizeVal / 100));
      ow = vp.width * pct; oh = vp.height * pct;
    }
    return {
      outW: Math.max(1, Math.min(2048, Math.round(ow))),
      outH: Math.max(1, Math.min(2048, Math.round(oh))),
    };
  }

  function expandVideoPauseFramesJs(framesRgba, steps, fps, pauseAfter) {
    if (!framesRgba.length || !pauseAfter || pauseAfter <= 1e-4) return framesRgba;
    const extra = Math.min(fps * 10, Math.round(pauseAfter * fps));
    if (extra <= 0) return framesRgba;
    const last = framesRgba[framesRgba.length - 1];
    const out = [...framesRgba];
    for (let i = 0; i < extra; i++) out.push(last);
    return out;
  }

  function packFramesToSpriteSheetJs(framesRgba, outW, outH, label) {
    const pad = 2;
    const cellW = outW + pad, cellH = outH + pad;
    const cols = Math.max(1, Math.ceil(Math.sqrt(framesRgba.length)));
    const rows = Math.max(1, Math.ceil(framesRgba.length / cols));
    const sheetW = cols * cellW + pad;
    const sheetH = rows * cellH + pad;
    const sheet = new Uint8Array(sheetW * sheetH * 4);
    const digits = Math.max(4, String(Math.max(0, framesRgba.length - 1)).length);
    const atlasLines = [
      `${label}.png`,
      `size:${sheetW},${sheetH}`,
      `filter:Linear,Linear`,
      `pma:false`,
    ];
    for (let i = 0; i < framesRgba.length; i++) {
      const col = i % cols, row = Math.floor(i / cols);
      const ox = pad + col * cellW, oy = pad + row * cellH;
      const fr = framesRgba[i];
      for (let y = 0; y < outH; y++) {
        const srcOff = y * outW * 4;
        const dstOff = ((oy + y) * sheetW + ox) * 4;
        sheet.set(fr.subarray(srcOff, srcOff + outW * 4), dstOff);
      }
      const regName = framesRgba.length <= 1 ? label : `${label}_${String(i).padStart(digits, "0")}`;
      atlasLines.push(regName, `  bounds:${ox},${oy},${outW},${outH}`);
    }
    return { sheet, sheetW, sheetH, atlasText: `${atlasLines.join("\n")}\n` };
  }

  function seqFrameNameJs(label, idx, total, ext) {
    if (total <= 1) return `${label}.${ext}`;
    const digits = Math.max(4, String(total - 1).length);
    return `${label}_${String(idx).padStart(digits, "0")}.${ext}`;
  }

  function buildMediaExportPlanJs(session, opts) {
    const meta = mediaFormatMetaJs(opts.exportFormat || opts.export_format || "gif");
    const rawOut = String(opts.outputPath || opts.output_path || "").trim();
    if (!rawOut) throw new Error(`Please select an output file or folder for ${meta.name} export.`);
    if (!opts.renderImages && !opts.renderBones && !opts.renderOthers) {
      throw new Error("Enable at least one Render layer (Images, Bones, or Others).");
    }
    const rawFps = Math.round(Number(opts.fps) || (meta.id === "gif" ? 50 : 30));
    const fps = Math.max(meta.minFps, Math.min(meta.maxFps, rawFps));
    const warnings = [];
    if (rawFps !== fps) warnings.push(`FPS ${rawFps} was clamped to ${fps} (supported range ${meta.minFps}-${meta.maxFps} for ${meta.name}).`);

    const animations = resolveMediaAnimationsJs(session, opts);
    const skins = resolveMediaSkinsJs(session, opts);
    const inputStem = sanitizeExportNameJs(fileStem(session.inputPath.split(/[\\/]/).pop() || "spine"));
    const outType = String(opts.outputType || "single_file").trim().toLowerCase();
    const tasks = [];

    if (outType === "per_animation") {
      for (const [animName, dur] of animations) {
        const combined = [];
        for (const skin of skins) combined.push(...sampleMediaSequenceJs(session, animName, dur, skin, opts, fps));
        const animPart = animName ? sanitizeExportNameJs(animName) : "setup";
        const label = `${inputStem}-${animPart}`;
        tasks.push({ subDir: meta.sequence ? animPart : "", fileName: `${label}.${meta.ext}`, label, steps: combined });
      }
    } else if (outType === "per_skin") {
      for (const skin of skins) {
        const combined = [];
        for (const [animName, dur] of animations) combined.push(...sampleMediaSequenceJs(session, animName, dur, skin, opts, fps));
        const skinPart = sanitizeExportNameJs(skin.label);
        const label = `${inputStem}-${skinPart}`;
        tasks.push({ subDir: meta.sequence ? skinPart : "", fileName: `${label}.${meta.ext}`, label, steps: combined });
      }
    } else if (outType === "per_animation_and_skin") {
      for (const skin of skins) {
        const skinPart = sanitizeExportNameJs(skin.label);
        for (const [animName, dur] of animations) {
          const steps = sampleMediaSequenceJs(session, animName, dur, skin, opts, fps);
          const animPart = animName ? sanitizeExportNameJs(animName) : "setup";
          const label = `${inputStem}-${skinPart}-${animPart}`;
          tasks.push({ subDir: meta.sequence ? `${skinPart}/${animPart}` : "", fileName: `${label}.${meta.ext}`, label, steps });
        }
      }
    } else {
      const combined = [];
      for (const skin of skins) {
        for (const [animName, dur] of animations) {
          combined.push(...sampleMediaSequenceJs(session, animName, dur, skin, opts, fps));
        }
      }
      const tail = normPath(rawOut).split("/").pop() || "";
      const hasExt = new RegExp(`\\.(gif|png|apng|psd|jpe?g|avi|mov|mp4)$`, "i").test(tail);
      const label = hasExt ? sanitizeExportNameJs(fileStem(tail)) : inputStem;
      const fileName = hasExt ? tail : `${label}.${meta.ext}`;
      tasks.push({ subDir: "", fileName, label, steps: combined });
    }

    const totalFrames = Math.max(1, tasks.reduce((acc, t) => acc + t.steps.length, 0));
    return {
      meta,
      fps,
      rawOut,
      tasks,
      opts,
      warnings,
      totalFrames,
      initialLabel: tasks[0]?.label || inputStem,
    };
  }

  async function executeWebMediaJob(job, session, plan) {
    const yieldFrame = () => new Promise(r => setTimeout(r, 0));
    try {
      const textures = plan.opts.renderImages !== false ? await loadSessionTexturesRgba(session) : [];
      const bgRgb = parseHexRgbArr(plan.opts.backgroundColor);
      const effTrans = mediaSupportsTransparencyJs(plan.meta.id, plan.opts.videoEncoding) && Boolean(plan.opts.transparentBg);
      const pendingFiles = []; // { relPath, bytes, mime }
      let doneFrames = 0;

      for (const task of plan.tasks) {
        if (job.cancelled) { job.progress.status = "cancelled"; return; }
        job.progress.label = task.label;
        const steps = task.steps;
        if (!steps.length) continue;
        const vp = computeMediaViewportJs(steps, plan.opts);
        const { outW, outH } = computeMediaOutputDimsJs(vp, plan.opts);
        const prefixDir = task.subDir ? `${task.subDir}/` : "";

        if (plan.meta.id === "gif") {
          const framesRgba = [];
          for (let i = 0; i < steps.length; i++) {
            if (job.cancelled) { job.progress.status = "cancelled"; return; }
            framesRgba.push(renderStepRgbaModeJs(steps[i], textures, vp, outW, outH, plan.opts, bgRgb, effTrans, false));
            job.progress.current = Math.min(plan.totalFrames, doneFrames + Math.round(((i + 1) / steps.length) * steps.length * 0.6));
            job.progress.percent = Math.min(99, Math.round((job.progress.current / plan.totalFrames) * 100));
            if (i % 2 === 1) await yieldFrame();
          }
          const { palette, transIdx } = buildGifPaletteJs(
            framesRgba,
            Number(plan.opts.colors || 256),
            effTrans,
            Number(plan.opts.alphaThreshold ?? 8),
            Number(plan.opts.quality ?? 10),
          );
          const lookup = new PaletteLookupJs(palette, transIdx);
          const indexed = [];
          for (let i = 0; i < framesRgba.length; i++) {
            if (job.cancelled) { job.progress.status = "cancelled"; return; }
            indexed.push([mapFrameToIndicesJs(framesRgba[i], outW, outH, lookup, transIdx, plan.opts), steps[i].delayCs]);
            if (i % 3 === 2) await yieldFrame();
          }
          const bytes = encodeGif89aJs(outW, outH, palette, transIdx, plan.opts.forever !== false, indexed);
          pendingFiles.push({ relPath: task.fileName, bytes, mime: plan.meta.mime });
          doneFrames += steps.length;
        } else if (plan.meta.id === "png") {
          if (plan.opts.packAtlas) {
            const framesRgba = [];
            for (let i = 0; i < steps.length; i++) {
              if (job.cancelled) { job.progress.status = "cancelled"; return; }
              framesRgba.push(renderStepRgbaModeJs(steps[i], textures, vp, outW, outH, plan.opts, bgRgb, effTrans, true));
              job.progress.current = Math.min(plan.totalFrames, doneFrames + i + 1);
              job.progress.percent = Math.min(99, Math.round((job.progress.current / plan.totalFrames) * 100));
              if (i % 2 === 1) await yieldFrame();
            }
            const { sheet, sheetW, sheetH, atlasText } = packFramesToSpriteSheetJs(framesRgba, outW, outH, task.label);
            const pngBytes = await encodePngBytes(sheet, sheetW, sheetH, effTrans);
            pendingFiles.push({ relPath: `${prefixDir}${task.label}.png`, bytes: pngBytes, mime: "image/png" });
            pendingFiles.push({ relPath: `${prefixDir}${task.label}.atlas`, bytes: new TextEncoder().encode(atlasText), mime: "text/plain" });
            doneFrames += steps.length;
          } else {
            for (let i = 0; i < steps.length; i++) {
              if (job.cancelled) { job.progress.status = "cancelled"; return; }
              const rgba = renderStepRgbaModeJs(steps[i], textures, vp, outW, outH, plan.opts, bgRgb, effTrans, true);
              const bytes = await encodePngBytes(rgba, outW, outH, effTrans);
              pendingFiles.push({ relPath: `${prefixDir}${seqFrameNameJs(task.label, i, steps.length, "png")}`, bytes, mime: "image/png" });
              doneFrames++;
              job.progress.current = doneFrames;
              job.progress.percent = Math.min(99, Math.round((doneFrames / plan.totalFrames) * 100));
              if (i % 2 === 1) await yieldFrame();
            }
          }
        } else if (plan.meta.id === "jpeg") {
          for (let i = 0; i < steps.length; i++) {
            if (job.cancelled) { job.progress.status = "cancelled"; return; }
            const rgba = renderStepRgbaModeJs(steps[i], textures, vp, outW, outH, plan.opts, bgRgb, false, false);
            const bytes = await encodeJpegBytes(rgba, outW, outH, Number(plan.opts.mediaQuality ?? 90));
            pendingFiles.push({ relPath: `${prefixDir}${seqFrameNameJs(task.label, i, steps.length, "jpg")}`, bytes, mime: "image/jpeg" });
            doneFrames++;
            job.progress.current = doneFrames;
            job.progress.percent = Math.min(99, Math.round((doneFrames / plan.totalFrames) * 100));
            if (i % 2 === 1) await yieldFrame();
          }
        } else if (plan.meta.id === "psd") {
          for (let i = 0; i < steps.length; i++) {
            if (job.cancelled) { job.progress.status = "cancelled"; return; }
            const composite = renderStepRgbaModeJs(steps[i], textures, vp, outW, outH, plan.opts, bgRgb, effTrans, true);
            const layers = renderPsdLayersForStepJs(steps[i], textures, vp, outW, outH, plan.opts, bgRgb, composite);
            const bytes = encodePsdBytes(outW, outH, layers, composite);
            pendingFiles.push({ relPath: `${prefixDir}${seqFrameNameJs(task.label, i, steps.length, "psd")}`, bytes, mime: plan.meta.mime });
            doneFrames++;
            job.progress.current = doneFrames;
            job.progress.percent = Math.min(99, Math.round((doneFrames / plan.totalFrames) * 100));
            await yieldFrame();
          }
        } else if (plan.meta.id === "apng") {
          const baseCsCeil = Math.ceil(100 / Math.max(1, plan.fps));
          const apngFrames = [];
          for (let i = 0; i < steps.length; i++) {
            if (job.cancelled) { job.progress.status = "cancelled"; return; }
            const rgba = renderStepRgbaModeJs(steps[i], textures, vp, outW, outH, plan.opts, bgRgb, effTrans, true);
            const hasPause = Number(plan.opts.pauseAfter || 0) > 1e-4 && steps[i].delayCs > baseCsCeil + 1;
            apngFrames.push({ rgba, delayNum: hasPause ? steps[i].delayCs : 1, delayDen: hasPause ? 100 : Math.min(65535, plan.fps) });
            job.progress.current = Math.min(plan.totalFrames, doneFrames + Math.round((i + 1) * 0.7));
            job.progress.percent = Math.min(99, Math.round((job.progress.current / plan.totalFrames) * 100));
            if (i % 2 === 1) await yieldFrame();
          }
          const bytes = await encodeApngBytes(apngFrames, outW, outH, effTrans, plan.opts.forever !== false);
          pendingFiles.push({ relPath: task.fileName, bytes, mime: plan.meta.mime });
          doneFrames += steps.length;
        } else {
          // AVI, MOV, MP4
          const framesRgba = [];
          for (let i = 0; i < steps.length; i++) {
            if (job.cancelled) { job.progress.status = "cancelled"; return; }
            framesRgba.push(renderStepRgbaModeJs(steps[i], textures, vp, outW, outH, plan.opts, bgRgb, effTrans, true));
            job.progress.current = Math.min(plan.totalFrames, doneFrames + Math.round((i + 1) * 0.7));
            job.progress.percent = Math.min(99, Math.round((job.progress.current / plan.totalFrames) * 100));
            if (i % 2 === 1) await yieldFrame();
          }
          const expanded = expandVideoPauseFramesJs(framesRgba, steps, plan.fps, Number(plan.opts.pauseAfter || 0));
          const q = Math.max(1, Math.min(100, Number(plan.opts.mediaQuality ?? 90)));
          const bytes = plan.meta.id === "avi"
            ? await encodeAviBytes(expanded, outW, outH, plan.fps, plan.opts.videoEncoding || "png", effTrans, q)
            : plan.meta.id === "mov"
              ? await encodeMovBytes(expanded, outW, outH, plan.fps, plan.opts.videoEncoding || "png", effTrans, q)
              : await encodeMp4Bytes(expanded, outW, outH, plan.fps, plan.opts.videoEncoding || "h264", q);
          pendingFiles.push({ relPath: task.fileName, bytes, mime: plan.meta.mime });
          doneFrames += steps.length;
        }
        job.progress.current = Math.min(plan.totalFrames, doneFrames);
        job.progress.percent = Math.min(99, Math.round((job.progress.current / plan.totalFrames) * 100));
      }

      if (job.cancelled) { job.progress.status = "cancelled"; return; }

      const written = [];
      const hasNativeFs = Boolean(fileHandlesByPath.get(normPath(plan.rawOut)) || resolveDirHandleForOutput(plan.rawOut));
      if (!hasNativeFs && pendingFiles.length > 4) {
        // Bundle multi-frame sequences into a single ZIP for smooth browser download
        const zipName = `${plan.initialLabel}_${plan.meta.id}.zip`;
        const zipBytes = buildZipArchive(pendingFiles.map(f => ({ name: f.relPath, bytes: f.bytes })));
        await triggerBrowserDownloadStaggered(zipName, zipBytes, "application/zip");
        written.push(`download://${zipName}`);
        plan.warnings.push(`Bundled ${pendingFiles.length} ${plan.meta.name} files into ${zipName} for browser download.`);
      } else {
        for (const f of pendingFiles) {
          written.push(await writeExportOutput(plan.rawOut, f.relPath, f.bytes, f.mime));
        }
      }

      job.progress.files = written;
      job.progress.warnings = plan.warnings;
      job.progress.current = plan.totalFrames;
      job.progress.percent = 100;
      job.progress.status = "done";
      job.lastOutputs = pendingFiles;
    } catch (err) {
      job.progress.status = "error";
      job.progress.error = String(err?.message || err);
    }
  }

  async function invoke(cmd, args = {}) {
    switch (cmd) {
      case "default_export_dir":
        return "download://export";

      case "inspect_import_folder":
        return inspectFolderVfs(args.folder);

      case "import_folder_assets":
        return loadFolderSession(args.folder);

      case "inspect_spine": {
        const s = requireSession();
        return buildSummary(s);
      }

      case "reload_spine":
        return loadFolderSession(requireSession().folderKey);

      case "workspace_frame": {
        const s = requireSession();
        const pose = evaluateSessionPose(s);
        return {
          batches: pose.batches,
          bones: pose.bones,
          textures: s.textures.map(t => ({ data_url: t.data_url })),
        };
      }

      case "start_preview": {
        const s = requireSession();
        s.previewState = { anim: args.animation, looping: Boolean(args.looping), time: Math.max(0, Number(args.startTime || 0)) };
        const pose = evaluateSessionPose(s, args.animation, s.previewState.time);
        return { batches: pose.batches, bones: pose.bones, textures: s.textures.map(t => ({ data_url: t.data_url })) };
      }

      case "next_preview_frame": {
        const s = requireSession();
        const animName = s.previewState.anim;
        const dur = animName ? computeAnimDuration(s.sourceJson.animations?.[animName]) : 0;
        let nextT = s.previewState.time + Math.max(0, Math.min(0.1, Number(args.delta || 0)));
        if (s.previewState.looping && dur > 1e-4) nextT = nextT % dur;
        else if (dur > 0) nextT = Math.min(nextT, dur);
        s.previewState.time = nextT;
        const pose = evaluateSessionPose(s, animName, nextT);
        return { batches: pose.batches, bones: pose.bones };
      }

      case "seek_animation": {
        const s = requireSession();
        const t = Math.max(0, Number(args.time || 0));
        s.previewState = { ...s.previewState, anim: args.animation, time: t };
        const pose = evaluateSessionPose(s, args.animation, t);
        return { batches: pose.batches, bones: pose.bones };
      }

      case "set_active_skins": {
        const s = requireSession();
        s.activeSkins = Array.isArray(args.skinNames) ? [...args.skinNames] : [];
        const useAnim = args.reapplyAnimation ? s.previewState.anim : null;
        const pose = evaluateSessionPose(s, useAnim, s.previewState.time);
        return { batches: pose.batches, bones: pose.bones, textures: [] };
      }

      case "preview_bone_transform": {
        const s = requireSession();
        const pose = evaluateSessionPose(s, null, 0, [args]);
        return { batches: pose.batches, bones: pose.bones };
      }

      case "preview_pose_bone_transform": {
        const s = requireSession();
        const pose = evaluateSessionPose(s, args.animation, Number(args.time || 0), [args]);
        return { batches: pose.batches, bones: pose.bones };
      }

      case "preview_pose_bone_transforms": {
        const s = requireSession();
        const pose = evaluateSessionPose(s, args.animation, Number(args.time || 0), args.transforms || []);
        return { batches: pose.batches, bones: pose.bones };
      }

      case "undo_spine": {
        const s = requireSession();
        if (!s.undoStack.length) throw new Error("Nothing to undo.");
        const curSnap = activeNativeDocJs(s);
        if (curSnap) s.redoStack.push(structuredClone(curSnap));
        const restored = s.undoStack.pop();
        if (s.sourceVersion === "4.3" && s.sourceV43Json) {
          s.sourceV43Json = restored;
          s.sourceJson = convert43To38(restored);
        } else if (s.sourceVersion === "4.1" && s.sourceV41Json) {
          s.sourceV41Json = restored;
          s.sourceJson = convert41To38(restored);
        } else {
          s.sourceJson = restored;
        }
        s.sourceEdited = true;
        return buildSummary(s);
      }

      case "redo_spine": {
        const s = requireSession();
        if (!s.redoStack.length) throw new Error("Nothing to redo.");
        const curSnap = activeNativeDocJs(s);
        if (curSnap) s.undoStack.push(structuredClone(curSnap));
        const restored = s.redoStack.pop();
        if (s.sourceVersion === "4.3" && s.sourceV43Json) {
          s.sourceV43Json = restored;
          s.sourceJson = convert43To38(restored);
        } else if (s.sourceVersion === "4.1" && s.sourceV41Json) {
          s.sourceV41Json = restored;
          s.sourceJson = convert41To38(restored);
        } else {
          s.sourceJson = restored;
        }
        s.sourceEdited = true;
        return buildSummary(s);
      }

      case "create_animation": {
        const s = requireSession();
        const name = String(args.name || "").trim();
        if (!name) throw new Error("Animation name cannot be empty.");
        mutateSource(s, doc => {
          doc.animations = doc.animations || {};
          if (doc.animations[name]) throw new Error(`Animation "${name}" already exists.`);
          doc.animations[name] = {};
        });
        return buildSummary(s);
      }

      case "apply_bone_edit": {
        const s = requireSession();
        mutateSource(s, doc => {
          const b = (doc.bones || []).find(item => item.name === args.bone);
          if (!b) throw new Error(`Bone "${args.bone}" not found.`);
          const propMap = { scale_x: "scaleX", scale_y: "scaleY", shear_x: "shearX", shear_y: "shearY" };
          b[propMap[args.property] || args.property] = Number(args.value);
        });
        return buildSummary(s);
      }

      case "apply_bone_transform": {
        const s = requireSession();
        mutateSource(s, doc => {
          const b = (doc.bones || []).find(item => item.name === args.bone);
          if (!b) throw new Error(`Bone "${args.bone}" not found.`);
          b.x = args.x;
          b.y = args.y;
          b.rotation = args.rotation;
          b.scaleX = args.scaleX ?? args.scale_x ?? 1;
          b.scaleY = args.scaleY ?? args.scale_y ?? 1;
        });
        return buildSummary(s);
      }

      case "apply_bone_transforms": {
        const s = requireSession();
        mutateSource(s, doc => {
          for (const t of args.transforms || []) {
            const b = (doc.bones || []).find(item => item.name === t.bone);
            if (!b) throw new Error(`Bone "${t.bone}" not found.`);
            b.x = t.x; b.y = t.y; b.rotation = t.rotation; b.scaleX = t.scale_x; b.scaleY = t.scale_y;
          }
        });
        return buildSummary(s);
      }

      case "apply_bone_properties": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          const bones = doc.bones || [];
          const b = bones.find(item => item.name === args.bone);
          if (!b) throw new Error(`Bone "${args.bone}" not found.`);
          const parentChanged = Boolean(args.clearParent) || args.parent !== undefined;
          if (parentChanged) {
            if (!args.clearParent && args.parent) {
              if (args.parent === args.bone) throw new Error("A bone cannot be its own parent.");
              if (!bones.some(item => item.name === args.parent)) throw new Error(`Parent bone "${args.parent}" not found.`);
              let cur = args.parent;
              let guard = 0;
              while (cur && guard++ <= bones.length) {
                if (cur === args.bone) throw new Error("Cannot set parent because it creates a hierarchy cycle.");
                cur = bones.find(item => item.name === cur)?.parent;
              }
            }
          }
          if (args.transformMode) {
            const key = ver === "4.3" ? "inherit" : "transform";
            delete b[ver === "4.3" ? "transform" : "inherit"];
            if (args.transformMode === "normal") delete b[key];
            else b[key] = args.transformMode;
          }
          if (args.clearColor) delete b.color;
          else if (args.color) b.color = args.color;
          if (args.clearParent || args.parent === "") delete b.parent;
          else if (args.parent) b.parent = args.parent;
          if (parentChanged) reorderBonesTopologicallyJs(doc);

          if (args.newName && args.newName.trim() && args.newName.trim() !== args.bone) {
            const old = args.bone;
            const trimmed = args.newName.trim();
            if ((doc.bones || []).some(item => item.name === trimmed)) throw new Error(`Bone "${trimmed}" already exists.`);
            b.name = trimmed;
            for (const other of doc.bones || []) if (other.parent === old) other.parent = trimmed;
            for (const sl of doc.slots || []) if (sl.bone === old) sl.bone = trimmed;
            renameBoneInVersionConstraintsJs(doc, old, trimmed, ver);
            for (const anim of Object.values(doc.animations || {})) {
              if (anim.bones?.[old]) {
                anim.bones[trimmed] = anim.bones[old];
                delete anim.bones[old];
              }
            }
          }
        });
        return buildSummary(s);
      }

      case "edit_bone_structure": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          doc.bones = doc.bones || [];
          if (args.operation === "create") {
            const trimmed = String(args.name || "").trim();
            if (!trimmed) throw new Error("New bone name cannot be empty.");
            if (doc.bones.some(b => b.name === trimmed)) throw new Error(`Bone "${trimmed}" already exists.`);
            if (args.parent && !doc.bones.some(b => b.name === args.parent)) throw new Error(`Parent bone "${args.parent}" not found.`);
            const nb = { name: trimmed, x: args.x, y: args.y, rotation: args.rotation, length: args.length };
            if (args.parent) nb.parent = args.parent;
            doc.bones.push(nb);
          } else if (args.operation === "delete") {
            const delIdx = doc.bones.findIndex(b => b.name === args.name);
            if (delIdx < 0) throw new Error(`Bone "${args.name}" not found.`);
            if (doc.bones.some(b => b.parent === args.name)) throw new Error("Cannot delete a bone that has child bones.");
            const weightedHits = findWeightedBoneUsagesJs(doc, delIdx);
            if (weightedHits.length) {
              throw new Error(`Cannot delete bone "${args.name}" because it is used by weighted meshes: ${weightedHits.join(", ")}.`);
            }
            const target = doc.bones[delIdx];
            for (const sl of doc.slots || []) {
              if (sl.bone === args.name) {
                if (!target?.parent) throw new Error(`Cannot delete root bone "${args.name}" while slot "${sl.name}" is attached to it.`);
                sl.bone = target.parent;
              }
            }
            for (const kind of ["ik", "transform", "path"]) {
              if (Array.isArray(doc[kind])) {
                doc[kind] = doc[kind].filter(c => {
                  if (c.target === args.name) return false;
                  if (Array.isArray(c.bones)) {
                    c.bones = c.bones.filter(bn => bn !== args.name);
                    if (!c.bones.length) return false;
                  }
                  return true;
                });
              }
            }
            if (Array.isArray(doc.constraints)) {
              doc.constraints = doc.constraints.filter(c => {
                if (c.bone === args.name || c.target === args.name || c.source === args.name) return false;
                if (Array.isArray(c.bones)) {
                  c.bones = c.bones.filter(bn => bn !== args.name);
                  if (!c.bones.length) return false;
                }
                return true;
              });
            }
            for (const anim of Object.values(doc.animations || {})) if (anim.bones) delete anim.bones[args.name];
            const prevLen = doc.bones.length;
            doc.bones.splice(delIdx, 1);
            const remap = Array.from({ length: prevLen }, (_, i) => (i < delIdx ? i : i === delIdx ? null : i - 1));
            remapWeightedVertexBonesJs(doc, remap);
          }
        });
        return buildSummary(s);
      }

      case "upsert_bone_keyframe":
        return invoke("upsert_bone_keyframes", {
          ...args,
          items: [{
            bone: args.bone,
            property: args.property,
            time: args.time,
            angle: args.angle,
            x: args.x,
            y: args.y,
          }],
        });

      case "upsert_bone_keyframes": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          doc.animations = doc.animations || {};
          doc.animations[args.animation] = doc.animations[args.animation] || {};
          const anim = doc.animations[args.animation];
          anim.bones = anim.bones || {};
          for (const it of args.items || []) {
            anim.bones[it.bone] = anim.bones[it.bone] || {};
            const track = anim.bones[it.bone][it.property] || [];
            const tRounded = Math.round(it.time * 1e4) / 1e4;
            const fr = { time: tRounded };
            if (it.property === "rotate") {
              if (ver === "4.3" || ver === "4.1") fr.value = it.angle ?? 0;
              else fr.angle = it.angle ?? 0;
            } else if (["translatex", "shearx"].includes(it.property)) {
              fr.value = it.x ?? it.angle ?? 0;
            } else if (["translatey", "sheary"].includes(it.property)) {
              fr.value = it.y ?? it.angle ?? 0;
            } else if (it.property === "scalex") {
              fr.value = it.x ?? it.angle ?? 1;
            } else if (it.property === "scaley") {
              fr.value = it.y ?? it.angle ?? 1;
            } else {
              fr.x = it.x ?? (it.property === "scale" ? 1 : 0);
              fr.y = it.y ?? (it.property === "scale" ? 1 : 0);
            }
            let existingIdx = track.findIndex(k => Math.abs((k.time || 0) - tRounded) < 1e-4);
            if (existingIdx >= 0) {
              if ((ver === "4.3" || ver === "4.1") && it.property === "rotate") delete track[existingIdx].angle;
              track[existingIdx] = { ...track[existingIdx], ...fr };
            } else {
              track.push(fr);
              track.sort((a, b) => (a.time || 0) - (b.time || 0));
              const insertedIdx = track.indexOf(fr);
              const dc = it.defaultCurve || it.default_curve;
              if (dc) writeVersionedCurveToFramesJs(track, insertedIdx, it.property, dc, ver);
            }
            track.sort((a, b) => (a.time || 0) - (b.time || 0));
            anim.bones[it.bone][it.property] = track;
          }
        });
        return buildSummary(s);
      }

      case "delete_keyframe":
        return invoke("delete_keyframes", {
          ...args,
          items: [{ path: args.path, frame_index: args.frameIndex ?? args.frame_index ?? 0 }],
        });

      case "delete_keyframes": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          const anim = doc.animations?.[args.animation];
          if (!anim) return;
          const byPath = new Map();
          for (const it of args.items || []) {
            const realPath = resolveTimelinePathJs(anim, it.path, ver);
            if (!realPath) continue;
            const key = JSON.stringify(realPath);
            if (!byPath.has(key)) byPath.set(key, { path: realPath, idxs: [] });
            byPath.get(key).idxs.push(it.frame_index);
          }
          for (const { path, idxs } of byPath.values()) {
            let cur = anim;
            for (let i = 0; i < path.length - 1; i++) cur = cur?.[path[i]];
            const arr = cur?.[path[path.length - 1]];
            if (Array.isArray(arr)) {
              for (const idx of [...idxs].sort((a, b) => b - a)) arr.splice(idx, 1);
            }
          }
        });
        return buildSummary(s);
      }

      case "move_keyframe":
        return invoke("move_keyframes", {
          ...args,
          moves: [{ path: args.path, frame_index: args.frameIndex ?? args.frame_index ?? 0, new_time: args.newTime ?? args.new_time ?? 0 }],
        });

      case "edit_graph_keyframes": {
        const s = requireSession();
        const moved = [];
        mutateSource(s, (doc, ver) => {
          const anim = doc.animations?.[args.animation];
          if (!anim) throw new Error(`Animation "${args.animation}" not found.`);
          const byPath = new Map();
          for (const e of args.edits || []) {
            const realPath = resolveTimelinePathJs(anim, e.path, ver);
            if (!realPath) continue;
            const key = realPath.join("\u0000");
            if (!byPath.has(key)) byPath.set(key, { uiPath: e.path, realPath, idxMap: new Map() });
            const idx = e.frameIndex ?? e.frame_index ?? 0;
            if (!byPath.get(key).idxMap.has(idx)) byPath.get(key).idxMap.set(idx, { newTime: null, fields: [] });
            const rec = byPath.get(key).idxMap.get(idx);
            const nt = e.newTime ?? e.new_time;
            if (typeof nt === "number" && Number.isFinite(nt)) rec.newTime = Math.round(nt * 1e4) / 1e4;
            const nv = e.newValue ?? e.new_value;
            if (typeof e.field === "string" && typeof nv === "number" && Number.isFinite(nv)) {
              const prop = realPath.at(-1) || "";
              let fld = e.field;
              if (ver === "3.8" && prop === "rotate" && fld === "value") fld = "angle";
              if (ver !== "3.8" && prop === "rotate" && fld === "angle") fld = "value";
              rec.fields.push([fld, Math.round(nv * 1e4) / 1e4]);
            }
          }
          for (const { uiPath, realPath, idxMap } of byPath.values()) {
            let cur = anim;
            for (const p of realPath) cur = cur?.[p];
            if (!Array.isArray(cur)) continue;
            const indicesDesc = [...idxMap.keys()].sort((a, b) => b - a);
            const extracted = [];
            for (const idx of indicesDesc) {
              if (idx < 0 || idx >= cur.length) continue;
              const rec = idxMap.get(idx);
              const [obj] = cur.splice(idx, 1);
              const targetTime = rec.newTime !== null ? rec.newTime : Number(obj.time || 0);
              if (rec.newTime !== null) obj.time = targetTime;
              for (const [k, v] of rec.fields) obj[k] = v;
              extracted.push({ targetTime, obj });
            }
            extracted.reverse();
            const targetTimes = [];
            for (const { targetTime, obj } of extracted) {
              for (let i = cur.length - 1; i >= 0; i--) {
                if (Math.abs(Number(cur[i]?.time || 0) - targetTime) <= 0.0005) cur.splice(i, 1);
              }
              const ins = cur.findIndex(f => Number(f?.time || 0) > targetTime);
              if (ins < 0) cur.push(obj);
              else cur.splice(ins, 0, obj);
              if (!targetTimes.some(t => Math.abs(t - targetTime) <= 0.0005)) targetTimes.push(targetTime);
            }
            for (const targetTime of targetTimes) {
              const finalIdx = cur.findIndex(f => Math.abs(Number(f?.time || 0) - targetTime) <= 0.0005);
              if (finalIdx >= 0) moved.push({ path: uiPath, time: targetTime, frame_index: finalIdx });
            }
          }
        });
        return { summary: buildSummary(s), moved };
      }

      case "move_keyframes": {
        const s = requireSession();
        const moved = [];
        mutateSource(s, (doc, ver) => {
          const anim = doc.animations?.[args.animation];
          if (!anim) throw new Error(`Animation "${args.animation}" not found.`);
          const byPath = new Map();
          for (const m of args.moves || []) {
            const realPath = resolveTimelinePathJs(anim, m.path, ver);
            if (!realPath) continue;
            const key = realPath.join("\u0000");
            if (!byPath.has(key)) byPath.set(key, { uiPath: m.path, realPath, idxMap: new Map() });
            byPath.get(key).idxMap.set(m.frame_index, Math.round(Number(m.new_time || 0) * 1e4) / 1e4);
          }
          for (const { uiPath, realPath, idxMap } of byPath.values()) {
            let cur = anim;
            for (const p of realPath) cur = cur?.[p];
            if (!Array.isArray(cur)) continue;
            const indicesDesc = [...idxMap.keys()].sort((a, b) => b - a);
            const extracted = [];
            for (const idx of indicesDesc) {
              if (idx < 0 || idx >= cur.length) continue;
              const targetTime = idxMap.get(idx);
              const [obj] = cur.splice(idx, 1);
              obj.time = targetTime;
              extracted.push({ targetTime, obj });
            }
            extracted.reverse();
            const targetTimes = [];
            for (const { targetTime, obj } of extracted) {
              for (let i = cur.length - 1; i >= 0; i--) {
                if (Math.abs(Number(cur[i]?.time || 0) - targetTime) <= 0.0005) cur.splice(i, 1);
              }
              const pos = cur.findIndex(f => Number(f?.time || 0) > targetTime);
              if (pos < 0) cur.push(obj);
              else cur.splice(pos, 0, obj);
              if (!targetTimes.some(t => Math.abs(t - targetTime) <= 0.0005)) targetTimes.push(targetTime);
            }
            for (const t of targetTimes) {
              const fi = cur.findIndex(f => Math.abs(Number(f?.time || 0) - t) <= 0.0005);
              if (fi >= 0) moved.push({ path: uiPath, time: t, frame_index: fi });
            }
          }
        });
        return { summary: buildSummary(s), moved };
      }

      case "apply_attachment_transform": {
        const s = requireSession();
        mutateSource(s, doc => {
          const atts = findSkinAttachments(doc, args.skin);
          const att = atts?.[args.slot]?.[args.attachment];
          if (!att) throw new Error(`Attachment "${args.attachment}" not found.`);
          const kind = att.type || "region";
          if (kind === "region") {
            att.x = (att.x || 0) + args.dx;
            att.y = (att.y || 0) + args.dy;
            att.rotation = (att.rotation || 0) + args.dRot;
            att.scaleX = (att.scaleX ?? 1) * args.scaleFx;
            att.scaleY = (att.scaleY ?? 1) * args.scaleFy;
          } else if (kind === "mesh" && Array.isArray(att.vertices)) {
            if (isWeightedMeshObjJs(att)) {
              throw new Error("Weighted meshes do not support direct Transform.");
            }
            const px = args.pivotX || 0, py = args.pivotY || 0;
            const rad = (args.dRot * Math.PI) / 180;
            const cosR = Math.cos(rad), sinR = Math.sin(rad);
            for (let i = 0; i + 1 < att.vertices.length; i += 2) {
              const lx = (att.vertices[i] - px) * args.scaleFx;
              const ly = (att.vertices[i + 1] - py) * args.scaleFy;
              att.vertices[i] = px + args.dx + lx * cosR - ly * sinR;
              att.vertices[i + 1] = py + args.dy + lx * sinR + ly * cosR;
            }
          } else {
            throw new Error(`Attachment type "${kind}" does not support direct Transform.`);
          }
        });
        return buildSummary(s);
      }

      case "update_attachment_properties": {
        const s = requireSession();
        mutateSource(s, doc => {
          const atts = findSkinAttachments(doc, args.skin);
          const slotMap = atts?.[args.slot];
          const att = slotMap?.[args.attachment];
          if (!att) throw new Error(`Attachment "${args.attachment}" not found.`);
          const defaultRegionName = effectiveAttNameJs(args.attachment, att);
          if (args.clearPath) {
            delete att.path;
          } else if (args.path !== undefined && args.path !== null) {
            const p = String(args.path).trim();
            const attKind = att.type || "region";
            if (p && (attKind === "region" || attKind === "mesh") && s.atlasDoc?.regionMap && !s.atlasDoc.regionMap.has(p)) {
              throw new Error(`Region "${p}" not found in atlas for attachment "${args.attachment}".`);
            }
            if (!p || p === defaultRegionName) delete att.path;
            else att.path = p;
          }
          if (args.clearColor) {
            delete att.color;
          } else if (args.color !== undefined && args.color !== null) {
            const cleanColor = String(args.color).replace(/^#/, "").trim().toLowerCase();
            if (cleanColor === "ffffffff") delete att.color;
            else att.color = cleanColor;
          }
          if (args.export !== undefined) {
            if (args.export) delete att.export;
            else att.export = false;
          }
          if (args.newName && args.newName.trim() && args.newName.trim() !== args.attachment) {
            const old = args.attachment;
            const trimmed = args.newName.trim();
            if (slotMap[trimmed]) throw new Error(`Attachment "${trimmed}" already exists in slot "${args.slot}".`);
            if (!att.path) att.path = effectiveAttNameJs(old, att);
            if (att.name !== undefined) att.name = trimmed;
            delete slotMap[old];
            slotMap[trimmed] = att;
            updateLinkedMeshesOnRenameJs(doc, args.skin, args.slot, old, trimmed);
            for (const sl of doc.slots || []) {
              if (sl.name === args.slot && sl.attachment === old) sl.attachment = trimmed;
            }
            for (const anim of Object.values(doc.animations || {})) {
              for (const fr of anim?.slots?.[args.slot]?.attachment || []) {
                if (fr.name === old) fr.name = trimmed;
              }
              renameDeformTimelinesJs(anim, args.skin, args.slot, old, trimmed);
            }
          }
        });
        return buildSummary(s);
      }

      case "delete_attachment": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          const deps = findDependentLinkedMeshesJs(doc, args.skin, args.slot, args.attachment);
          if (deps.length) throw new Error(`Cannot delete "${args.attachment}" because linkedmesh references it: ${deps.join(", ")}.`);
          const atts = findSkinAttachments(doc, args.skin);
          delete atts?.[args.slot]?.[args.attachment];
          for (const sl of doc.slots || []) {
            if (sl.name === args.slot && sl.attachment === args.attachment) delete sl.attachment;
          }
          pruneDeformTimelinesJs(doc, args.skin, args.slot, args.attachment, ver);
        });
        return buildSummary(s);
      }

      case "duplicate_attachment": {
        const s = requireSession();
        mutateSource(s, doc => {
          const atts = findSkinAttachments(doc, args.skin);
          const sm = atts?.[args.slot];
          if (!sm?.[args.attachment]) throw new Error("Attachment does not exist.");
          let copyName = `${args.attachment}_copy`;
          let idx = 2;
          while (sm[copyName]) copyName = `${args.attachment}_copy${idx++}`;
          const copy = structuredClone(sm[args.attachment]);
          if (!copy.path) copy.path = effectiveAttNameJs(args.attachment, copy);
          if (copy.name !== undefined) copy.name = copyName;
          sm[copyName] = copy;
        });
        return buildSummary(s);
      }

      case "remove_attachment_mesh": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          const deps = findDependentLinkedMeshesJs(doc, args.skin, args.slot, args.attachment);
          if (deps.length) throw new Error(`Cannot remove mesh "${args.attachment}" because linkedmesh references it: ${deps.join(", ")}.`);
          const atts = findSkinAttachments(doc, args.skin);
          const sm = atts?.[args.slot];
          const oldAtt = sm?.[args.attachment];
          if (!oldAtt) throw new Error(`Attachment "${args.attachment}" not found.`);
          if (oldAtt.type === "linkedmesh") throw new Error(`Cannot remove mesh for linkedmesh "${args.attachment}".`);
          if (oldAtt.type !== "mesh" && !(Array.isArray(oldAtt.uvs) && Array.isArray(oldAtt.triangles))) {
            throw new Error("This attachment is already a region (no mesh).");
          }
          if (isWeightedMeshObjJs(oldAtt)) {
            throw new Error(`Cannot convert weighted mesh "${args.attachment}" directly to a region because it has bone weights.`);
          }
          const reg = s.atlasDoc?.regionMap?.get(effectiveRegionNameJs(args.attachment, oldAtt))?.region;
          const w = oldAtt.width || reg?.origWidth || reg?.width || 100;
          const h = oldAtt.height || reg?.origHeight || reg?.height || 100;
          const next = { type: "region", width: w, height: h };
          if (oldAtt.name && oldAtt.name !== args.attachment) next.name = oldAtt.name;
          if (oldAtt.path) next.path = oldAtt.path;
          if (oldAtt.color) next.color = oldAtt.color;
          if (oldAtt.export === false) next.export = false;
          if (oldAtt.x) next.x = oldAtt.x;
          if (oldAtt.y) next.y = oldAtt.y;
          if (oldAtt.rotation) next.rotation = oldAtt.rotation;
          if (oldAtt.scaleX !== undefined && oldAtt.scaleX !== 1) next.scaleX = oldAtt.scaleX;
          if (oldAtt.scaleY !== undefined && oldAtt.scaleY !== 1) next.scaleY = oldAtt.scaleY;
          sm[args.attachment] = next;
          pruneDeformTimelinesJs(doc, args.skin, args.slot, args.attachment, ver);
        });
        return buildSummary(s);
      }

      case "reset_attachment_mesh": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          const atts = findSkinAttachments(doc, args.skin);
          const oldAtt = atts?.[args.slot]?.[args.attachment];
          if (!oldAtt) throw new Error(`Attachment "${args.attachment}" not found.`);
          if (oldAtt.type === "linkedmesh") throw new Error(`Cannot reset linkedmesh "${args.attachment}".`);
          if (oldAtt.type === "mesh") {
            if (isWeightedMeshObjJs(oldAtt)) {
              throw new Error(`Cannot reset weighted mesh "${args.attachment}" because it has bone weights.`);
            }
            const reg = s.atlasDoc?.regionMap?.get(effectiveRegionNameJs(args.attachment, oldAtt))?.region;
            const w = oldAtt.width || reg?.origWidth || reg?.width || 100;
            const h = oldAtt.height || reg?.origHeight || reg?.height || 100;
            const hw = w * 0.5, hh = h * 0.5;
            oldAtt.uvs = [0, 0, 1, 0, 1, 1, 0, 1];
            oldAtt.vertices = [-hw, hh, hw, hh, hw, -hh, -hw, -hh];
            oldAtt.triangles = [0, 1, 2, 0, 2, 3];
            oldAtt.hull = 4;
            oldAtt.edges = [0, 2, 2, 4, 4, 6, 6, 0];
            oldAtt.width = w;
            oldAtt.height = h;
            pruneDeformTimelinesJs(doc, args.skin, args.slot, args.attachment, ver);
          }
          delete oldAtt.color;
        });
        return buildSummary(s);
      }

      case "auto_mesh_attachment": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          const atts = findSkinAttachments(doc, args.skin);
          const sm = atts?.[args.slot];
          const oldAtt = sm?.[args.attachment];
          if (!oldAtt) throw new Error(`Attachment "${args.attachment}" not found.`);
          const kind = oldAtt.type || "region";
          if (kind !== "region" && kind !== "mesh") {
            throw new Error(`Auto Mesh only applies to Region or Mesh attachments (current: ${kind}).`);
          }
          if (kind === "mesh" && isWeightedMeshObjJs(oldAtt)) {
            throw new Error(`Attachment "${args.attachment}" is a weighted mesh; cannot overwrite automatically with Auto Mesh.`);
          }
          const reg = s.atlasDoc?.regionMap?.get(effectiveRegionNameJs(args.attachment, oldAtt))?.region;
          const w = oldAtt.width || reg?.origWidth || reg?.width || 100;
          const h = oldAtt.height || reg?.origHeight || reg?.height || 100;
          const cx = Number(oldAtt.x || 0), cy = Number(oldAtt.y || 0);
          const rot = ((Number(oldAtt.rotation || 0)) * Math.PI) / 180;
          const sx = Number(oldAtt.scaleX ?? 1), sy = Number(oldAtt.scaleY ?? 1);
          const cosR = Math.cos(rot), sinR = Math.sin(rot);
          const grid = Math.max(2, Math.min(8, Math.round((Number(args.detail ?? 50) / 20) + 1)));
          const uvs = [];
          const vertices = [];
          const triangles = [];
          for (let gy = 0; gy <= grid; gy++) {
            const v = gy / grid;
            const ly = (0.5 - v) * h * sy;
            for (let gx = 0; gx <= grid; gx++) {
              const u = gx / grid;
              const lx = (u - 0.5) * w * sx;
              uvs.push(u, v);
              vertices.push(cx + lx * cosR - ly * sinR, cy + lx * sinR + ly * cosR);
            }
          }
          const stride = grid + 1;
          for (let gy = 0; gy < grid; gy++) {
            for (let gx = 0; gx < grid; gx++) {
              const tl = gy * stride + gx;
              const tr = tl + 1;
              const bl = tl + stride;
              const br = bl + 1;
              triangles.push(tl, tr, br, tl, br, bl);
            }
          }
          const edges = [];
          for (let gx = 0; gx < grid; gx++) edges.push(gx * 2, (gx + 1) * 2);
          for (let gy = 0; gy < grid; gy++) edges.push((gy * stride + grid) * 2, ((gy + 1) * stride + grid) * 2);
          for (let gx = grid; gx > 0; gx--) edges.push((grid * stride + gx) * 2, (grid * stride + gx - 1) * 2);
          for (let gy = grid; gy > 0; gy--) edges.push((gy * stride) * 2, ((gy - 1) * stride) * 2);
          const next = {
            type: "mesh",
            uvs,
            triangles,
            vertices,
            hull: grid * 4,
            width: w,
            height: h,
            edges,
          };
          if (oldAtt.name && oldAtt.name !== args.attachment) next.name = oldAtt.name;
          if (oldAtt.path) next.path = oldAtt.path;
          if (oldAtt.color) next.color = oldAtt.color;
          if (oldAtt.export === false) next.export = false;
          sm[args.attachment] = next;
          if ((oldAtt.vertices?.length || 0) !== vertices.length) {
            pruneDeformTimelinesJs(doc, args.skin, args.slot, args.attachment, ver);
          }
        });
        return buildSummary(s);
      }

      case "edit_mesh_topology": {
        const s = requireSession();
        const op = String(args.operation || "").trim().toLowerCase();
        const p = args.params || {};
        mutateSource(s, (doc, ver) => {
          const atts = findSkinAttachments(doc, args.skin);
          const slotObj = atts?.[args.slot];
          const att = slotObj?.[args.attachment];
          if (!att) throw new Error(`Attachment "${args.attachment}" not found.`);
          if (op === "create_linked_mesh") {
            const newName = String(p.newName || p.new_name || "").trim();
            if (!newName) throw new Error("Please enter a name for the new Linked Mesh.");
            const targetSkin = String(p.targetSkin || p.target_skin || args.skin).trim() || args.skin;
            const targetAtts = findSkinAttachments(doc, targetSkin);
            if (!targetAtts) throw new Error(`Skin "${targetSkin}" not found.`);
            if (!targetAtts[args.slot]) targetAtts[args.slot] = {};
            if (targetAtts[args.slot][newName]) throw new Error(`Attachment "${newName}" already exists.`);
            const parentName = att.type === "linkedmesh" ? (att.parent || args.attachment) : args.attachment;
            const parentSkin = att.type === "linkedmesh" ? (att.skin || args.skin) : args.skin;
            const linked = { type: "linkedmesh", parent: parentName };
            if (parentSkin !== targetSkin) linked.skin = parentSkin;
            if (p.inheritDeform === false || p.inherit_deform === false) linked.deform = false;
            const explicitPath = p.path && String(p.path).trim() ? String(p.path).trim() : null;
            const parentRegion = att.path || att.name || args.attachment;
            if (explicitPath) linked.path = explicitPath;
            else if (parentRegion && parentRegion !== newName) linked.path = parentRegion;
            targetAtts[args.slot][newName] = linked;
            return;
          }
          if (isWeightedMeshObjJs(att) || att.type === "linkedmesh") {
            throw new Error("Topology editing is only supported on unweighted mesh attachments.");
          }
          const verts = [];
          const uvs = [];
          for (let i = 0; i + 1 < (att.vertices?.length || 0); i += 2) verts.push([Number(att.vertices[i]), Number(att.vertices[i + 1])]);
          for (let i = 0; i + 1 < (att.uvs?.length || 0); i += 2) uvs.push([Number(att.uvs[i]), Number(att.uvs[i + 1])]);
          let hull = Math.max(3, Math.min(Number(att.hull) || verts.length, verts.length));
          const isHull = (a, b, h) => h >= 3 && a < h && b < h && ((a + 1) % h === b || (b + 1) % h === a);
          let userEdges = [];
          if (Array.isArray(att.edges)) {
            const seen = new Set();
            for (let i = 0; i + 1 < att.edges.length; i += 2) {
              const a = Math.floor(Number(att.edges[i]) / 2);
              const b = Math.floor(Number(att.edges[i + 1]) / 2);
              if (a < verts.length && b < verts.length && a !== b && !isHull(a, b, hull)) {
                const u = Math.min(a, b), v = Math.max(a, b), k = `${u}:${v}`;
                if (!seen.has(k)) { seen.add(k); userEdges.push([u, v]); }
              }
            }
          }
          // Least-squares affine local->uv mapping
          const fitUv = (vs, us) => {
            if (vs.length < 3 || vs.length !== us.length) return null;
            const solve3 = (m, r) => {
              const a = m.map(row => [...row]), b = [...r];
              for (let c = 0; c < 3; c++) {
                let piv = c;
                for (let row = c + 1; row < 3; row++) if (Math.abs(a[row][c]) > Math.abs(a[piv][c])) piv = row;
                if (Math.abs(a[piv][c]) < 1e-12) return null;
                [a[c], a[piv]] = [a[piv], a[c]]; [b[c], b[piv]] = [b[piv], b[c]];
                for (let row = c + 1; row < 3; row++) {
                  const f = a[row][c] / a[c][c];
                  for (let k = c; k < 3; k++) a[row][k] -= f * a[c][k];
                  b[row] -= f * b[c];
                }
              }
              const x = [0, 0, 0];
              for (let row = 2; row >= 0; row--) {
                let sum = b[row];
                for (let k = row + 1; k < 3; k++) sum -= a[row][k] * x[k];
                x[row] = sum / a[row][row];
              }
              return x;
            };
            const ata = [[0, 0, 0], [0, 0, 0], [0, 0, 0]];
            const au = [0, 0, 0], av = [0, 0, 0];
            for (let i = 0; i < vs.length; i++) {
              const row = [1, vs[i][0], vs[i][1]];
              for (let r = 0; r < 3; r++) {
                au[r] += row[r] * us[i][0];
                av[r] += row[r] * us[i][1];
                for (let c = 0; c < 3; c++) ata[r][c] += row[r] * row[c];
              }
            }
            const cu = solve3(ata, au), cv = solve3(ata, av);
            return (cu && cv) ? (x, y) => [Math.round((cu[0] + cu[1] * x + cu[2] * y) * 1e5) / 1e5, Math.round((cv[0] + cv[1] * x + cv[2] * y) * 1e5) / 1e5] : null;
          };
          const uvMapper = fitUv(verts, uvs);
          const commitTopo = (retri) => {
            att.vertices = verts.flatMap(v => [Math.round(v[0] * 100) / 100, Math.round(v[1] * 100) / 100]);
            att.uvs = uvs.flatMap(u => [Math.round(u[0] * 1e5) / 1e5, Math.round(u[1] * 1e5) / 1e5]);
            att.hull = hull;
            if (retri && typeof delaunayTriangulateJs === "function") {
              const tris = delaunayTriangulateJs(verts);
              const hullPoly = verts.slice(0, hull);
              const valid = [];
              for (const [i0, i1, i2] of tris) {
                const cx = (verts[i0][0] + verts[i1][0] + verts[i2][0]) / 3;
                const cy = (verts[i0][1] + verts[i1][1] + verts[i2][1]) / 3;
                if (typeof pointInPolygonJs !== "function" || pointInPolygonJs([cx, cy], hullPoly)) {
                  valid.push(i0, i1, i2);
                }
              }
              att.triangles = valid.length ? valid : tris.flat();
            }
            const edgesOut = [];
            for (let i = 0; i < hull; i++) edgesOut.push(i * 2, ((i + 1) % hull) * 2);
            for (const [a, b] of userEdges) edgesOut.push(a * 2, b * 2);
            att.edges = edgesOut;
          };

          if (op === "modify_vertices") {
            const deformed = Boolean(p.deformed);
            for (const m of p.moves || []) {
              if (m.index >= 0 && m.index < verts.length) {
                verts[m.index] = [Number(m.x), Number(m.y)];
                if (!deformed && uvMapper) uvs[m.index] = uvMapper(Number(m.x), Number(m.y));
              }
            }
            commitTopo(!deformed);
          } else if (op === "create_vertex") {
            const x = Number(p.x), y = Number(p.y);
            const nuv = uvMapper ? uvMapper(x, y) : [0.5, 0.5];
            const hIdx = p.hullEdgeIndex ?? p.hull_edge_index;
            if (Number.isInteger(hIdx)) {
              const ins = (hIdx % hull) + 1;
              verts.splice(ins, 0, [x, y]);
              uvs.splice(ins, 0, nuv);
              hull += 1;
              userEdges = userEdges.map(([a, b]) => [a >= ins ? a + 1 : a, b >= ins ? b + 1 : b]);
            } else {
              const ni = verts.length;
              verts.push([x, y]);
              uvs.push(nuv);
              const cf = p.connectFrom ?? p.connect_from;
              if (Number.isInteger(cf) && cf >= 0 && cf < ni) userEdges.push([Math.min(cf, ni), Math.max(cf, ni)]);
            }
            commitTopo(true);
          } else if (op === "create_edge") {
            const v0 = Number(p.v0), v1 = Number(p.v1);
            if (v0 !== v1 && !isHull(v0, v1, hull)) {
              const u = Math.min(v0, v1), v = Math.max(v0, v1);
              if (!userEdges.some(([a, b]) => a === u && b === v)) userEdges.push([u, v]);
            }
            commitTopo(true);
          } else if (op === "delete_edge") {
            const u = Math.min(Number(p.v0), Number(p.v1)), v = Math.max(Number(p.v0), Number(p.v1));
            userEdges = userEdges.filter(([a, b]) => !(Math.min(a, b) === u && Math.max(a, b) === v));
            commitTopo(true);
          } else if (op === "delete_vertices") {
            const del = new Set((p.indices || []).filter(i => i >= 0 && i < verts.length));
            const remHull = [...del].filter(i => i < hull).length;
            if (hull - remHull < 3) throw new Error("A mesh hull must retain at least 3 vertices.");
            const map = new Map();
            const nv = [], nu = [];
            for (let i = 0; i < verts.length; i++) {
              if (!del.has(i)) { map.set(i, nv.length); nv.push(verts[i]); nu.push(uvs[i]); }
            }
            hull -= remHull;
            verts.length = 0; verts.push(...nv);
            uvs.length = 0; uvs.push(...nu);
            userEdges = userEdges
              .filter(([a, b]) => map.has(a) && map.has(b))
              .map(([a, b]) => [Math.min(map.get(a), map.get(b)), Math.max(map.get(a), map.get(b))])
              .filter(([a, b]) => a !== b && !isHull(a, b, hull));
            commitTopo(true);
          } else if (op === "generate_grid") {
            const density = Math.max(5, Math.min(100, Number(p.density || 50)));
            const hullPoly = verts.slice(0, hull);
            verts.length = hull;
            uvs.length = hull;
            userEdges = userEdges.filter(([a, b]) => a < hull && b < hull);
            let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
            for (const [x, y] of hullPoly) { minX = Math.min(minX, x); minY = Math.min(minY, y); maxX = Math.max(maxX, x); maxY = Math.max(maxY, y); }
            const cols = Math.round(2 + (density / 100) * 8);
            const sx = Math.max(1, maxX - minX) / (cols + 1);
            const sy = Math.max(1, maxY - minY) / (cols + 1);
            for (let y = minY + sy; y < maxY - sy * 0.25; y += sy) {
              for (let x = minX + sx; x < maxX - sx * 0.25; x += sx) {
                if (typeof pointInPolygonJs !== "function" || pointInPolygonJs([x, y], hullPoly)) {
                  verts.push([x, y]);
                  uvs.push(uvMapper ? uvMapper(x, y) : [0.5, 0.5]);
                }
              }
            }
            commitTopo(true);
          } else if (op === "reset_quad") {
            const w = Number(att.width || 100), h = Number(att.height || 100);
            att.uvs = [1, 1, 0, 1, 0, 0, 1, 0];
            att.vertices = [w / 2, -h / 2, -w / 2, -h / 2, -w / 2, h / 2, w / 2, h / 2];
            att.triangles = [1, 2, 3, 1, 3, 0];
            att.hull = 4;
            att.edges = [0, 2, 2, 4, 4, 6, 6, 0];
          }
          void ver;
        });
        return buildSummary(s);
      }

      case "upsert_deform_keyframe": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          const atts = findSkinAttachments(doc, args.skin);
          const att = atts?.[args.slot]?.[args.attachment];
          if (!att?.vertices) throw new Error(`Mesh "${args.attachment}" not found.`);
          const setup = att.vertices;
          const cur = args.vertices || [];
          if (setup.length !== cur.length * 2) throw new Error("Deform vertex count mismatch.");
          const deltas = [];
          for (let i = 0; i < cur.length; i++) {
            const dx = Math.round((cur[i][0] - setup[i * 2]) * 100) / 100;
            const dy = Math.round((cur[i][1] - setup[i * 2 + 1]) * 100) / 100;
            deltas.push(Math.abs(dx) < 1e-4 ? 0 : dx, Math.abs(dy) < 1e-4 ? 0 : dy);
          }
          const firstNz = deltas.findIndex(d => Math.abs(d) >= 1e-4);
          let lastNz = -1;
          for (let i = deltas.length - 1; i >= 0; i--) if (Math.abs(deltas[i]) >= 1e-4) { lastNz = i; break; }
          const t = Math.round(Number(args.time || 0) * 1e4) / 1e4;
          const kf = { time: t };
          if (firstNz >= 0 && lastNz >= firstNz) {
            if (firstNz > 0) kf.offset = firstNz;
            kf.vertices = deltas.slice(firstNz, lastNz + 1);
          }
          if (!doc.animations) doc.animations = {};
          if (!doc.animations[args.animation]) doc.animations[args.animation] = {};
          const anim = doc.animations[args.animation];
          let arr;
          if (ver === "3.8") {
            anim.deform = anim.deform || {};
            anim.deform[args.skin] = anim.deform[args.skin] || {};
            anim.deform[args.skin][args.slot] = anim.deform[args.skin][args.slot] || {};
            anim.deform[args.skin][args.slot][args.attachment] = anim.deform[args.skin][args.slot][args.attachment] || [];
            arr = anim.deform[args.skin][args.slot][args.attachment];
          } else {
            anim.attachments = anim.attachments || {};
            anim.attachments[args.skin] = anim.attachments[args.skin] || {};
            anim.attachments[args.skin][args.slot] = anim.attachments[args.skin][args.slot] || {};
            anim.attachments[args.skin][args.slot][args.attachment] = anim.attachments[args.skin][args.slot][args.attachment] || {};
            anim.attachments[args.skin][args.slot][args.attachment].deform = anim.attachments[args.skin][args.slot][args.attachment].deform || [];
            arr = anim.attachments[args.skin][args.slot][args.attachment].deform;
          }
          for (let i = arr.length - 1; i >= 0; i--) {
            if (Math.abs(Number(arr[i]?.time || 0) - t) <= 0.0005) arr.splice(i, 1);
          }
          const ins = arr.findIndex(f => Number(f?.time || 0) > t);
          if (ins < 0) arr.push(kf);
          else arr.splice(ins, 0, kf);
        });
        return buildSummary(s);
      }

      case "apply_mesh_vertex_transform": {
        const s = requireSession();
        mutateSource(s, doc => {
          const atts = findSkinAttachments(doc, args.skin);
          const att = atts?.[args.slot]?.[args.attachment];
          if (isWeightedMeshObjJs(att)) throw new Error("Weighted meshes are read-only; only unweighted meshes support vertex editing.");
          if (att?.vertices && args.vertexIndex * 2 + 1 < att.vertices.length) {
            att.vertices[args.vertexIndex * 2] = args.x;
            att.vertices[args.vertexIndex * 2 + 1] = args.y;
          }
        });
        return buildSummary(s);
      }

      case "apply_mesh_vertex_edit": {
        const s = requireSession();
        mutateSource(s, doc => {
          const atts = findSkinAttachments(doc, args.skin);
          const att = atts?.[args.slot]?.[args.attachment];
          if (isWeightedMeshObjJs(att)) throw new Error("Weighted meshes are read-only; only unweighted meshes support vertex editing.");
          if (att?.vertices && args.componentIndex < att.vertices.length) {
            att.vertices[args.componentIndex] = args.value;
          }
        });
        return buildSummary(s);
      }

      case "apply_slot_edit": {
        const s = requireSession();
        mutateSource(s, doc => {
          const sl = (doc.slots || []).find(item => item.name === args.slot);
          if (!sl) throw new Error(`Slot "${args.slot}" not found.`);
          sl.color = (args.color || [1, 1, 1, 1]).map(c => Math.round(Math.max(0, Math.min(1, c)) * 255).toString(16).padStart(2, "0")).join("");
          if (args.attachment) sl.attachment = args.attachment;
          else delete sl.attachment;
        });
        return buildSummary(s);
      }

      case "set_slot_bone": {
        const s = requireSession();
        mutateSource(s, doc => {
          const sl = (doc.slots || []).find(item => item.name === args.slot);
          if (sl) sl.bone = args.bone;
        });
        return buildSummary(s);
      }

      case "reorder_draw_order": {
        const s = requireSession();
        const orderedSlots = args.orderedSlots || args.ordered_slots || [];
        const isKeyframe = Boolean(args.keyframeMode ?? args.keyframe_mode);
        mutateSource(s, doc => {
          const setupSlots = doc.slots || [];
          const setupNames = setupSlots.map(sl => sl.name);
          if (orderedSlots.length !== setupNames.length) {
            throw new Error(`Draw Order requires all ${setupNames.length} slots (received ${orderedSlots.length}).`);
          }
          const idxByName = new Map(setupNames.map((n, i) => [n, i]));
          const seen = new Set();
          const targetIndices = [];
          for (const name of orderedSlots) {
            const idx = idxByName.get(name);
            if (idx === undefined) throw new Error(`Unknown slot "${name}" in Draw Order.`);
            if (seen.has(idx)) throw new Error(`Duplicate slot "${name}" in Draw Order.`);
            seen.add(idx);
            targetIndices.push(idx);
          }
          if (!isKeyframe) {
            const newSlots = targetIndices.map(i => setupSlots[i]);
            const newIdxByName = new Map(orderedSlots.map((n, i) => [n, i]));
            for (const animObj of Object.values(doc.animations || {})) {
              const key = animObj.drawOrder ? "drawOrder" : (animObj.draworder ? "draworder" : null);
              if (!key || !Array.isArray(animObj[key])) continue;
              for (const fr of animObj[key]) {
                if (!fr?.offsets?.length) continue;
                const absOld = applyDrawOrderOffsetsJs(setupNames, fr.offsets);
                const absNew = absOld.map(oi => newIdxByName.get(setupNames[oi])).filter(x => x !== undefined);
                const nextOff = computeDrawOrderOffsetsJs(orderedSlots.length, absNew);
                if (!nextOff.length) delete fr.offsets;
                else fr.offsets = nextOff.map(([si, offset]) => ({ slot: orderedSlots[si], offset }));
              }
            }
            doc.slots = newSlots;
          } else {
            const animName = String(args.animation || "").trim();
            const animObj = doc.animations?.[animName];
            if (!animObj) throw new Error(`Animation "${animName}" not found.`);
            const t = Math.round(Math.max(0, Number(args.time || 0)) * 1e4) / 1e4;
            const offsets = computeDrawOrderOffsetsJs(setupNames.length, targetIndices);
            const keyObj = offsets.length
              ? { time: t, offsets: offsets.map(([si, offset]) => ({ slot: setupNames[si], offset })) }
              : { time: t };
            if (!animObj.drawOrder && animObj.draworder) {
              animObj.drawOrder = animObj.draworder;
              delete animObj.draworder;
            }
            if (!Array.isArray(animObj.drawOrder)) animObj.drawOrder = [];
            animObj.drawOrder = animObj.drawOrder.filter(f => Math.abs(Number(f?.time || 0) - t) > 0.0005);
            const pos = animObj.drawOrder.findIndex(f => Number(f?.time || 0) > t);
            if (pos < 0) animObj.drawOrder.push(keyObj);
            else animObj.drawOrder.splice(pos, 0, keyObj);
          }
        });
        return buildSummary(s);
      }

      case "upsert_slot_attachment_keyframe": {
        const s = requireSession();
        mutateSource(s, doc => {
          const animObj = doc.animations?.[args.animation];
          if (!animObj) throw new Error(`Animation "${args.animation}" not found.`);
          const t = Math.round(Math.max(0, Number(args.time || 0)) * 1e4) / 1e4;
          if (!animObj.slots) animObj.slots = {};
          if (!animObj.slots[args.slot]) animObj.slots[args.slot] = {};
          if (!Array.isArray(animObj.slots[args.slot].attachment)) animObj.slots[args.slot].attachment = [];
          const arr = animObj.slots[args.slot].attachment.filter(f => Math.abs(Number(f?.time || 0) - t) > 0.0005);
          const keyObj = { time: t, name: args.attachment || null };
          const pos = arr.findIndex(f => Number(f?.time || 0) > t);
          if (pos < 0) arr.push(keyObj);
          else arr.splice(pos, 0, keyObj);
          animObj.slots[args.slot].attachment = arr;
        });
        return buildSummary(s);
      }

      case "apply_keyframe_edit": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          const anim = doc.animations?.[args.animation];
          const realPath = resolveTimelinePathJs(anim, args.path || [], ver);
          if (!realPath) throw new Error(`Timeline ${(args.path || []).join(" / ")} not found.`);
          let cur = anim;
          for (const p of realPath) cur = cur?.[p];
          if (Array.isArray(cur) && cur[args.frameIndex]) {
            const num = Number(args.value);
            const parsed = args.value === "true" ? true : args.value === "false" ? false : (Number.isFinite(num) && args.value !== "" ? num : args.value);
            const propKey = (ver === "4.3" || ver === "4.1") && realPath[realPath.length - 1] === "rotate" && args.property === "angle" && cur[args.frameIndex].angle === undefined
              ? "value"
              : args.property;
            cur[args.frameIndex][propKey] = parsed;
          }
        });
        return buildSummary(s);
      }

      case "apply_keyframes_curve": {
        const s = requireSession();
        if (!args.items?.length) throw new Error("No keyframes selected to update curve.");
        mutateSource(s, (doc, ver) => {
          applyKeyframesCurveToDoc(doc, args.animation, args.items, ver);
        });
        return buildSummary(s);
      }

      case "preview_keyframes_curve": {
        const s = requireSession();
        if (!args.items?.length) throw new Error("No keyframes selected to preview curve.");
        const tmp38 = structuredClone(s.sourceJson);
        applyKeyframesCurveToDoc(tmp38, args.animation, args.items, "3.8");
        const pose = evaluateSessionPose({ ...s, sourceJson: tmp38 }, args.animation, Number(args.time || 0));
        return { batches: pose.batches, bones: pose.bones };
      }

      case "edit_constraint_structure": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          if (ver === "4.3") {
            doc.constraints = doc.constraints || [];
            if (args.operation === "create") {
              const base = { type: args.kind, name: args.name, bones: [args.bone] };
              if (args.kind === "transform") {
                Object.assign(base, { source: args.target, mixRotate: 1, mixX: 1, mixY: 1, mixScaleX: 1, mixScaleY: 1, mixShearY: 1 });
              } else {
                base.target = args.target;
              }
              doc.constraints.push(base);
            } else if (args.operation === "delete") {
              doc.constraints = doc.constraints.filter(c => !(c.name === args.name && c.type === args.kind));
            }
          } else {
            const arrKey = args.kind;
            doc[arrKey] = doc[arrKey] || [];
            if (args.operation === "create") {
              doc[arrKey].push({ name: args.name, bones: [args.bone], target: args.target });
            } else if (args.operation === "delete") {
              doc[arrKey] = doc[arrKey].filter(c => c.name !== args.name);
            }
          }
        });
        return buildSummary(s);
      }

      case "apply_constraint_edit": {
        const s = requireSession();
        mutateSource(s, (doc, ver) => {
          const num = Number(args.value);
          const parsed = args.value === "true" ? true : args.value === "false" ? false : (Number.isFinite(num) && args.value !== "" ? num : args.value);
          if (ver === "4.3") {
            const item = (doc.constraints || []).find(c => c.name === args.name && c.type === args.kind);
            if (!item) return;
            if (args.kind === "transform") {
              if (args.property === "target" || args.property === "source") item.source = parsed;
              else if (args.property === "rotateMix" || args.property === "mixRotate") item.mixRotate = parsed;
              else if (args.property === "translateMix") { item.mixX = parsed; item.mixY = parsed; }
              else if (args.property === "scaleMix") { item.mixScaleX = parsed; item.mixScaleY = parsed; }
              else if (args.property === "shearMix") item.mixShearY = parsed;
              else item[args.property] = parsed;
            } else if (args.kind === "path") {
              if (args.property === "rotateMix" || args.property === "mixRotate") item.mixRotate = parsed;
              else if (args.property === "translateMix") { item.mixX = parsed; item.mixY = parsed; }
              else item[args.property] = parsed;
            } else {
              item[args.property] = parsed;
            }
          } else if (ver === "4.1") {
            const item = (doc[args.kind] || []).find(c => c.name === args.name);
            if (!item) return;
            if (args.kind === "transform") {
              if (args.property === "source") item.target = parsed;
              else if (args.property === "rotateMix" || args.property === "mixRotate") item.mixRotate = parsed;
              else if (args.property === "translateMix") { item.mixX = parsed; item.mixY = parsed; }
              else if (args.property === "scaleMix") { item.mixScaleX = parsed; item.mixScaleY = parsed; }
              else if (args.property === "shearMix") item.mixShearY = parsed;
              else if (args.property === "offsetRotation") item.rotation = parsed;
              else if (args.property === "offsetX") item.x = parsed;
              else if (args.property === "offsetY") item.y = parsed;
              else if (args.property === "offsetScaleX") item.scaleX = parsed;
              else if (args.property === "offsetScaleY") item.scaleY = parsed;
              else if (args.property === "offsetShearY") item.shearY = parsed;
              else item[args.property] = parsed;
            } else if (args.kind === "path") {
              if (args.property === "slot") item.target = parsed;
              else if (args.property === "rotateMix" || args.property === "mixRotate") item.mixRotate = parsed;
              else if (args.property === "translateMix") { item.mixX = parsed; item.mixY = parsed; }
              else if (args.property === "offsetRotation") item.rotation = parsed;
              else item[args.property] = parsed;
            } else {
              item[args.property] = parsed;
            }
          } else {
            const item = (doc[args.kind] || []).find(c => c.name === args.name);
            if (item) item[args.property] = parsed;
          }
        });
        return buildSummary(s);
      }

      case "save_export_preset": {
        triggerBrowserDownload(args.path.split(/[\\/]/).pop() || "export.json", new TextEncoder().encode(args.content), "application/json");
        return null;
      }

      case "load_export_preset": {
        const folder = vfsFolders.get(args.path);
        if (folder?.singleText !== undefined) return folder.singleText;
        throw new Error("Failed to read export preset file.");
      }

      case "get_settings_paths":
        return { backupsDir: "", hotkeysFile: "hotkeys.jsonl", logFile: "This_is.log" };

      case "load_hotkeys":
        return [];

      case "open_settings_file":
      case "create_project_backup":
        throw new Error("This feature is only supported in the Desktop (PC) app. Please download the Desktop build.");

      case "set_memory_limit":
        // Web standalone always enforces a fixed 500 MB memory limit.
        return { enabled: true, limitMb: 500, maxUndoEntries: 10 };

      case "append_app_log_entry":
        return true;

      case "gif_preview_init": {
        const s = requireSession();
        const opts = args.options || args || {};
        const fmt = String(opts.exportFormat || opts.export_format || "gif").toLowerCase();
        const minFps = fmt === "gif" ? 24 : 1;
        const maxFps = fmt === "gif" ? 90 : 120;
        const defFps = fmt === "gif" ? 50 : 30;
        const fps = Math.max(minFps, Math.min(maxFps, Math.round(Number(opts.fps) || defFps)));
        const animNames = Object.keys(s.sourceJson?.animations || {});
        const mode = String(opts.animationsMode || "current").toLowerCase();
        const pickedAnim = mode === "single" && opts.animationName
          ? opts.animationName
          : (opts.currentAnimation && animNames.includes(opts.currentAnimation) ? opts.currentAnimation : (animNames[0] || ""));
        let duration = 0;
        if (pickedAnim && s.sourceJson?.animations?.[pickedAnim]) {
          duration = computeAnimDuration(s.sourceJson.animations[pickedAnim]);
        }
        const rawFrames = duration > 1e-5 ? Math.max(1, Math.round(duration * fps)) : 0;
        const startFrame = opts.rangeEnabled ? Math.max(0, Math.round(Number(opts.rangeStart) || 0)) : 0;
        const endFrame = opts.rangeEnabled
          ? Math.max(startFrame, Math.round(Number(opts.rangeEnd) || 0))
          : (rawFrames === 0 ? 0 : (opts.includeLastFrame ? rawFrames : Math.max(0, rawFrames - 1)));
        const prevSkins = [...s.activeSkins];
        const skinMode = String(opts.skinsMode || "current").toLowerCase();
        if (skinMode === "single") {
          s.activeSkins = (!opts.skinName || opts.skinName === "<none>") ? [] : [opts.skinName];
        } else if (skinMode === "all" || skinMode === "all_plus_none") {
          const nonDef = (s.sourceJson?.skins || []).map(sk => sk.name).filter(n => n && n !== "default");
          s.activeSkins = nonDef.length ? [nonDef[0]] : [];
        }
        const steps = [];
        let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity;
        const count = Math.min(600, endFrame - startFrame + 1);
        for (let i = 0; i < count; i += 1) {
          const fi = startFrame + i;
          const t = duration > 1e-5 ? Math.min(duration, fi / fps) : 0;
          const pose = evaluateSessionPose(s, pickedAnim || null, t);
          for (const b of pose.batches || []) {
            for (const v of b.vertices || []) {
              if (v.x < minX) minX = v.x;
              if (v.x > maxX) maxX = v.x;
              if (v.y < minY) minY = v.y;
              if (v.y > maxY) maxY = v.y;
            }
          }
          steps.push({ frameIndex: i, time: t, delayCs: Math.max(1, Math.round(100 / fps)), batches: pose.batches, bones: pose.bones });
        }
        s.activeSkins = prevSkins;
        s._gifPreviewSteps = steps;
        if (!Number.isFinite(minX)) { minX = -64; maxX = 64; minY = -64; maxY = 64; }
        const pad = 4;
        const autoBounds = { minX: minX - pad, minY: minY - pad, width: Math.max(1, maxX - minX) + pad * 2, height: Math.max(1, maxY - minY) + pad * 2 };
        const vp = (opts.cropEnabled && Number(opts.cropWidth) > 0.5 && Number(opts.cropHeight) > 0.5)
          ? { minX: Number(opts.cropX) || 0, minY: Number(opts.cropY) || 0, width: Number(opts.cropWidth), height: Number(opts.cropHeight) }
          : autoBounds;
        const sizeVal = Number(opts.sizeValue) > 0 ? Number(opts.sizeValue) : 100;
        const sizeMode = String(opts.sizeMode || "scale").toLowerCase();
        let ow = vp.width, oh = vp.height;
        if (sizeMode === "width") { ow = sizeVal; oh = ow * (vp.height / Math.max(1e-4, vp.width)); }
        else if (sizeMode === "height") { oh = sizeVal; ow = oh * (vp.width / Math.max(1e-4, vp.height)); }
        else if (sizeMode === "fit") { const sc = Math.min(sizeVal / Math.max(1e-4, vp.width), sizeVal / Math.max(1e-4, vp.height)); ow = vp.width * sc; oh = vp.height * sc; }
        else { const pct = Math.max(0.05, Math.min(8, sizeVal / 100)); ow = vp.width * pct; oh = vp.height * pct; }
        const outW = Math.max(1, Math.min(2048, Math.round(ow)));
        const outH = Math.max(1, Math.min(2048, Math.round(oh)));
        const bpp = 0.22;
        const rep = Math.max(1, Math.min(10, Math.round(Number(opts.animationRepeat) || 1)));
        const estBytes = Math.max(512, Math.round(781 + bpp * outW * outH * steps.length * rep * 0.85));
        return {
          animation: pickedAnim,
          skin: prevSkins[0] || "default",
          fps,
          duration,
          totalFrames: steps.length,
          startFrame,
          endFrame: startFrame + Math.max(0, steps.length - 1),
          autoBounds,
          outputWidth: outW,
          outputHeight: outH,
          estimatedBytes: estBytes,
          bytesPerPixel: bpp,
          frame: steps[0],
        };
      }

      case "gif_preview_frame": {
        const s = requireSession();
        const steps = s._gifPreviewSteps || [];
        if (!steps.length) throw new Error("GIF preview has not been initialized.");
        const idx = Math.max(0, Math.min(steps.length - 1, Number(args.frameIndex ?? args.frame_index ?? 0)));
        return steps[idx];
      }

      case "start_gif_export": {
        const s = requireSession();
        const opts = args.options || args || {};
        const plan = buildMediaExportPlanJs(s, opts);
        const jobId = webMediaJobSeq++;
        const job = {
          id: jobId,
          cancelled: false,
          lastOutputs: [],
          progress: {
            jobId,
            status: "running",
            label: plan.initialLabel,
            current: 0,
            total: plan.totalFrames,
            percent: 0,
            files: [],
            warnings: [...plan.warnings],
            openTarget: null,
            error: null,
          },
        };
        webMediaJobs.set(jobId, job);
        job.promise = executeWebMediaJob(job, s, plan);
        return { ...job.progress };
      }

      case "get_gif_export_progress": {
        const jobId = Number(args.jobId ?? args.job_id);
        const job = webMediaJobs.get(jobId);
        if (!job) throw new Error(`Export job #${jobId} not found.`);
        return { ...job.progress };
      }

      case "cancel_gif_export": {
        const jobId = Number(args.jobId ?? args.job_id);
        const job = webMediaJobs.get(jobId);
        if (!job) throw new Error(`Export job #${jobId} not found.`);
        job.cancelled = true;
        if (job.progress.status === "running") job.progress.status = "cancelled";
        return { ...job.progress };
      }

      case "export_gif": {
        const s = requireSession();
        const opts = args.options || args || {};
        const plan = buildMediaExportPlanJs(s, opts);
        const jobId = webMediaJobSeq++;
        const job = {
          id: jobId,
          cancelled: false,
          lastOutputs: [],
          progress: {
            jobId,
            status: "running",
            label: plan.initialLabel,
            current: 0,
            total: plan.totalFrames,
            percent: 0,
            files: [],
            warnings: [...plan.warnings],
            openTarget: null,
            error: null,
          },
        };
        webMediaJobs.set(jobId, job);
        await executeWebMediaJob(job, s, plan);
        if (job.progress.status === "error") throw new Error(job.progress.error || "Media export failed.");
        return { files: job.progress.files, warnings: job.progress.warnings };
      }

      case "pack_texture_atlas":
      case "unpack_texture_atlas":
        throw new Error("Standalone Texture Packer / Unpacker requires filesystem access (run the Desktop GUI or `spine_toolkit_web`).");

      case "export_spine": {
        const s = requireSession();
        const rawVer = String(args.spineVersion || "").trim();
        const targetVer = rawVer.startsWith("4.3")
          ? "4.3.26"
          : rawVer.startsWith("4.1")
            ? "4.1.24"
            : (args.spineVersion
                ? "3.8.75"
                : (s.sourceVersion === "4.3"
                    ? "4.3.26"
                    : s.sourceVersion === "4.1"
                      ? "4.1.24"
                      : "3.8.75"));
        const isV43 = targetVer.startsWith("4.3");
        const isV41 = targetVer.startsWith("4.1");
        const noness = args.nonessential !== false;
        const animCleanup = Boolean(args.animationCleanup);
        const pretty = args.prettyPrint !== false;
        const jfmt = (args.jsonFormat || "json").toLowerCase();
        const warnings = [];
        let docToPrepare;
        if (isV43) {
          if (s.sourceVersion === "4.3" && s.sourceV43Json) {
            docToPrepare = { ...structuredClone(s.sourceV43Json), skeleton: { ...(s.sourceV43Json.skeleton || {}), spine: targetVer } };
          } else if (s.sourceVersion === "4.1" && s.sourceV41Json) {
            docToPrepare = convert41To43(s.sourceV41Json, targetVer);
          } else {
            docToPrepare = convert38To43(s.sourceJson, s.sourceV43Json, targetVer);
          }
        } else if (isV41) {
          if (s.sourceVersion === "4.1" && s.sourceV41Json) {
            docToPrepare = { ...structuredClone(s.sourceV41Json), skeleton: { ...(s.sourceV41Json.skeleton || {}), spine: targetVer } };
          } else if (s.sourceVersion === "4.3" && s.sourceV43Json) {
            docToPrepare = convert43To41(s.sourceV43Json, targetVer);
          } else {
            docToPrepare = convert38To41(s.sourceJson, targetVer);
          }
        } else {
          docToPrepare = { ...structuredClone(s.sourceJson), skeleton: { ...(s.sourceJson.skeleton || {}), spine: targetVer } };
        }

        const prepared = prepareExportJsonDoc(docToPrepare, noness, animCleanup, warnings);
        const stem = fileStem(s.inputPath.split("/").pop() || "skeleton");
        const extRaw = String(args.extension || "").trim();
        const defaultExt = args.format === "binary" ? ".skel" : ".json";
        const ext = !extRaw ? defaultExt : extRaw.startsWith(".") ? extRaw : `.${extRaw}`;
        const outName = `${stem}${ext}`;
        let outBytes;
        if (args.format === "binary") {
          if (isV43) {
            outBytes = encode43SkelFromJson(prepared, noness);
          } else if (isV41) {
            outBytes = encode41SkelFromJson(prepared, noness);
          } else {
            outBytes = encode38SkelFromJson(prepared, noness);
          }
        } else {
          const text = (jfmt === "javascript" || jfmt === "minimal")
            ? formatJsonMinimalOrJs(prepared, jfmt, pretty)
            : (pretty ? JSON.stringify(prepared, null, 2) : JSON.stringify(prepared));
          outBytes = new TextEncoder().encode(text);
        }

        const written = [];
        written.push(await writeExportOutput(args.outputDir, outName, outBytes));
        if (args.copyTextures && s.atlasDoc) {
          const targetAtlasVer = (isV43 || isV41) ? "4.3" : "3.8";
          const atlasOut = detectAtlasVersion(s.atlasText) === targetAtlasVer
            ? s.atlasText
            : renderAtlasText(s.atlasDoc, targetAtlasVer);
          const atlasName = s.atlasPath.split("/").pop() || `${stem}.atlas`;
          written.push(await writeExportOutput(args.outputDir, atlasName, new TextEncoder().encode(atlasOut)));
          for (const t of s.textures) {
            written.push(await writeExportOutput(args.outputDir, t.name.split("/").pop() || "atlas.png", t.bytes));
          }
        }
        return { files: written, warnings: args.warnings === false ? [] : warnings };
      }

      default:
        throw new Error(`Unsupported Web standalone command: ${cmd}`);
    }
  }

  const api = {
    invoke,
    dialogOpen,
    dialogSave,
    ingestDataTransfer,
    inspectFolderVfs,
    parseAtlasText,
    renderAtlasText,
    detectAtlasVersion,
    detectJsonVersion,
    detectSkelVersionBytes,
    read43SkelToJson,
    read41SkelToJson,
    read38SkelToJson,
    encode43SkelFromJson,
    encode41SkelFromJson,
    encode38SkelFromJson,
    convert43To38,
    convert38To43,
    convert41To38,
    convert38To41,
    convert41To43,
    convert43To41,
    evaluateSessionPose,
    encodePngBytes,
    encodeJpegBytes,
    encodeApngBytes,
    encodePsdBytes,
    encodeGif89aJs,
    encodeAviBytes,
    encodeMovBytes,
    encodeMp4Bytes,
    buildZipArchive,
  };

  global.SpineWebStandalone = api;
  if (typeof module !== "undefined" && module.exports) {
    module.exports = api;
  }
})(typeof window !== "undefined" ? window : globalThis);
