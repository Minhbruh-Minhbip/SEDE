/**
 * Environment bridge for Web builds vs Tauri Desktop GUI.
 * - Inside Tauri (`window.__TAURI__.core.invoke` present): leaves native IPC untouched.
 * - In Browser connected to `spine_toolkit_web` / `--web`: routes IPC to `/api/invoke/*` & `/api/dialog/*`.
 * - On static web servers without a Rust server: seamlessly activates `window.SpineWebStandalone`.
 */
(function initSpineWebBridge(global) {
  "use strict";

  const existingInvoke = global.__TAURI__?.core?.invoke;
  const existingOpen = global.__TAURI__?.dialog?.open;
  const existingSave = global.__TAURI__?.dialog?.save;

  if (typeof existingInvoke === "function") {
    global.__SPINE_ENV_MODE__ = "desktop";
    return;
  }

  global.__SPINE_ENV_MODE__ = "web";

  let modePromise = null;
  let detectedMode = null;

  async function detectBackendMode() {
    if (detectedMode) return detectedMode;
    if (!modePromise) {
      modePromise = (async () => {
        if (global.location?.protocol === "http:" || global.location?.protocol === "https:") {
          try {
            const ctrl = typeof AbortController !== "undefined" ? new AbortController() : null;
            const timer = ctrl ? setTimeout(() => ctrl.abort(), 900) : null;
            const res = await fetch("/api/health", {
              method: "GET",
              cache: "no-store",
              signal: ctrl?.signal,
            });
            if (timer) clearTimeout(timer);
            if (res.ok) {
              const info = await res.json().catch(() => null);
              if (info?.ok) {
                detectedMode = "server";
                return detectedMode;
              }
            }
          } catch (_) {
            // Static host without Rust backend
          }
        }
        detectedMode = "standalone";
        return detectedMode;
      })();
    }
    return modePromise;
  }

  function standaloneApi() {
    if (!global.SpineWebStandalone) {
      throw new Error("Web standalone runtime not found.");
    }
    return global.SpineWebStandalone;
  }

  async function webInvoke(cmd, args = {}) {
    const mode = await detectBackendMode();
    if (mode === "server") {
      const res = await fetch(`/api/invoke/${encodeURIComponent(cmd)}`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(args ?? {}),
      });
      const text = await res.text();
      let payload = null;
      try {
        payload = text ? JSON.parse(text) : null;
      } catch (_) {
        payload = { error: text || `HTTP ${res.status}` };
      }
      if (!res.ok) {
        throw new Error(payload?.error || `Backend error (${res.status})`);
      }
      return payload;
    }
    return standaloneApi().invoke(cmd, args ?? {});
  }

  async function webOpenDialog(options = {}) {
    const mode = await detectBackendMode();
    if (mode === "server") {
      try {
        const res = await fetch("/api/dialog/open", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify(options ?? {}),
        });
        const data = await res.json().catch(() => ({}));
        if (res.ok && data && "path" in data) return data.path;
      } catch (_) {
        // fallback below if dialog failed
      }
    }
    if (global.SpineWebStandalone) {
      return global.SpineWebStandalone.dialogOpen(options ?? {});
    }
    return null;
  }

  async function webSaveDialog(options = {}) {
    const mode = await detectBackendMode();
    if (mode === "server") {
      try {
        const res = await fetch("/api/dialog/save", {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify(options ?? {}),
        });
        const data = await res.json().catch(() => ({}));
        if (res.ok && data && "path" in data) return data.path;
      } catch (_) {
        // fallback below
      }
    }
    if (global.SpineWebStandalone) {
      return global.SpineWebStandalone.dialogSave(options ?? {});
    }
    return null;
  }

  global.__TAURI__ = {
    core: { invoke: webInvoke },
    dialog: {
      open: typeof existingOpen === "function" ? existingOpen : webOpenDialog,
      save: typeof existingSave === "function" ? existingSave : webSaveDialog,
    },
  };

  function setupWebEnhancements() {
    const tag = document.getElementById("envVersionTag") || document.querySelector(".version-tag");
    if (tag) tag.textContent = "WEB";

    const importModal = document.getElementById("importDataModal");
    const folderInput = document.getElementById("importFolderInput");
    const importBtn = document.getElementById("importConfirmBtn");
    if (importModal && global.SpineWebStandalone) {
      importModal.addEventListener("dragover", e => {
        e.preventDefault();
      });
      importModal.addEventListener("drop", async e => {
        e.preventDefault();
        const mode = await detectBackendMode();
        if (mode !== "standalone") return;
        const folderKey = await global.SpineWebStandalone.ingestDataTransfer(e.dataTransfer);
        if (folderKey && folderInput) {
          folderInput.value = folderKey;
          folderInput.dispatchEvent(new CustomEvent("spine:folder-dropped", {
            bubbles: true,
            detail: { folder: folderKey },
          }));
        }
      });
    }
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", setupWebEnhancements, { once: true });
  } else {
    setupWebEnhancements();
  }

  // Kick off health detection early
  detectBackendMode();
})(window);
