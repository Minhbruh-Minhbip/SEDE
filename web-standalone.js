/**
 * Thin Browser Shell + Rust WebAssembly Core Host (`spine_toolkit.wasm`)
 * for standalone Web builds (static web hosting without `sede_web`).
 *
 * All Spine processing (3.8/4.1/4.3 binary & JSON codecs, pure-Rust runtime,
 * pose & animation evaluator, editing, undo/redo, draw order, auto-mesh,
 * texture packer/unpacker, GIF/PNG/APNG/PSD/JPEG/AVI/MOV/MP4 and HTML export)
 * runs directly in the compiled Rust Wasm core — zero duplicated JS core logic.
 * The UI (`index.html`, `styles.css`, `app.js`, `gpu-renderer.js`) remains pure HTML/CSS/JS.
 */
(function initSpineWebStandalone(global) {
  "use strict";

  const textEncoder = new TextEncoder();
  const textDecoder = new TextDecoder("utf-8");

  // ── Browser Virtual Folder & File System Access API Handles ────────────────

  const vfsFolders = new Map();       // folderKey -> { name, dirHandle, files: Map<relPath, FileEntry>, synced: boolean }
  const dirHandlesByPath = new Map(); // folderKey -> FileSystemDirectoryHandle
  const fileHandlesByPath = new Map();// fileKey   -> FileSystemFileHandle
  const singleFileBlobs = new Map();  // fileKey   -> Uint8Array

  const ASSET_EXTS = new Set(["json", "skel", "spine", "atlas", "png", "jpg", "jpeg"]);

  function normPath(p) {
    const s = String(p || "").replace(/\\/g, "/");
    const idx = s.indexOf("://");
    if (idx >= 0) {
      return s.slice(0, idx + 3) + s.slice(idx + 3).replace(/\/+/g, "/");
    }
    return s.replace(/\/+/g, "/");
  }

  function isVirtualPath(val) {
    return (
      typeof val === "string" &&
      (val.startsWith("mem://") || val.startsWith("mem-file://") || val.startsWith("preset://"))
    );
  }

  function sanitizeVirtualArgs(val) {
    if (isVirtualPath(val)) return normPath(val);
    if (Array.isArray(val)) return val.map(sanitizeVirtualArgs);
    if (val && typeof val === "object") {
      const out = {};
      for (const [k, v] of Object.entries(val)) {
        out[k] = sanitizeVirtualArgs(v);
      }
      return out;
    }
    return val;
  }

  function fileExt(name) {
    const idx = String(name || "").lastIndexOf(".");
    return idx >= 0 ? String(name).slice(idx + 1).toLowerCase() : "";
  }

  function mimeForPath(pathStr) {
    switch (fileExt(pathStr)) {
      case "html":
      case "htm":
        return "text/html;charset=utf-8";
      case "json":
        return "application/json;charset=utf-8";
      case "atlas":
      case "txt":
      case "jsonl":
      case "log":
        return "text/plain;charset=utf-8";
      case "png":
        return "image/png";
      case "apng":
        return "image/apng";
      case "jpg":
      case "jpeg":
        return "image/jpeg";
      case "gif":
        return "image/gif";
      case "psd":
        return "image/vnd.adobe.photoshop";
      case "avi":
        return "video/x-msvideo";
      case "mov":
        return "video/quicktime";
      case "mp4":
        return "video/mp4";
      default:
        return "application/octet-stream";
    }
  }

  // ── Rust Wasm Core Loader & C-ABI Bridge ───────────────────────────────────

  let wasmExports = null;
  let wasmInitPromise = null;

  function resolveWasmUrl() {
    if (typeof global.__SPINE_WASM_URL__ === "string" && global.__SPINE_WASM_URL__) {
      return global.__SPINE_WASM_URL__;
    }
    if (typeof document !== "undefined") {
      const scripts = document.getElementsByTagName("script");
      for (let i = scripts.length - 1; i >= 0; i--) {
        const src = scripts[i].getAttribute("src") || "";
        if (src.includes("web-standalone.js")) {
          try {
            return new URL("spine_toolkit.wasm", new URL(src, global.location.href)).href;
          } catch (_) {
            // fallback below
          }
        }
      }
    }
    return "./spine_toolkit.wasm";
  }

  function makeWasmImports(getExports) {
    return {
      env: {
        js_now_ms: () => Date.now(),
        js_console_error: (ptr, len) => {
          const ex = getExports();
          if (!ex?.memory || !len) return;
          const msg = textDecoder.decode(new Uint8Array(ex.memory.buffer, ptr, len));
          console.error(msg);
        },
      },
    };
  }

  async function instantiateFromBytes(wasmBytes) {
    let instanceExports = null;
    const imports = makeWasmImports(() => instanceExports);
    const { instance } = await WebAssembly.instantiate(wasmBytes, imports);
    instanceExports = instance.exports;
    if (typeof instanceExports.wasm_init === "function") {
      instanceExports.wasm_init();
    }
    wasmExports = instanceExports;
    return wasmExports;
  }

  async function ensureWasm() {
    if (wasmExports) return wasmExports;
    if (!wasmInitPromise) {
      wasmInitPromise = (async () => {
        const url = resolveWasmUrl();
        let instanceExports = null;
        const imports = makeWasmImports(() => instanceExports);

        const response = await fetch(url, { cache: "no-cache" });
        if (!response.ok) {
          throw new Error(`Failed to load Rust Wasm core (${url}): HTTP ${response.status}`);
        }
        let instance = null;
        if (typeof WebAssembly.instantiateStreaming === "function") {
          try {
            const streamed = await WebAssembly.instantiateStreaming(response.clone(), imports);
            instance = streamed.instance;
          } catch (_) {
            // Fall back to ArrayBuffer instantiation (e.g. server returned application/octet-stream)
          }
        }
        if (!instance) {
          const buf = await response.arrayBuffer();
          const instantiated = await WebAssembly.instantiate(buf, imports);
          instance = instantiated.instance;
        }
        instanceExports = instance.exports;
        if (typeof instanceExports.wasm_init === "function") {
          instanceExports.wasm_init();
        }
        wasmExports = instanceExports;
        return wasmExports;
      })().catch(err => {
        wasmInitPromise = null;
        throw err;
      });
    }
    return wasmInitPromise;
  }

  function withWasmBytes(ex, u8, fn) {
    const len = u8.length;
    const ptr = len > 0 ? ex.wasm_alloc(len) : 0;
    if (len > 0) {
      new Uint8Array(ex.memory.buffer, ptr, len).set(u8);
    }
    try {
      return fn(ptr, len);
    } finally {
      if (ptr) ex.wasm_dealloc(ptr, len);
    }
  }

  function withWasmStr(ex, str, fn) {
    return withWasmBytes(ex, textEncoder.encode(String(str ?? "")), fn);
  }

  function readLastResultBytes(ex) {
    const ptr = ex.wasm_result_ptr();
    const len = ex.wasm_result_len();
    const isErr = ex.wasm_result_is_err() !== 0;
    const copy = len > 0 ? new Uint8Array(ex.memory.buffer, ptr, len).slice() : new Uint8Array(0);
    return { bytes: copy, isErr };
  }

  function wasmVfsPut(ex, pathStr, bytes) {
    return withWasmStr(ex, pathStr, (pPtr, pLen) =>
      withWasmBytes(ex, bytes, (dPtr, dLen) => ex.wasm_vfs_put(pPtr, pLen, dPtr, dLen))
    );
  }

  function wasmVfsMkdir(ex, pathStr) {
    return withWasmStr(ex, pathStr, (pPtr, pLen) => ex.wasm_vfs_mkdir(pPtr, pLen));
  }

  function wasmVfsRead(ex, pathStr) {
    const code = withWasmStr(ex, pathStr, (pPtr, pLen) => ex.wasm_vfs_read(pPtr, pLen));
    const { bytes, isErr } = readLastResultBytes(ex);
    if (code !== 0 || isErr) {
      throw new Error(textDecoder.decode(bytes) || `Virtual file not found: ${pathStr}`);
    }
    return bytes;
  }

  function wasmTakeExports(ex) {
    const code = ex.wasm_vfs_take_exports();
    const { bytes, isErr } = readLastResultBytes(ex);
    if (code !== 0 || isErr) return [];
    try {
      const parsed = JSON.parse(textDecoder.decode(bytes));
      return Array.isArray(parsed) ? parsed : [];
    } catch (_) {
      return [];
    }
  }

  function wasmInvokeRaw(ex, cmd, argsObj) {
    const argsJson = JSON.stringify(argsObj ?? {});
    const code = withWasmStr(ex, cmd, (cPtr, cLen) =>
      withWasmStr(ex, argsJson, (aPtr, aLen) => ex.wasm_invoke(cPtr, cLen, aPtr, aLen))
    );
    const { bytes, isErr } = readLastResultBytes(ex);
    const text = textDecoder.decode(bytes);
    if (code !== 0 || isErr) {
      throw new Error(text || `Wasm backend error in \`${cmd}\``);
    }
    return text ? JSON.parse(text) : null;
  }

  // ── Sync Browser Folders / Picked Files into Wasm In-Memory VFS ────────────

  async function syncFolderToWasm(ex, folderKey) {
    const folder = vfsFolders.get(folderKey);
    if (!folder || folder.synced) return;
    wasmVfsMkdir(ex, folderKey);
    for (const [rel, entry] of folder.files.entries()) {
      if (!entry.bytes && entry.file) {
        entry.bytes = new Uint8Array(await entry.file.arrayBuffer());
      }
      if (entry.bytes) {
        wasmVfsPut(ex, `${folderKey}/${rel}`, entry.bytes);
      }
    }
    folder.synced = true;
  }

  async function syncReferencedPathsToWasm(ex, args) {
    if (!args || typeof args !== "object") return;
    const candidates = new Set();
    const visit = val => {
      if (isVirtualPath(val)) {
        candidates.add(val);
      } else if (Array.isArray(val)) {
        for (const item of val) visit(item);
      } else if (val && typeof val === "object") {
        for (const v of Object.values(val)) visit(v);
      }
    };
    visit(args);

    for (const p of candidates) {
      const norm = normPath(p);
      if (singleFileBlobs.has(norm)) {
        wasmVfsPut(ex, norm, singleFileBlobs.get(norm));
        continue;
      }
      if (vfsFolders.has(norm)) {
        await syncFolderToWasm(ex, norm);
        continue;
      }
      for (const folderKey of vfsFolders.keys()) {
        if (norm.startsWith(`${folderKey}/`)) {
          await syncFolderToWasm(ex, folderKey);
        }
      }
    }
  }

  // ── Browser Folder Pickers, Drag-and-Drop & Export Saving / Downloads ──────

  async function collectDirHandleFiles(dirHandle, prefix = "", depth = 0, outMap = new Map()) {
    if (depth > 4) return outMap;
    for await (const [name, handle] of dirHandle.entries()) {
      if (handle.kind === "directory") {
        if (!name.startsWith(".") && name !== "target" && name !== "node_modules") {
          await collectDirHandleFiles(handle, prefix ? `${prefix}/${name}` : name, depth + 1, outMap);
        }
      } else if (handle.kind === "file") {
        const ext = fileExt(name);
        if (ASSET_EXTS.has(ext)) {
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
      if (ASSET_EXTS.has(ext)) {
        const depth = Math.max(0, rel.split("/").length - 1);
        files.set(rel, { relPath: rel, depth, ext, file });
      }
    }
    if (!files.size) return null;
    const key = `mem://${rootName}`;
    vfsFolders.set(key, { name: rootName, dirHandle: null, files, synced: false });
    return key;
  }

  async function readEntryRecursively(entry, prefix = "", depth = 0, outMap = new Map()) {
    if (depth > 4 || !entry) return outMap;
    if (entry.isFile) {
      const file = await new Promise((resolve, reject) => entry.file(resolve, reject));
      const rel = prefix ? `${prefix}/${entry.name}` : entry.name;
      const ext = fileExt(rel);
      if (ASSET_EXTS.has(ext)) {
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
        vfsFolders.set(key, { name: rootName, dirHandle: null, files, synced: false });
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
      const activeId = document.activeElement?.id || "";
      const isWriteDir = isExportModalOpen || activeId === "tpBrowseOutputBtn";
      if (typeof global.showDirectoryPicker === "function") {
        try {
          const handle = await global.showDirectoryPicker({
            mode: isWriteDir ? "readwrite" : "read",
          });
          const key = `mem://${handle.name}`;
          dirHandlesByPath.set(key, handle);
          if (!isWriteDir) {
            const files = await collectDirHandleFiles(handle);
            vfsFolders.set(key, { name: handle.name, dirHandle: handle, files, synced: false });
          }
          return key;
        } catch (err) {
          if (err?.name === "AbortError") return null;
        }
      }
      if (isWriteDir) {
        return "mem://export";
      }
      const picked = await pickFilesFallback({ directory: true });
      if (!picked?.length) return null;
      return registerFileList(picked, "folder");
    }

    const filterExts = (opts.filters || []).flatMap(f =>
      (f.extensions || []).map(e => String(e).replace(/^\./, "").toLowerCase())
    );
    const isAtlasPick = filterExts.includes("atlas");
    const accept = isAtlasPick
      ? ".atlas,.png,.jpg,.jpeg"
      : filterExts.map(e => `.${e}`).join(",");
    const picked = await pickFilesFallback({
      directory: false,
      accept,
      multiple: Boolean(opts.multiple) || isAtlasPick,
    });
    if (!picked?.length) return null;
    if (isAtlasPick) {
      const folderKey = "mem://atlas-unpack";
      const files = new Map();
      let atlasRel = null;
      for (const file of picked) {
        const rel = file.name;
        const ext = fileExt(rel);
        const bytes = new Uint8Array(await file.arrayBuffer());
        files.set(rel, { relPath: rel, depth: 0, ext, file, bytes });
        if (ext === "atlas" && !atlasRel) atlasRel = rel;
      }
      vfsFolders.set(folderKey, { name: "atlas-unpack", dirHandle: null, files, synced: false });
      return `${folderKey}/${atlasRel || picked[0].name}`;
    }
    const file = picked[0];
    const key = `preset://${file.name}`;
    singleFileBlobs.set(key, new Uint8Array(await file.arrayBuffer()));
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
    return `mem://export/${rawDefault}`;
  }

  let lastDownloadTs = 0;
  function triggerBrowserDownload(filename, bytes, mime = "application/octet-stream") {
    if (typeof document === "undefined") return;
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

  async function triggerBrowserDownloadStaggered(filename, bytes, mime = "application/octet-stream") {
    if (typeof document === "undefined") return;
    const now = Date.now();
    const wait = Math.max(0, 140 - (now - lastDownloadTs));
    if (wait > 0) await new Promise(r => setTimeout(r, wait));
    lastDownloadTs = Date.now();
    triggerBrowserDownload(filename, bytes, mime);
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

  async function deliverWasmExports(ex, hintOutputPath = "") {
    const exportedPaths = wasmTakeExports(ex);
    if (!exportedPaths.length) return [];

    const delivered = [];
    const directHandle = fileHandlesByPath.get(normPath(hintOutputPath));

    for (const vfsPath of exportedPaths) {
      const bytes = wasmVfsRead(ex, vfsPath);
      const mime = mimeForPath(vfsPath);
      const normVfs = normPath(vfsPath);

      const exactHandle = fileHandlesByPath.get(normVfs) || (exportedPaths.length === 1 ? directHandle : null);
      if (exactHandle) {
        const w = await exactHandle.createWritable();
        await w.write(bytes);
        await w.close();
        delivered.push(normVfs);
        continue;
      }

      const resolvedDir = resolveDirHandleForOutput(normVfs) || resolveDirHandleForOutput(hintOutputPath);
      if (resolvedDir) {
        const rel = normVfs.startsWith(`${resolvedDir.dirKey}/`)
          ? normVfs.slice(resolvedDir.dirKey.length + 1)
          : (normVfs.split("/").pop() || "export.bin");
        await writeNestedDirHandleFile(resolvedDir.handle, rel, bytes);
        delivered.push(`${resolvedDir.dirKey}/${rel}`);
        continue;
      }

      const flatName = normVfs.split("/").pop() || "export.bin";
      await triggerBrowserDownloadStaggered(flatName, bytes, mime);
      delivered.push(`download://${flatName}`);
    }
    return delivered;
  }

  // ── Unified Command Dispatch -> Rust Wasm `wasm_invoke` ────────────────────

  const EXPORT_COMMANDS = new Set([
    "export_spine",
    "export_html",
    "export_gif",
    "pack_texture_atlas",
    "unpack_texture_atlas",
    "save_export_preset",
    "create_project_backup",
  ]);

  let pendingMediaOutputHint = "";

  async function invoke(cmd, args = {}) {
    const ex = await ensureWasm();
    const cleanArgs = sanitizeVirtualArgs(args ?? {});
    await syncReferencedPathsToWasm(ex, cleanArgs);

    if (EXPORT_COMMANDS.has(cmd) || cmd === "start_gif_export") {
      ex.wasm_vfs_clear_exports();
    }
    if (cmd === "start_gif_export") {
      const opts = cleanArgs?.options || cleanArgs || {};
      pendingMediaOutputHint = String(opts.outputPath || opts.output_path || "");
    }

    const result = wasmInvokeRaw(ex, cmd, cleanArgs);

    if (EXPORT_COMMANDS.has(cmd)) {
      const hint = String(
        cleanArgs?.outputDir ||
        cleanArgs?.output_dir ||
        cleanArgs?.path ||
        cleanArgs?.options?.outputPath ||
        cleanArgs?.options?.output_path ||
        ""
      );
      const delivered = await deliverWasmExports(ex, hint);
      if (delivered.length && result && typeof result === "object" && Array.isArray(result.files)) {
        result.files = delivered;
      }
    } else if (cmd === "get_gif_export_progress" && result?.status === "done") {
      const delivered = await deliverWasmExports(ex, pendingMediaOutputHint);
      if (delivered.length && Array.isArray(result.files)) {
        result.files = delivered;
      }
      pendingMediaOutputHint = "";
    } else if (cmd === "cancel_gif_export") {
      ex.wasm_vfs_clear_exports();
      pendingMediaOutputHint = "";
    }

    return result;
  }

  global.SpineWebStandalone = {
    invoke,
    dialogOpen,
    dialogSave,
    ingestDataTransfer,
    ensureWasm,
    instantiateFromBytes,
    putVirtualFile: async (pathStr, bytes) => {
      const ex = await ensureWasm();
      const u8 = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
      wasmVfsPut(ex, pathStr, u8);
    },
    readVirtualFile: async pathStr => {
      const ex = await ensureWasm();
      return wasmVfsRead(ex, pathStr);
    },
    clearVirtualFiles: async () => {
      const ex = await ensureWasm();
      ex.wasm_vfs_clear();
      vfsFolders.clear();
      singleFileBlobs.clear();
    },
  };
})(typeof window !== "undefined" ? window : globalThis);
