const { invoke } = window.__TAURI__.core;
const { open, save } = window.__TAURI__.dialog;

const $ = selector => document.querySelector(selector);
const elements = {
  message: $("#message"),
  status: $("#statusBadge"),
  previewAnimation: $("#workspaceAnimation"),
  previewCanvas: $("#workspaceCanvas"),
  workspaceCanvas: $("#workspaceCanvas"),
  previewToggle: $("#workspacePlay"),
  workspacePlay: $("#workspacePlay"),
  workspaceAnimation: $("#workspaceAnimation"),
};

const MIN_FPS = 24;
const MAX_FPS = 90;
const DEFAULT_FPS = 50;

function clampFps(value) {
  const n = Number(value);
  if (!Number.isFinite(n)) return DEFAULT_FPS;
  return Math.max(MIN_FPS, Math.min(MAX_FPS, Math.round(n)));
}

let loadedAssetKey = "";
let loadedTexturesKey = "";
let timelinesByAnimation = new Map();
let lastTimelineReadoutText = "";
let pendingCanvasRedrawRaf = 0;
let cachedCanvasRect = null;

function getAnimationTimelines(animation) {
  if (!animation) return [];
  return timelinesByAnimation.get(animation) ?? [];
}

const APP_SETTINGS_STORAGE_KEY = "spineToolkitAppSettings";
const MIN_MEMORY_LIMIT_MB = 500;
const MAX_MEMORY_LIMIT_MB = 2048;
const DEFAULT_APP_SETTINGS = {
  autoBackupMinutes: 0,
  memoryLimitEnabled: false,
  memoryLimitMb: 1024,
  memoryLimitUnit: "MB",
  deleteConfirmation: true,
  smoothScrolling: true,
  toolbarPosition: "center",
  toolbarLabels: "show",
  bgMode: "checkers",
  bgColor1: "#55565a",
  bgColor2: "#5e5f63",
  bgColor3: "#45474e",
  bgCheckerSize: 50,
  editorFrameRate: 60,
  missingImages: true,
  msaa: 1,
  showFps: false,
};

function loadInitialAppSettings() {
  try {
    const raw = localStorage.getItem(APP_SETTINGS_STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw);
      return { ...DEFAULT_APP_SETTINGS, ...(parsed && typeof parsed === "object" ? parsed : {}) };
    }
  } catch {}
  return { ...DEFAULT_APP_SETTINGS };
}

let appSettings = loadInitialAppSettings();
const customHotkeysMap = new Map();

function normalizeHotkeyString(raw) {
  return String(raw || "")
    .split("+")
    .map(part => part.trim().toLowerCase())
    .filter(Boolean);
}

function matchesSingleHotkey(event, rawBinding) {
  const parts = normalizeHotkeyString(rawBinding);
  if (!parts.length) return false;
  let needCtrl = false;
  let needShift = false;
  let needAlt = false;
  let mainKey = "";
  for (const p of parts) {
    if (p === "ctrl" || p === "control" || p === "cmd" || p === "meta") needCtrl = true;
    else if (p === "shift") needShift = true;
    else if (p === "alt" || p === "option") needAlt = true;
    else mainKey = p;
  }
  if (!mainKey) return false;
  if (Boolean(event.ctrlKey || event.metaKey) !== needCtrl) return false;
  if (Boolean(event.shiftKey) !== needShift) return false;
  if (Boolean(event.altKey) !== needAlt) return false;
  const evKey = String(event.key || "").toLowerCase();
  const evCode = String(event.code || "").toLowerCase();
  if (mainKey === "space" || mainKey === "spacebar") {
    return evKey === " " || evKey === "spacebar" || evCode === "space";
  }
  if (mainKey === "esc" || mainKey === "escape") {
    return evKey === "escape";
  }
  if (mainKey === "del" || mainKey === "delete") {
    return evKey === "delete";
  }
  return evKey === mainKey || evCode === mainKey;
}

function matchesAppHotkey(event, action, fallbackBinding) {
  const binding = customHotkeysMap.get(action) || fallbackBinding;
  return matchesSingleHotkey(event, binding);
}

let lastCanvasRedrawMs = 0;

function scheduleCanvasRedraw() {
  if (pendingCanvasRedrawRaf) return;
  const run = now => {
    const targetFps = Math.max(24, Math.min(240, Number(appSettings?.editorFrameRate) || 60));
    const minInterval = 1000 / targetFps;
    if (!previewing && lastCanvasRedrawMs && (now - lastCanvasRedrawMs) < minInterval - 0.5) {
      pendingCanvasRedrawRaf = requestAnimationFrame(run);
      return;
    }
    pendingCanvasRedrawRaf = 0;
    lastCanvasRedrawMs = now;
    if (currentSummary) drawFrame(lastBatches);
  };
  pendingCanvasRedrawRaf = requestAnimationFrame(run);
}
let currentInputPath = "";
let currentAtlasPath = "";
let defaultOutputDir = "";
let currentSummary = null;
let selectedBoneName = "";
let selectedSlotName = "";
let selectedConstraintId = "";
let selectedMeshId = "";
let lastBatches = [];
let lastPoseBones = null;
let previewing = false;
let previewStarting = false;
let animationFrame = 0;
let lastPreviewTick = 0;
let previewTextures = [];
let autoLoading = false;
let activeTool = "select";
let editorSelection = null;
let selectedBoneNames = new Set();
let lastSelectedTreeBoneName = null;
let activeSkinNames = new Set();
let viewportTransform = null;
let viewportCamera = null;
let baseViewportBounds = null;
let viewportBones = [];
let viewportMeshVertices = [];
let dragState = null;
let draftBoneTransform = null;
let draftBoneTransforms = null;
let draftMeshVertex = null;
let draftAttachmentTransform = null;
let hoveredScaleHandle = null;
let timelineCurrentTime = 0;
let timelineScrubbing = false;
let timelineScrubTrack = null;
let previewGeneration = 0;
let bonePreviewGeneration = 0;
let pendingBonePreview = null;
let bonePreviewPromise = null;
let poseMode = "setup";
let autoKeyEnabled = false;
let lastSelectedAnimation = "";
let exportJsonFormat = "json";
let exportVersion = "3.8.75";
let exportVersionManual = false;
let exportExtCustom = false;
const dirtyBoneProps = new Map();
const workspaceOptions = {
  bones: { selectable: true, visible: true, showName: false },
  images: { selectable: false, visible: true, showName: false },
};
const collapsedTreeNodes = new Set([
  "group:constraints",
  "group:events",
  "group:skins",
  "group:animations",
  "group:images",
]);
const treeState = {
  searchQuery: "",
  searchMatches: [],
  searchMatchIndex: -1,
  textSearchFilters: true,
  autoScroll: true,
  filtersEnabled: true,
  hideBones: false,
  hideSlots: false,
  hideAttachments: false,
  hideDrawOrder: false,
  hideConstraints: false,
  hideEvents: false,
  hideSkins: false,
  hideAnimations: false,
  hideImages: false,
  hiddenBones: new Set(),
  hiddenSlots: new Set(),
  hiddenSkeleton: false,
  selectionHistory: [],
  selectionHistoryIndex: -1,
  isNavigatingHistory: false,
  pendingDrawOrder: null,
  dragSlotName: null,
};
let keyDragState = null;
let timelineMarqueeState = null;
let selectedKeyframes = [];
let selectedKeyframeIds = new Set();
let lastInteractionScope = "viewport";
let pendingBoneCreate = null;
let namePromptHandler = null;
let inspectorModalHandler = null;
let setDockTabFn = () => {};
let refreshGraphViewFn = () => {};
let graphDefaultCurveSpecFn = () => null;

let lastImportInspect = null;
let importInspectSeq = 0;
let importInspectTimer = 0;
let busyState = false;

function syncImportConfirmState() {
  const btn = $("#importConfirmBtn");
  if (!btn) return;
  const blocked = lastImportInspect !== null && !lastImportInspect.canImport;
  btn.disabled = busyState || blocked;
}

function setBusy(isBusy) {
  busyState = isBusy;
  syncImportConfirmState();
  if ($("#importBrowseBtn")) $("#importBrowseBtn").disabled = isBusy;
  if ($("#exportConfirmBtn")) $("#exportConfirmBtn").disabled = isBusy;
  if ($("#menuImportDataBtn")) $("#menuImportDataBtn").disabled = isBusy;
  if ($("#menuExportBtn")) $("#menuExportBtn").disabled = isBusy;
}

function setMessage(text, isError = false) {
  elements.message.textContent = text;
  if (elements.status) {
    elements.status.textContent = isError ? "ERROR" : "READY";
    elements.status.classList.toggle("error", isError);
  }
}

function selectedAtlas() {
  return currentAtlasPath.trim() || null;
}

function requireInput() {
  const input = currentInputPath.trim();
  if (!input) {
    throw new Error("No Spine data loaded. Go to File > Import Data (Ctrl+I).");
  }
  return input;
}

function updateAutoKeyUi() {
  const btn = $("#workspaceAutoKey");
  if (!btn) return;
  btn.classList.toggle("active", autoKeyEnabled);
  btn.setAttribute("aria-pressed", String(autoKeyEnabled));
}

function getRecentFolders(storageKey) {
  try {
    const raw = localStorage.getItem(storageKey);
    const arr = raw ? JSON.parse(raw) : [];
    return Array.isArray(arr) ? arr.filter(x => typeof x === "string" && x.trim()) : [];
  } catch {
    return [];
  }
}

function pushRecentFolder(storageKey, folder) {
  const clean = folder.trim();
  if (!clean) return;
  const list = [clean, ...getRecentFolders(storageKey).filter(x => x !== clean)].slice(0, 8);
  try {
    localStorage.setItem(storageKey, JSON.stringify(list));
  } catch {
    // ignore storage quota errors
  }
}

function renderImportDialogHint(inspect, pendingText = null) {
  const hintEl = $("#importDialogHint");
  if (!hintEl) return;
  hintEl.classList.remove("is-ok", "is-error");
  hintEl.replaceChildren();

  if (pendingText) {
    const msg = document.createElement("div");
    msg.className = "spine-dialog-hint-status";
    msg.textContent = pendingText;
    hintEl.append(msg);
    return;
  }

  if (!inspect) {
    const msg = document.createElement("div");
    msg.className = "spine-dialog-hint-status";
    msg.textContent = "Folder must contain .skel/.json, .atlas, and .png texture files.";
    hintEl.append(msg);
    return;
  }

  const list = document.createElement("div");
  list.className = "spine-dialog-hint-list";
  const hasMismatch = !inspect.versionMatch
    && Array.isArray(inspect.skeletons) && inspect.skeletons.length > 0
    && Array.isArray(inspect.atlases) && inspect.atlases.length > 0;

  const skelList = inspect.skeletons || [];
  const atlasList = inspect.atlases || [];
  if (!hasMismatch && skelList.length > 0) {
    for (const sk of skelList) {
      const chip = document.createElement("span");
      chip.className = "spine-dialog-hint-chip";
      if (sk.isSelected) chip.classList.add("is-selected");
      chip.textContent = skelList.length === 1 ? `${sk.version}` : `${sk.name}: ${sk.version}`;
      const atlasNote = atlasList.map(a => `${a.name} (${a.version})`).join(", ");
      chip.title = `${sk.name} (.${sk.kind}): ${sk.version}${atlasNote ? ` · Atlas: ${atlasNote}` : ""}`;
      list.append(chip);
    }
  } else {
    for (const sk of skelList) {
      const chip = document.createElement("span");
      chip.className = "spine-dialog-hint-chip";
      if (sk.isSelected) chip.classList.add("is-selected");
      if (hasMismatch && sk.isSelected) chip.classList.add("is-mismatch");
      chip.textContent = `${sk.name}: ${sk.version}`;
      list.append(chip);
    }
    for (const at of atlasList) {
      const chip = document.createElement("span");
      chip.className = "spine-dialog-hint-chip";
      if (at.isSelected) chip.classList.add("is-selected");
      if (hasMismatch && at.isSelected) chip.classList.add("is-mismatch");
      chip.textContent = `${at.name}: ${at.version}`;
      list.append(chip);
    }
  }
  if (inspect.pngCount > 0) {
    const pngChip = document.createElement("span");
    pngChip.className = "spine-dialog-hint-chip";
    pngChip.textContent = `[.png] ${inspect.pngCount} image${inspect.pngCount === 1 ? "" : "s"}`;
    list.append(pngChip);
  }
  if (list.childElementCount > 0) {
    hintEl.append(list);
  }

  const status = document.createElement("div");
  status.className = "spine-dialog-hint-status";
  if (inspect.error) {
    hintEl.classList.add("is-error");
    status.textContent = inspect.error;
  } else {
    hintEl.classList.add("is-ok");
    status.textContent = "Versions of .skel/.json and .atlas match — ready to Import.";
  }
  hintEl.append(status);
}

async function refreshImportFolderInspection(folder) {
  const trimmed = String(folder || "").trim();
  const seq = ++importInspectSeq;
  if (!trimmed) {
    lastImportInspect = null;
    renderImportDialogHint(null);
    syncImportConfirmState();
    return null;
  }
  renderImportDialogHint(null, "Checking .skel/.json and .atlas versions...");
  try {
    const res = await invoke("inspect_import_folder", { folder: trimmed });
    if (seq !== importInspectSeq) return res;
    lastImportInspect = res;
    renderImportDialogHint(res);
    syncImportConfirmState();
    return res;
  } catch (error) {
    if (seq !== importInspectSeq) return null;
    lastImportInspect = {
      folder: trimmed,
      canImport: false,
      versionMatch: false,
      error: String(error),
      pngCount: 0,
      skeletons: [],
      atlases: [],
    };
    renderImportDialogHint(lastImportInspect);
    syncImportConfirmState();
    return lastImportInspect;
  }
}

async function importFolderAssets(folder) {
  const trimmed = String(folder || "").trim();
  if (!trimmed) {
    setMessage("Please choose or enter a folder path.", true);
    return null;
  }
  const inspect = (lastImportInspect && lastImportInspect.folder === trimmed)
    ? lastImportInspect
    : await refreshImportFolderInspection(trimmed);
  if (!inspect || !inspect.canImport) {
    const errMsg = inspect?.error || "Invalid folder or mismatched .skel/.json and .atlas versions.";
    setMessage(errMsg, true);
    return null;
  }
  if (autoLoading) return null;
  autoLoading = true;
  setBusy(true);
  setMessage("Scanning folder and loading .skel/.json, .atlas, and .png...");
  try {
    baseViewportBounds = null;
    viewportCamera = null;
    const res = await invoke("import_folder_assets", { folder: trimmed });
    currentInputPath = res.input;
    currentAtlasPath = res.atlas;
    loadedAssetKey = `${res.input}\u0000${res.atlas}`;
    exportVersionManual = false;
    exportVersion = res.summary?.export_version || "3.8.75";
    renderSummary(res.summary);
    await renderSetupPose(res.input);
    pushRecentFolder("spineToolkitRecentImportFolders", trimmed);
    $("#importDataModal")?.classList.add("hidden");
    setDockTabFn("tree");
    const fileName = res.input.split(/[\\/]/).pop() || res.input;
    const verBadge = res.summary?.spine_version
      ? ` · ${res.summary.spine_version}`
      : "";
    setMessage(`Imported "${fileName}" from folder (${res.png_count} PNG${verBadge}).`);
    return res;
  } catch (error) {
    setMessage(String(error), true);
    throw error;
  } finally {
    autoLoading = false;
    setBusy(false);
  }
}

function stopPreview() {
  previewGeneration += 1;
  previewing = false;
  previewStarting = false;
  cancelAnimationFrame(animationFrame);
  elements.previewToggle.textContent = "Play";
  elements.workspacePlay.textContent = "Play";
  updateEditorTools();
  updateKeyButtonsState();
  if (currentSummary) drawFrame(lastBatches);
}

function clearSummary() {
  loadedAssetKey = "";
  loadedTexturesKey = "";
  timelinesByAnimation.clear();
  lastTimelineReadoutText = "";
  cachedCanvasRect = null;
  currentInputPath = "";
  currentAtlasPath = "";
  currentSummary = null;
  exportVersion = "3.8.75";
  exportVersionManual = false;
  editorSelection = null;
  selectedBoneNames.clear();
  lastSelectedTreeBoneName = null;
  activeSkinNames.clear();
  poseMode = "setup";
  lastSelectedAnimation = "";
  dirtyBoneProps.clear();
  keyDragState = null;
  timelineMarqueeState = null;
  selectedKeyframes = [];
  selectedKeyframeIds = new Set();
  treeState.hiddenBones.clear();
  treeState.hiddenSlots.clear();
  treeState.hiddenSkeleton = false;
  treeState.pendingDrawOrder = null;
  treeState.dragSlotName = null;
  treeState.selectionHistory = [];
  treeState.selectionHistoryIndex = -1;
  treeState.searchMatches = [];
  treeState.searchMatchIndex = -1;
  syncTreeToolbarUi();
  updatePoseModeUi();
  dragState = null;
  draftBoneTransform = null;
  draftBoneTransforms = null;
  draftMeshVertex = null;
  draftAttachmentTransform = null;
  hoveredScaleHandle = null;
  viewportTransform = null;
  viewportCamera = null;
  baseViewportBounds = null;
  viewportBones = [];
  viewportMeshVertices = [];
  stopPreview();
  previewTextures = [];
  lastBatches = [];
  lastPoseBones = null;
  if ($("#gifOutputPath")) $("#gifOutputPath").value = "";
  if ($("#gifCropX")) $("#gifCropX").value = "";
  if ($("#gifCropY")) $("#gifCropY").value = "";
  if ($("#gifCropWidth")) $("#gifCropWidth").value = "";
  if ($("#gifCropHeight")) $("#gifCropHeight").value = "";
  if ($("#gifRangeStart")) $("#gifRangeStart").value = "0";
  if ($("#gifRangeEnd")) $("#gifRangeEnd").value = "0";
  $("#skinTabCount").textContent = "0";
  $("#skinTabList").replaceChildren();
  $("#skinTabList").classList.add("empty-state");
  $("#skinTabList").textContent = "Select a skeleton to view skins.";
  $("#workspaceTree").replaceChildren();
  $("#workspaceTree").classList.add("empty-state");
  $("#workspaceTree").textContent = "Import a Spine folder from File > Import Data (Ctrl+I).";
  $("#workspaceTimeline").replaceChildren();
  $("#workspaceTimeline").classList.add("empty-state");
  $("#workspaceTimeline").textContent = "Select an animation to view keyframes.";
  $("#timelineAnimSummaryRow")?.classList.add("hidden");
  $("#timelineAnimSummaryLabel") && ($("#timelineAnimSummaryLabel").textContent = "");
  $("#timelineAnimSummaryTrack")?.replaceChildren();
  $("#timelineRuler").replaceChildren();
  timelineCurrentTime = 0;
  updateTimelineReadout();
  $("#workspaceStatus").textContent = "Go to File > Import Data (Ctrl+I) and select a Spine folder to open the workspace.";
  $("#workspaceSelection").textContent = "No selection";
  selectedBoneName = "";
  selectedSlotName = "";
  selectedConstraintId = "";
  selectedMeshId = "";
  elements.previewAnimation.replaceChildren();
  elements.workspaceAnimation.replaceChildren();
  if (typeof resetAnimationRecycledPicker === "function") resetAnimationRecycledPicker();
  $("#constraintProperty").replaceChildren();
  $("#timelineSelect").replaceChildren();
  $("#keyframeProperty").replaceChildren();
  $("#constraintProperty").disabled = true;
  $("#constraintValue").disabled = true;
  $("#meshComponent").disabled = true;
  $("#meshValue").disabled = true;
  $("#timelineSelect").disabled = true;
  $("#keyframeIndex").disabled = true;
  $("#keyframeProperty").disabled = true;
  $("#keyframeValue").disabled = true;
  elements.previewAnimation.disabled = true;
  elements.workspaceAnimation.disabled = true;
  $("#applySlotEdit").disabled = true;
  $("#applyConstraintEdit").disabled = true;
  $("#applyMeshEdit").disabled = true;
  $("#applyKeyframeEdit").disabled = true;
  elements.previewToggle.disabled = true;
  elements.workspacePlay.disabled = true;
  $("#undoBtn").disabled = true;
  $("#redoBtn").disabled = true;
  $("#topSkinsBadge").textContent = "0";
  updateAutoKeyUi();
  updateEditorTools();
  drawEmptyPreview();
}

function buildSkinTree(skins) {
  const root = { name: "", folders: new Map(), skins: [] };
  for (const skin of skins) {
    const parts = skin.name.split("/").filter(p => p.trim().length > 0);
    if (parts.length <= 1) {
      root.skins.push({ skin, displayName: skin.name });
    } else {
      let current = root;
      for (let i = 0; i < parts.length - 1; i++) {
        const folderName = parts[i];
        if (!current.folders.has(folderName)) {
          current.folders.set(folderName, { name: folderName, folders: new Map(), skins: [] });
        }
        current = current.folders.get(folderName);
      }
      current.skins.push({ skin, displayName: parts[parts.length - 1] });
    }
  }
  return root;
}

function countSkinsInTreeNode(node) {
  let count = node.skins.length;
  for (const child of node.folders.values()) {
    count += countSkinsInTreeNode(child);
  }
  return count;
}

async function applyActiveSkins(skipSeek = false) {
  if (!currentSummary) return;
  const skinNames = Array.from(activeSkinNames);
  const keepPlaying = previewing;
  try {
    const frame = await invoke("set_active_skins", {
      input: requireInput(),
      atlas: selectedAtlas(),
      skinNames,
      reapplyAnimation: keepPlaying,
    });
    if (frame && frame.batches) {
      if (frame.bones) syncSummaryBones(frame.bones);
      lastBatches = frame.batches;
      renderWorkspaceTree(currentSummary);
      if (!skipSeek) {
        if (keepPlaying) {
          drawFrame(lastBatches);
        } else if (poseMode === "animate" && elements.workspaceAnimation?.value) {
          await seekTimeline(timelineCurrentTime);
        } else {
          drawFrame(lastBatches);
        }
      }
    }
  } catch (error) {
    setMessage(`Failed to apply skins: ${error}`, true);
  }
}

function renderSkinTreeNode(node, container, depth = 0) {
  const sortedFolders = Array.from(node.folders.entries()).sort((a, b) => a[0].localeCompare(b[0]));
  for (const [folderName, folderNode] of sortedFolders) {
    const folderEl = document.createElement("div");
    folderEl.className = "skin-folder";

    const headerEl = document.createElement("div");
    headerEl.className = "skin-folder-header";
    headerEl.style.paddingLeft = `${depth * 12 + 6}px`;

    const chevronEl = document.createElement("span");
    chevronEl.className = "skin-folder-chevron";
    chevronEl.textContent = "▼";

    const iconEl = document.createElement("span");
    iconEl.className = "skin-folder-icon";
    iconEl.textContent = "📂";

    const nameEl = document.createElement("span");
    nameEl.className = "skin-folder-name";
    nameEl.textContent = folderName;

    const countEl = document.createElement("span");
    countEl.className = "skin-folder-count";
    countEl.textContent = String(countSkinsInTreeNode(folderNode));

    headerEl.append(chevronEl, iconEl, nameEl, countEl);

    const childrenEl = document.createElement("div");
    childrenEl.className = "skin-folder-children";

    headerEl.addEventListener("click", () => {
      const isCollapsed = childrenEl.classList.toggle("collapsed");
      chevronEl.textContent = isCollapsed ? "▶" : "▼";
      iconEl.textContent = isCollapsed ? "📁" : "📂";
    });

    folderEl.append(headerEl, childrenEl);
    container.append(folderEl);

    renderSkinTreeNode(folderNode, childrenEl, depth + 1);
  }

  for (const { skin, displayName } of node.skins) {
    const item = document.createElement("div");
    item.className = "skin-tab-item";
    item.style.paddingLeft = `${depth * 12 + 8}px`;
    item.classList.toggle("active-applied", activeSkinNames.has(skin.name));

    const checkbox = document.createElement("input");
    checkbox.type = "checkbox";
    checkbox.className = "skin-checkbox";
    checkbox.checked = activeSkinNames.has(skin.name);
    checkbox.title = "Toggle skin visibility";

    const syncCheck = async () => {
      if (checkbox.checked) {
        activeSkinNames.add(skin.name);
      } else {
        activeSkinNames.delete(skin.name);
      }
      item.classList.toggle("active-applied", checkbox.checked);
      await applyActiveSkins();
    };

    checkbox.addEventListener("click", e => e.stopPropagation());
    checkbox.addEventListener("change", syncCheck);

    const nameSpan = document.createElement("span");
    nameSpan.className = "skin-name";
    nameSpan.textContent = displayName;
    nameSpan.title = skin.name;

    const countSmall = document.createElement("small");
    countSmall.textContent = skin.attachments_available
      ? `${skin.attachment_count}`
      : "";

    item.append(checkbox, nameSpan, countSmall);

    item.addEventListener("click", async () => {
      checkbox.checked = !checkbox.checked;
      await syncCheck();
    });

    container.append(item);
  }
}

function renderSkinBrowser(summary) {
  const skins = summary?.skins ?? [];
  const list = $("#skinTabList");
  $("#skinTabCount").textContent = String(skins.length);
  list.replaceChildren();
  list.classList.toggle("empty-state", skins.length === 0);
  if (!skins.length) {
    list.textContent = "No skins found in skeleton.";
    activeSkinNames.clear();
    return;
  }
  if (activeSkinNames.size === 0) {
    if (skins.some(s => s.name === "default")) {
      activeSkinNames.add("default");
    } else {
      activeSkinNames.add(skins[0].name);
    }
  }

  const tree = buildSkinTree(skins);
  renderSkinTreeNode(tree, list, 0);
}

function updateSelect(select, entries, getValue, getLabel, selectedValue) {
  select.replaceChildren();
  for (const entry of entries) {
    const option = document.createElement("option");
    option.value = getValue(entry);
    option.textContent = getLabel(entry);
    select.append(option);
  }
  if (selectedValue && entries.some(entry => getValue(entry) === selectedValue)) {
    select.value = selectedValue;
  }
  select.disabled = entries.length === 0;
}

function syncSelectedKey(entries, getValue, currentValue) {
  return entries.some(entry => getValue(entry) === currentValue)
    ? currentValue
    : (entries[0] ? getValue(entries[0]) : "");
}

function selectedConstraint() {
  return currentSummary?.constraints.find(item => item.id === selectedConstraintId) ?? null;
}

function updateConstraintEditor() {
  const constraint = selectedConstraint();
  const fields = constraint?.fields ?? [];
  updateSelect(
    $("#constraintProperty"),
    fields,
    field => field.name,
    field => field.name,
    $("#constraintProperty").value,
  );
  const field = fields.find(item => item.name === $("#constraintProperty").value);
  const editable = Boolean(currentSummary?.editable && constraint && field);
  $("#constraintProperty").disabled = !editable;
  $("#constraintValue").disabled = !editable;
  $("#applyConstraintEdit").disabled = !editable;
  $("#constraintValue").value = field
    ? typeof field.value === "string" ? field.value : JSON.stringify(field.value)
    : "";
}

function selectedMesh() {
  return currentSummary?.meshes.find(mesh => mesh.id === selectedMeshId) ?? null;
}

function updateMeshEditor() {
  const attTarget = typeof editorSelection === "object" && editorSelection?.type === "attachment"
    ? selectedAttachmentTarget()
    : null;
  const mesh = attTarget?.meshInfo ?? selectedMesh();
  const allowedBySelection = Boolean(attTarget);
  const editable = Boolean(currentSummary?.editable && allowedBySelection && mesh?.editable);
  $("#meshComponent").disabled = !editable;
  $("#meshValue").disabled = !editable;
  $("#applyMeshEdit").disabled = !editable;
  $("#meshComponent").max = mesh ? Math.max(mesh.vertex_count * 2 - 1, 0) : 0;
  if (!allowedBySelection) {
    $("#meshHint").textContent = "Mesh operations (create/delete/edit) apply only to the selected attachment.";
  } else if (!mesh) {
    $("#meshHint").textContent = "This attachment is not a mesh yet. Click 'Auto Mesh' above to generate a mesh.";
  } else if (!mesh.editable) {
    $("#meshHint").textContent = "Weighted meshes are read-only; only unweighted meshes allow editing X/Y components.";
  } else {
    $("#meshHint").textContent = "Edit a scalar component in the vertices array (interleaved X/Y).";
  }
}

function selectedTimeline() {
  return currentSummary?.timelines.find(timeline => timeline.id === $("#timelineSelect").value) ?? null;
}

function defaultPropertiesForTimeline(timeline) {
  const path = timeline?.path ?? [];
  const p0 = path[0];
  const prop = path.at(-1) ?? "";
  if (p0 === "bones") {
    if (prop === "rotate") {
      return [String(currentSummary?.spine_version ?? "").startsWith("4.") ? "value" : "angle"];
    }
    if (["translatex", "translatey", "scalex", "scaley", "shearx", "sheary"].includes(prop)) {
      return ["value"];
    }
    if (["translate", "scale", "shear"].includes(prop)) return ["x", "y"];
  }
  if (p0 === "ik") return ["mix", "softness", "bendPositive"];
  if (p0 === "transform") return ["mixRotate", "mixX", "mixY", "mixScaleX", "mixScaleY", "mixShearY"];
  return ["time"];
}

function updateKeyframeEditor() {
  const timeline = selectedTimeline();
  const frameIndex = Number($("#keyframeIndex").value) || 0;
  const frame = timeline?.frames[frameIndex];
  const rawKeys = frame && typeof frame === "object" ? Object.keys(frame) : [];
  const properties = rawKeys.length ? rawKeys : (frame ? defaultPropertiesForTimeline(timeline) : []);
  const previousProperty = $("#keyframeProperty").value;
  updateSelect(
    $("#keyframeProperty"),
    properties,
    property => property,
    property => property,
    previousProperty,
  );
  const property = $("#keyframeProperty").value;
  const value = frame?.[property];
  const editable = Boolean(currentSummary?.editable && timeline && property);
  $("#keyframeIndex").disabled = !timeline;
  $("#keyframeIndex").max = timeline ? timeline.keyframe_count - 1 : 0;
  $("#keyframeProperty").disabled = !editable;
  $("#keyframeValue").disabled = !editable;
  $("#applyKeyframeEdit").disabled = !editable;
  $("#keyframeValue").value = value === undefined
    ? ""
    : typeof value === "string" ? value : JSON.stringify(value);
  const kfView = $("#inspectorKeyframeView");
  if (kfView) {
    const showKf = Boolean(poseMode === "animate" && currentSummary && selectedKeyframes.length > 0);
    kfView.classList.toggle("hidden", !showKf);
  }
}

let attEditMeshExpanded = false;

function findAttachmentDetail(skin, slot, name) {
  const details = currentSummary?.attachment_details ?? [];
  if (skin) {
    const exact = details.find(d => d.skin === skin && d.slot === slot && d.name === name);
    if (exact) return exact;
  }
  return details.find(d => d.slot === slot && d.name === name) ?? null;
}

function attachmentMatchesBatch(batch, slotName, attName, skinName = null, detail = null) {
  if (!batch || batch.slot_name !== slotName) return false;
  if (batch.attachment_name === attName) return true;
  const resolved = detail ?? findAttachmentDetail(skinName, slotName, attName);
  return Boolean(resolved?.actual_name && batch.attachment_name === resolved.actual_name);
}

function parseRgbaHexToInputs(hex, fallbackHex = "ffffffff") {
  const clean = String(hex || fallbackHex).replace(/^#/, "").trim();
  const padded = clean.length === 6 ? `${clean}ff` : (clean.length === 8 ? clean : fallbackHex);
  const rgb = `#${padded.slice(0, 6).toLowerCase()}`;
  const alphaByte = parseInt(padded.slice(6, 8), 16);
  const alpha = Number.isFinite(alphaByte) ? Math.round((alphaByte / 255) * 100) / 100 : 1;
  return { rgb, alpha };
}

function inputsToRgbaHex(rgb, alpha) {
  const cleanRgb = String(rgb || "#ffffff").replace(/^#/, "").slice(0, 6).padEnd(6, "f").toLowerCase();
  const a = Math.max(0, Math.min(1, Number.isFinite(alpha) ? alpha : 1));
  const aHex = Math.round(a * 255).toString(16).padStart(2, "0");
  return `${cleanRgb}${aHex}`;
}

function transformModeToChecks(mode) {
  switch (mode || "normal") {
    case "onlyTranslation":
      return { rotation: false, scale: false, reflection: false };
    case "noRotationOrReflection":
      return { rotation: false, scale: true, reflection: false };
    case "noScale":
      return { rotation: true, scale: false, reflection: true };
    case "noScaleOrReflection":
      return { rotation: true, scale: false, reflection: false };
    default:
      return { rotation: true, scale: true, reflection: true };
  }
}

function checksToTransformMode(rot, scale, reflect) {
  if (!rot && !scale) return "onlyTranslation";
  if (!rot) return "noRotationOrReflection";
  if (!scale && reflect) return "noScale";
  if (!scale && !reflect) return "noScaleOrReflection";
  return "normal";
}

function syncWorkspaceOptionDots() {
  for (const dot of document.querySelectorAll(".opt-dot")) {
    const group = dot.dataset.optGroup;
    const key = dot.dataset.optKey;
    const val = Boolean(workspaceOptions[group]?.[key]);
    dot.classList.toggle("active", val);
    dot.setAttribute("aria-pressed", String(val));
  }
  if ($("#inspAttOptSelect")) $("#inspAttOptSelect").checked = workspaceOptions.images.selectable;
  if ($("#inspAttOptName")) $("#inspAttOptName").checked = workspaceOptions.images.showName;
  if ($("#inspBoneOptSelect")) $("#inspBoneOptSelect").checked = workspaceOptions.bones.selectable;
  if ($("#inspBoneOptName")) $("#inspBoneOptName").checked = workspaceOptions.bones.showName;
}

function uniqueAnimationName() {
  const existing = new Set((currentSummary?.animations ?? []).map(a => a.name));
  if (!existing.has("animation")) return "animation";
  let idx = 2;
  while (existing.has(`animation${idx}`)) idx += 1;
  return `animation${idx}`;
}

function openBoneCreateModal(geometry) {
  pendingBoneCreate = geometry;
  const modal = $("#boneCreateModal");
  const label = $("#boneCreateLabel");
  const input = $("#boneCreateNameInput");
  if (!modal || !input) return;
  if (label) label.textContent = "Enter a new name for the bone:";
  input.value = uniqueBoneName();
  namePromptHandler = async name => {
    const summary = await invoke("edit_bone_structure", {
      input: requireInput(),
      atlas: selectedAtlas(),
      operation: "create",
      name,
      parent: geometry.parentName,
      x: geometry.x,
      y: geometry.y,
      rotation: geometry.rotation,
      length: geometry.length,
    });
    pendingBoneCreate = null;
    namePromptHandler = null;
    modal.classList.add("hidden");
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    selectBone(summary.bones.find(b => b.name === name));
    setMessage(`Created bone "${name}".`);
  };
  modal.classList.remove("hidden");
  requestAnimationFrame(() => {
    input.focus();
    input.select();
  });
}

function openAnimationCreateModal() {
  if (!currentSummary?.editable) return;
  pendingBoneCreate = null;
  const modal = $("#boneCreateModal");
  const label = $("#boneCreateLabel");
  const input = $("#boneCreateNameInput");
  if (!modal || !input) return;
  if (label) label.textContent = "Enter a new name for the animation:";
  input.value = uniqueAnimationName();
  namePromptHandler = async name => {
    const summary = await invoke("create_animation", {
      input: requireInput(),
      atlas: selectedAtlas(),
      name,
    });
    namePromptHandler = null;
    modal.classList.add("hidden");
    renderSummary(summary);
    elements.workspaceAnimation.value = name;
    lastSelectedAnimation = name;
    if (typeof syncAnimationTriggerLabel === "function") syncAnimationTriggerLabel();
    refreshAnimationTimelines(!previewing);
    setMessage(`Created animation "${name}".`);
  };
  modal.classList.remove("hidden");
  requestAnimationFrame(() => {
    input.focus();
    input.select();
  });
}

function cancelBoneCreate() {
  pendingBoneCreate = null;
  namePromptHandler = null;
  $("#boneCreateModal")?.classList.add("hidden");
  drawFrame(lastBatches);
}

async function confirmBoneCreate() {
  const input = $("#boneCreateNameInput");
  if (!input || !namePromptHandler) return;
  const name = input.value.trim();
  if (!name) {
    setMessage("Name cannot be empty.", true);
    input.focus();
    return;
  }
  try {
    await namePromptHandler(name);
  } catch (error) {
    setMessage(String(error), true);
    input.focus();
    input.select();
  }
}

function openInspectorModal({ title, fields, onConfirm }) {
  const modal = $("#inspectorActionModal");
  const label = $("#inspectorModalLabel");
  const host = $("#inspectorModalFields");
  if (!modal || !label || !host) return;
  label.textContent = title;
  host.replaceChildren();
  for (const field of fields) {
    if (field.label) {
      const lbl = document.createElement("label");
      lbl.textContent = field.label;
      if (field.id) lbl.setAttribute("for", field.id);
      host.append(lbl);
    }
    let ctrl;
    if (field.type === "select") {
      ctrl = document.createElement("select");
      for (const opt of field.options ?? []) {
        const o = document.createElement("option");
        o.value = opt.value;
        o.textContent = opt.label;
        ctrl.append(o);
      }
      if (field.value !== undefined) ctrl.value = field.value;
    } else {
      ctrl = document.createElement("input");
      ctrl.type = field.type || "text";
      if (field.placeholder) ctrl.placeholder = field.placeholder;
      if (field.value !== undefined) ctrl.value = field.value;
    }
    if (field.id) ctrl.id = field.id;
    host.append(ctrl);
  }
  inspectorModalHandler = onConfirm;
  modal.classList.remove("hidden");
  const firstCtrl = host.querySelector("input, select");
  requestAnimationFrame(() => {
    firstCtrl?.focus();
    if (firstCtrl?.select) firstCtrl.select();
  });
}

let inspectorModalCancelCallback = null;

function closeInspectorModal() {
  if (typeof inspectorModalCancelCallback === "function") {
    const cancelCb = inspectorModalCancelCallback;
    inspectorModalCancelCallback = null;
    cancelCb();
  }
  inspectorModalHandler = null;
  $("#inspectorActionModal")?.classList.add("hidden");
  $("#inspectorModalFields")?.replaceChildren();
}

function confirmDeleteIfNeeded(promptText) {
  if (!appSettings.deleteConfirmation) return Promise.resolve(true);
  return new Promise(resolve => {
    let settled = false;
    const finish = val => {
      if (settled) return;
      settled = true;
      inspectorModalCancelCallback = null;
      resolve(val);
    };
    inspectorModalCancelCallback = () => finish(false);
    openInspectorModal({
      title: promptText,
      fields: [],
      onConfirm: () => {
        finish(true);
        closeInspectorModal();
      },
    });
    requestAnimationFrame(() => {
      $("#inspectorModalOkBtn")?.focus();
    });
  });
}

function updateInspectorPanel() {
  const drawer = $("#inspectorDrawer");
  const emptyEl = $("#inspectorEmptyState");
  const attView = $("#inspectorAttachmentView");
  const boneView = $("#inspectorBoneView");
  const slotView = $("#inspectorSlotView");
  const conView = $("#inspectorConstraintView");
  const kfView = $("#inspectorKeyframeView");
  const summaryTitle = $("#inspectorSummaryTitle");

  emptyEl?.classList.add("hidden");
  attView?.classList.add("hidden");
  boneView?.classList.add("hidden");
  slotView?.classList.add("hidden");
  conView?.classList.add("hidden");
  $("#inspBoneNewMenu")?.classList.add("hidden");
  $("#inspBoneNewBtn")?.classList.remove("open");
  $("#inspBoneNewBtn")?.setAttribute("aria-expanded", "false");

  const showInspector = Boolean(
    currentSummary && (editorSelection?.type === "attachment" || editorSelection?.type === "bone"),
  );
  drawer?.classList.toggle("hidden", !showInspector);
  const showKf = Boolean(showInspector && poseMode === "animate" && selectedKeyframes.length > 0);
  kfView?.classList.toggle("hidden", !showKf);

  if (!showInspector) {
    if (summaryTitle) summaryTitle.textContent = "Properties";
    return;
  }

  const canEdit = Boolean(currentSummary.editable && !previewing);

  if (editorSelection.type === "attachment") {
    const att = selectedAttachmentTarget();
    if (!att) {
      emptyEl?.classList.remove("hidden");
      return;
    }
    attView?.classList.remove("hidden");
    const kindName = att.kind === "mesh" ? "Mesh" : (att.kind === "linkedmesh" ? "LinkedMesh" : "Region");
    if (summaryTitle) summaryTitle.textContent = `${kindName}: ${att.name}`;
    $("#inspAttHeaderTitle").textContent = `${kindName}: ${att.name}`;
    const detail = findAttachmentDetail(att.skin, att.slot, att.name);

    const pathInput = $("#inspAttPath");
    pathInput.value = detail?.path ?? "";
    pathInput.placeholder = `<${detail?.actual_name || att.name}>`;
    pathInput.disabled = !canEdit;

    $("#inspAttOptSelect").checked = workspaceOptions.images.selectable;
    $("#inspAttOptName").checked = workspaceOptions.images.showName;
    $("#inspAttOptExport").checked = detail?.export ?? true;
    $("#inspAttOptExport").disabled = !canEdit;

    const isMeshKind = att.kind === "mesh" || att.kind === "linkedmesh";
    const isWeightedMesh = Boolean(detail?.weighted);
    $("#inspAttOptMesh").checked = isMeshKind;
    $("#inspAttOptMesh").disabled = !canEdit || att.kind === "linkedmesh" || isWeightedMesh;

    const { rgb, alpha } = parseRgbaHexToInputs(detail?.color, "ffffffff");
    $("#inspAttColor").value = rgb;
    $("#inspAttColor").disabled = !canEdit;
    $("#inspAttAlpha").value = String(alpha);
    $("#inspAttAlpha").disabled = !canEdit;

    $("#inspAttDupBtn").disabled = !canEdit;
    $("#inspAttRenameBtn").disabled = !canEdit;
    $("#inspAttDeleteBtn").disabled = !canEdit;
    $("#inspAttResetBtn").disabled = !canEdit || att.kind === "linkedmesh" || isWeightedMesh;
    $("#inspAttResetBtn").title = isWeightedMesh
      ? "Weighted meshes have bone weights and do not support direct Reset."
      : (att.kind === "linkedmesh" ? "LinkedMesh shares its parent mesh." : "Reset attachment");
    $("#inspAttSetParentBtn").disabled = !canEdit;

    const canOpenEditMesh = Boolean(canEdit && att.kind !== "linkedmesh" && att.meshInfo?.editable !== false);
    const editMeshBtn = $("#inspAttEditMeshBtn");
    editMeshBtn.disabled = !canOpenEditMesh;
    const isExpanded = canOpenEditMesh && (attEditMeshExpanded || activeTool === "mesh");
    editMeshBtn.classList.toggle("active", isExpanded);
    $("#inspAttEditMeshSection")?.classList.toggle("hidden", !isExpanded);

    const vertBtn = $("#inspMeshVertToolBtn");
    const canVertTool = Boolean(canEdit && att.kind === "mesh" && att.meshInfo?.editable);
    if (vertBtn) {
      vertBtn.disabled = !canVertTool;
      vertBtn.classList.toggle("active", activeTool === "mesh");
      vertBtn.textContent = activeTool === "mesh" ? "Moving Vertices" : "Move Vertices";
    }
    $("#autoMeshBtn").disabled = !canOpenEditMesh;
    $("#deleteMeshBtn").disabled = !Boolean(canEdit && isMeshKind);
    updateMeshEditor();
    return;
  }

  if (editorSelection.type === "bone") {
    const bone = currentBone();
    if (!bone) {
      emptyEl?.classList.remove("hidden");
      return;
    }
    boneView?.classList.remove("hidden");
    if (summaryTitle) summaryTitle.textContent = `Bone: ${bone.name}`;
    $("#inspBoneHeaderTitle").textContent = `Bone: ${bone.name}`;

    const mode = currentSummary.bone_transforms?.[bone.name] ?? "normal";
    const checks = transformModeToChecks(mode);
    $("#inspBoneInhRot").checked = checks.rotation;
    $("#inspBoneInhScale").checked = checks.scale;
    $("#inspBoneInhReflect").checked = checks.reflection;
    $("#inspBoneInhRot").disabled = !canEdit;
    $("#inspBoneInhScale").disabled = !canEdit;
    $("#inspBoneInhReflect").disabled = !canEdit;

    const lenInput = $("#inspBoneLength");
    if (document.activeElement !== lenInput) {
      lenInput.value = Number(bone.length ?? 0).toFixed(2);
    }
    lenInput.disabled = !canEdit;

    $("#inspBoneShapeIco").textContent = bone.ik ? "⋀" : ((bone.length ?? 0) > 0.001 ? "╱" : "⌖");
    $("#inspBoneOptName").checked = workspaceOptions.bones.showName;
    $("#inspBoneOptSelect").checked = workspaceOptions.bones.selectable;

    const { rgb, alpha } = parseRgbaHexToInputs(bone.color, "9b9b9bff");
    $("#inspBoneColor").value = rgb;
    $("#inspBoneColor").disabled = !canEdit;
    $("#inspBoneAlpha").value = String(alpha);
    $("#inspBoneAlpha").disabled = !canEdit;

    $("#inspBoneSetParentBtn").disabled = !canEdit;
    $("#inspBoneRenameBtn").disabled = !canEdit;
    $("#inspBoneDeleteBtn").disabled = !canEdit || selectedBoneNames.size !== 1;
    $("#inspBoneNewBtn").disabled = !canEdit || selectedBoneNames.size !== 1;
    return;
  }

  if (editorSelection.type === "slot") {
    const slot = currentSummary.slots.find(s => s.name === editorSelection.key) ?? null;
    if (!slot) {
      emptyEl?.classList.remove("hidden");
      return;
    }
    slotView?.classList.remove("hidden");
    if (summaryTitle) summaryTitle.textContent = `Slot: ${slot.name}`;
    $("#inspSlotHeaderTitle").textContent = `Slot: ${slot.name}`;
    updateSelect($("#inspSlotBone"), currentSummary.bones, b => b.name, b => b.name, slot.bone_name);
    $("#inspSlotBone").disabled = !canEdit;
    $("#slotColor").disabled = !canEdit;
    $("#slotAlpha").disabled = !canEdit;
    $("#slotAttachment").disabled = !canEdit;
    updateSlotEditor();
    return;
  }

  if (editorSelection.type === "constraint") {
    const constraint = currentSummary.constraints.find(c => c.id === editorSelection.key) ?? null;
    if (!constraint) {
      emptyEl?.classList.remove("hidden");
      return;
    }
    conView?.classList.remove("hidden");
    if (summaryTitle) summaryTitle.textContent = `${constraint.kind}: ${constraint.name}`;
    $("#inspConstraintHeaderTitle").textContent = `${constraint.kind}: ${constraint.name}`;
    $("#inspConstraintDeleteBtn").disabled = !canEdit;
    updateConstraintEditor();
    return;
  }

  if (!showKf) emptyEl?.classList.remove("hidden");
}

const TIMELINE_PAD_LEFT = 12;
const TIMELINE_PAD_RIGHT = 96;
const TIMELINE_MIN_PX_PER_FRAME = 3;
const TIMELINE_MAX_PX_PER_FRAME = 46;
let timelinePxPerFrame = 16;
let timelineDisplayHorizonFrames = 90;
let lastTimelineRulerWindow = null;
let timelineScrollRaf = 0;

function timelineFrameToPx(frame) {
  return TIMELINE_PAD_LEFT + Math.max(0, frame) * timelinePxPerFrame;
}

function timelineFrameLeftCss(frame) {
  return `${timelineFrameToPx(frame)}px`;
}

function timelineClientXToFrame(el, clientX) {
  const rect = el.getBoundingClientRect();
  return Math.max(0, Math.round((clientX - rect.left - TIMELINE_PAD_LEFT) / timelinePxPerFrame));
}

function lastKeyframeInfo(animation, allTimelines = currentSummary?.timelines?.filter(item => item.animation === animation) ?? []) {
  let maxKeyTime = 0;
  let hasAnyKey = false;
  for (const timeline of allTimelines) {
    for (const frame of timeline.frames ?? []) {
      const t = Number(frame.time) || 0;
      if (!hasAnyKey || t > maxKeyTime) maxKeyTime = t;
      hasAnyKey = true;
    }
  }
  const animationInfo = currentSummary?.animations?.find(item => item.name === animation);
  const animDuration = Number(animationInfo?.duration) || 0;
  return {
    hasAnyKey,
    lastKeyTime: hasAnyKey ? maxKeyTime : 0,
    animDuration,
  };
}

function timelineZoomSteps(pxPerFrame = timelinePxPerFrame) {
  if (pxPerFrame >= 28) return { majorStep: 1, minorStep: 1 };
  if (pxPerFrame >= 13) return { majorStep: 5, minorStep: 1 };
  if (pxPerFrame >= 6.5) return { majorStep: 10, minorStep: 2 };
  if (pxPerFrame >= 3.8) return { majorStep: 15, minorStep: 5 };
  return { majorStep: 30, minorStep: 10 };
}

function timelineMetrics(animation = elements.workspaceAnimation?.value) {
  const allTimelines = getAnimationTimelines(animation);
  const fps = clampFps($("#previewFps")?.value);
  const { hasAnyKey, lastKeyTime, animDuration } = lastKeyframeInfo(animation, allTimelines);
  const duration = hasAnyKey ? lastKeyTime : Math.max(animDuration, 0);
  const totalFrames = hasAnyKey
    ? Math.max(0, Math.round(lastKeyTime * fps))
    : Math.max(0, Math.round(animDuration * fps));
  const layerEl = $(".layer-timeline");
  const trackViewportW = Math.max(360, (layerEl?.clientWidth || 720) - 205);
  const currentFrame = Math.max(0, Math.round(timelineCurrentTime * fps));
  const scrollRightFrames = layerEl
    ? Math.ceil((layerEl.scrollLeft + trackViewportW) / timelinePxPerFrame) + 30
    : 0;
  const minVisibleFrames = Math.ceil(trackViewportW / timelinePxPerFrame) + 20;
  const displayFrames = Math.max(
    timelineDisplayHorizonFrames,
    totalFrames + 25,
    currentFrame + 20,
    minVisibleFrames,
    scrollRightFrames,
  );
  timelineDisplayHorizonFrames = Math.max(timelineDisplayHorizonFrames, displayFrames);
  const trackWidthPx = Math.max(
    trackViewportW,
    Math.ceil(TIMELINE_PAD_LEFT + displayFrames * timelinePxPerFrame + TIMELINE_PAD_RIGHT),
  );
  return {
    allTimelines,
    duration,
    hasAnyKey,
    lastKeyTime,
    animDuration,
    fps,
    totalFrames,
    displayFrames,
    trackWidthPx,
    spanDuration: totalFrames / fps,
  };
}

function visibleTimelineFrameRange(displayFrames) {
  const layerEl = $(".layer-timeline");
  if (!layerEl) {
    return { visStart: 0, visEnd: Math.min(displayFrames, 120) };
  }
  const trackViewportW = Math.max(360, (layerEl.clientWidth || 720) - 205);
  const visStart = Math.max(0, Math.floor((layerEl.scrollLeft - TIMELINE_PAD_LEFT) / timelinePxPerFrame) - 16);
  const visEnd = Math.min(displayFrames, Math.ceil((layerEl.scrollLeft + trackViewportW) / timelinePxPerFrame) + 24);
  return { visStart, visEnd: Math.max(visStart, visEnd) };
}

function renderVisibleRulerAndGuides(metrics = timelineMetrics(), force = false) {
  const layerEl = $(".layer-timeline");
  const ruler = $("#timelineRuler");
  if (!ruler) return;
  if (layerEl) {
    layerEl.style.setProperty("--timeline-track-width", `${metrics.trackWidthPx}px`);
  }
  const { visStart, visEnd } = visibleTimelineFrameRange(metrics.displayFrames);
  const { majorStep, minorStep } = timelineZoomSteps(timelinePxPerFrame);
  if (
    !force
    && lastTimelineRulerWindow
    && visStart >= lastTimelineRulerWindow.visStart
    && visEnd <= lastTimelineRulerWindow.visEnd
    && lastTimelineRulerWindow.pxPerFrame === timelinePxPerFrame
    && lastTimelineRulerWindow.totalFrames === metrics.totalFrames
    && lastTimelineRulerWindow.hasAnyKey === metrics.hasAnyKey
  ) {
    return;
  }
  const renderStart = Math.max(0, visStart - majorStep);
  const renderEnd = Math.min(metrics.displayFrames, visEnd + majorStep);
  lastTimelineRulerWindow = {
    visStart: Math.max(0, visStart - 4),
    visEnd: Math.min(metrics.displayFrames, visEnd + 4),
    renderStart,
    renderEnd,
    pxPerFrame: timelinePxPerFrame,
    totalFrames: metrics.totalFrames,
    hasAnyKey: metrics.hasAnyKey,
  };

  ruler.replaceChildren();
  const firstMinor = Math.floor(renderStart / minorStep) * minorStep;
  for (let f = firstMinor; f <= renderEnd; f += minorStep) {
    const x = timelineFrameToPx(f);
    if (f % majorStep === 0) {
      const tick = document.createElement("span");
      tick.className = "ruler-tick";
      tick.textContent = `${f}`;
      tick.style.left = `${x}px`;
      ruler.append(tick);
    } else {
      const minor = document.createElement("span");
      minor.className = "ruler-minor-tick";
      minor.style.left = `${x}px`;
      ruler.append(minor);
    }
  }
  if (metrics.hasAnyKey) {
    const endMarker = document.createElement("span");
    endMarker.className = "timeline-end-marker";
    endMarker.style.left = timelineFrameLeftCss(metrics.totalFrames);
    endMarker.title = `Last keyframe: Frame ${metrics.totalFrames}`;
    ruler.append(endMarker);
  }
  const keyedFrames = new Set();
  for (const tl of metrics.allTimelines ?? []) {
    for (const frame of tl.frames ?? []) {
      const t = typeof frame?.time === "number" ? frame.time : 0;
      const fNum = Math.max(0, Math.round(t * metrics.fps));
      if (fNum >= renderStart && fNum <= renderEnd) {
        keyedFrames.add(fNum);
      }
    }
  }
  for (const fNum of keyedFrames) {
    const diamond = document.createElement("span");
    diamond.className = "ruler-key-diamond";
    diamond.dataset.frame = String(fNum);
    diamond.style.left = timelineFrameLeftCss(fNum);
    ruler.append(diamond);
  }
  const rulerPlayhead = document.createElement("span");
  rulerPlayhead.className = "timeline-playhead";
  ruler.append(rulerPlayhead);

  const firstMajor = Math.floor(renderStart / majorStep) * majorStep;
  for (const guidesLayer of document.querySelectorAll(".timeline-guides-layer")) {
    guidesLayer.replaceChildren();
    for (let f = firstMajor; f <= renderEnd; f += majorStep) {
      const guide = document.createElement("span");
      guide.className = "timeline-grid-line";
      guide.style.left = timelineFrameLeftCss(f);
      guidesLayer.append(guide);
    }
    if (metrics.hasAnyKey) {
      const endMarker = document.createElement("span");
      endMarker.className = "timeline-end-marker";
      endMarker.style.left = timelineFrameLeftCss(metrics.totalFrames);
      guidesLayer.append(endMarker);
    }
  }
}

function ensurePlayheadVisibleInTimeline(metrics = timelineMetrics()) {
  const layerEl = $(".layer-timeline");
  if (!layerEl) return;
  const sidebarW = $(".layer-name-heading")?.getBoundingClientRect().width || 205;
  const viewW = Math.max(120, layerEl.clientWidth - sidebarW);
  const frameX = timelineFrameToPx(timelineCurrentTime * metrics.fps);
  if (frameX < layerEl.scrollLeft + 24) {
    layerEl.scrollLeft = Math.max(0, frameX - 48);
  } else if (frameX > layerEl.scrollLeft + viewW - 24) {
    layerEl.scrollLeft = Math.max(0, frameX - viewW + 64);
  }
}

function refreshAnimationTimelines(shouldSeek = false) {
  const animation = elements.workspaceAnimation.value || elements.previewAnimation.value;
  const previous = $("#timelineSelect").value;
  const allTimelines = currentSummary?.timelines.filter(item => item.animation === animation) ?? [];
  updateSelect(
    $("#timelineSelect"),
    allTimelines,
    item => item.id,
    item => `${item.label} (${item.keyframe_count})`,
    previous,
  );
  selectedMeshId = syncSelectedKey(currentSummary?.meshes ?? [], item => item.id, selectedMeshId);
  updateKeyframeEditor();
  updateKeyButtonsState();
  timelineCurrentTime = 0;
  timelineDisplayHorizonFrames = 90;
  lastTimelineRulerWindow = null;
  const layerEl = $(".layer-timeline");
  if (layerEl) layerEl.scrollLeft = 0;
  dirtyBoneProps.clear();
  treeState.pendingDrawOrder = null;
  renderWorkspaceTimeline(animation);
  if (currentSummary) renderWorkspaceTree(currentSummary);
  if (shouldSeek && animation) {
    seekTimeline(0);
  }
}

function keyframeUid(timeline, index) {
  return `${timeline.id}\u0000${index}`;
}

function isKeyframeSelected(timeline, index) {
  return selectedKeyframeIds.has(keyframeUid(timeline, index));
}

function syncSelectedKeyframesVisuals(syncInspector = true) {
  const timelineScope = $(".layer-timeline") ?? $("#workspaceTimeline");
  const timelineButtons = timelineScope?.querySelectorAll(".timeline-key") ?? [];
  for (const el of timelineButtons) {
    if (el._groupEntries) {
      const hitCount = el._groupEntries.filter(item => isKeyframeSelected(item.timeline, item.index)).length;
      el.classList.toggle("selected", hitCount > 0 && hitCount === el._groupEntries.length);
      el.classList.toggle("partial-selected", hitCount > 0 && hitCount < el._groupEntries.length);
    } else if (el._kfEntry) {
      el.classList.toggle("selected", isKeyframeSelected(el._kfEntry.timeline, el._kfEntry.index));
    }
  }

  if (syncInspector && selectedKeyframes.length > 0) {
    const primary = selectedKeyframes[selectedKeyframes.length - 1];
    $("#timelineSelect").value = primary.timeline.id;
    $("#keyframeIndex").value = String(primary.index);
    updateKeyframeEditor();
    $("#workspaceSelection").textContent = selectedKeyframes.length === 1
      ? primary.timeline.label
      : `${selectedKeyframes.length} keyframes selected`;
  } else if (syncInspector) {
    $("#workspaceSelection").textContent = editorSelection?.type === "bone"
      ? `${selectedBoneNames.size} bone${selectedBoneNames.size === 1 ? "" : "s"}: ${[...selectedBoneNames].join(", ")}`
      : "No selection";
  }
  updateKeyButtonsState();
  refreshGraphViewFn();
}

function setSelectedKeyframes(items, { seek = false, syncInspector = true } = {}) {
  const dedup = new Map();
  for (const item of items) {
    if (!item?.timeline) continue;
    dedup.set(keyframeUid(item.timeline, item.index), item);
  }
  selectedKeyframes = [...dedup.values()];
  selectedKeyframeIds = new Set(dedup.keys());
  syncSelectedKeyframesVisuals(syncInspector);
  if (seek && selectedKeyframes.length > 0) {
    const last = selectedKeyframes[selectedKeyframes.length - 1];
    seekTimeline(last.time);
  }
}

function toggleSelectedKeyframes(items, additive = true) {
  const map = new Map(selectedKeyframes.map(it => [keyframeUid(it.timeline, it.index), it]));
  const uids = items.map(it => keyframeUid(it.timeline, it.index));
  const allAlready = uids.length > 0 && uids.every(u => map.has(u));
  if (!additive) {
    map.clear();
  }
  if (allAlready) {
    for (const u of uids) map.delete(u);
  } else {
    for (const it of items) map.set(keyframeUid(it.timeline, it.index), it);
  }
  selectedKeyframes = [...map.values()];
  selectedKeyframeIds = new Set(map.keys());
  syncSelectedKeyframesVisuals(true);
}

function reconcileSelectedKeyframes(animation) {
  if (!selectedKeyframes.length) return;
  const activeTimelines = new Map(
    (currentSummary?.timelines ?? [])
      .filter(t => t.animation === animation)
      .map(t => [t.id, t]),
  );
  const next = [];
  for (const item of selectedKeyframes) {
    const tl = activeTimelines.get(item.timeline.id);
    if (!tl || item.index < 0 || item.index >= tl.keyframe_count) continue;
    const f = tl.frames[item.index];
    const t = typeof f?.time === "number" ? f.time : item.time;
    next.push({ timeline: tl, frame: f, index: item.index, time: t });
  }
  selectedKeyframes = next;
  selectedKeyframeIds = new Set(next.map(it => keyframeUid(it.timeline, it.index)));
}

async function createKeyframesAtFrameForTrack(targetFrame, trackMeta) {
  if (!currentSummary?.editable || previewing) return;
  const animation = elements.workspaceAnimation?.value;
  if (!animation || animation === "__new__") return;
  const { fps } = timelineMetrics(animation);
  const targetTime = targetFrame / fps;
  await seekTimeline(targetTime);

  const boneKeyProps = ["rotate", "translate", "scale", "shear", "translatex", "translatey", "scalex", "scaley", "shearx", "sheary"];
  let boneNames = [];
  let props = [];
  if (trackMeta?.timeline?.path?.[0] === "bones") {
    boneNames = selectedBoneNames.has(trackMeta.timeline.path[1]) && selectedBoneNames.size > 1
      ? [...selectedBoneNames]
      : [trackMeta.timeline.path[1]];
    const prop = trackMeta.timeline.path[2];
    if (boneKeyProps.includes(prop)) {
      props = [prop];
    }
  } else if (trackMeta?.isGroup && trackMeta.timelines?.[0]?.path?.[0] === "bones") {
    const groupBone = trackMeta.timelines[0].path[1];
    boneNames = selectedBoneNames.has(groupBone) && selectedBoneNames.size > 1
      ? [...selectedBoneNames]
      : [groupBone];
    const groupProps = [...new Set(trackMeta.timelines.map(t => t.path[2]).filter(p => boneKeyProps.includes(p)))];
    props = groupProps.length ? groupProps : ["rotate", "translate", "scale"];
  } else if (selectedBoneNames.size > 0) {
    boneNames = [...selectedBoneNames];
    props = ["rotate", "translate", "scale"];
  }
  if (!boneNames.length || !props.length) return;

  const entries = boneNames
    .map(name => currentSummary.bones.find(b => b.name === name))
    .filter(Boolean)
    .map(boneState => ({ boneState, props }));
  if (!entries.length) return;
  await saveMultipleBoneKeyframeProps(entries, { auto: false });
}

function renderAnimationSummaryRow(animation, metrics) {
  const row = $("#timelineAnimSummaryRow");
  const labelBtn = $("#timelineAnimSummaryLabel");
  const track = $("#timelineAnimSummaryTrack");
  if (!row || !labelBtn || !track) return;

  if (!animation || animation === "__new__") {
    row.classList.add("hidden");
    labelBtn.textContent = "";
    track.replaceChildren();
    return;
  }

  row.classList.remove("hidden");
  labelBtn.textContent = animation;
  track.replaceChildren();
  track.onpointerdown = scrubTimelineStart;

  const { allTimelines, duration, fps } = metrics;
  const guidesLayer = document.createElement("div");
  guidesLayer.className = "timeline-guides-layer";
  track.append(guidesLayer);

  const buckets = new Map();
  for (const timeline of allTimelines) {
    (timeline.frames ?? []).forEach((frame, index) => {
      const time = typeof frame?.time === "number"
        ? frame.time
        : (index === 0 || timeline.keyframe_count <= 1 ? 0 : duration * index / (timeline.keyframe_count - 1));
      const frameNum = Math.max(0, Math.round(time * fps));
      if (!buckets.has(frameNum)) {
        buckets.set(frameNum, {
          frameNum,
          time,
          entries: [],
        });
      }
      buckets.get(frameNum).entries.push({ timeline, frame, index, time });
    });
  }

  const allEntriesFlat = [];
  for (const bucket of [...buckets.values()].sort((a, b) => a.frameNum - b.frameNum)) {
    for (const e of bucket.entries) allEntriesFlat.push(e);
    const key = document.createElement("button");
    key.type = "button";
    key.className = "timeline-key timeline-anim-summary-key";
    key.dataset.summaryFrame = String(bucket.frameNum);
    key.style.left = timelineFrameLeftCss(bucket.frameNum);
    key._groupEntries = bucket.entries;
    key.title = `${animation} · Frame ${bucket.frameNum} (${bucket.time.toFixed(3)}s) · ${bucket.entries.length} key${bucket.entries.length === 1 ? "" : "s"} · Drag to move all keyframes at this frame`;
    key.setAttribute("aria-label", key.title);
    key.addEventListener("pointerdown", event => {
      event.stopPropagation();
      lastInteractionScope = "timeline";
      if (event.button !== 0) return;

      const ownItems = bucket.entries.map(g => ({
        timeline: g.timeline,
        frame: g.frame,
        index: g.index,
        time: g.time,
      }));

      if (event.ctrlKey || event.metaKey) {
        if (previewing) stopPreview();
        toggleSelectedKeyframes(ownItems, true);
        return;
      }

      if (currentSummary?.editable) {
        if (previewing) stopPreview();
        const partOfSelection = selectedKeyframes.length > 0
          && ownItems.every(it => isKeyframeSelected(it.timeline, it.index));
        const dragSource = partOfSelection ? selectedKeyframes : ownItems;
        const timelineScope = $(".layer-timeline") ?? $("#workspaceTimeline");
        const allKeyEls = [...(timelineScope?.querySelectorAll(".timeline-key") ?? [])];
        const dragUidSet = new Set(dragSource.map(it => keyframeUid(it.timeline, it.index)));
        const movingItems = dragSource.map(it => {
          const uid = keyframeUid(it.timeline, it.index);
          const matchedEls = [];
          for (const el of allKeyEls) {
            if (el._kfEntry && keyframeUid(el._kfEntry.timeline, el._kfEntry.index) === uid) {
              matchedEls.push(el);
            } else if (el._groupEntries && el._groupEntries.every(ge => dragUidSet.has(keyframeUid(ge.timeline, ge.index)))) {
              if (!matchedEls.includes(el)) matchedEls.push(el);
            }
          }
          if (!matchedEls.includes(key) && bucket.entries.some(ge => keyframeUid(ge.timeline, ge.index) === uid)) {
            matchedEls.push(key);
          }
          return {
            timeline: it.timeline,
            index: it.index,
            origTime: it.time,
            origFrame: Math.round(it.time * fps),
            els: matchedEls,
          };
        });
        const minOrigFrame = Math.min(...movingItems.map(m => m.origFrame));
        keyDragState = {
          track,
          keyEl: key,
          startClientX: event.clientX,
          moved: false,
          anchorOrigFrame: bucket.frameNum,
          minOrigFrame,
          deltaFrames: 0,
          movingItems,
          ownItems,
          wasPartOfSelection: partOfSelection,
        };
        key.setPointerCapture?.(event.pointerId);
      } else {
        setSelectedKeyframes(ownItems, { seek: true, syncInspector: true });
      }
    });
    track.append(key);
  }

  labelBtn.ondblclick = () => {
    if (allEntriesFlat.length) {
      setSelectedKeyframes(allEntriesFlat, { seek: false, syncInspector: true });
    }
  };

  const playhead = document.createElement("span");
  playhead.className = "timeline-playhead";
  track.append(playhead);
}

function renderWorkspaceTimeline(animation) {
  const container = $("#workspaceTimeline");
  container.replaceChildren();
  reconcileSelectedKeyframes(animation);
  const metrics = timelineMetrics(animation);
  renderAnimationSummaryRow(animation, metrics);
  const { allTimelines, duration, fps } = metrics;
  const hasSelectedBones = selectedBoneNames.size > 0;
  const activeConstraint = !hasSelectedBones && editorSelection?.type === "constraint"
    ? selectedConstraint()
    : null;
  const isDrawOrderSelected = !hasSelectedBones && editorSelection?.type === "drawOrder";
  const selectedSlotFilter = !hasSelectedBones && editorSelection?.type === "slot"
    ? editorSelection.key
    : (!hasSelectedBones && editorSelection?.type === "attachment" ? editorSelection.slot : null);
  let timelines = allTimelines;
  if (hasSelectedBones) {
    const relatedConstraints = new Map();
    for (const c of currentSummary?.constraints ?? []) {
      const linked = (c.bones ?? []).some(b => selectedBoneNames.has(b))
        || (c.target && selectedBoneNames.has(c.target));
      if (linked) {
        if (!relatedConstraints.has(c.kind)) relatedConstraints.set(c.kind, new Set());
        relatedConstraints.get(c.kind).add(c.name);
      }
    }
    timelines = allTimelines.filter(item => {
      const p0 = item.path[0];
      if (p0 === "bones") return selectedBoneNames.has(item.path[1]);
      return relatedConstraints.get(p0)?.has(item.path[1]) ?? false;
    });
  } else if (activeConstraint) {
    const cBones = new Set(activeConstraint.bones ?? []);
    if (activeConstraint.target) cBones.add(activeConstraint.target);
    timelines = allTimelines.filter(item => {
      const p0 = item.path[0];
      if (p0 === activeConstraint.kind && item.path[1] === activeConstraint.name) return true;
      return p0 === "bones" && cBones.has(item.path[1]);
    });
  } else if (isDrawOrderSelected) {
    timelines = allTimelines.filter(item => item.path[0] === "drawOrder" || item.path[0] === "draworder");
  } else if (selectedSlotFilter) {
    timelines = allTimelines.filter(item => {
      const p0 = item.path[0];
      if (p0 === "slots" && item.path[1] === selectedSlotFilter) return true;
      if ((p0 === "deform" || p0 === "attachments") && item.path[2] === selectedSlotFilter) return true;
      return false;
    });
  }
  container.classList.toggle("empty-state", timelines.length === 0);

  if (!timelines.length) {
    const emptyRow = document.createElement("div");
    emptyRow.className = "timeline-row";
    const emptySpacer = document.createElement("div");
    emptySpacer.className = "timeline-layer-label";
    emptySpacer.textContent = hasSelectedBones
      ? [...selectedBoneNames].join(", ")
      : isDrawOrderSelected
        ? "Draw Order"
        : selectedSlotFilter
          ? selectedSlotFilter
          : "Timeline";
    const emptyTrack = document.createElement("div");
    emptyTrack.className = "timeline-empty-track";
    const guidesLayer = document.createElement("div");
    guidesLayer.className = "timeline-guides-layer";
    const emptyMsg = document.createElement("span");
    emptyMsg.className = "timeline-empty-msg";
    emptyMsg.textContent = !currentSummary?.editable
      ? "Keyframe data could not be recovered from .skel by the current runtime."
      : hasSelectedBones
        ? "No keyframes for selected bone. Double-click track or use Auto Key / Key button at any frame."
        : isDrawOrderSelected
          ? "No Draw Order keyframes yet. Reorder slots in Draw Order and click its Key icon."
          : "Animation has no keyframes yet. Select a bone and set a key at frame 0 or any frame.";
    const playhead = document.createElement("span");
    playhead.className = "timeline-playhead";
    emptyTrack.append(guidesLayer, emptyMsg, playhead);
    emptyTrack.addEventListener("pointerdown", scrubTimelineStart);
    emptyTrack.addEventListener("dblclick", event => {
      if (!currentSummary?.editable || previewing) return;
      const frame = timelineClientXToFrame(emptyTrack, event.clientX);
      createKeyframesAtFrameForTrack(frame, null);
    });
    emptyRow.append(emptySpacer, emptyTrack);
    container.append(emptyRow);
    renderVisibleRulerAndGuides(metrics, true);
    syncSelectedKeyframesVisuals(false);
    updateTimelineReadout(animation);
    return;
  }
  const groups = new Map();
  for (const timeline of timelines) {
    const isTopLevel = timeline.path.length <= 1;
    const targetPath = isTopLevel ? timeline.path : timeline.path.slice(0, -1);
    const groupKey = targetPath.join("/");
    if (!groups.has(groupKey)) {
      const rawName = targetPath.at(-1) ?? timeline.label;
      groups.set(groupKey, {
        name: isTopLevel ? timelinePropertyName(rawName) : rawName,
        timelines: [],
      });
    }
    groups.get(groupKey).timelines.push(timeline);
  }
  for (const group of groups.values()) {
    const groupRow = document.createElement("div");
    groupRow.className = "timeline-row timeline-group-row";
    groupRow.classList.toggle(
      "selected",
      group.timelines.some(timeline => timeline.id === $("#timelineSelect").value),
    );
    const groupLabel = document.createElement("button");
    groupLabel.type = "button";
    groupLabel.className = "timeline-group-label";
    groupLabel.textContent = group.name;
    groupLabel.title = group.timelines[0].path.slice(0, -1).join(" / ");
    groupLabel.addEventListener("click", () => selectTimeline(group.timelines[0], 0));

    const summaryBuckets = new Map();
    for (const timeline of group.timelines) {
      timeline.frames.forEach((frame, index) => {
        const time = typeof frame.time === "number"
          ? frame.time
          : (index === 0 || timeline.keyframe_count <= 1 ? 0 : duration * index / (timeline.keyframe_count - 1));
        const bucketKey = String(Math.round(time * fps));
        if (!summaryBuckets.has(bucketKey)) {
          summaryBuckets.set(bucketKey, {
            timeline,
            frame,
            index,
            time,
            groupEntries: [],
          });
        }
        summaryBuckets.get(bucketKey).groupEntries.push({ timeline, frame, index, time });
      });
    }
    const groupTrack = createTimelineTrack(
      [...summaryBuckets.values()],
      metrics,
      true,
      { isGroup: true, timelines: group.timelines },
    );
    groupRow.append(groupLabel, groupTrack);
    container.append(groupRow);

    for (const timeline of group.timelines) {
      const property = timeline.path.at(-1) ?? "keys";
      const row = document.createElement("div");
      row.className = "timeline-row";
      row.classList.toggle("selected", timeline.id === $("#timelineSelect").value);
      const label = document.createElement("button");
      label.type = "button";
      label.className = `timeline-layer-label timeline-property-label property-${timelinePropertyClass(property)}`;
      const icon = document.createElement("span");
      icon.className = "layer-icon";
      icon.textContent = timelinePropertyIcon(property);
      const title = document.createElement("span");
      title.textContent = timelinePropertyName(property);
      label.append(icon, title);
      label.title = timeline.label;
      label.addEventListener("click", () => selectTimeline(timeline, 0));
      const track = createTimelineTrack(
        timeline.frames.map((frame, index) => {
          const time = typeof frame.time === "number"
            ? frame.time
            : (index === 0 || timeline.keyframe_count <= 1 ? 0 : duration * index / (timeline.keyframe_count - 1));
          return { timeline, frame, index, time };
        }),
        metrics,
        false,
        { isGroup: false, timeline },
      );
      row.append(label, track);
      container.append(row);
    }
  }
  renderVisibleRulerAndGuides(metrics, true);
  syncSelectedKeyframesVisuals(false);
  updateTimelineReadout(animation);
}

function timelinePropertyName(property) {
  const names = {
    rotate: "Rotate",
    translate: "Translate",
    translatex: "Translate X",
    translatey: "Translate Y",
    scale: "Scale",
    scalex: "Scale X",
    scaley: "Scale Y",
    shear: "Shear",
    shearx: "Shear X",
    sheary: "Shear Y",
    inherit: "Inherit",
    ik: "IK",
    transform: "Transform",
    path: "Path",
    physics: "Physics",
    color: "Color",
    rgb: "Color",
    rgba: "Color",
    attachment: "Attachment",
    deform: "Deform",
    drawOrder: "Draw Order",
    draworder: "Draw Order",
    events: "Events",
    sequence: "Sequence",
  };
  return names[property] ?? property.replace(/([A-Z])/g, " $1");
}

function timelinePropertyClass(property) {
  if (property === "rotate" || property === "rotatex") return "rotate";
  if (property.startsWith("translate")) return "translate";
  if (property.startsWith("scale")) return "scale";
  if (property === "drawOrder" || property === "draworder") return "draworder";
  return "other";
}

function timelinePropertyIcon(property) {
  if (property === "rotate" || property === "rotatex") return "↻";
  if (property.startsWith("translate")) return "✥";
  if (property.startsWith("scale")) return "▧";
  if (property === "drawOrder" || property === "draworder") return "▤";
  return "◆";
}

function keyframeNumericTuple(property, frame) {
  const f = frame || {};
  switch (property) {
    case "rotate":
      return [Number(f.angle ?? f.value ?? 0)];
    case "translate":
    case "shear":
      return [Number(f.x ?? 0), Number(f.y ?? 0)];
    case "scale":
      return [Number(f.x ?? 1), Number(f.y ?? 1)];
    case "translatex":
    case "translatey":
    case "shearx":
    case "sheary":
    case "rotatex":
      return [Number(f.value ?? 0)];
    case "scalex":
    case "scaley":
      return [Number(f.value ?? 1)];
    default:
      return null;
  }
}

function doesKeyframeIntervalChange(property, f0, f1) {
  const a = keyframeNumericTuple(property, f0);
  const b = keyframeNumericTuple(property, f1);
  if (!a || !b) return false;
  for (let i = 0; i < a.length; i += 1) {
    const v0 = Number.isFinite(a[i]) ? a[i] : 0;
    const v1 = Number.isFinite(b[i]) ? b[i] : 0;
    if (Math.abs(v0 - v1) > 1e-4) return true;
  }
  return false;
}

function timelineSegmentCurveKind(frame) {
  if (!frame || frame.curve === undefined || frame.curve === null) return "linear";
  if (frame.curve === "stepped") return "stepped";
  if (Array.isArray(frame.curve) && frame.curve.length >= 4) return "bezier";
  if (typeof frame.curve === "number" && Number.isFinite(frame.curve)) return "bezier";
  return "linear";
}

function appendTimelineConnector(track, x0, x1, curveKind, isGroup = false) {
  const spanPx = x1 - x0;
  if (!(spanPx > 3)) return;
  const h = 22;
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("class", `timeline-connector is-${curveKind}${isGroup ? " is-group" : ""}`);
  svg.setAttribute("viewBox", `0 0 ${spanPx.toFixed(2)} ${h}`);
  svg.setAttribute("preserveAspectRatio", "none");
  svg.setAttribute("aria-hidden", "true");
  svg.style.left = `${x0.toFixed(2)}px`;
  svg.style.width = `${spanPx.toFixed(2)}px`;

  const path = document.createElementNS("http://www.w3.org/2000/svg", "path");
  let d = "";
  if (curveKind === "bezier") {
    const edge = Math.min(2.5, spanPx * 0.16);
    const xL = edge;
    const xR = Math.max(xL + 1, spanPx - edge);
    const inner = xR - xL;
    const s = Math.min(7, inner * 0.36);
    const yMid = 11;
    const yLow = 14.5;
    const yHigh = 7.5;
    if (inner >= 8) {
      d = `M ${xL.toFixed(2)} ${yLow} C ${(xL + 0.25 * s).toFixed(2)} 11.3, ${(xL + 0.55 * s).toFixed(2)} ${yMid}, ${(xL + s).toFixed(2)} ${yMid} L ${(xR - s).toFixed(2)} ${yMid} C ${(xR - 0.55 * s).toFixed(2)} ${yMid}, ${(xR - 0.25 * s).toFixed(2)} 10.7, ${xR.toFixed(2)} ${yHigh}`;
    } else {
      d = `M ${xL.toFixed(2)} ${yLow} L ${xR.toFixed(2)} ${yHigh}`;
    }
  } else {
    d = `M 0 11 L ${spanPx.toFixed(2)} 11`;
  }
  path.setAttribute("d", d);
  svg.append(path);
  track.append(svg);
}

function createTimelineTrack(entries, metrics, groupTrack = false, trackMeta = null) {
  const { duration, fps } = metrics;
  const track = document.createElement("div");
  track.className = `timeline-track${groupTrack ? " timeline-group-track" : ""}`;
  track.addEventListener("pointerdown", timelineTrackPointerDown);
  track.addEventListener("dblclick", event => {
    if (event.target.closest(".timeline-key")) return;
    if (!currentSummary?.editable || previewing) return;
    const frame = timelineClientXToFrame(track, event.clientX);
    createKeyframesAtFrameForTrack(frame, trackMeta);
  });

  const guidesLayer = document.createElement("div");
  guidesLayer.className = "timeline-guides-layer";
  track.append(guidesLayer);

  if (entries.length >= 2) {
    const resolvedTime = e => (
      typeof e.time === "number"
        ? e.time
        : (typeof e.frame?.time === "number"
          ? e.frame.time
          : (e.index === 0 || e.timeline.keyframe_count <= 1 ? 0 : duration * e.index / (e.timeline.keyframe_count - 1)))
    );
    const sorted = entries
      .map(e => ({ entry: e, t: resolvedTime(e) }))
      .sort((a, b) => a.t - b.t);
    if (!groupTrack && trackMeta?.timeline?.path?.[0] === "bones") {
      const prop = trackMeta.timeline.path.at(-1) ?? "";
      for (let i = 0; i + 1 < sorted.length; i += 1) {
        const a = sorted[i];
        const b = sorted[i + 1];
        if (!doesKeyframeIntervalChange(prop, a.entry.frame, b.entry.frame)) continue;
        appendTimelineConnector(
          track,
          timelineFrameToPx(a.t * fps),
          timelineFrameToPx(b.t * fps),
          timelineSegmentCurveKind(a.entry.frame),
          false,
        );
      }
    } else if (groupTrack && trackMeta?.isGroup && Array.isArray(trackMeta.timelines)
        && trackMeta.timelines[0]?.path?.[0] === "bones") {
      for (let i = 0; i + 1 < sorted.length; i += 1) {
        const a = sorted[i];
        const b = sorted[i + 1];
        const tMid = (a.t + b.t) * 0.5;
        let hasChange = false;
        let groupCurve = null;
        for (const tl of trackMeta.timelines) {
          const prop = tl.path.at(-1) ?? "";
          const frames = tl.frames || [];
          for (let k = 0; k + 1 < frames.length; k += 1) {
            const ft0 = typeof frames[k]?.time === "number" ? frames[k].time : 0;
            const ft1 = typeof frames[k + 1]?.time === "number" ? frames[k + 1].time : duration;
            if (ft0 <= tMid + 1e-5 && ft1 >= tMid - 1e-5) {
              if (doesKeyframeIntervalChange(prop, frames[k], frames[k + 1])) {
                hasChange = true;
                const kind = timelineSegmentCurveKind(frames[k]);
                if (kind === "bezier") groupCurve = "bezier";
                else if (kind === "stepped" && groupCurve !== "bezier") groupCurve = "stepped";
                else if (groupCurve === null) groupCurve = "linear";
              }
              break;
            }
          }
        }
        if (hasChange) {
          appendTimelineConnector(
            track,
            timelineFrameToPx(a.t * fps),
            timelineFrameToPx(b.t * fps),
            groupCurve || "linear",
            true,
          );
        }
      }
    }
  }

  for (const entry of entries) {
    const { timeline, frame, index, groupEntries } = entry;
    const time = typeof entry.time === "number"
      ? entry.time
      : (typeof frame.time === "number"
        ? frame.time
        : (index === 0 || timeline.keyframe_count <= 1 ? 0 : duration * index / (timeline.keyframe_count - 1)));
    const key = document.createElement("button");
    key.type = "button";
    let curveMarkerClass = "";
    if (!groupTrack) {
      if (frame?.curve === "stepped") curveMarkerClass = " curve-stepped";
      else if (frame?.curve !== undefined && frame?.curve !== null) curveMarkerClass = " curve-bezier";
    } else if (groupEntries?.some(ge => ge.frame?.curve !== undefined && ge.frame?.curve !== null)) {
      const hasStepped = groupEntries.some(ge => ge.frame?.curve === "stepped");
      curveMarkerClass = hasStepped ? " curve-stepped" : " curve-bezier";
    }
    key.className = `timeline-key${groupTrack ? " timeline-group-key" : ` property-${timelinePropertyClass(timeline.path.at(-1) ?? "")}`}${curveMarkerClass}`;
    const frameNum = Math.round(time * fps);
    key.style.left = timelineFrameLeftCss(time * fps);

    if (groupTrack) {
      key._groupEntries = groupEntries;
      key.title = `${timeline.path.slice(0, -1).at(-1) ?? timeline.label} (${groupEntries.length} keys) · Frame ${frameNum} (${time.toFixed(3)}s) · Drag to move group, Ctrl+Click to add to selection`;
    } else {
      key._kfEntry = { timeline, frame, index, time };
      key.title = `${timeline.label} · Frame ${frameNum} (${time.toFixed(3)}s) · Drag to move, Ctrl+Click to multi-select, Delete to remove`;
    }
    key.setAttribute("aria-label", key.title);
    key.addEventListener("pointerdown", event => {
      event.stopPropagation();
      lastInteractionScope = "timeline";
      if (event.button !== 0) return;

      const ownItems = groupTrack
        ? groupEntries.map(g => ({ timeline: g.timeline, frame: g.frame, index: g.index, time: g.time }))
        : [{ timeline, frame, index, time }];

      if (event.ctrlKey || event.metaKey) {
        if (previewing) stopPreview();
        toggleSelectedKeyframes(ownItems, true);
        return;
      }

      if (currentSummary?.editable) {
        if (previewing) stopPreview();
        const partOfSelection = selectedKeyframes.length > 0 && (groupTrack
          ? ownItems.every(it => isKeyframeSelected(it.timeline, it.index))
          : isKeyframeSelected(timeline, index));
        const dragSource = partOfSelection ? selectedKeyframes : ownItems;
        const timelineScope = $(".layer-timeline") ?? $("#workspaceTimeline");
        const allKeyEls = [...(timelineScope?.querySelectorAll(".timeline-key") ?? [])];
        const dragUidSet = new Set(dragSource.map(it => keyframeUid(it.timeline, it.index)));
        const movingItems = dragSource.map(it => {
          const matchedEls = [];
          for (const el of allKeyEls) {
            if (el._kfEntry && keyframeUid(el._kfEntry.timeline, el._kfEntry.index) === keyframeUid(it.timeline, it.index)) {
              matchedEls.push(el);
            } else if (el._groupEntries && el._groupEntries.every(ge => dragUidSet.has(keyframeUid(ge.timeline, ge.index)))) {
              if (!matchedEls.includes(el)) matchedEls.push(el);
            }
          }
          return {
            timeline: it.timeline,
            index: it.index,
            origTime: it.time,
            origFrame: Math.round(it.time * fps),
            els: matchedEls,
          };
        });
        const minOrigFrame = Math.min(...movingItems.map(m => m.origFrame));
        keyDragState = {
          track,
          keyEl: key,
          startClientX: event.clientX,
          moved: false,
          anchorOrigFrame: frameNum,
          minOrigFrame,
          deltaFrames: 0,
          movingItems,
          ownItems,
          wasPartOfSelection: partOfSelection,
        };
        key.setPointerCapture?.(event.pointerId);
      } else {
        setSelectedKeyframes(ownItems, { seek: true, syncInspector: true });
      }
    });
    track.append(key);
  }
  const playhead = document.createElement("span");
  playhead.className = "timeline-playhead";
  track.append(playhead);
  return track;
}

function animationDuration(animation, timelines = []) {
  const { hasAnyKey, lastKeyTime, animDuration } = lastKeyframeInfo(animation, timelines);
  return hasAnyKey ? Math.max(lastKeyTime, 0.001) : Math.max(animDuration, 0.001);
}

function updateTimelineReadout(animation = elements.workspaceAnimation?.value) {
  const metrics = timelineMetrics(animation);
  const { fps, totalFrames } = metrics;
  timelineCurrentTime = Math.max(0, timelineCurrentTime);
  const currentFrame = Math.max(0, Math.round(timelineCurrentTime * fps));
  const readoutText = `Frame ${currentFrame} / ${totalFrames}`;
  if (readoutText !== lastTimelineReadoutText) {
    lastTimelineReadoutText = readoutText;
    $("#timelineTime").textContent = readoutText;
  }
  const playheadPx = timelineFrameToPx(timelineCurrentTime * fps);
  const layerEl = $(".layer-timeline");
  if (layerEl) {
    layerEl.style.setProperty("--playhead-x", `${playheadPx}px`);
    if (currentFrame + 16 >= metrics.displayFrames || !lastTimelineRulerWindow) {
      renderVisibleRulerAndGuides(metrics);
    }
  }
  if (!previewing) {
    updateKeyButtonsState();
  }
  refreshGraphViewFn(true);
}

let syncDockNavState = () => {};

function updatePoseModeUi() {
  const btn = $("#poseModeToggle");
  const isAnimate = poseMode === "animate";
  if (btn) {
    btn.textContent = isAnimate ? "Animate" : "Setup";
    btn.classList.toggle("animate-mode", isAnimate);
    btn.setAttribute("aria-pressed", String(isAnimate));
  }
  $("#dockedTimelinePanel")?.classList.toggle("mode-hidden", !isAnimate);
  $("#bottomResizer")?.classList.toggle("mode-hidden", !isAnimate);
  $("#toggleTimelineBtn")?.classList.toggle("mode-hidden", !isAnimate);
  $("#workspaceToolsPanel")?.classList.toggle("mode-hidden", isAnimate);
  const showInspector = Boolean(
    currentSummary && (editorSelection?.type === "attachment" || editorSelection?.type === "bone"),
  );
  $("#inspectorDrawer")?.classList.toggle("hidden", !showInspector);
  const showKf = Boolean(isAnimate && showInspector && selectedKeyframes.length > 0);
  $("#inspectorKeyframeView")?.classList.toggle("hidden", !showKf);
  syncDockNavState();
  refreshGraphViewFn();
}

async function setPoseMode(mode, refreshPose = true) {
  const prev = poseMode;
  poseMode = mode;
  dirtyBoneProps.clear();
  treeState.pendingDrawOrder = null;
  if (mode !== "animate" && previewing) {
    stopPreview();
  }
  if (mode === "animate" && activeTool === "create-bone") {
    activeTool = "select";
  }
  if (mode === "animate" && prev !== "animate") {
    $("#dockedTimelinePanel")?.classList.remove("collapsed");
    $("#bottomResizer")?.classList.remove("collapsed");
  }
  updatePoseModeUi();
  if (mode === "animate" && elements.workspaceAnimation?.value) {
    renderWorkspaceTimeline(elements.workspaceAnimation.value);
  }
  resizeWorkspaceCanvas();
  if (!refreshPose || !currentSummary) {
    updateKeyButtonsState();
    return;
  }
  try {
    if (poseMode === "animate" && elements.workspaceAnimation?.value) {
      await seekTimeline(timelineCurrentTime);
    } else {
      await resetWorkspacePose();
      updateTransformControls();
      updateKeyButtonsState();
    }
  } catch (err) {
    console.warn(err);
  }
}

function expandEffectiveBoneProps(animation, boneName, prop) {
  const timelines = (currentSummary?.timelines ?? []).filter(
    item => item.animation === animation && item.path[0] === "bones" && item.path[1] === boneName,
  );
  if (timelines.some(item => item.path[2] === prop)) {
    return [prop];
  }
  if (prop === "translate" || prop === "scale" || prop === "shear") {
    const splits = [`${prop}x`, `${prop}y`].filter(sp => timelines.some(item => item.path[2] === sp));
    if (splits.length) return splits;
  }
  return [prop];
}

function findBoneKeyframeAtTime(animation, boneName, prop, time, fps) {
  const timeline = currentSummary?.timelines?.find(
    item => item.animation === animation
      && item.path[0] === "bones"
      && item.path[1] === boneName
      && item.path[2] === prop,
  );
  if (!timeline) return null;
  const targetFrame = Math.round(time * fps);
  const index = timeline.frames.findIndex(frame => {
    const t = Number(frame.time) || 0;
    return Math.abs(t - time) <= 0.0015 || Math.round(t * fps) === targetFrame;
  });
  return index >= 0 ? { timeline, index, frame: timeline.frames[index] } : null;
}

function markDirtyBoneProp(boneName, prop) {
  if (!boneName || poseMode !== "animate") return;
  if (!dirtyBoneProps.has(boneName)) dirtyBoneProps.set(boneName, new Set());
  dirtyBoneProps.get(boneName).add(prop);
}

function selectedBoneObjects() {
  if (!currentSummary?.bones) return [];
  const names = [...selectedBoneNames];
  return names
    .map(name => currentSummary.bones.find(b => b.name === name))
    .filter(Boolean);
}

function restoreBoneSelection(names, primaryName = null) {
  const validSet = new Set((currentSummary?.bones ?? []).map(b => b.name));
  const kept = names.filter(name => validSet.has(name));
  if (!kept.length) return;
  const primary = primaryName && validSet.has(primaryName) ? primaryName : kept[kept.length - 1];
  selectedBoneNames = new Set(kept);
  editorSelection = { type: "bone", key: primary };
  lastSelectedTreeBoneName = primary;
  updateBoneSelectionSummary();
}

function updateKeyButtonsState(bone = editorSelection?.type === "bone" ? currentBone() : null) {
  const animation = elements.workspaceAnimation?.value;
  const { fps } = timelineMetrics(animation);
  const selectedList = selectedBoneObjects();
  const targetBones = selectedList.length ? selectedList : (bone ? [bone] : []);
  const canKey = Boolean(currentSummary?.editable && targetBones.length > 0 && animation && animation !== "__new__" && !previewing);
  for (const button of document.querySelectorAll("[data-key-prop]")) {
    const prop = button.dataset.keyProp;
    button.disabled = !canKey;
    button.classList.remove("keyed", "dirty", "unkeyed");
    if (!canKey) {
      button.classList.add("unkeyed");
      continue;
    }
    const anyDirty = targetBones.some(item =>
      dirtyBoneProps.get(item.name)?.has(prop)
      || expandEffectiveBoneProps(animation, item.name, prop).some(ep => dirtyBoneProps.get(item.name)?.has(ep)),
    );
    const allKeyed = targetBones.every(item =>
      expandEffectiveBoneProps(animation, item.name, prop).every(ep =>
        Boolean(findBoneKeyframeAtTime(animation, item.name, ep, timelineCurrentTime, fps)),
      ),
    );
    if (anyDirty) {
      button.classList.add("dirty");
    } else if (allKeyed) {
      button.classList.add("keyed");
    } else {
      button.classList.add("unkeyed");
    }
  }
  const delBtn = $("#deleteKeyframeBtn");
  if (delBtn) {
    const hasSelectedMulti = selectedKeyframes.some(
      it => it.timeline && Number.isInteger(it.index) && it.index >= 0 && it.index < it.timeline.keyframe_count,
    );
    const selTl = selectedTimeline();
    const idx = Number($("#keyframeIndex").value);
    const hasSingle = Boolean(selTl && Number.isInteger(idx) && idx >= 0 && idx < selTl.keyframe_count);
    delBtn.disabled = !(currentSummary?.editable && !previewing && (hasSelectedMulti || hasSingle));
  }
}

async function saveMultipleBoneKeyframeProps(entries, { auto = false } = {}) {
  const animation = elements.workspaceAnimation?.value;
  if (!entries?.length || !animation || animation === "__new__" || !currentSummary?.editable) {
    return false;
  }
  if (poseMode !== "animate") {
    poseMode = "animate";
    $("#dockedTimelinePanel")?.classList.remove("collapsed");
    $("#bottomResizer")?.classList.remove("collapsed");
    updatePoseModeUi();
    resizeWorkspaceCanvas();
  }
  const { fps } = timelineMetrics(animation);
  const savedTime = timelineCurrentTime;
  const preservedNames = [...selectedBoneNames];
  const preservedPrimary = editorSelection?.type === "bone" ? editorSelection.key : preservedNames.at(-1) ?? null;
  const specs = [];
  let lastKeyTime = savedTime;

  for (const { boneState, props } of entries) {
    if (!boneState || !props?.length) continue;
    const setup = (currentSummary.setup_bones ?? currentSummary.bones).find(item => item.name === boneState.name) ?? boneState;
    for (const rawProp of props) {
      for (const prop of expandEffectiveBoneProps(animation, boneState.name, rawProp)) {
        const hit = findBoneKeyframeAtTime(animation, boneState.name, prop, savedTime, fps);
        const keyTime = hit ? (Number(hit.frame.time) || 0) : (Math.round(savedTime * fps) / fps);
        let angle = null;
        let x = null;
        let y = null;
        if (prop === "rotate") {
          angle = boneState.rotation - setup.rotation;
        } else if (prop === "translate") {
          x = boneState.x - setup.x;
          y = boneState.y - setup.y;
        } else if (prop === "translatex") {
          x = boneState.x - setup.x;
        } else if (prop === "translatey") {
          y = boneState.y - setup.y;
        } else if (prop === "scale") {
          x = Math.abs(setup.scale_x) > 1e-6 ? boneState.scale_x / setup.scale_x : boneState.scale_x;
          y = Math.abs(setup.scale_y) > 1e-6 ? boneState.scale_y / setup.scale_y : boneState.scale_y;
        } else if (prop === "scalex") {
          x = Math.abs(setup.scale_x) > 1e-6 ? boneState.scale_x / setup.scale_x : boneState.scale_x;
        } else if (prop === "scaley") {
          y = Math.abs(setup.scale_y) > 1e-6 ? boneState.scale_y / setup.scale_y : boneState.scale_y;
        } else if (prop === "shear") {
          x = (boneState.shear_x ?? 0) - (setup.shear_x ?? 0);
          y = (boneState.shear_y ?? 0) - (setup.shear_y ?? 0);
        } else if (prop === "shearx") {
          x = (boneState.shear_x ?? 0) - (setup.shear_x ?? 0);
        } else if (prop === "sheary") {
          y = (boneState.shear_y ?? 0) - (setup.shear_y ?? 0);
        } else {
          continue;
        }
        specs.push({
          bone: boneState.name,
          property: prop,
          time: keyTime,
          angle,
          x,
          y,
          defaultCurve: graphDefaultCurveSpecFn() || undefined,
        });
        lastKeyTime = keyTime;
      }
    }
  }

  if (!specs.length) return false;
  const summary = await invoke("upsert_bone_keyframes", {
    input: requireInput(),
    atlas: selectedAtlas(),
    animation,
    items: specs,
  });

  for (const spec of specs) {
    dirtyBoneProps.get(spec.bone)?.delete(spec.property);
  }

  renderSummary(summary);
  poseMode = "animate";
  updatePoseModeUi();
  timelineCurrentTime = savedTime;
  if (preservedNames.length) {
    restoreBoneSelection(preservedNames, preservedPrimary);
  } else {
    restoreBoneSelection([specs[0].bone], specs[0].bone);
  }
  const hitRefs = [];
  for (const spec of specs) {
    const updatedHit = findBoneKeyframeAtTime(animation, spec.bone, spec.property, spec.time, fps);
    if (updatedHit) {
      hitRefs.push({
        timeline: updatedHit.timeline,
        frame: updatedHit.frame,
        index: updatedHit.index,
        time: spec.time,
      });
    }
  }
  if (hitRefs.length) {
    setSelectedKeyframes(hitRefs);
  }
  await seekTimeline(lastKeyTime);
  renderWorkspaceTimeline(animation);
  const frameNum = Math.round(lastKeyTime * fps);
  const distinctBones = [...new Set(specs.map(s => s.bone))];
  const distinctProps = [...new Set(specs.map(s => s.property))];
  setMessage(
    auto
      ? (distinctBones.length > 1
        ? `Auto Key: saved ${distinctProps.join(", ")} for ${distinctBones.length} bones at frame ${frameNum}.`
        : `Auto Key: saved ${distinctProps.join(", ")} keyframe for "${distinctBones[0]}" at frame ${frameNum}.`)
      : (distinctBones.length > 1
        ? `Saved ${distinctProps.join(", ")} keyframes for ${distinctBones.length} bones at frame ${frameNum}.`
        : `Saved ${distinctProps[0]} keyframe for "${distinctBones[0]}" at frame ${frameNum}.`),
  );
  return true;
}

async function saveBoneKeyframeProps(boneState, props, { auto = false } = {}) {
  return saveMultipleBoneKeyframeProps([{ boneState, props }], { auto });
}

async function saveBoneKeyframe(prop) {
  if (!elements.workspaceAnimation?.value || !currentSummary?.editable) return;
  const bones = selectedBoneObjects();
  const targetBones = bones.length ? bones : (editorSelection?.type === "bone" && currentBone() ? [currentBone()] : []);
  if (!targetBones.length) return;
  try {
    await saveMultipleBoneKeyframeProps(
      targetBones.map(bone => ({ boneState: bone, props: [prop] })),
      { auto: false },
    );
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
}

async function deleteSelectedKeyframe() {
  if (!currentSummary?.editable) return;
  let targets = selectedKeyframes.filter(
    it => it.timeline && Number.isInteger(it.index) && it.index >= 0 && it.index < it.timeline.keyframe_count,
  );
  if (targets.length === 0) {
    const timeline = selectedTimeline();
    const frameIndex = Number($("#keyframeIndex").value);
    if (!timeline || !Number.isInteger(frameIndex) || frameIndex < 0 || frameIndex >= timeline.keyframe_count) {
      return;
    }
    targets = [{ timeline, index: frameIndex, time: timelineCurrentTime }];
  }
  if (!(await confirmDeleteIfNeeded(
    targets.length === 1
      ? `Delete keyframe (${targets[0].timeline.label})?`
      : `Delete ${targets.length} selected keyframes?`,
  ))) {
    return;
  }
  try {
    const savedTime = timelineCurrentTime;
    const savedAnim = targets[0].timeline.animation;
    const savedBoneNames = [...selectedBoneNames];
    const savedPrimary = editorSelection?.type === "bone" ? editorSelection.key : savedBoneNames.at(-1) ?? null;
    const summary = await invoke("delete_keyframes", {
      input: requireInput(),
      atlas: selectedAtlas(),
      animation: savedAnim,
      items: targets.map(it => ({ path: it.timeline.path, frame_index: it.index })),
    });
    selectedKeyframes = [];
    selectedKeyframeIds = new Set();
    renderSummary(summary);
    timelineCurrentTime = savedTime;
    if (savedBoneNames.length) {
      restoreBoneSelection(savedBoneNames, savedPrimary);
    }
    if (poseMode === "animate" && savedAnim && summary.animations.some(a => a.name === savedAnim)) {
      await seekTimeline(savedTime);
      renderWorkspaceTimeline(savedAnim);
    } else {
      await renderSetupPose(summary.source);
      updateTimelineReadout();
    }
    setMessage(targets.length === 1
      ? `Deleted keyframe (${targets[0].timeline.label}).`
      : `Deleted ${targets.length} keyframes.`);
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
}

function setTimelineTime(time, _ignoredDuration = null) {
  timelineCurrentTime = Math.max(0, Number(time) || 0);
  updateTimelineReadout();
}

let pendingScrubTime = null;
let isSeeking = false;
let seekGeneration = 0;
let seekPromise = null;

function syncSummaryBones(bones) {
  if (!bones || !currentSummary?.bones) return;
  const boneMap = new Map(bones.map(b => [b.name, b]));
  for (let i = 0; i < currentSummary.bones.length; i++) {
    const existing = currentSummary.bones[i];
    const updated = boneMap.get(existing.name);
    if (updated) {
      currentSummary.bones[i] = {
        ...updated,
        color: updated.color ?? existing.color ?? null,
        ik: updated.ik ?? existing.ik ?? false,
      };
    }
  }
  lastPoseBones = currentSummary.bones.slice();
}

async function seekTimeline(time, _ignoredDuration = null) {
  if (poseMode !== "animate") {
    poseMode = "animate";
    $("#dockedTimelinePanel")?.classList.remove("collapsed");
    $("#bottomResizer")?.classList.remove("collapsed");
    updatePoseModeUi();
    resizeWorkspaceCanvas();
  }
  dirtyBoneProps.clear();
  if (treeState.pendingDrawOrder) {
    treeState.pendingDrawOrder = null;
  }
  setTimelineTime(time);
  const animation = elements.workspaceAnimation?.value;
  if (!animation || !currentSummary) return;

  pendingScrubTime = time;
  const mySeekGen = ++seekGeneration;
  if (isSeeking) return seekPromise;
  isSeeking = true;

  seekPromise = (async () => {
    try {
      while (pendingScrubTime !== null) {
        if (previewing || previewStarting) {
          pendingScrubTime = null;
          break;
        }
        const t = pendingScrubTime;
        const activeAnim = elements.workspaceAnimation?.value;
        pendingScrubTime = null;
        if (!activeAnim) break;
        const iterGen = seekGeneration;
        try {
          const scrubFrame = await invoke("seek_animation", {
            animation: activeAnim,
            time: t,
          });
          if (previewing || previewStarting || iterGen !== seekGeneration) {
            break;
          }
          if (scrubFrame) {
            lastBatches = scrubFrame.batches;
            syncSummaryBones(scrubFrame.bones);
            drawFrame(lastBatches);
          }
        } catch (err) {
          console.warn("Timeline scrub error:", err);
        }
      }
    } finally {
      isSeeking = false;
      seekPromise = null;
    }
    if (!previewing && !previewStarting && mySeekGen <= seekGeneration) {
      updateTransformControls();
      updateKeyButtonsState();
      refreshGraphViewFn(true);
      if (currentSummary) renderWorkspaceTree(currentSummary);
    }
  })();

  return seekPromise;
}

function selectTimeline(timeline, frameIndex, explicitTime = null) {
  if (previewing || previewStarting) stopPreview();
  lastInteractionScope = "timeline";
  const frame = timeline.frames[frameIndex];
  const seekTarget = typeof explicitTime === "number"
    ? explicitTime
    : (typeof frame?.time === "number" ? frame.time : 0);
  setSelectedKeyframes(
    frame ? [{ timeline, frame, index: frameIndex, time: seekTarget }] : [],
    { seek: false, syncInspector: true },
  );
  seekTimeline(seekTarget);
  renderWorkspaceTimeline(timeline.animation);
}

function scrubToTrackClientX(track, clientX) {
  const { fps } = timelineMetrics();
  const frame = timelineClientXToFrame(track, clientX);
  const layerEl = $(".layer-timeline");
  if (layerEl && timelineScrubbing) {
    const layerRect = layerEl.getBoundingClientRect();
    const sidebarW = $(".layer-name-heading")?.getBoundingClientRect().width || 205;
    if (clientX > layerRect.right - 20) {
      layerEl.scrollLeft += 24;
    } else if (clientX < layerRect.left + sidebarW + 16 && layerEl.scrollLeft > 0) {
      layerEl.scrollLeft = Math.max(0, layerEl.scrollLeft - 24);
    }
  }
  seekTimeline(frame / fps);
}

function scrubTimelineStart(event) {
  if (event.target.closest(".timeline-key")) return;
  if (previewing || previewStarting) stopPreview();
  lastInteractionScope = "timeline";
  timelineScrubbing = true;
  timelineScrubTrack = event.target.closest(".timeline-track") || event.currentTarget;
  timelineScrubTrack.setPointerCapture?.(event.pointerId);
  scrubTimelineMove(event);
}

function scrubTimelineMove(event) {
  if (!timelineScrubbing || !timelineScrubTrack) return;
  scrubToTrackClientX(timelineScrubTrack, event.clientX);
}

function timelineTrackPointerDown(event) {
  if (event.button !== 0) return;
  if (event.target.closest(".timeline-key")) return;
  if (previewing || previewStarting) stopPreview();
  lastInteractionScope = "timeline";
  const track = event.currentTarget;
  const container = $("#workspaceTimeline");
  const initialItems = (event.ctrlKey || event.metaKey) ? [...selectedKeyframes] : [];
  timelineMarqueeState = {
    track,
    container,
    startClientX: event.clientX,
    startClientY: event.clientY,
    additive: event.ctrlKey || event.metaKey,
    initialItems,
    active: false,
    boxEl: null,
  };
  track.setPointerCapture?.(event.pointerId);
}

function markTreeSelection() {
  document.querySelectorAll(".tree-item.selected").forEach(item => item.classList.remove("selected"));
  for (const item of document.querySelectorAll(".tree-item")) {
    if (item.dataset.kind === "bone") {
      if (selectedBoneNames.has(item.dataset.key)) {
        item.classList.add("selected");
      }
    } else if (editorSelection && item.dataset.kind === editorSelection.type && item.dataset.key === editorSelection.key) {
      item.classList.add("selected");
    } else if (
      editorSelection?.type === "mesh"
      && item.dataset.kind === "attachment"
      && item.dataset.key === `${editorSelection.slot}:${editorSelection.name}`
    ) {
      item.classList.add("selected");
    }
  }
}

function clearEditorSelection({ preserveTool = false } = {}) {
  selectedBoneNames.clear();
  lastSelectedTreeBoneName = null;
  selectedBoneName = "";
  selectedSlotName = "";
  selectedMeshId = "";
  selectedConstraintId = "";
  editorSelection = null;
  attEditMeshExpanded = false;
  draftAttachmentTransform = null;
  hoveredScaleHandle = null;
  if (!preserveTool && (activeTool === "mesh" || ["rotate", "move", "scale"].includes(activeTool))) {
    activeTool = "select";
  }
  const selEl = $("#workspaceSelection");
  if (selEl) selEl.textContent = "No selection";
  markTreeSelection();
  updateEditorTools();
  renderWorkspaceTimeline(elements.workspaceAnimation?.value ?? "");
  drawFrame(lastBatches);
}

function updateBoneSelectionSummary() {
  const count = selectedBoneNames.size;
  draftAttachmentTransform = null;
  hoveredScaleHandle = null;
  if (count === 0) {
    selectedBoneName = "";
    editorSelection = null;
    $("#workspaceSelection").textContent = "No selection";
  } else {
    const names = [...selectedBoneNames];
    const primaryName = editorSelection?.type === "bone" && selectedBoneNames.has(editorSelection.key)
      ? editorSelection.key
      : names[names.length - 1];
    selectedBoneName = primaryName;
    editorSelection = { type: "bone", key: primaryName };
    $("#workspaceSelection").textContent = count === 1
      ? `Bone · ${primaryName}`
      : `${count} bones selected`;
  }
  if (activeTool === "mesh") {
    activeTool = "select";
  }
  recordTreeSelectionHistory();
  markTreeSelection();
  revealSelectedInTree(false);
  updateEditorTools();
  updateKeyButtonsState();
  renderWorkspaceTimeline(elements.workspaceAnimation.value);
  drawFrame(lastBatches);
}

function selectBone(bone, options = {}) {
  const mode = options.mode ?? "replace";
  if (!bone) {
    if (mode === "replace") {
      clearEditorSelection();
    } else {
      updateBoneSelectionSummary();
    }
    return;
  }

  if (mode === "toggle") {
    if (selectedBoneNames.has(bone.name)) {
      selectedBoneNames.delete(bone.name);
      if (editorSelection?.key === bone.name) {
        const remaining = [...selectedBoneNames].at(-1);
        editorSelection = remaining ? { type: "bone", key: remaining } : null;
      }
    } else {
      selectedBoneNames.add(bone.name);
      editorSelection = { type: "bone", key: bone.name };
      lastSelectedTreeBoneName = bone.name;
    }
  } else if (mode === "range" && currentSummary?.bones) {
    const bonesList = currentSummary.bones;
    const anchorIndex = lastSelectedTreeBoneName
      ? Math.max(0, bonesList.findIndex(b => b.name === lastSelectedTreeBoneName))
      : 0;
    const targetIndex = Math.max(0, bonesList.findIndex(b => b.name === bone.name));
    const start = Math.min(anchorIndex, targetIndex);
    const end = Math.max(anchorIndex, targetIndex);
    for (let i = start; i <= end; i += 1) {
      selectedBoneNames.add(bonesList[i].name);
    }
    editorSelection = { type: "bone", key: bone.name };
  } else {
    selectedBoneNames = new Set([bone.name]);
    editorSelection = { type: "bone", key: bone.name };
    lastSelectedTreeBoneName = bone.name;
  }
  updateBoneSelectionSummary();
}

function selectMultipleBones(names, additive = false) {
  if (!additive) {
    selectedBoneNames = new Set(names);
  } else {
    for (const name of names) selectedBoneNames.add(name);
  }
  const primary = names.at(-1) ?? [...selectedBoneNames].at(-1) ?? null;
  editorSelection = primary ? { type: "bone", key: primary } : null;
  if (primary) lastSelectedTreeBoneName = primary;
  updateBoneSelectionSummary();
}

function selectConstraint(constraint) {
  selectedBoneNames.clear();
  lastSelectedTreeBoneName = null;
  if (activeTool === "mesh") activeTool = "select";
  selectedConstraintId = constraint ? constraint.id : "";
  editorSelection = constraint ? { type: "constraint", key: constraint.id } : null;
  if (constraint) {
    $("#workspaceSelection").textContent = `${constraint.kind} · ${constraint.name}`;
    updateConstraintEditor();
  }
  recordTreeSelectionHistory();
  markTreeSelection();
  revealSelectedInTree(false);
  updateEditorTools();
  renderWorkspaceTimeline(elements.workspaceAnimation.value);
}

function selectDrawOrder() {
  selectedBoneNames.clear();
  lastSelectedTreeBoneName = null;
  selectedSlotName = "";
  selectedConstraintId = "";
  selectedMeshId = "";
  lastInteractionScope = "tree";
  if (activeTool === "mesh") activeTool = "select";
  editorSelection = { type: "drawOrder", key: "drawOrder" };
  $("#workspaceSelection").textContent = "Draw Order";
  recordTreeSelectionHistory();
  markTreeSelection();
  updateEditorTools();
  renderWorkspaceTimeline(elements.workspaceAnimation.value);
  drawFrame(lastBatches);
}

function selectSlot(slot) {
  selectedBoneNames.clear();
  lastSelectedTreeBoneName = null;
  lastInteractionScope = "tree";
  if (activeTool === "mesh") activeTool = "select";
  if (!slot) {
    selectedSlotName = "";
    editorSelection = null;
    $("#workspaceSelection").textContent = "No selection";
  } else {
    selectedSlotName = slot.name;
    editorSelection = { type: "slot", key: slot.name };
    $("#workspaceSelection").textContent = `Slot · ${slot.name}`;
    updateSlotEditor();
  }
  recordTreeSelectionHistory();
  markTreeSelection();
  revealSelectedInTree(false);
  updateEditorTools();
  renderWorkspaceTimeline(elements.workspaceAnimation.value);
  drawFrame(lastBatches);
}

function selectedAttachmentTarget() {
  if (editorSelection?.type !== "attachment") return null;
  const isMeshKind = editorSelection.kind === "mesh" || editorSelection.kind === "linkedmesh";
  const meshInfo = isMeshKind
    ? findMeshInfoForAttachment(editorSelection.slot, editorSelection.name, editorSelection.skin)
    : null;
  return {
    skin: editorSelection.skin || "default",
    slot: editorSelection.slot,
    name: editorSelection.name,
    kind: editorSelection.kind || "region",
    meshInfo,
  };
}

function selectMesh(mesh) {
  if (!mesh) {
    selectAttachment(null);
    return;
  }
  selectAttachment({
    slot: mesh.slot,
    name: mesh.name,
    kind: "mesh",
    skin: mesh.skin,
  });
}

function findMeshInfoForAttachment(slotName, attName, skinName = null) {
  const meshes = currentSummary?.meshes ?? [];
  return meshes.find(m => m.slot === slotName && m.name === attName && (!skinName || m.skin === skinName))
    ?? meshes.find(m => m.slot === slotName && m.name === attName)
    ?? null;
}

function selectAttachment(att) {
  selectedBoneNames.clear();
  selectedBoneName = "";
  lastSelectedTreeBoneName = null;
  lastInteractionScope = "tree";
  draftAttachmentTransform = null;
  hoveredScaleHandle = null;
  if (!att) {
    clearEditorSelection();
    return;
  }
  const nextKey = `${att.slot}:${att.name}`;
  if (editorSelection?.type !== "attachment" || editorSelection.key !== nextKey) {
    attEditMeshExpanded = false;
  }
  const isMeshKind = att.kind === "mesh" || att.kind === "linkedmesh";
  editorSelection = {
    type: "attachment",
    key: nextKey,
    slot: att.slot,
    name: att.name,
    kind: att.kind || "region",
    skin: att.skin || "default",
  };
  const labelKind = isMeshKind ? "Mesh" : "Attachment";
  $("#workspaceSelection").textContent = `${labelKind} · ${att.slot} / ${att.name}`;
  if (currentSummary?.slots.some(s => s.name === att.slot)) {
    selectedSlotName = att.slot;
  }
  const meshInfo = isMeshKind ? findMeshInfoForAttachment(att.slot, att.name, att.skin) : null;
  selectedMeshId = meshInfo ? meshInfo.id : "";
  if (!meshInfo?.editable && activeTool === "mesh") {
    activeTool = "select";
  }
  recordTreeSelectionHistory();
  markTreeSelection();
  revealSelectedInTree(false);
  updateEditorTools();
  renderWorkspaceTimeline(elements.workspaceAnimation.value);
  drawFrame(lastBatches);
}

function selectedMeshOverlayInfo() {
  const target = selectedAttachmentTarget();
  if (!target) return null;
  if (target.kind === "mesh" || target.kind === "linkedmesh") {
    return { slot: target.slot, name: target.name, meshInfo: target.meshInfo };
  }
  return null;
}

function isBoneDirectlyHidden(boneName) {
  return treeState.hiddenBones.has(boneName);
}

function isBoneVisibleInTree(boneName, summary = currentSummary) {
  if (treeState.hiddenSkeleton) return false;
  if (!boneName || !summary?.bones?.length) return true;
  if (!treeState.hiddenBones.size) return true;
  const boneByName = new Map(summary.bones.map(b => [b.name, b]));
  let cur = boneByName.get(boneName);
  const visited = new Set();
  while (cur && !visited.has(cur.name)) {
    visited.add(cur.name);
    if (treeState.hiddenBones.has(cur.name)) return false;
    cur = (cur.parent_index !== null && cur.parent_index !== undefined)
      ? summary.bones[cur.parent_index]
      : null;
  }
  return true;
}

function isSlotVisibleInTree(slotName, summary = currentSummary) {
  if (treeState.hiddenSkeleton) return false;
  if (!slotName) return true;
  if (treeState.hiddenSlots.has(slotName)) return false;
  if (!treeState.hiddenBones.size || !summary?.slots?.length) return true;
  const slot = summary.slots.find(s => s.name === slotName);
  if (!slot) return true;
  return isBoneVisibleInTree(slot.bone_name, summary);
}

function applyTreeVisibilityAndDrawOrderToBatches(batches) {
  if (!Array.isArray(batches) || !batches.length) {
    return { batches, modified: false };
  }
  const hasVisFilter = treeState.hiddenSkeleton
    || treeState.hiddenBones.size > 0
    || treeState.hiddenSlots.size > 0;
  const hasPendingOrder = Array.isArray(treeState.pendingDrawOrder)
    && treeState.pendingDrawOrder.length > 0;
  if (!hasVisFilter && !hasPendingOrder) {
    return { batches, modified: false };
  }
  let out = hasVisFilter
    ? batches.filter(batch => isSlotVisibleInTree(batch.slot_name))
    : [...batches];
  if (hasPendingOrder) {
    const rank = new Map(treeState.pendingDrawOrder.map((name, idx) => [name, idx]));
    out = out
      .map((batch, origIdx) => ({
        batch,
        rank: rank.has(batch.slot_name) ? rank.get(batch.slot_name) : (100000 + origIdx),
        origIdx,
      }))
      .sort((a, b) => (a.rank - b.rank) || (a.origIdx - b.origIdx))
      .map(entry => entry.batch);
  }
  return { batches: out, modified: true };
}

function applyDrawOrderOffsetsUi(setupNames, offsets) {
  const n = setupNames.length;
  if (!n || !offsets || !offsets.length) return [...setupNames];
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
  const indices = drawOrder.filter(i => i >= 0);
  if (indices.length !== n) {
    const used = new Set(indices);
    for (let i = 0; i < n; i++) if (!used.has(i)) indices.push(i);
  }
  return indices.map(i => setupNames[i]);
}

function getActiveDrawOrderBottomToTop(summary = currentSummary) {
  const setupNames = (summary?.slots ?? []).map(s => s.name);
  if (!setupNames.length) return [];
  if (poseMode === "animate" && Array.isArray(treeState.pendingDrawOrder)
      && treeState.pendingDrawOrder.length === setupNames.length) {
    return [...treeState.pendingDrawOrder];
  }
  if (poseMode === "animate") {
    const anim = elements.workspaceAnimation?.value;
    if (anim) {
      const tl = (summary?.timelines ?? []).find(
        item => item.animation === anim && (item.path?.[0] === "drawOrder" || item.path?.[0] === "draworder"),
      );
      if (tl?.frames?.length) {
        let activeFrame = null;
        for (const fr of tl.frames) {
          if ((Number(fr?.time) || 0) <= timelineCurrentTime + 1e-4) activeFrame = fr;
        }
        if (activeFrame?.offsets?.length) {
          return applyDrawOrderOffsetsUi(setupNames, activeFrame.offsets);
        }
      }
    }
  }
  return setupNames;
}

function getDrawOrderKeyState(summary = currentSummary) {
  if (!summary?.editable) return "disabled";
  if (poseMode !== "animate" || !elements.workspaceAnimation?.value) return "unkeyed";
  if (treeState.pendingDrawOrder) return "modified";
  const anim = elements.workspaceAnimation.value;
  const tl = (summary.timelines ?? []).find(
    item => item.animation === anim && (item.path?.[0] === "drawOrder" || item.path?.[0] === "draworder"),
  );
  if (tl?.frames?.some(fr => Math.abs((Number(fr?.time) || 0) - timelineCurrentTime) <= 0.002)) {
    return "keyed";
  }
  return "unkeyed";
}

function isSlotAttachmentKeyedAtTime(slotName, summary = currentSummary) {
  if (poseMode !== "animate" || !elements.workspaceAnimation?.value) return false;
  const anim = elements.workspaceAnimation.value;
  const tl = (summary?.timelines ?? []).find(
    item => item.animation === anim
      && item.path?.[0] === "slots"
      && item.path?.[1] === slotName
      && item.path?.[2] === "attachment",
  );
  return Boolean(tl?.frames?.some(fr => Math.abs((Number(fr?.time) || 0) - timelineCurrentTime) <= 0.002));
}

function getEffectiveSlotAttachmentName(slot, summary = currentSummary) {
  if (poseMode === "animate" && elements.workspaceAnimation?.value) {
    const anim = elements.workspaceAnimation.value;
    const tl = (summary?.timelines ?? []).find(
      item => item.animation === anim
        && item.path?.[0] === "slots"
        && item.path?.[1] === slot.name
        && item.path?.[2] === "attachment",
    );
    if (tl?.frames?.length) {
      let activeFrame = null;
      for (const fr of tl.frames) {
        if ((Number(fr?.time) || 0) <= timelineCurrentTime + 1e-4) activeFrame = fr;
      }
      if (activeFrame) return activeFrame.name ?? null;
    }
  }
  return slot.attachment_name ?? null;
}

async function commitDrawOrderChange(nextBottomToTop) {
  if (!currentSummary?.editable) {
    setMessage("Skeleton is read-only; Draw Order cannot be edited.", true);
    return;
  }
  if (previewing) stopPreview();
  const input = requireInput();
  const atlas = selectedAtlas();
  const anim = elements.workspaceAnimation?.value || "";
  if (poseMode === "animate" && anim && anim !== "__new__") {
    if (!autoKeyEnabled) {
      treeState.pendingDrawOrder = [...nextBottomToTop];
      renderWorkspaceTree(currentSummary);
      drawFrame(lastBatches);
      const frameNum = Math.round(timelineCurrentTime * clampFps($("#previewFps")?.value));
      setMessage(`Draw Order updated (preview). Click the orange Key icon to key at Frame ${frameNum}.`);
      return;
    }
    try {
      const summary = await invoke("reorder_draw_order", {
        input,
        atlas,
        orderedSlots: nextBottomToTop,
        animation: anim,
        time: timelineCurrentTime,
        keyframeMode: true,
      });
      treeState.pendingDrawOrder = null;
      renderSummary(summary);
      await seekTimeline(timelineCurrentTime);
      const frameNum = Math.round(timelineCurrentTime * clampFps($("#previewFps")?.value));
      setMessage(`Auto Key: saved Draw Order keyframe at Frame ${frameNum}.`);
    } catch (error) {
      setMessage(String(error), true);
    }
    return;
  }

  try {
    const summary = await invoke("reorder_draw_order", {
      input,
      atlas,
      orderedSlots: nextBottomToTop,
      keyframeMode: false,
    });
    treeState.pendingDrawOrder = null;
    renderSummary(summary);
    await refreshWorkspacePose(input);
    setMessage("Updated Setup Draw Order.");
  } catch (error) {
    setMessage(String(error), true);
  }
}

async function keyCurrentDrawOrder() {
  if (!currentSummary?.editable) return;
  if (poseMode !== "animate") {
    setMessage("Switch to Animate mode to key Draw Order.");
    return;
  }
  const anim = elements.workspaceAnimation?.value || "";
  if (!anim || anim === "__new__") {
    setMessage("Select an animation before keying Draw Order.", true);
    return;
  }
  if (previewing) stopPreview();
  try {
    const orderedSlots = getActiveDrawOrderBottomToTop(currentSummary);
    const summary = await invoke("reorder_draw_order", {
      input: requireInput(),
      atlas: selectedAtlas(),
      orderedSlots,
      animation: anim,
      time: timelineCurrentTime,
      keyframeMode: true,
    });
    treeState.pendingDrawOrder = null;
    renderSummary(summary);
    await seekTimeline(timelineCurrentTime);
    const frameNum = Math.round(timelineCurrentTime * clampFps($("#previewFps")?.value));
    setMessage(`Saved Draw Order keyframe at Frame ${frameNum}.`);
  } catch (error) {
    setMessage(String(error), true);
  }
}

async function nudgeSlotDrawOrder(slotName, deltaUp) {
  if (!currentSummary?.slots?.length || !slotName) return;
  const bottomToTop = getActiveDrawOrderBottomToTop(currentSummary);
  const topToBottom = [...bottomToTop].reverse();
  const idx = topToBottom.indexOf(slotName);
  if (idx < 0) return;
  // deltaUp > 0 moves higher in the Draw Order list (smaller index = drawn on top).
  const targetIdx = Math.max(0, Math.min(topToBottom.length - 1, idx - deltaUp));
  if (targetIdx === idx) return;
  const [moved] = topToBottom.splice(idx, 1);
  topToBottom.splice(targetIdx, 0, moved);
  await commitDrawOrderChange([...topToBottom].reverse());
}

async function keySlotAttachmentAtCurrentFrame(slot) {
  if (!currentSummary?.editable || !slot) return;
  if (poseMode !== "animate") {
    setMessage("Switch to Animate mode to key slot attachments.");
    return;
  }
  const anim = elements.workspaceAnimation?.value || "";
  if (!anim || anim === "__new__") return;
  if (previewing) stopPreview();
  try {
    const activeAtt = getEffectiveSlotAttachmentName(slot, currentSummary);
    const summary = await invoke("upsert_slot_attachment_keyframe", {
      input: requireInput(),
      atlas: selectedAtlas(),
      animation: anim,
      slot: slot.name,
      time: timelineCurrentTime,
      attachment: activeAtt,
    });
    renderSummary(summary);
    await seekTimeline(timelineCurrentTime);
    const frameNum = Math.round(timelineCurrentTime * clampFps($("#previewFps")?.value));
    setMessage(`Keyed slot "${slot.name}" attachment at Frame ${frameNum}.`);
  } catch (error) {
    setMessage(String(error), true);
  }
}

async function toggleAttachmentActiveFromTree(slot, att) {
  if (!currentSummary?.editable || !slot || !att) return;
  if (previewing) stopPreview();
  const currentActive = getEffectiveSlotAttachmentName(slot, currentSummary);
  const nextAtt = currentActive === att.name ? null : att.name;
  const input = requireInput();
  const atlas = selectedAtlas();
  try {
    if (poseMode === "animate" && elements.workspaceAnimation?.value && elements.workspaceAnimation.value !== "__new__") {
      const summary = await invoke("upsert_slot_attachment_keyframe", {
        input,
        atlas,
        animation: elements.workspaceAnimation.value,
        slot: slot.name,
        time: timelineCurrentTime,
        attachment: nextAtt,
      });
      renderSummary(summary);
      await seekTimeline(timelineCurrentTime);
      setMessage(nextAtt
        ? `Activated attachment "${nextAtt}" on slot "${slot.name}" (keyed).`
        : `Cleared attachment on slot "${slot.name}" (keyed).`);
    } else {
      const c = slot.color || { r: 1, g: 1, b: 1, a: 1 };
      const summary = await invoke("apply_slot_edit", {
        input,
        atlas,
        slot: slot.name,
        color: [c.r ?? 1, c.g ?? 1, c.b ?? 1, c.a ?? 1],
        attachment: nextAtt,
      });
      renderSummary(summary);
      await refreshWorkspacePose(input);
      setMessage(nextAtt
        ? `Set slot "${slot.name}" attachment to "${nextAtt}".`
        : `Cleared attachment on slot "${slot.name}".`);
    }
  } catch (error) {
    setMessage(String(error), true);
  }
}

function recordTreeSelectionHistory() {
  if (treeState.isNavigatingHistory || !editorSelection) return;
  const snap = editorSelection.type === "bone"
    ? { type: "bone", key: editorSelection.key, boneNames: [...selectedBoneNames] }
    : { ...editorSelection };
  const cur = treeState.selectionHistory[treeState.selectionHistoryIndex];
  if (cur && cur.type === snap.type && cur.key === snap.key) {
    syncTreeToolbarUi();
    return;
  }
  treeState.selectionHistory = treeState.selectionHistory.slice(0, treeState.selectionHistoryIndex + 1);
  treeState.selectionHistory.push(snap);
  if (treeState.selectionHistory.length > 60) {
    treeState.selectionHistory.shift();
  }
  treeState.selectionHistoryIndex = treeState.selectionHistory.length - 1;
  syncTreeToolbarUi();
}

function navigateTreeSelectionHistory(delta) {
  const nextIdx = treeState.selectionHistoryIndex + delta;
  if (nextIdx < 0 || nextIdx >= treeState.selectionHistory.length || !currentSummary) return;
  treeState.selectionHistoryIndex = nextIdx;
  const snap = treeState.selectionHistory[nextIdx];
  treeState.isNavigatingHistory = true;
  try {
    if (snap.type === "bone") {
      const valid = (snap.boneNames || [snap.key]).filter(n => currentSummary.bones.some(b => b.name === n));
      if (valid.length) selectMultipleBones(valid, false);
    } else if (snap.type === "slot") {
      const sl = currentSummary.slots.find(s => s.name === snap.key);
      if (sl) selectSlot(sl);
    } else if (snap.type === "attachment") {
      selectAttachment({ slot: snap.slot, name: snap.name, kind: snap.kind, skin: snap.skin });
    } else if (snap.type === "constraint") {
      const c = currentSummary.constraints.find(x => x.id === snap.key);
      if (c) selectConstraint(c);
    } else if (snap.type === "drawOrder") {
      selectDrawOrder();
    }
  } finally {
    treeState.isNavigatingHistory = false;
    syncTreeToolbarUi();
  }
}

function collectAncestorNodeIdsForSelection(summary = currentSummary) {
  const ids = ["skeleton:root"];
  if (!summary || !editorSelection) return ids;
  const addBoneAncestors = boneName => {
    let cur = summary.bones.find(b => b.name === boneName);
    const seen = new Set();
    while (cur && !seen.has(cur.name)) {
      seen.add(cur.name);
      ids.push(`bone:${cur.name}`);
      cur = (cur.parent_index !== null && cur.parent_index !== undefined)
        ? summary.bones[cur.parent_index]
        : null;
    }
  };
  if (editorSelection.type === "bone") {
    const b = summary.bones.find(x => x.name === editorSelection.key);
    if (b && b.parent_index !== null && b.parent_index !== undefined && summary.bones[b.parent_index]) {
      addBoneAncestors(summary.bones[b.parent_index].name);
    }
  } else if (editorSelection.type === "slot") {
    const sl = summary.slots.find(s => s.name === editorSelection.key);
    if (sl?.bone_name) addBoneAncestors(sl.bone_name);
    ids.push("group:drawOrder");
  } else if (editorSelection.type === "attachment") {
    const sl = summary.slots.find(s => s.name === editorSelection.slot);
    if (sl?.bone_name) addBoneAncestors(sl.bone_name);
    ids.push(`slot:${editorSelection.slot}`);
  } else if (editorSelection.type === "constraint") {
    ids.push("group:constraints");
  } else if (editorSelection.type === "drawOrder") {
    ids.push("group:drawOrder");
  }
  return ids;
}

function revealSelectedInTree(force = false) {
  if (!currentSummary || !editorSelection) return;
  if (!force && (!treeState.autoScroll || lastInteractionScope === "tree")) return;
  const ancestors = collectAncestorNodeIdsForSelection(currentSummary);
  let expandedAny = false;
  for (const id of ancestors) {
    if (collapsedTreeNodes.delete(id)) expandedAny = true;
  }
  if (expandedAny) {
    renderWorkspaceTree(currentSummary);
  }
  const tree = $("#workspaceTree");
  const selectedEl = tree?.querySelector(".tree-item.selected");
  if (selectedEl) {
    selectedEl.scrollIntoView({ block: "nearest", inline: "nearest" });
  }
}

function collectDescendantBranchIds(summary, nodeId) {
  const out = new Set([nodeId]);
  if (!summary) return out;
  const childBonesMap = new Map();
  for (const b of summary.bones ?? []) {
    if (b.parent_index !== null && b.parent_index !== undefined && summary.bones[b.parent_index]) {
      const pName = summary.bones[b.parent_index].name;
      if (!childBonesMap.has(pName)) childBonesMap.set(pName, []);
      childBonesMap.get(pName).push(b);
    }
  }
  const slotsByBone = new Map();
  for (const sl of summary.slots ?? []) {
    if (!slotsByBone.has(sl.bone_name)) slotsByBone.set(sl.bone_name, []);
    slotsByBone.get(sl.bone_name).push(sl);
  }
  const walkBone = boneName => {
    out.add(`bone:${boneName}`);
    for (const sl of slotsByBone.get(boneName) ?? []) {
      out.add(`slot:${sl.name}`);
    }
    for (const cb of childBonesMap.get(boneName) ?? []) {
      walkBone(cb.name);
    }
  };
  if (nodeId === "skeleton:root") {
    for (const b of summary.bones ?? []) out.add(`bone:${b.name}`);
    for (const sl of summary.slots ?? []) out.add(`slot:${sl.name}`);
    for (const g of ["group:drawOrder", "group:constraints", "group:events", "group:skins", "group:animations", "group:images"]) {
      out.add(g);
    }
  } else if (nodeId.startsWith("bone:")) {
    walkBone(nodeId.slice(5));
  }
  return out;
}

function toggleRecursiveExpandNode(nodeId) {
  if (!currentSummary) return;
  const allIds = collectDescendantBranchIds(currentSummary, nodeId);
  const shouldExpand = collapsedTreeNodes.has(nodeId);
  for (const id of allIds) {
    if (shouldExpand) collapsedTreeNodes.delete(id);
    else collapsedTreeNodes.add(id);
  }
  renderWorkspaceTree(currentSummary);
}

function expandOrCollapseTree(expand, forceAll = false) {
  if (!currentSummary) return;
  const targetNodeIds = new Set();
  if (!forceAll && editorSelection) {
    if (editorSelection.type === "bone") {
      for (const bName of selectedBoneNames) {
        for (const id of collectDescendantBranchIds(currentSummary, `bone:${bName}`)) targetNodeIds.add(id);
      }
    } else if (editorSelection.type === "slot") {
      targetNodeIds.add(`slot:${editorSelection.key}`);
    } else if (editorSelection.type === "drawOrder") {
      targetNodeIds.add("group:drawOrder");
    } else if (editorSelection.type === "constraint") {
      targetNodeIds.add("group:constraints");
    }
  }
  if (!targetNodeIds.size) {
    for (const id of collectDescendantBranchIds(currentSummary, "skeleton:root")) {
      if (!expand && id === "skeleton:root") continue;
      targetNodeIds.add(id);
    }
  }
  for (const id of targetNodeIds) {
    if (expand) collapsedTreeNodes.delete(id);
    else collapsedTreeNodes.add(id);
  }
  renderWorkspaceTree(currentSummary);
}

function hasAnyTreeFilterActive() {
  return Boolean(
    treeState.hideBones
    || treeState.hideSlots
    || treeState.hideAttachments
    || treeState.hideDrawOrder
    || treeState.hideConstraints
    || treeState.hideEvents
    || treeState.hideSkins
    || treeState.hideAnimations
    || treeState.hideImages,
  );
}

function syncTreeToolbarUi() {
  const backBtn = $("#treeHistoryBackBtn");
  const fwdBtn = $("#treeHistoryFwdBtn");
  if (backBtn) backBtn.disabled = treeState.selectionHistoryIndex <= 0;
  if (fwdBtn) fwdBtn.disabled = treeState.selectionHistoryIndex < 0
    || treeState.selectionHistoryIndex >= treeState.selectionHistory.length - 1;

  const activeFilters = treeState.filtersEnabled;
  const bindToggle = (id, flag) => {
    const el = $(id);
    if (!el) return;
    el.classList.toggle("active", Boolean(activeFilters && flag));
    el.setAttribute("aria-pressed", String(Boolean(flag)));
  };
  bindToggle("#treeHideBonesBtn", treeState.hideBones);
  bindToggle("#treeHideSlotsBtn", treeState.hideSlots);
  bindToggle("#treeHideAttachmentsBtn", treeState.hideAttachments);

  const filterBtn = $("#treeFilterMenuBtn");
  if (filterBtn) {
    const anyFilter = hasAnyTreeFilterActive();
    filterBtn.classList.toggle("filter-active", anyFilter && treeState.filtersEnabled);
    filterBtn.classList.toggle("filter-paused", anyFilter && !treeState.filtersEnabled);
  }
  for (const chk of document.querySelectorAll("input[data-tree-filter]")) {
    const k = chk.dataset.treeFilter;
    chk.checked = Boolean(treeState[k]);
  }
  const autoScrollBtn = $("#treeAutoScrollBtn");
  if (autoScrollBtn) {
    autoScrollBtn.classList.toggle("active", treeState.autoScroll);
    autoScrollBtn.setAttribute("aria-pressed", String(treeState.autoScroll));
  }
  const searchFilterBtn = $("#treeSearchFilterBtn");
  if (searchFilterBtn) {
    searchFilterBtn.classList.toggle("active", treeState.textSearchFilters);
    searchFilterBtn.setAttribute("aria-pressed", String(treeState.textSearchFilters));
  }
  if ($("#treeOptSearchFilters")) $("#treeOptSearchFilters").checked = treeState.textSearchFilters;
  if ($("#treeOptAutoScroll")) $("#treeOptAutoScroll").checked = treeState.autoScroll;
  const clearBtn = $("#treeSearchClearBtn");
  if (clearBtn) clearBtn.classList.toggle("hidden", !treeState.searchQuery);
  const hdrVis = $("#treeHeaderVisBtn");
  if (hdrVis) {
    const anyHidden = treeState.hiddenSkeleton || treeState.hiddenBones.size > 0 || treeState.hiddenSlots.size > 0;
    hdrVis.classList.toggle("has-hidden", anyHidden);
  }
}

function createTreeIconSvg(kind, color = "#9b9b9b") {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("aria-hidden", "true");
  svg.classList.add("tree-icon-svg");

  if (kind === "skeleton") {
    const head = document.createElementNS(ns, "circle");
    head.setAttribute("cx", "8");
    head.setAttribute("cy", "3.1");
    head.setAttribute("r", "1.7");
    head.setAttribute("fill", "#eef1f7");
    const body = document.createElementNS(ns, "path");
    body.setAttribute("d", "M4.4 6.2h7.2M8 5.2v4.6M8 9.8l-2.3 4.3M8 9.8l2.3 4.3M5.3 6.2l-.9 3.2M10.7 6.2l.9 3.2");
    body.setAttribute("fill", "none");
    body.setAttribute("stroke", "#eef1f7");
    body.setAttribute("stroke-width", "1.4");
    body.setAttribute("stroke-linecap", "round");
    svg.append(head, body);
    return svg;
  }
  if (kind === "bone-cross") {
    const arms = document.createElementNS(ns, "path");
    arms.setAttribute("d", "M8 2.2v3.2M8 10.6v3.2M2.2 8h3.2M10.6 8h3.2");
    arms.setAttribute("fill", "none");
    arms.setAttribute("stroke", color);
    arms.setAttribute("stroke-width", "2.1");
    arms.setAttribute("stroke-linecap", "square");
    const outline = document.createElementNS(ns, "circle");
    outline.setAttribute("cx", "8");
    outline.setAttribute("cy", "8");
    outline.setAttribute("r", "1.1");
    outline.setAttribute("fill", "#272a30");
    svg.append(arms, outline);
    return svg;
  }
  if (kind === "bone" || kind === "bone-wedge") {
    const body = document.createElementNS(ns, "path");
    body.setAttribute("d", "M2.7 13.3L12.7 2.4L13.5 3.2L6.6 13.6L3.6 14.1Z");
    body.setAttribute("fill", color);
    body.setAttribute("stroke", "#24262c");
    body.setAttribute("stroke-width", "0.95");
    body.setAttribute("stroke-linejoin", "round");
    svg.append(body);
    return svg;
  }
  if (kind === "slot") {
    const outer = document.createElementNS(ns, "circle");
    outer.setAttribute("cx", "8");
    outer.setAttribute("cy", "8");
    outer.setAttribute("r", "5.1");
    outer.setAttribute("fill", "#4e5159");
    outer.setAttribute("stroke", "#d7dce8");
    outer.setAttribute("stroke-width", "1.45");
    const inner = document.createElementNS(ns, "circle");
    inner.setAttribute("cx", "8");
    inner.setAttribute("cy", "8");
    inner.setAttribute("r", "2.2");
    inner.setAttribute("fill", "#f0f3f9");
    svg.append(outer, inner);
    return svg;
  }
  if (kind === "mesh" || kind === "linkedmesh") {
    const edge = document.createElementNS(ns, "path");
    edge.setAttribute("d", "M2.8 2.8h10.4v10.4H2.8z");
    edge.setAttribute("fill", "rgba(38, 178, 198, 0.16)");
    edge.setAttribute("stroke", "#39d9ea");
    edge.setAttribute("stroke-width", "1.15");
    const tri = document.createElementNS(ns, "path");
    tri.setAttribute("d", "M2.8 2.8 13.2 13.2M8 2.8 2.8 13.2M8 2.8 13.2 8M2.8 8 13.2 8");
    tri.setAttribute("stroke", "#e38b3b");
    tri.setAttribute("stroke-width", "1.05");
    svg.append(edge, tri);
    for (const [cx, cy] of [[2.8, 2.8], [8, 2.8], [13.2, 2.8], [2.8, 8], [13.2, 8], [2.8, 13.2], [13.2, 13.2]]) {
      const pt = document.createElementNS(ns, "rect");
      pt.setAttribute("x", String(cx - 1.1));
      pt.setAttribute("y", String(cy - 1.1));
      pt.setAttribute("width", "2.2");
      pt.setAttribute("height", "2.2");
      pt.setAttribute("fill", "#47ecff");
      svg.append(pt);
    }
    return svg;
  }
  if (kind === "drawOrder") {
    const b1 = document.createElementNS(ns, "rect");
    b1.setAttribute("x", "2.2");
    b1.setAttribute("y", "6.2");
    b1.setAttribute("width", "7.4");
    b1.setAttribute("height", "7.4");
    b1.setAttribute("rx", "0.8");
    b1.setAttribute("fill", "#5a97d6");
    b1.setAttribute("stroke", "#24374d");
    b1.setAttribute("stroke-width", "1");
    const b2 = document.createElementNS(ns, "rect");
    b2.setAttribute("x", "4.3");
    b2.setAttribute("y", "4.1");
    b2.setAttribute("width", "7.4");
    b2.setAttribute("height", "7.4");
    b2.setAttribute("rx", "0.8");
    b2.setAttribute("fill", "#70aff0");
    b2.setAttribute("stroke", "#24374d");
    b2.setAttribute("stroke-width", "1");
    const b3 = document.createElementNS(ns, "rect");
    b3.setAttribute("x", "6.4");
    b3.setAttribute("y", "2.0");
    b3.setAttribute("width", "7.4");
    b3.setAttribute("height", "7.4");
    b3.setAttribute("rx", "0.8");
    b3.setAttribute("fill", "#8ec4fa");
    b3.setAttribute("stroke", "#24374d");
    b3.setAttribute("stroke-width", "1");
    svg.append(b1, b2, b3);
    return svg;
  }
  if (kind === "ik") {
    const bones = document.createElementNS(ns, "path");
    bones.setAttribute("d", "M3.2 12.6L7.6 4.1L12.6 11.4");
    bones.setAttribute("fill", "none");
    bones.setAttribute("stroke", "#f26b38");
    bones.setAttribute("stroke-width", "1.7");
    bones.setAttribute("stroke-linecap", "round");
    bones.setAttribute("stroke-linejoin", "round");
    const tgt = document.createElementNS(ns, "circle");
    tgt.setAttribute("cx", "3.5");
    tgt.setAttribute("cy", "12.5");
    tgt.setAttribute("r", "1.9");
    tgt.setAttribute("fill", "none");
    tgt.setAttribute("stroke", "#ff9b54");
    tgt.setAttribute("stroke-width", "1.2");
    svg.append(bones, tgt);
    return svg;
  }
  if (kind === "transform") {
    const p = document.createElementNS(ns, "path");
    p.setAttribute("d", "M3.2 12.8L12.8 3.2M9.2 3.2h3.6v3.6M3.2 9.2v3.6h3.6");
    p.setAttribute("fill", "none");
    p.setAttribute("stroke", "#d162e8");
    p.setAttribute("stroke-width", "1.5");
    p.setAttribute("stroke-linecap", "round");
    p.setAttribute("stroke-linejoin", "round");
    svg.append(p);
    return svg;
  }
  if (kind === "path-constraint" || kind === "path") {
    const curve = document.createElementNS(ns, "path");
    curve.setAttribute("d", "M2.5 12.5C5.2 3.5 10.8 12.5 13.5 3.5");
    curve.setAttribute("fill", "none");
    curve.setAttribute("stroke", "#a3e048");
    curve.setAttribute("stroke-width", "1.5");
    curve.setAttribute("stroke-linecap", "round");
    const p1 = document.createElementNS(ns, "circle");
    p1.setAttribute("cx", "2.5");
    p1.setAttribute("cy", "12.5");
    p1.setAttribute("r", "1.6");
    p1.setAttribute("fill", "#d8ff72");
    const p2 = document.createElementNS(ns, "circle");
    p2.setAttribute("cx", "13.5");
    p2.setAttribute("cy", "3.5");
    p2.setAttribute("r", "1.6");
    p2.setAttribute("fill", "#d8ff72");
    svg.append(curve, p1, p2);
    return svg;
  }
  if (kind === "constraint" || kind === "physics") {
    const link = document.createElementNS(ns, "path");
    link.setAttribute("d", "M3 8h10M8.5 3.5L13 8l-4.5 4.5");
    link.setAttribute("fill", "none");
    link.setAttribute("stroke", "#ffcf5b");
    link.setAttribute("stroke-width", "1.55");
    link.setAttribute("stroke-linecap", "round");
    link.setAttribute("stroke-linejoin", "round");
    svg.append(link);
    return svg;
  }
  if (kind === "event") {
    const flag = document.createElementNS(ns, "path");
    flag.setAttribute("d", "M4 2.5v11M4 3h8.5L10.3 6.2 12.5 9.4H4");
    flag.setAttribute("fill", "#f0a943");
    flag.setAttribute("stroke", "#f5c570");
    flag.setAttribute("stroke-width", "1.15");
    flag.setAttribute("stroke-linejoin", "round");
    svg.append(flag);
    return svg;
  }
  if (kind === "skin") {
    const mask = document.createElementNS(ns, "path");
    mask.setAttribute("d", "M3 4.2h10v5.4c0 2.6-2.2 4.3-5 4.9-2.8-.6-5-2.3-5-4.9V4.2z");
    mask.setAttribute("fill", "#69b98c");
    mask.setAttribute("stroke", "#bcebd0");
    mask.setAttribute("stroke-width", "1.1");
    svg.append(mask);
    return svg;
  }
  if (kind === "animation") {
    const play = document.createElementNS(ns, "path");
    play.setAttribute("d", "M4.5 3.1L12.7 8l-8.2 4.9z");
    play.setAttribute("fill", "#56c9f0");
    play.setAttribute("stroke", "#224d61");
    play.setAttribute("stroke-width", "0.9");
    svg.append(play);
    return svg;
  }
  if (kind === "images" || kind === "folder") {
    const folder = document.createElementNS(ns, "path");
    folder.setAttribute("d", "M2 4.2h4.2l1.4 1.5H14v7.1H2z");
    folder.setAttribute("fill", "#c9ab63");
    folder.setAttribute("stroke", "#3d331d");
    folder.setAttribute("stroke-width", "0.95");
    svg.append(folder);
    return svg;
  }
  if (kind === "boundingbox") {
    const poly = document.createElementNS(ns, "polygon");
    poly.setAttribute("points", "8,2.2 13.5,6.2 11.4,13.2 4.6,13.2 2.5,6.2");
    poly.setAttribute("fill", "rgba(116, 232, 134, 0.2)");
    poly.setAttribute("stroke", "#67e07a");
    poly.setAttribute("stroke-width", "1.3");
    svg.append(poly);
    return svg;
  }
  if (kind === "clipping") {
    const clip = document.createElementNS(ns, "polygon");
    clip.setAttribute("points", "3,3 13,5 11,13 4,11");
    clip.setAttribute("fill", "rgba(232, 92, 174, 0.22)");
    clip.setAttribute("stroke", "#eb6cc0");
    clip.setAttribute("stroke-width", "1.3");
    svg.append(clip);
    return svg;
  }
  if (kind === "point") {
    const p = document.createElementNS(ns, "path");
    p.setAttribute("d", "M8 2.5v11M2.5 8h11");
    p.setAttribute("stroke", "#f2dd5e");
    p.setAttribute("stroke-width", "1.4");
    const c = document.createElementNS(ns, "circle");
    c.setAttribute("cx", "8");
    c.setAttribute("cy", "8");
    c.setAttribute("r", "2.4");
    c.setAttribute("fill", "none");
    c.setAttribute("stroke", "#f2dd5e");
    c.setAttribute("stroke-width", "1.2");
    svg.append(p, c);
    return svg;
  }
  if (kind === "key") {
    const p = document.createElementNS(ns, "path");
    p.setAttribute("d", "M5.6 5.2a3.4 3.4 0 1 1 2.5 5.7l1.1 1.1h1.7v1.7h1.8V15h1.8v-2.1L8.9 7.3a3.4 3.4 0 0 1-3.3-2.1zm-.9-.9a1.4 1.4 0 1 0 2 2 1.4 1.4 0 0 0-2-2z");
    p.setAttribute("fill", "currentColor");
    svg.append(p);
    return svg;
  }
  if (kind === "paperclip") {
    const clip = document.createElementNS(ns, "path");
    clip.setAttribute("d", "M11.6 5.2 6.4 10.4a1.6 1.6 0 0 1-2.3-2.3l5.6-5.6a2.6 2.6 0 0 1 3.7 3.7L7.3 12.3a3.6 3.6 0 0 1-5.1-5.1L7.3 2");
    clip.setAttribute("fill", "none");
    clip.setAttribute("stroke", "currentColor");
    clip.setAttribute("stroke-width", "1.35");
    clip.setAttribute("stroke-linecap", "round");
    svg.append(clip);
    return svg;
  }
  // Default region / image attachment icon
  const frame = document.createElementNS(ns, "rect");
  frame.setAttribute("x", "2.2");
  frame.setAttribute("y", "2.6");
  frame.setAttribute("width", "11.6");
  frame.setAttribute("height", "10.8");
  frame.setAttribute("rx", "1.4");
  frame.setAttribute("fill", "#357f8e");
  frame.setAttribute("stroke", "#9fe3f0");
  frame.setAttribute("stroke-width", "1.1");
  const hill = document.createElementNS(ns, "path");
  hill.setAttribute("d", "M3 12.2 6.2 8.2l2.3 2.5 1.8-1.9 2.7 3.4z");
  hill.setAttribute("fill", "#8ce4c9");
  const sun = document.createElementNS(ns, "circle");
  sun.setAttribute("cx", "10.8");
  sun.setAttribute("cy", "5.5");
  sun.setAttribute("r", "1.2");
  sun.setAttribute("fill", "#fff4c2");
  svg.append(frame, hill, sun);
  return svg;
}

function collectSlotAttachments(summary, slot) {
  const allEntries = summary.skin_attachments ?? [];
  const activeSet = new Set(["default", ...activeSkinNames]);
  const slotEntries = allEntries.filter(e => e.slot_name === slot.name);
  const picked = [];
  const seenNames = new Set();

  const pushUnique = entry => {
    if (seenNames.has(entry.attachment_name)) return;
    seenNames.add(entry.attachment_name);
    picked.push({
      slot: slot.name,
      name: entry.attachment_name,
      kind: entry.attachment_type || "region",
      skin: entry.skin_name,
    });
  };

  for (const e of slotEntries) {
    if (e.skin_name === "default") pushUnique(e);
  }
  for (const e of slotEntries) {
    if (activeSet.has(e.skin_name)) pushUnique(e);
  }
  if (slot.attachment_name) {
    const activeMatch = slotEntries.find(e => e.attachment_name === slot.attachment_name);
    if (activeMatch) {
      pushUnique(activeMatch);
    } else if (!seenNames.has(slot.attachment_name)) {
      const isMesh = Boolean(findMeshInfoForAttachment(slot.name, slot.attachment_name));
      seenNames.add(slot.attachment_name);
      picked.push({
        slot: slot.name,
        name: slot.attachment_name,
        kind: isMesh ? "mesh" : "region",
        skin: "default",
      });
    }
  }
  if (picked.length === 0) {
    for (const e of slotEntries) pushUnique(e);
  }
  return picked;
}

function renderWorkspaceTree(summary) {
  const tree = $("#workspaceTree");
  if (!tree) return;
  tree.replaceChildren();
  syncTreeToolbarUi();
  const isEmpty = !summary
    || (!summary.bones.length && !summary.slots.length && !summary.constraints.length && !summary.meshes.length);
  tree.classList.toggle("empty-state", isEmpty);
  if (isEmpty) {
    tree.textContent = "Import a Spine folder from File > Import Data (Ctrl+I).";
    return;
  }

  tree.onclick = event => {
    lastInteractionScope = "tree";
    if (!event.target.closest(".tree-item")
        && !event.target.closest(".tree-toggle")
        && !event.target.closest(".tree-vis-dot")
        && !event.target.closest(".tree-key-btn")
        && !event.target.closest(".tree-constraint-badge")
        && !event.target.closest(".tree-do-move-btn")) {
      selectBone(null);
    }
  };

  const query = treeState.searchQuery.trim().toLowerCase();
  const filterBySearch = Boolean(query && treeState.textSearchFilters);
  const filtersOn = treeState.filtersEnabled;
  const hideBones = filtersOn && treeState.hideBones;
  const hideSlots = filtersOn && treeState.hideSlots;
  const hideAttachments = filtersOn && treeState.hideAttachments;
  const hideDrawOrder = filtersOn && treeState.hideDrawOrder;
  const hideConstraints = filtersOn && treeState.hideConstraints;
  const hideEvents = filtersOn && treeState.hideEvents;
  const hideSkins = filtersOn && treeState.hideSkins;
  const hideAnimations = filtersOn && treeState.hideAnimations;
  const hideImages = filtersOn && treeState.hideImages;

  const childBonesMap = new Map();
  const rootBones = [];
  for (let i = 0; i < summary.bones.length; i++) {
    const b = summary.bones[i];
    if (b.parent_index !== null && b.parent_index !== undefined && summary.bones[b.parent_index]) {
      const pName = summary.bones[b.parent_index].name;
      if (!childBonesMap.has(pName)) childBonesMap.set(pName, []);
      childBonesMap.get(pName).push(b);
    } else {
      rootBones.push(b);
    }
  }

  const slotByName = new Map(summary.slots.map(s => [s.name, s]));
  const slotsByBone = new Map();
  const orphanSlots = [];
  const boneNames = new Set(summary.bones.map(b => b.name));
  for (const slot of summary.slots) {
    if (boneNames.has(slot.bone_name)) {
      if (!slotsByBone.has(slot.bone_name)) slotsByBone.set(slot.bone_name, []);
      slotsByBone.get(slot.bone_name).push(slot);
    } else {
      orphanSlots.push(slot);
    }
  }

  const boneConstraintBadges = new Map();
  for (const c of summary.constraints ?? []) {
    const refs = new Set(c.bones ?? []);
    if (c.target && boneNames.has(c.target)) refs.add(c.target);
    for (const bName of refs) {
      if (!boneConstraintBadges.has(bName)) boneConstraintBadges.set(bName, []);
      boneConstraintBadges.get(bName).push(c);
    }
  }

  const activeDrawOrderB2T = getActiveDrawOrderBottomToTop(summary);
  const drawOrderTopToBottom = [...activeDrawOrderB2T].reverse();

  // Build logical node descriptors so search filtering can preserve matching ancestors cleanly
  const buildAttachmentNode = (slot, att) => {
    const activeAtt = getEffectiveSlotAttachmentName(slot, summary);
    const isActive = activeAtt === att.name;
    return {
      nodeId: `att:${att.slot}:${att.name}`,
      kind: "attachment",
      key: `${att.slot}:${att.name}`,
      label: att.name,
      iconKind: att.kind,
      dimmed: !isActive,
      visMode: "attachment",
      visActive: isActive,
      onVisClick: () => toggleAttachmentActiveFromTree(slot, att),
      onClick: () => selectAttachment(att),
      children: [],
    };
  };

  const buildSlotNode = (slot, { inDrawOrder = false, doIndex = -1, doTotal = 0 } = {}) => {
    const atts = (inDrawOrder || hideAttachments) ? [] : collectSlotAttachments(summary, slot);
    const visDirect = !treeState.hiddenSlots.has(slot.name);
    const visEffective = isSlotVisibleInTree(slot.name, summary);
    return {
      nodeId: inDrawOrder ? `draworder-slot:${slot.name}` : `slot:${slot.name}`,
      kind: "slot",
      key: slot.name,
      label: slot.name,
      iconKind: "slot",
      inDrawOrder,
      doIndex,
      doTotal,
      visMode: "toggle",
      visVisible: visDirect && visEffective,
      visInheritedHidden: visDirect && !visEffective,
      onVisClick: () => {
        if (treeState.hiddenSlots.has(slot.name)) treeState.hiddenSlots.delete(slot.name);
        else treeState.hiddenSlots.add(slot.name);
        renderWorkspaceTree(currentSummary);
        drawFrame(lastBatches);
      },
      keyState: (!inDrawOrder && poseMode === "animate" && currentSummary?.editable)
        ? (isSlotAttachmentKeyedAtTime(slot.name, summary) ? "keyed" : "unkeyed")
        : null,
      keyTitle: `Key attachment for slot "${slot.name}"`,
      onKeyClick: () => keySlotAttachmentAtCurrentFrame(slot),
      onClick: () => selectSlot(slot),
      children: atts.map(att => buildAttachmentNode(slot, att)),
    };
  };

  const buildBoneNode = bone => {
    const childBones = childBonesMap.get(bone.name) ?? [];
    const childSlots = slotsByBone.get(bone.name) ?? [];
    const boneColor = parseBoneColor(bone.color, 1.0) || "#c7ccd6";
    const isZeroLen = (bone.length ?? 0) <= 0.001;
    const visDirect = !treeState.hiddenBones.has(bone.name);
    const visEffective = isBoneVisibleInTree(bone.name, summary);
    const children = [];
    if (!hideSlots) {
      for (const sl of childSlots) children.push(buildSlotNode(sl));
    } else if (!hideAttachments) {
      for (const sl of childSlots) {
        for (const att of collectSlotAttachments(summary, sl)) {
          children.push(buildAttachmentNode(sl, att));
        }
      }
    }
    for (const cb of childBones) children.push(buildBoneNode(cb));
    return {
      nodeId: `bone:${bone.name}`,
      kind: "bone",
      key: bone.name,
      label: bone.name,
      iconKind: isZeroLen ? "bone-cross" : "bone-wedge",
      iconColor: boneColor,
      badges: boneConstraintBadges.get(bone.name) ?? [],
      visMode: "toggle",
      visVisible: visDirect && visEffective,
      visInheritedHidden: visDirect && !visEffective,
      onVisClick: () => {
        if (treeState.hiddenBones.has(bone.name)) treeState.hiddenBones.delete(bone.name);
        else treeState.hiddenBones.add(bone.name);
        renderWorkspaceTree(currentSummary);
        drawFrame(lastBatches);
      },
      onVisRightClick: () => {
        const descendants = [];
        const walk = bName => {
          descendants.push(bName);
          for (const cb of childBonesMap.get(bName) ?? []) walk(cb.name);
        };
        walk(bone.name);
        const makeHidden = !treeState.hiddenBones.has(bone.name);
        for (const bn of descendants) {
          if (makeHidden) treeState.hiddenBones.add(bn);
          else treeState.hiddenBones.delete(bn);
        }
        renderWorkspaceTree(currentSummary);
        drawFrame(lastBatches);
      },
      onClick: event => {
        const mode = event.shiftKey ? "range" : (event.ctrlKey || event.metaKey) ? "toggle" : "replace";
        selectBone(bone, { mode });
      },
      children,
    };
  };

  const skeletonChildren = [];
  if (!hideBones) {
    for (const rb of rootBones) skeletonChildren.push(buildBoneNode(rb));
    if (!hideSlots) {
      for (const orphan of orphanSlots) skeletonChildren.push(buildSlotNode(orphan));
    }
  } else if (!hideSlots) {
    // Per Spine Tree docs: hiding bones displays slots directly under skeleton in active Draw Order.
    for (const slotName of drawOrderTopToBottom) {
      const sl = slotByName.get(slotName);
      if (sl) skeletonChildren.push(buildSlotNode(sl));
    }
  } else if (!hideAttachments) {
    for (const slotName of drawOrderTopToBottom) {
      const sl = slotByName.get(slotName);
      if (!sl) continue;
      for (const att of collectSlotAttachments(summary, sl)) {
        skeletonChildren.push(buildAttachmentNode(sl, att));
      }
    }
  }

  if (!hideDrawOrder && summary.slots.length > 0) {
    const doKeyState = getDrawOrderKeyState(summary);
    skeletonChildren.push({
      nodeId: "group:drawOrder",
      kind: "drawOrder",
      key: "drawOrder",
      label: "Draw Order",
      iconKind: "drawOrder",
      isDrawOrderHeader: true,
      visMode: "none",
      keyState: doKeyState,
      keyTitle: poseMode === "animate"
        ? (doKeyState === "modified"
          ? "Draw Order modified — click to key at current frame"
          : (doKeyState === "keyed"
            ? "Draw Order keyed at current frame (click to update)"
            : "Click to key Draw Order at current frame"))
        : "Switch to Animate mode to key Draw Order",
      onKeyClick: () => keyCurrentDrawOrder(),
      onClick: () => selectDrawOrder(),
      children: drawOrderTopToBottom.map((slotName, idx) => {
        const sl = slotByName.get(slotName);
        return sl ? buildSlotNode(sl, { inDrawOrder: true, doIndex: idx, doTotal: drawOrderTopToBottom.length }) : null;
      }).filter(Boolean),
    });
  }

  if (!hideConstraints) {
    skeletonChildren.push({
      nodeId: "group:constraints",
      kind: "group",
      key: "constraints",
      label: "Constraints",
      subLabel: summary.constraints.length ? `(${summary.constraints.length})` : "",
      iconKind: "constraint",
      visMode: "none",
      onClick: () => {
        if (collapsedTreeNodes.has("group:constraints")) collapsedTreeNodes.delete("group:constraints");
        else collapsedTreeNodes.add("group:constraints");
        renderWorkspaceTree(currentSummary);
      },
      children: (summary.constraints ?? []).map(c => ({
        nodeId: `constraint:${c.id}`,
        kind: "constraint",
        key: c.id,
        label: c.name,
        subLabel: c.kind.toUpperCase(),
        iconKind: c.kind === "path" ? "path-constraint" : c.kind,
        visMode: "none",
        onClick: () => selectConstraint(c),
        children: [],
      })),
    });
  }

  if (!hideEvents) {
    const events = summary.events ?? [];
    skeletonChildren.push({
      nodeId: "group:events",
      kind: "group",
      key: "events",
      label: "Events",
      subLabel: events.length ? `(${events.length})` : "",
      iconKind: "event",
      visMode: "none",
      onClick: () => {
        if (collapsedTreeNodes.has("group:events")) collapsedTreeNodes.delete("group:events");
        else collapsedTreeNodes.add("group:events");
        renderWorkspaceTree(currentSummary);
      },
      children: events.map(ev => ({
        nodeId: `event:${ev.name}`,
        kind: "event",
        key: ev.name,
        label: ev.name,
        iconKind: "event",
        visMode: "none",
        onClick: () => {
          $("#workspaceSelection").textContent = `Event · ${ev.name}`;
        },
        children: [],
      })),
    });
  }

  if (!hideSkins) {
    const skins = summary.skins ?? [];
    skeletonChildren.push({
      nodeId: "group:skins",
      kind: "group",
      key: "skins",
      label: "Skins",
      subLabel: skins.length ? `(${skins.length})` : "",
      iconKind: "skin",
      visMode: "none",
      onClick: () => {
        if (collapsedTreeNodes.has("group:skins")) collapsedTreeNodes.delete("group:skins");
        else collapsedTreeNodes.add("group:skins");
        renderWorkspaceTree(currentSummary);
      },
      children: skins.map(sk => {
        const isDefault = sk.name === "default";
        const isOn = isDefault || activeSkinNames.has(sk.name);
        return {
          nodeId: `skin:${sk.name}`,
          kind: "skin",
          key: sk.name,
          label: sk.name,
          iconKind: "skin",
          visMode: "skin",
          visActive: isOn,
          onVisClick: () => {
            if (isDefault) return;
            if (activeSkinNames.has(sk.name)) activeSkinNames.delete(sk.name);
            else activeSkinNames.add(sk.name);
            applyActiveSkins().then(() => {
              renderSkinList(currentSummary);
              renderWorkspaceTree(currentSummary);
            });
          },
          onClick: () => {
            if (isDefault) return;
            if (activeSkinNames.has(sk.name)) activeSkinNames.delete(sk.name);
            else activeSkinNames.add(sk.name);
            applyActiveSkins().then(() => {
              renderSkinList(currentSummary);
              renderWorkspaceTree(currentSummary);
            });
          },
          children: [],
        };
      }),
    });
  }

  if (!hideAnimations) {
    const anims = summary.animations ?? [];
    skeletonChildren.push({
      nodeId: "group:animations",
      kind: "group",
      key: "animations",
      label: "Animations",
      subLabel: anims.length ? `(${anims.length})` : "",
      iconKind: "animation",
      visMode: "none",
      onClick: () => {
        if (collapsedTreeNodes.has("group:animations")) collapsedTreeNodes.delete("group:animations");
        else collapsedTreeNodes.add("group:animations");
        renderWorkspaceTree(currentSummary);
      },
      children: anims.map(anim => ({
        nodeId: `anim:${anim.name}`,
        kind: "animation",
        key: anim.name,
        label: anim.name,
        iconKind: "animation",
        dimmed: elements.workspaceAnimation?.value !== anim.name,
        visMode: "none",
        onClick: async () => {
          if (elements.workspaceAnimation) {
            elements.workspaceAnimation.value = anim.name;
            elements.workspaceAnimation.dispatchEvent(new Event("change", { bubbles: true }));
          }
          if (poseMode !== "animate") {
            await setPoseMode("animate", true);
          }
          renderWorkspaceTree(currentSummary);
        },
        children: [],
      })),
    });
  }

  if (!hideImages) {
    const textures = summary.textures ?? [];
    skeletonChildren.push({
      nodeId: "group:images",
      kind: "group",
      key: "images",
      label: "Images",
      subLabel: summary.images_path || (textures.length ? `(${textures.length})` : ""),
      iconKind: "images",
      visMode: "none",
      onClick: () => {
        if (collapsedTreeNodes.has("group:images")) collapsedTreeNodes.delete("group:images");
        else collapsedTreeNodes.add("group:images");
        renderWorkspaceTree(currentSummary);
      },
      children: textures.map((texPath, idx) => {
        const base = String(texPath).split(/[\\/]/).pop() || `page_${idx}.png`;
        return {
          nodeId: `image:${idx}:${base}`,
          kind: "image",
          key: base,
          label: base,
          iconKind: "region",
          visMode: "none",
          onClick: () => {
            $("#workspaceSelection").textContent = `Image · ${base}`;
          },
          children: [],
        };
      }),
    });
  }

  const rootNode = {
    nodeId: "skeleton:root",
    kind: "skeleton",
    key: summary.skeleton_name || "skeleton",
    label: summary.skeleton_name || "skeleton",
    iconKind: "skeleton",
    visMode: "toggle",
    visVisible: !treeState.hiddenSkeleton,
    visInheritedHidden: false,
    onVisClick: () => {
      treeState.hiddenSkeleton = !treeState.hiddenSkeleton;
      renderWorkspaceTree(currentSummary);
      drawFrame(lastBatches);
    },
    onClick: () => clearEditorSelection(),
    children: skeletonChildren,
  };

  // Search filtering & match collection
  const matchesList = [];
  const annotateSearch = (node, ancestorMatched) => {
    const selfHit = Boolean(query) && node.label.toLowerCase().includes(query);
    let anyChildHit = false;
    for (const ch of node.children ?? []) {
      if (annotateSearch(ch, ancestorMatched || selfHit)) anyChildHit = true;
    }
    node._selfHit = selfHit;
    node._keep = !filterBySearch || selfHit || anyChildHit || ancestorMatched || node.nodeId === "skeleton:root";
    node._forceExpand = Boolean(query && anyChildHit);
    return selfHit || anyChildHit;
  };
  annotateSearch(rootNode, false);

  const renderNode = (node, depth) => {
    if (!node._keep) return;
    const visibleChildren = (node.children ?? []).filter(c => c._keep);
    const hasChildren = visibleChildren.length > 0;
    const isCollapsed = hasChildren && !node._forceExpand && collapsedTreeNodes.has(node.nodeId);

    const row = document.createElement("div");
    row.className = "spine-tree-row";
    row.dataset.nodeId = node.nodeId;
    if (node.isDrawOrderHeader) row.classList.add("is-draworder-header");
    if (node._selfHit) {
      const hitIdx = matchesList.length;
      matchesList.push({ nodeId: node.nodeId, row, kind: node.kind, key: node.key });
      row.classList.add("search-hit");
      if (hitIdx === treeState.searchMatchIndex) row.classList.add("search-current");
    }

    // Col 1: Visibility dot
    const visCell = document.createElement("div");
    visCell.className = "tree-vis-cell";
    if (node.visMode && node.visMode !== "none") {
      const dot = document.createElement("button");
      dot.type = "button";
      dot.className = "tree-vis-dot";
      if (node.visMode === "toggle") {
        if (!node.visVisible && !node.visInheritedHidden) dot.classList.add("is-hidden");
        else if (node.visInheritedHidden) dot.classList.add("is-inherited-hidden");
        dot.title = node.onVisRightClick
          ? "Click to toggle visibility · Right-click to toggle branch recursively"
          : "Click to toggle visibility";
      } else if (node.visMode === "attachment") {
        dot.classList.add(node.visActive ? "is-attachment-active" : "is-attachment-inactive");
        dot.title = node.visActive ? "Active attachment (click to hide)" : "Inactive attachment (click to activate)";
      } else if (node.visMode === "skin") {
        dot.classList.add(node.visActive ? "is-skin-active" : "is-hidden");
        dot.title = node.visActive ? "Skin active (click to toggle)" : "Skin inactive (click to enable)";
      }
      dot.addEventListener("click", event => {
        event.stopPropagation();
        node.onVisClick?.(event);
      });
      if (node.onVisRightClick) {
        dot.addEventListener("contextmenu", event => {
          event.preventDefault();
          event.stopPropagation();
          node.onVisRightClick(event);
        });
      }
      visCell.append(dot);
    }

    // Col 2: Keyframe column
    const keyCell = document.createElement("div");
    keyCell.className = "tree-key-cell";
    if (node.keyState) {
      const keyBtn = document.createElement("button");
      keyBtn.type = "button";
      keyBtn.className = `tree-key-btn state-${node.keyState}`;
      keyBtn.title = node.keyTitle || "Key";
      keyBtn.append(createTreeIconSvg("key"));
      keyBtn.addEventListener("click", event => {
        event.stopPropagation();
        node.onKeyClick?.(event);
      });
      keyCell.append(keyBtn);
    }

    // Col 3: Hierarchy cell
    const hierCell = document.createElement("div");
    hierCell.className = "tree-hier-cell";
    hierCell.style.paddingLeft = `${4 + depth * 14}px`;

    const toggle = document.createElement("button");
    toggle.type = "button";
    toggle.className = `tree-toggle${hasChildren ? "" : " leaf"}`;
    toggle.textContent = isCollapsed ? "▸" : "▾";
    toggle.tabIndex = hasChildren ? 0 : -1;
    toggle.addEventListener("click", event => {
      event.stopPropagation();
      if (collapsedTreeNodes.has(node.nodeId)) collapsedTreeNodes.delete(node.nodeId);
      else collapsedTreeNodes.add(node.nodeId);
      renderWorkspaceTree(currentSummary);
    });

    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = `tree-item${node.dimmed ? " dimmed" : ""}`;
    btn.dataset.kind = node.kind;
    btn.dataset.key = node.key;
    btn.append(createTreeIconSvg(node.iconKind, node.iconColor));
    const textSpan = document.createElement("span");
    textSpan.textContent = node.label;
    btn.append(textSpan);
    if (node.subLabel) {
      const sub = document.createElement("span");
      sub.className = "tree-item-sub";
      sub.textContent = node.subLabel;
      btn.append(sub);
    }
    btn.addEventListener("click", event => {
      event.stopPropagation();
      lastInteractionScope = "tree";
      node.onClick?.(event);
    });
    hierCell.append(toggle, btn);

    // Click anywhere to the left of the icon toggles expand/collapse (per Spine Tree docs)
    hierCell.addEventListener("click", event => {
      if (!hasChildren) return;
      if (event.target === hierCell) {
        event.stopPropagation();
        if (collapsedTreeNodes.has(node.nodeId)) collapsedTreeNodes.delete(node.nodeId);
        else collapsedTreeNodes.add(node.nodeId);
        renderWorkspaceTree(currentSummary);
      }
    });

    // Right-click on expandable row recursively expands/collapses node and children (per Spine Tree docs)
    if (hasChildren) {
      row.addEventListener("contextmenu", event => {
        if (event.target.closest(".tree-vis-dot")) return;
        event.preventDefault();
        event.stopPropagation();
        toggleRecursiveExpandNode(node.nodeId);
      });
    }

    // Right-aligned constraint indicator badges on bone rows (Image 2)
    if (node.badges?.length) {
      const badgesWrap = document.createElement("div");
      badgesWrap.className = "tree-row-badges";
      for (const c of node.badges) {
        const badgeBtn = document.createElement("button");
        badgeBtn.type = "button";
        badgeBtn.className = "tree-constraint-badge";
        badgeBtn.title = `${c.kind.toUpperCase()} Constraint: ${c.name}`;
        badgeBtn.append(createTreeIconSvg(c.kind === "path" ? "path-constraint" : c.kind));
        badgeBtn.addEventListener("click", event => {
          event.stopPropagation();
          selectConstraint(c);
        });
        badgesWrap.append(badgeBtn);
      }
      hierCell.append(badgesWrap);
    }

    // Draw Order slot drag-and-drop & up/down move buttons (Image 3)
    if (node.inDrawOrder) {
      row.draggable = Boolean(currentSummary?.editable);
      row.dataset.drawOrderSlot = node.key;
      row.title = "Drag up/down to change Draw Order (higher draws on top) · + / - keys to nudge";
      const actWrap = document.createElement("div");
      actWrap.className = "tree-draworder-actions";
      const upBtn = document.createElement("button");
      upBtn.type = "button";
      upBtn.className = "tree-do-move-btn";
      upBtn.textContent = "▲";
      upBtn.title = "Draw higher (on top) [+]";
      upBtn.disabled = !currentSummary?.editable || node.doIndex <= 0;
      upBtn.addEventListener("click", event => {
        event.stopPropagation();
        nudgeSlotDrawOrder(node.key, 1);
      });
      const downBtn = document.createElement("button");
      downBtn.type = "button";
      downBtn.className = "tree-do-move-btn";
      downBtn.textContent = "▼";
      downBtn.title = "Draw lower (behind) [-]";
      downBtn.disabled = !currentSummary?.editable || node.doIndex >= node.doTotal - 1;
      downBtn.addEventListener("click", event => {
        event.stopPropagation();
        nudgeSlotDrawOrder(node.key, -1);
      });
      actWrap.append(upBtn, downBtn);
      hierCell.append(actWrap);

      row.addEventListener("dragstart", event => {
        if (!currentSummary?.editable) {
          event.preventDefault();
          return;
        }
        treeState.dragSlotName = node.key;
        row.classList.add("dragging");
        event.dataTransfer.effectAllowed = "move";
        try { event.dataTransfer.setData("text/plain", node.key); } catch (_) {}
      });
      row.addEventListener("dragover", event => {
        if (!treeState.dragSlotName || treeState.dragSlotName === node.key) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = "move";
        const rect = row.getBoundingClientRect();
        const above = (event.clientY - rect.top) < rect.height * 0.5;
        row.classList.toggle("drag-over-above", above);
        row.classList.toggle("drag-over-below", !above);
      });
      row.addEventListener("dragleave", () => {
        row.classList.remove("drag-over-above", "drag-over-below");
      });
      row.addEventListener("drop", event => {
        event.preventDefault();
        const placeAbove = row.classList.contains("drag-over-above");
        row.classList.remove("drag-over-above", "drag-over-below");
        const dragged = treeState.dragSlotName;
        treeState.dragSlotName = null;
        if (!dragged || dragged === node.key) return;
        const nextTop = [...drawOrderTopToBottom];
        const fromIdx = nextTop.indexOf(dragged);
        if (fromIdx < 0) return;
        nextTop.splice(fromIdx, 1);
        let toIdx = nextTop.indexOf(node.key);
        if (toIdx < 0) return;
        if (!placeAbove) toIdx += 1;
        nextTop.splice(toIdx, 0, dragged);
        commitDrawOrderChange([...nextTop].reverse());
      });
      row.addEventListener("dragend", () => {
        treeState.dragSlotName = null;
        row.classList.remove("dragging", "drag-over-above", "drag-over-below");
      });
    }

    row.append(visCell, keyCell, hierCell);
    tree.append(row);

    if (hasChildren && !isCollapsed) {
      for (const child of visibleChildren) {
        renderNode(child, depth + 1);
      }
    }
  };

  renderNode(rootNode, 0);
  treeState.searchMatches = matchesList;
  if (treeState.searchMatchIndex >= matchesList.length) {
    treeState.searchMatchIndex = matchesList.length ? 0 : -1;
  }
  markTreeSelection();
}

function stepTreeSearchMatch(delta) {
  if (!treeState.searchMatches.length) return;
  const len = treeState.searchMatches.length;
  treeState.searchMatchIndex = treeState.searchMatchIndex < 0
    ? (delta >= 0 ? 0 : len - 1)
    : (treeState.searchMatchIndex + delta + len) % len;
  const hit = treeState.searchMatches[treeState.searchMatchIndex];
  for (const r of document.querySelectorAll(".spine-tree-row.search-current")) {
    r.classList.remove("search-current");
  }
  hit.row?.classList.add("search-current");
  hit.row?.scrollIntoView({ block: "nearest", inline: "nearest" });
}

function currentBone() {
  const key = editorSelection?.type === "bone" ? editorSelection.key : selectedBoneName;
  return currentSummary?.bones.find(bone => bone.name === key) ?? null;
}

function selectedValidAttachmentTarget() {
  const selAtt = selectedAttachmentTarget();
  if (!selAtt || !currentSummary) return null;
  const exists = (currentSummary.attachment_details ?? []).some(
    a => a.slot === selAtt.slot && a.name === selAtt.name,
  ) || (currentSummary.skin_attachments ?? []).some(
    a => a.slot_name === selAtt.slot && a.attachment_name === selAtt.name,
  ) || (currentSummary.slots ?? []).some(
    s => s.name === selAtt.slot && s.attachment_name === selAtt.name,
  );
  return exists ? selAtt : null;
}

function isAttachmentTransformEditable(att) {
  if (!att) return false;
  return att.kind === "region"
    || att.kind === "boundingbox"
    || (att.kind === "mesh" && Boolean(att.meshInfo?.editable));
}

function getAttachmentLocalTransformValues(att) {
  if (!att) return null;
  const detail = findAttachmentDetail(att.skin, att.slot, att.name);
  if (att.kind === "region") {
    return {
      x: detail?.x ?? 0,
      y: detail?.y ?? 0,
      rotation: detail?.rotation ?? 0,
      scale_x: detail?.scale_x ?? 1,
      scale_y: detail?.scale_y ?? 1,
    };
  }
  const verts = att.meshInfo?.vertices;
  if (verts?.length) {
    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (const [vx, vy] of verts) {
      minX = Math.min(minX, vx);
      maxX = Math.max(maxX, vx);
      minY = Math.min(minY, vy);
      maxY = Math.max(maxY, vy);
    }
    return {
      x: (minX + maxX) * 0.5,
      y: (minY + maxY) * 0.5,
      rotation: 0,
      scale_x: 1,
      scale_y: 1,
    };
  }
  return { x: 0, y: 0, rotation: 0, scale_x: 1, scale_y: 1 };
}

function updateEditorTools() {
  const canEdit = Boolean(currentSummary?.editable && !previewing);
  const selectedBone = editorSelection?.type === "bone" ? currentBone() : null;
  const selAtt = selectedValidAttachmentTarget();
  const hasTransformTarget = Boolean(selectedBone || selAtt);
  const canUseTransformTools = Boolean(canEdit && hasTransformTarget);
  const canEditTransformFields = Boolean(canEdit && (selectedBone || isAttachmentTransformEditable(selAtt)));
  const canEditMeshVerts = Boolean(canEdit && selAtt?.kind === "mesh" && selAtt.meshInfo?.editable);
  const canAutoMesh = Boolean(canEdit && selAtt && (selAtt.kind === "region" || selAtt.kind === "mesh") && selAtt.meshInfo?.editable !== false);
  const canRemoveMesh = Boolean(canEdit && selAtt && (selAtt.kind === "mesh" || selAtt.kind === "linkedmesh"));
  if (activeTool === "mesh" && !canEditMeshVerts) {
    activeTool = "select";
  }
  if (activeTool === "create-bone" && poseMode !== "setup") {
    activeTool = "select";
  }
  if (["rotate", "move", "scale"].includes(activeTool) && !canUseTransformTools) {
    activeTool = "select";
    hoveredScaleHandle = null;
  }
  if (activeTool !== "scale") {
    hoveredScaleHandle = null;
  }
  for (const button of document.querySelectorAll("button[data-tool]")) {
    if (button.dataset.tool === "mesh") {
      button.disabled = !canEditMeshVerts;
    } else if (button.dataset.tool === "create-bone") {
      button.disabled = !canEdit || poseMode !== "setup";
    } else {
      button.disabled = !currentSummary || (button.dataset.tool !== "select" && !canEdit);
    }
  }
  const autoMeshBtn = $("#autoMeshBtn");
  const deleteMeshBtn = $("#deleteMeshBtn");
  if (autoMeshBtn) autoMeshBtn.disabled = !canAutoMesh;
  if (deleteMeshBtn) deleteMeshBtn.disabled = !canRemoveMesh;
  for (const button of document.querySelectorAll("[data-transform-tool]")) {
    button.disabled = !canUseTransformTools;
  }
  for (const input of document.querySelectorAll("[data-transform-field]")) {
    input.disabled = !canEditTransformFields;
  }
  const transformTitle = $("#transformTitle");
  if (transformTitle) {
    transformTitle.textContent = "Transform";
    transformTitle.title = selectedBone
      ? (selectedBoneNames.size > 1 ? `Transform · ${selectedBone.name} (+${selectedBoneNames.size - 1})` : `Transform · ${selectedBone.name}`)
      : (selAtt ? `Transform · ${selAtt.name}` : "Transform");
  }
  document.querySelectorAll(".transform-row").forEach(row =>
    row.classList.toggle("active", row.dataset.toolRow === activeTool));
  elements.workspaceCanvas.dataset.tool = activeTool;
  for (const button of document.querySelectorAll("button[data-tool]")) {
    const active = button.dataset.tool === activeTool;
    button.classList.toggle("active", active);
    button.setAttribute("aria-pressed", String(active));
  }
  updateMeshEditor();
  updateInspectorPanel();
  updateTransformControls(selectedBone, selAtt);
  updateKeyButtonsState(selectedBone);
  updatePoseModeUi();
}

function setActiveTool(tool) {
  if (tool === "create-bone" && poseMode !== "setup") {
    setMessage("Bones can only be created in Setup mode.", true);
    return;
  }
  if (["rotate", "move", "scale"].includes(tool) && !currentBone() && !selectedValidAttachmentTarget()) {
    setMessage("Select a bone or attachment before using Transform.", true);
    return;
  }
  if (tool === "mesh") {
    const selAtt = selectedAttachmentTarget();
    if (!selAtt || selAtt.kind !== "mesh" || !selAtt.meshInfo?.editable) {
      setMessage(
        selAtt
          ? "Selected attachment is not an unweighted mesh; run Auto Mesh first."
          : "Mesh tool applies only to the selected attachment.",
        true,
      );
      return;
    }
  }
  activeTool = tool;
  hoveredScaleHandle = null;
  updateEditorTools();
  drawFrame(lastBatches);
}

async function runAutoMeshForSelection() {
  const att = selectedAttachmentTarget();
  if (!att || !currentSummary?.editable) {
    setMessage("Select a region or mesh attachment before running Auto Mesh.", true);
    return;
  }
  if (att.kind !== "region" && att.kind !== "mesh") {
    setMessage(`Auto Mesh is not supported for attachment type "${att.kind}".`, true);
    return;
  }
  const readNum = (sel, fallback, min, max) => {
    const n = Math.round(Number($(sel)?.value));
    if (!Number.isFinite(n)) return fallback;
    return Math.max(min, Math.min(max, n));
  };
  try {
    setMessage(`Generating Auto Mesh for "${att.slot} / ${att.name}"...`);
    const summary = await invoke("auto_mesh_attachment", {
      input: requireInput(),
      atlas: selectedAtlas(),
      skin: att.skin,
      slot: att.slot,
      attachment: att.name,
      detail: readNum("#meshParamDetail", 100, 1, 100),
      concavity: readNum("#meshParamConcavity", 20, 0, 100),
      refinement: readNum("#meshParamRefinement", 50, 0, 100),
      alphaThresh: readNum("#meshParamAlpha", 8, 0, 255),
      padding: readNum("#meshParamPadding", 1, 0, 16),
      includeOptionalFields: Boolean($("#meshParamOptional")?.checked),
    });
    attEditMeshExpanded = true;
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    selectAttachment({ slot: att.slot, name: att.name, kind: "mesh", skin: att.skin });
    const meshInfo = findMeshInfoForAttachment(att.slot, att.name, att.skin);
    if (meshInfo?.editable) {
      setActiveTool("mesh");
    }
    setMessage(`Generated Auto Mesh for "${att.name}" (${meshInfo?.vertex_count ?? 0} vertices).`);
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
}

async function removeMeshFromSelection() {
  const att = selectedAttachmentTarget();
  if (!att || !currentSummary?.editable) {
    setMessage("Delete Mesh applies only to the selected attachment.", true);
    return;
  }
  if (att.kind !== "mesh" && att.kind !== "linkedmesh") {
    setMessage("The selected attachment is not a mesh.", true);
    return;
  }
  try {
    const summary = await invoke("remove_attachment_mesh", {
      input: requireInput(),
      atlas: selectedAtlas(),
      skin: att.skin,
      slot: att.slot,
      attachment: att.name,
    });
    if (activeTool === "mesh") activeTool = "select";
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    selectAttachment({ slot: att.slot, name: att.name, kind: "region", skin: att.skin });
    setMessage(`Removed mesh from "${att.name}" and converted back to region.`);
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
}

function updateTransformControls(
  bone = editorSelection?.type === "bone" ? currentBone() : null,
  selAtt = selectedValidAttachmentTarget(),
) {
  let sourceValues = null;
  if (bone) {
    sourceValues = bone;
  } else if (selAtt) {
    if (
      draftAttachmentTransform
      && draftAttachmentTransform.slot === selAtt.slot
      && draftAttachmentTransform.name === selAtt.name
      && draftAttachmentTransform.previewValues
    ) {
      sourceValues = draftAttachmentTransform.previewValues;
    } else {
      sourceValues = getAttachmentLocalTransformValues(selAtt);
    }
  }
  const values = sourceValues
    ? {
        rotation: sourceValues.rotation,
        x: sourceValues.x,
        y: sourceValues.y,
        scale_x: sourceValues.scale_x,
        scale_y: sourceValues.scale_y,
      }
    : null;
  for (const input of document.querySelectorAll("[data-transform-field]")) {
    if (document.activeElement === input) continue;
    const value = values ? values[input.dataset.transformField] : undefined;
    input.value = value !== undefined && Number.isFinite(Number(value))
      ? Number(value).toFixed(3)
      : "";
  }
}

async function applyTransformFields() {
  const bone = editorSelection?.type === "bone" ? currentBone() : null;
  const att = !bone ? selectedValidAttachmentTarget() : null;
  if (!currentSummary?.editable) return;
  const values = Object.fromEntries([...document.querySelectorAll("[data-transform-field]")]
    .map(input => [input.dataset.transformField, Number(input.value)]));
  if (!Object.values(values).every(Number.isFinite)) {
    setMessage("Transform values must be finite numbers.", true);
    updateTransformControls(bone, att);
    return;
  }

  if (!bone && att) {
    if (!isAttachmentTransformEditable(att)) {
      setMessage(`Attachment type "${att.kind}" does not support Transform editing.`, true);
      updateTransformControls(null, att);
      return;
    }
    const base = getAttachmentLocalTransformValues(att);
    const dx = values.x - base.x;
    const dy = values.y - base.y;
    const dRot = values.rotation - base.rotation;
    const scaleFx = Math.abs(base.scale_x) > 1e-6 ? values.scale_x / base.scale_x : values.scale_x;
    const scaleFy = Math.abs(base.scale_y) > 1e-6 ? values.scale_y / base.scale_y : values.scale_y;
    try {
      const summary = await invoke("apply_attachment_transform", {
        input: requireInput(),
        atlas: selectedAtlas(),
        skin: att.skin,
        slot: att.slot,
        attachment: att.name,
        dx,
        dy,
        dRot,
        scaleFx,
        scaleFy,
        pivotX: base.x,
        pivotY: base.y,
      });
      renderSummary(summary);
      await refreshWorkspacePose(summary.source);
      selectAttachment(att);
      setMessage(`Updated Transform for attachment "${att.name}".`);
    } catch (error) {
      setMessage(String(error), true);
      updateTransformControls(null, att);
    }
    return;
  }

  const selectedList = selectedBoneObjects();
  const targetBones = selectedList.length ? selectedList : (bone ? [bone] : []);
  if (!bone || !targetBones.length) return;

  const rotChanged = Math.abs(values.rotation - bone.rotation) > 1e-4;
  const xChanged = Math.abs(values.x - bone.x) > 1e-4;
  const yChanged = Math.abs(values.y - bone.y) > 1e-4;
  const sxChanged = Math.abs(values.scale_x - bone.scale_x) > 1e-4;
  const syChanged = Math.abs(values.scale_y - bone.scale_y) > 1e-4;
  const dRot = values.rotation - bone.rotation;
  const dx = values.x - bone.x;
  const dy = values.y - bone.y;
  const hasBaseSx = Math.abs(bone.scale_x) > 1e-6;
  const hasBaseSy = Math.abs(bone.scale_y) > 1e-6;
  const sxRatio = hasBaseSx ? values.scale_x / bone.scale_x : 1;
  const syRatio = hasBaseSy ? values.scale_y / bone.scale_y : 1;
  const sxDelta = values.scale_x - bone.scale_x;
  const syDelta = values.scale_y - bone.scale_y;

  const transforms = targetBones.map(item => (item.name === bone.name
    ? {
        bone: item.name,
        x: values.x,
        y: values.y,
        rotation: values.rotation,
        scale_x: values.scale_x,
        scale_y: values.scale_y,
      }
    : {
        bone: item.name,
        x: xChanged ? item.x + dx : item.x,
        y: yChanged ? item.y + dy : item.y,
        rotation: rotChanged ? item.rotation + dRot : item.rotation,
        scale_x: sxChanged ? (hasBaseSx ? item.scale_x * sxRatio : item.scale_x + sxDelta) : item.scale_x,
        scale_y: syChanged ? (hasBaseSy ? item.scale_y * syRatio : item.scale_y + syDelta) : item.scale_y,
      }));

  if (poseMode === "animate") {
    const changedProps = [];
    if (rotChanged) changedProps.push("rotate");
    if (xChanged || yChanged) changedProps.push("translate");
    if (sxChanged || syChanged) changedProps.push("scale");
    try {
      const rawAnim = elements.workspaceAnimation?.value || null;
      const anim = rawAnim && rawAnim !== "__new__" ? rawAnim : null;
      const frame = await invoke("preview_pose_bone_transforms", {
        input: requireInput(),
        atlas: selectedAtlas(),
        animation: anim,
        time: anim ? timelineCurrentTime : null,
        transforms,
      });
      if (frame?.bones) syncSummaryBones(frame.bones);
      lastBatches = frame.batches;
      drawFrame(lastBatches);
      if (autoKeyEnabled && anim && changedProps.length > 0) {
        await saveMultipleBoneKeyframeProps(
          transforms.map(t => ({
            boneState: {
              name: t.bone,
              x: t.x,
              y: t.y,
              rotation: t.rotation,
              scale_x: t.scale_x,
              scale_y: t.scale_y,
            },
            props: changedProps,
          })),
          { auto: true },
        );
        return;
      }
      for (const t of transforms) {
        for (const prop of changedProps) markDirtyBoneProp(t.bone, prop);
      }
      updateTransformControls(currentBone());
      updateKeyButtonsState(currentBone());
      setMessage(
        transforms.length > 1
          ? `Adjusted pose for ${transforms.length} bones (click the Key icon to save keyframes).`
          : `Adjusted pose for "${bone.name}" (click the Key icon to save keyframes).`,
      );
    } catch (error) {
      setMessage(String(error), true);
      updateTransformControls(bone);
    }
    return;
  }
  const preservedNames = targetBones.map(b => b.name);
  try {
    const summary = await invoke("apply_bone_transforms", {
      input: requireInput(),
      atlas: selectedAtlas(),
      transforms,
    });
    renderSummary(summary);
    await renderSetupPose(summary.source);
    restoreBoneSelection(preservedNames, bone.name);
    setMessage(
      transforms.length > 1
        ? `Updated Transform for ${transforms.length} bones.`
        : `Updated Transform for "${bone.name}".`,
    );
  } catch (error) {
    setMessage(String(error), true);
    updateTransformControls(bone);
  }
}

function hexToRgb(hex) {
  return [1, 3, 5].map(index => parseInt(hex.slice(index, index + 2), 16) / 255);
}

function updateSlotEditor() {
  const slotKey = editorSelection?.type === "slot" ? editorSelection.key : selectedSlotName;
  const slot = currentSummary?.slots.find(item => item.name === slotKey) ?? null;
  $("#applySlotEdit").disabled = !currentSummary?.editable || !slot;
  if (!slot) return;
  const color = slot.color;
  const red = Math.round(color.r * 255).toString(16).padStart(2, "0");
  const green = Math.round(color.g * 255).toString(16).padStart(2, "0");
  const blue = Math.round(color.b * 255).toString(16).padStart(2, "0");
  $("#slotColor").value = `#${red}${green}${blue}`;
  $("#slotAlpha").value = color.a;
  $("#slotAttachment").value = slot.attachment_name ?? "";
}

function renderSummary(summary) {
  stopPreview();
  const validBones = new Set(summary.bones.map(b => b.name));
  for (const name of [...selectedBoneNames]) {
    if (!validBones.has(name)) selectedBoneNames.delete(name);
  }
  if (editorSelection?.type === "bone" && !validBones.has(editorSelection.key)) {
    const fallback = [...selectedBoneNames].at(-1);
    editorSelection = fallback ? { type: "bone", key: fallback } : null;
  } else if (editorSelection?.type === "constraint" && !summary.constraints.some(c => c.id === editorSelection.key)) {
    editorSelection = null;
  } else if (editorSelection?.type === "attachment") {
    const attMatch = (summary.attachment_details ?? []).find(
      item => item.skin === editorSelection.skin && item.slot === editorSelection.slot && item.name === editorSelection.name,
    );
    if (!attMatch) {
      editorSelection = null;
    } else {
      editorSelection = { ...editorSelection, kind: attMatch.kind };
    }
  }
  const prevBone = editorSelection?.type === "bone" ? editorSelection.key : selectedBoneName;
  const prevSlot = editorSelection?.type === "slot" ? editorSelection.key : selectedSlotName;
  const selectedAnimation = elements.workspaceAnimation.value;
  const prevConstraint = editorSelection?.type === "constraint" ? editorSelection.key : selectedConstraintId;
  const prevMesh = selectedMeshId;
  currentSummary = summary;
  timelinesByAnimation = new Map();
  if (Array.isArray(summary?.timelines)) {
    for (let i = 0; i < summary.timelines.length; i += 1) {
      const item = summary.timelines[i];
      let list = timelinesByAnimation.get(item.animation);
      if (!list) {
        list = [];
        timelinesByAnimation.set(item.animation, list);
      }
      list.push(item);
    }
  }
  lastTimelineReadoutText = "";
  if (!exportVersionManual && summary.export_version) {
    exportVersion = summary.export_version;
  }
  const source = summary.source.split(/[\\/]/).pop() || summary.source;
  const verBadges = $("#workspaceVersionBadges");
  const conciseVersion = summary.spine_version || summary.atlas_version || "";
  if (verBadges) {
    verBadges.replaceChildren();
    if (conciseVersion) {
      const verPill = document.createElement("span");
      verPill.className = "workspace-ver-pill";
      verPill.textContent = conciseVersion;
      const atlasNote = summary.atlas_version ? ` · .atlas ${summary.atlas_version}` : "";
      verPill.title = `Spine ${conciseVersion}${atlasNote}`;
      verBadges.append(verPill);
    }
    verBadges.classList.toggle("hidden", verBadges.childElementCount === 0);
  }
  const versionLabel = conciseVersion ? `${conciseVersion} · ` : "";
  $("#workspaceTitle").textContent = source;
  $("#workspaceStatus").textContent = summary.editable
    ? `${versionLabel}Select bones to filter keyframes; hold Ctrl/Shift or box-drag to multi-select. Right-drag to pan, scroll to zoom. ${summary.bone_count} bones · ${summary.slot_count} slots · ${summary.textures.length} PNG.`
    : `${versionLabel}Loaded from .skel in view-only mode.`;
  renderSkinBrowser(summary);
  selectedBoneName = syncSelectedKey(summary.bones, bone => bone.name, prevBone);
  selectedSlotName = syncSelectedKey(summary.slots, slot => slot.name, prevSlot);

  const animSelect = elements.workspaceAnimation;
  animSelect.replaceChildren();
  if (summary.animations.length === 0 && summary.editable) {
    const placeholder = document.createElement("option");
    placeholder.value = "";
    placeholder.textContent = "(No animation)";
    animSelect.append(placeholder);
  }
  for (const animation of summary.animations) {
    const option = document.createElement("option");
    option.value = animation.name;
    option.textContent = `${animation.name} (${animation.duration.toFixed(2)}s)`;
    animSelect.append(option);
  }
  if (summary.editable) {
    const newOpt = document.createElement("option");
    newOpt.value = "__new__";
    newOpt.textContent = "+ New animation...";
    animSelect.append(newOpt);
  }
  const validPrev = selectedAnimation && selectedAnimation !== "__new__"
    && summary.animations.some(a => a.name === selectedAnimation);
  const nextAnim = validPrev ? selectedAnimation : (summary.animations[0]?.name ?? "");
  animSelect.value = nextAnim;
  lastSelectedAnimation = nextAnim;
  animSelect.disabled = !summary.editable && summary.animations.length === 0;
  elements.previewToggle.disabled = summary.animations.length === 0;
  if (typeof syncAnimationRecycledPicker === "function") {
    syncAnimationRecycledPicker(summary, nextAnim);
  }

  selectedConstraintId = syncSelectedKey(summary.constraints, item => item.id, prevConstraint);
  selectedMeshId = syncSelectedKey(summary.meshes, item => item.id, prevMesh);
  updateSlotEditor();
  updateConstraintEditor();
  updateMeshEditor();
  refreshAnimationTimelines(false);
  renderWorkspaceTree(summary);
  $("#undoBtn").disabled = !summary.can_undo;
  $("#redoBtn").disabled = !summary.can_redo;
  $("#topSkinsBadge").textContent = summary.skins?.length ?? 0;
  updateEditorTools();
  refreshGraphViewFn(false);
}

function drawEmptyPreview(message = "Select an animation and press Play", canvas = elements.previewCanvas) {
  const context = canvas.getContext("2d");
  context.clearRect(0, 0, canvas.width, canvas.height);
  context.fillStyle = "#818597";
  context.font = "14px Segoe UI";
  context.textAlign = "center";
  context.fillText(message, canvas.width / 2, canvas.height / 2);
}

const textureObjectIds = new WeakMap();
const baseImageDataCache = new WeakMap();
const tintedTextureCache = new Map();
let nextTextureObjectId = 1;

function getTextureObjectId(image) {
  let id = textureObjectIds.get(image);
  if (!id) {
    id = nextTextureObjectId++;
    textureObjectIds.set(image, id);
  }
  return id;
}

function getTintedTexture(image, r, g, b) {
  if (r === 255 && g === 255 && b === 255) return image;
  const key = `${getTextureObjectId(image)}:${r},${g},${b}`;
  const cached = tintedTextureCache.get(key);
  if (cached) return cached;

  const w = image.naturalWidth;
  const h = image.naturalHeight;
  if (!w || !h) return image;

  let base = baseImageDataCache.get(image);
  if (!base) {
    const srcCanvas = document.createElement("canvas");
    srcCanvas.width = w;
    srcCanvas.height = h;
    const srcCtx = srcCanvas.getContext("2d");
    srcCtx.drawImage(image, 0, 0);
    base = srcCtx.getImageData(0, 0, w, h);
    baseImageDataCache.set(image, base);
  }

  const outCanvas = document.createElement("canvas");
  outCanvas.width = w;
  outCanvas.height = h;
  const outCtx = outCanvas.getContext("2d");
  const outData = outCtx.createImageData(w, h);
  const src = base.data;
  const dst = outData.data;
  for (let i = 0; i < src.length; i += 4) {
    dst[i] = (src[i] * r + 127) / 255;
    dst[i + 1] = (src[i + 1] * g + 127) / 255;
    dst[i + 2] = (src[i + 2] * b + 127) / 255;
    dst[i + 3] = src[i + 3];
  }
  outCtx.putImageData(outData, 0, 0);
  const maxTintedCache = getMaxTintedTextureCacheEntries();
  while (tintedTextureCache.size >= maxTintedCache) {
    const oldestKey = tintedTextureCache.keys().next().value;
    if (oldestKey === undefined) break;
    tintedTextureCache.delete(oldestKey);
  }
  tintedTextureCache.set(key, outCanvas);
  return outCanvas;
}

function drawTriangle(context, image, vertices, points) {
  const color = (vertices[0]?.color ?? 0xffffffff) >>> 0;
  const r = color & 255;
  const g = (color >>> 8) & 255;
  const b = (color >>> 16) & 255;
  const a = ((color >>> 24) & 255) / 255;
  if (a <= 0.001) return;

  if (!image || !image.complete || !image.naturalWidth) {
    if (!appSettings.missingImages) return;
    context.save();
    context.beginPath();
    context.moveTo(points[0].x, points[0].y);
    context.lineTo(points[1].x, points[1].y);
    context.lineTo(points[2].x, points[2].y);
    context.closePath();
    context.fillStyle = "rgba(220, 42, 42, 0.32)";
    context.fill();
    context.strokeStyle = "rgba(255, 110, 110, 0.85)";
    context.lineWidth = 1;
    context.stroke();
    context.restore();
    return;
  }

  const source = vertices.map(vertex => ({
    x: vertex.u * image.naturalWidth,
    y: vertex.v * image.naturalHeight,
  }));
  const [s1, s2, s3] = source;
  const [d1, d2, d3] = points;
  const determinant =
    s1.x * (s2.y - s3.y) +
    s2.x * (s3.y - s1.y) +
    s3.x * (s1.y - s2.y);
  if (Math.abs(determinant) < 0.00001) return;

  const affine = (keyX, keyY) => {
    const aCoeff =
      (keyX(d1) * (s2.y - s3.y) +
        keyX(d2) * (s3.y - s1.y) +
        keyX(d3) * (s1.y - s2.y)) /
      determinant;
    const c =
      (keyX(d1) * (s3.x - s2.x) +
        keyX(d2) * (s1.x - s3.x) +
        keyX(d3) * (s2.x - s1.x)) /
      determinant;
    const e =
      (keyX(d1) * (s2.x * s3.y - s3.x * s2.y) +
        keyX(d2) * (s3.x * s1.y - s1.x * s3.y) +
        keyX(d3) * (s1.x * s2.y - s2.x * s1.y)) /
      determinant;
    const bCoeff =
      (keyY(d1) * (s2.y - s3.y) +
        keyY(d2) * (s3.y - s1.y) +
        keyY(d3) * (s1.y - s2.y)) /
      determinant;
    const d =
      (keyY(d1) * (s3.x - s2.x) +
        keyY(d2) * (s1.x - s3.x) +
        keyY(d3) * (s2.x - s1.x)) /
      determinant;
    const f =
      (keyY(d1) * (s2.x * s3.y - s3.x * s2.y) +
        keyY(d2) * (s3.x * s1.y - s1.x * s3.y) +
        keyY(d3) * (s1.x * s2.y - s2.x * s1.y)) /
      determinant;
    return [aCoeff, bCoeff, c, d, e, f];
  };
  const transform = affine(point => point.x, point => point.y);
  const drawSource = (r !== 255 || g !== 255 || b !== 255)
    ? getTintedTexture(image, r, g, b)
    : image;
  context.save();
  context.globalAlpha *= a;
  context.beginPath();
  context.moveTo(d1.x, d1.y);
  context.lineTo(d2.x, d2.y);
  context.lineTo(d3.x, d3.y);
  context.closePath();
  context.clip();
  context.setTransform(...transform);
  context.drawImage(drawSource, 0, 0);
  context.restore();
}

function parseBoneRgb(colorStr) {
  if (!colorStr) return null;
  const clean = colorStr.startsWith("#") ? colorStr.slice(1) : colorStr;
  if (clean.length === 6) {
    const r = parseInt(clean.slice(0, 2), 16);
    const g = parseInt(clean.slice(2, 4), 16);
    const b = parseInt(clean.slice(4, 6), 16);
    if (Number.isNaN(r) || Number.isNaN(g) || Number.isNaN(b)) return null;
    return { r, g, b, a: 1 };
  }
  if (clean.length === 8) {
    const r = parseInt(clean.slice(0, 2), 16);
    const g = parseInt(clean.slice(2, 4), 16);
    const b = parseInt(clean.slice(4, 6), 16);
    const aRaw = parseInt(clean.slice(6, 8), 16);
    if (Number.isNaN(r) || Number.isNaN(g) || Number.isNaN(b) || Number.isNaN(aRaw)) return null;
    if (r === 0 && g === 0 && b === 0 && aRaw === 0) return null;
    return { r, g, b, a: aRaw / 255 };
  }
  return null;
}

function parseBoneColor(colorStr, alpha = 0.85) {
  const rgb = parseBoneRgb(colorStr);
  if (!rgb) return null;
  const a = rgb.a * alpha;
  return `rgba(${rgb.r}, ${rgb.g}, ${rgb.b}, ${a.toFixed(2)})`;
}

function buildBoneWorldTransforms(bonesOverride = null) {
  const bones = bonesOverride ?? lastPoseBones ?? currentSummary?.bones ?? [];
  const result = [];
  for (let index = 0; index < bones.length; index += 1) {
    const source = bones[index];
    const bone = source;
    let matrix;
    if (typeof source.world_x === "number" && typeof source.a === "number") {
      matrix = {
        x: source.world_x,
        y: source.world_y,
        a: source.a,
        b: source.b,
        c: source.c,
        d: source.d,
      };
    } else {
      const rotation = (bone.rotation + bone.shear_x) * Math.PI / 180;
      const secondRotation = (bone.rotation + 90 + bone.shear_y) * Math.PI / 180;
      const la = Math.cos(rotation) * bone.scale_x;
      const lc = Math.sin(rotation) * bone.scale_x;
      const lb = Math.cos(secondRotation) * bone.scale_y;
      const ld = Math.sin(secondRotation) * bone.scale_y;
      const parent = bone.parent_index !== null && bone.parent_index !== undefined ? result[bone.parent_index] : null;
      matrix = parent
        ? {
            x: parent.x + parent.a * bone.x + parent.b * bone.y,
            y: parent.y + parent.c * bone.x + parent.d * bone.y,
            a: parent.a * la + parent.b * lc,
            b: parent.a * lb + parent.b * ld,
            c: parent.c * la + parent.d * lc,
            d: parent.c * lb + parent.d * ld,
          }
        : { x: bone.x, y: bone.y, a: la, b: lb, c: lc, d: ld };
    }
    const len = bone.length > 0 ? bone.length : 15;
    result.push({
      source,
      bone,
      index,
      ...matrix,
      endX: matrix.x + matrix.a * len,
      endY: matrix.y + matrix.c * len,
    });
  }
  return result;
}

function transformLocalPoint(matrix, x, y) {
  return {
    x: matrix.x + matrix.a * x + matrix.b * y,
    y: matrix.y + matrix.c * x + matrix.d * y,
  };
}

function inverseTransformPoint(matrix, x, y) {
  const determinant = matrix.a * matrix.d - matrix.b * matrix.c;
  if (Math.abs(determinant) < 1e-8) return null;
  const dx = x - matrix.x;
  const dy = y - matrix.y;
  return {
    x: (matrix.d * dx - matrix.b * dy) / determinant,
    y: (-matrix.c * dx + matrix.a * dy) / determinant,
  };
}

function getSlotBoneTransform(slotName, bones = viewportBones) {
  const slot = currentSummary?.slots?.find(item => item.name === slotName);
  const bone = bones.find(item => item.source.name === slot?.bone_name);
  return bone ?? { x: 0, y: 0, a: 1, b: 0, c: 0, d: 1 };
}

function getMeshWorldTransform(mesh, bones = viewportBones) {
  return getSlotBoneTransform(mesh.slot, bones);
}

function worldToCanvas(point) {
  if (!viewportTransform) return { x: 0, y: 0 };
  return {
    x: (point.x - viewportTransform.centerX) * viewportTransform.scale + viewportTransform.width / 2,
    y: viewportTransform.height / 2 - (point.y - viewportTransform.centerY) * viewportTransform.scale,
  };
}

function canvasToWorld(point) {
  if (!viewportTransform) return { x: 0, y: 0 };
  return {
    x: (point.x - viewportTransform.width / 2) / viewportTransform.scale + viewportTransform.centerX,
    y: (viewportTransform.height / 2 - point.y) / viewportTransform.scale + viewportTransform.centerY,
  };
}

function drawViewportAxes(context) {
  const origin = worldToCanvas({ x: 0, y: 0 });
  context.save();
  context.strokeStyle = "rgba(18, 19, 20, 0.62)";
  context.lineWidth = 1;
  context.beginPath();
  if (origin.x >= 0 && origin.x <= viewportTransform.width) {
    context.moveTo(origin.x, 0);
    context.lineTo(origin.x, viewportTransform.height);
  }
  if (origin.y >= 0 && origin.y <= viewportTransform.height) {
    context.moveTo(0, origin.y);
    context.lineTo(viewportTransform.width, origin.y);
  }
  context.stroke();
  context.restore();
}

function getCanvasPoint(event) {
  const rect = cachedCanvasRect || elements.workspaceCanvas.getBoundingClientRect();
  return {
    x: (event.clientX - rect.left) * elements.workspaceCanvas.width / (rect.width || 1),
    y: (event.clientY - rect.top) * elements.workspaceCanvas.height / (rect.height || 1),
  };
}

function drawBoneGeometry(context, start, end, axis1End, axis2End, {
  hasLength = true,
  rgb = { r: 155, g: 155, b: 155, a: 1 },
  bodyAlpha = 0.88,
  ringColor = "rgba(220, 224, 232, 0.94)",
  selected = false,
  isIk = false,
  uiScale = 1,
} = {}) {
  const boneOpacity = Math.max(0, Math.min(1, rgb.a ?? 1));
  const bodyFill = `rgba(${rgb.r}, ${rgb.g}, ${rgb.b}, ${bodyAlpha.toFixed(2)})`;
  const jointR = 5.5 * uiScale;
  const dx = end.x - start.x;
  const dy = end.y - start.y;
  const dist = Math.hypot(dx, dy);

  context.save();
  context.globalAlpha *= selected ? Math.max(0.08, boneOpacity) : boneOpacity;

  if (hasLength && dist > 2 * uiScale) {
    const ux = dx / dist;
    const uy = dy / dist;
    const px = -uy;
    const py = ux;
    const halfW = Math.min(5.5 * uiScale, Math.max(2.2 * uiScale, dist * 0.28));
    const baseDist = Math.min(jointR * 0.92, dist * 0.25);
    const shoulderDist = Math.min(baseDist + halfW * 1.15, baseDist + (dist - baseDist) * 0.35);

    context.beginPath();
    context.moveTo(start.x + ux * baseDist, start.y + uy * baseDist);
    context.lineTo(start.x + ux * shoulderDist + px * halfW, start.y + uy * shoulderDist + py * halfW);
    context.lineTo(end.x, end.y);
    context.lineTo(start.x + ux * shoulderDist - px * halfW, start.y + uy * shoulderDist - py * halfW);
    context.closePath();

    if (isIk) {
      if (selected) {
        context.strokeStyle = "#e5ffac";
        context.lineWidth = 4.0 * uiScale;
        context.stroke();
      }
      context.strokeStyle = "rgba(14, 16, 20, 0.92)";
      context.lineWidth = 2.9 * uiScale;
      context.stroke();
      context.strokeStyle = bodyFill;
      context.lineWidth = 1.9 * uiScale;
      context.stroke();
    } else {
      if (selected) {
        context.strokeStyle = "#e5ffac";
        context.lineWidth = 3.2 * uiScale;
        context.stroke();
      }
      context.strokeStyle = "rgba(14, 16, 20, 0.9)";
      context.lineWidth = 1.4 * uiScale;
      context.stroke();
      context.fillStyle = bodyFill;
      context.fill();
    }
  } else if (!hasLength || dist <= 2 * uiScale) {
    const crossLen = 8.5 * uiScale;
    const a1 = axis1End ?? { x: start.x + 10, y: start.y };
    const a2 = axis2End ?? { x: start.x, y: start.y - 10 };
    const len1 = Math.hypot(a1.x - start.x, a1.y - start.y) || 1;
    const len2 = Math.hypot(a2.x - start.x, a2.y - start.y) || 1;
    const u1x = (a1.x - start.x) / len1;
    const u1y = (a1.y - start.y) / len1;
    const u2x = (a2.x - start.x) / len2;
    const u2y = (a2.y - start.y) / len2;

    context.beginPath();
    context.moveTo(start.x - u1x * crossLen, start.y - u1y * crossLen);
    context.lineTo(start.x + u1x * crossLen, start.y + u1y * crossLen);
    context.moveTo(start.x - u2x * crossLen, start.y - u2y * crossLen);
    context.lineTo(start.x + u2x * crossLen, start.y + u2y * crossLen);
    context.strokeStyle = "rgba(14, 16, 20, 0.85)";
    context.lineWidth = 2.6 * uiScale;
    context.stroke();
    context.strokeStyle = bodyFill;
    context.lineWidth = 1.3 * uiScale;
    context.stroke();
  }

  // Joint ring at bone origin (hollow dark center + light-tinted ring + dark outline)
  if (selected) {
    context.beginPath();
    context.arc(start.x, start.y, jointR + 1.0 * uiScale, 0, Math.PI * 2);
    context.strokeStyle = "#e5ffac";
    context.lineWidth = 2.2 * uiScale;
    context.stroke();
  }

  context.beginPath();
  context.arc(start.x, start.y, jointR, 0, Math.PI * 2);
  context.fillStyle = "rgba(34, 36, 40, 0.92)";
  context.fill();
  context.strokeStyle = "rgba(14, 16, 20, 0.92)";
  context.lineWidth = 3.0 * uiScale;
  context.stroke();

  context.beginPath();
  context.arc(start.x, start.y, jointR, 0, Math.PI * 2);
  context.strokeStyle = ringColor;
  context.lineWidth = 1.9 * uiScale;
  context.stroke();

  context.beginPath();
  context.arc(start.x, start.y, Math.max(1.5, jointR - 1.2 * uiScale), 0, Math.PI * 2);
  context.fillStyle = "rgba(32, 34, 38, 0.92)";
  context.fill();
  context.restore();
}

function getBoneDirectionWorld(item, bones = viewportBones) {
  if ((item.a * item.a + item.c * item.c) > 1e-8) {
    return { x: item.a, y: item.c };
  }
  let totalDeg = 0;
  let cur = item;
  const guard = new Set();
  while (cur && !guard.has(cur.source.name)) {
    guard.add(cur.source.name);
    totalDeg += Number(cur.bone?.rotation ?? cur.source?.rotation ?? 0);
    const pIdx = cur.source?.parent_index;
    cur = pIdx !== null && pIdx !== undefined ? bones[pIdx] : null;
  }
  const rad = totalDeg * Math.PI / 180;
  return { x: Math.cos(rad), y: Math.sin(rad) };
}

function getScaleGizmoMetrics(originWorld, axisXWorld, project, uiScale = Math.min(window.devicePixelRatio || 1, 2)) {
  const originScreen = project(originWorld);
  const tip = project({
    x: originWorld.x + axisXWorld.x * 10,
    y: originWorld.y + axisXWorld.y * 10,
  });
  const dx = tip.x - originScreen.x;
  const dy = tip.y - originScreen.y;
  const len = Math.hypot(dx, dy);
  const rx = len > 1e-6 ? dx / len : 1;
  const ry = len > 1e-6 ? dy / len : 0;
  // Green Y-axis is always 90° earlier than Red X-axis (CCW in Spine world Y-up => (ry, -rx) on canvas Y-down).
  const gx = ry;
  const gy = -rx;
  return {
    originScreen,
    axisX: { x: rx, y: ry },
    axisY: { x: gx, y: gy },
    dTip: 5.5 * uiScale,
    dShoulder: 14.0 * uiScale,
    dEnd: 24.5 * uiScale,
    tipHalfW: 0.65 * uiScale,
    neckHalfW: 1.9 * uiScale,
    headHalfW: 5.4 * uiScale,
  };
}

function drawScaleHandleTab(context, originScreen, dir, metrics, baseFill, hoverFill, isHovered, uiScale) {
  const perp = { x: -dir.y, y: dir.x };
  const pt = (along, across) => ({
    x: originScreen.x + dir.x * along + perp.x * across,
    y: originScreen.y + dir.y * along + perp.y * across,
  });
  const { dTip, dShoulder, dEnd, tipHalfW, neckHalfW, headHalfW } = metrics;
  const neckD = dShoulder - 1.8 * uiScale;
  const tipPos = pt(dTip, tipHalfW);
  const tipNeg = pt(dTip, -tipHalfW);
  const neckPos = pt(neckD, neckHalfW);
  const neckNeg = pt(neckD, -neckHalfW);
  const shPos = pt(dShoulder, headHalfW);
  const shNeg = pt(dShoulder, -headHalfW);
  const endPos = pt(dEnd, headHalfW);
  const endNeg = pt(dEnd, -headHalfW);
  const ctrlPos = pt(dShoulder - 0.5 * uiScale, neckHalfW);
  const ctrlNeg = pt(dShoulder - 0.5 * uiScale, -neckHalfW);

  context.save();
  context.beginPath();
  context.moveTo(tipPos.x, tipPos.y);
  context.lineTo(neckPos.x, neckPos.y);
  context.quadraticCurveTo(ctrlPos.x, ctrlPos.y, shPos.x, shPos.y);
  context.lineTo(endPos.x, endPos.y);
  context.lineTo(endNeg.x, endNeg.y);
  context.lineTo(shNeg.x, shNeg.y);
  context.quadraticCurveTo(ctrlNeg.x, ctrlNeg.y, neckNeg.x, neckNeg.y);
  context.lineTo(tipNeg.x, tipNeg.y);
  context.closePath();

  if (isHovered) {
    context.strokeStyle = "#e5ffac";
    context.lineWidth = 3.2 * uiScale;
    context.stroke();
  }
  context.shadowColor = "rgba(0, 0, 0, 0.52)";
  context.shadowBlur = 3 * uiScale;
  context.fillStyle = isHovered ? hoverFill : baseFill;
  context.fill();
  context.shadowBlur = 0;
  context.strokeStyle = "rgba(10, 12, 16, 0.92)";
  context.lineWidth = 1.35 * uiScale;
  context.stroke();
  context.restore();
}

function pickScaleHandle(screenPoint, gizmo) {
  if (!gizmo) return null;
  const dx = screenPoint.x - gizmo.originScreen.x;
  const dy = screenPoint.y - gizmo.originScreen.y;
  const px = dx * gizmo.axisX.x + dy * gizmo.axisX.y;
  const py = dx * gizmo.axisY.x + dy * gizmo.axisY.y;
  const pad = 4;
  const inX = px >= gizmo.dTip - pad && px <= gizmo.dEnd + pad && Math.abs(py) <= gizmo.headHalfW + pad;
  const inY = py >= gizmo.dTip - pad && py <= gizmo.dEnd + pad && Math.abs(px) <= gizmo.headHalfW + pad;
  if (inX && inY) return Math.abs(py) <= Math.abs(px) ? "x" : "y";
  if (inX) return "x";
  if (inY) return "y";
  return null;
}

function drawTransformGizmo(context, originWorld, axisXWorld, tool, project, uiScale, hoveredAxis = null) {
  const start = project(originWorld);
  if (tool === "rotate") {
    context.save();
    context.strokeStyle = "rgba(196, 243, 107, 0.72)";
    context.lineWidth = 1.4 * uiScale;
    context.beginPath();
    context.arc(start.x, start.y, 22 * uiScale, 0, Math.PI * 2);
    context.stroke();
    context.beginPath();
    context.arc(start.x, start.y, 3.2 * uiScale, 0, Math.PI * 2);
    context.fillStyle = "#c4f36b";
    context.fill();
    context.restore();
  } else if (tool === "scale") {
    const metrics = getScaleGizmoMetrics(originWorld, axisXWorld, project, uiScale);
    drawScaleHandleTab(context, metrics.originScreen, metrics.axisY, metrics, "#00eb00", "#76ff76", hoveredAxis === "y", uiScale);
    drawScaleHandleTab(context, metrics.originScreen, metrics.axisX, metrics, "#ff0000", "#ff6666", hoveredAxis === "x", uiScale);
  } else if (tool === "move") {
    context.save();
    context.strokeStyle = "#72c9ff";
    context.lineWidth = 2 * uiScale;
    context.beginPath();
    context.moveTo(start.x, start.y);
    context.lineTo(start.x + 25 * uiScale, start.y);
    context.moveTo(start.x, start.y);
    context.lineTo(start.x, start.y - 25 * uiScale);
    context.stroke();
    context.beginPath();
    context.arc(start.x, start.y, 3.2 * uiScale, 0, Math.PI * 2);
    context.fillStyle = "#72c9ff";
    context.fill();
    context.restore();
  }
}

function getSelectedAttachmentCenterAndAxes(selAtt, bones = viewportBones, batches = lastBatches) {
  if (!selAtt) return null;
  const slotBone = getSlotBoneTransform(selAtt.slot, bones);
  const detail = findAttachmentDetail(selAtt.skin, selAtt.slot, selAtt.name);
  const batch = (batches ?? []).find(
    b => attachmentMatchesBatch(b, selAtt.slot, selAtt.name, selAtt.skin, detail),
  ) ?? null;

  let originWorld = null;
  if (batch?.vertices?.length) {
    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (const v of batch.vertices) {
      minX = Math.min(minX, v.x);
      maxX = Math.max(maxX, v.x);
      minY = Math.min(minY, v.y);
      maxY = Math.max(maxY, v.y);
    }
    originWorld = { x: (minX + maxX) * 0.5, y: (minY + maxY) * 0.5 };
  }

  let localOrigin = null;
  const verts = selAtt.meshInfo?.vertices;
  if (verts?.length) {
    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (const [vx, vy] of verts) {
      minX = Math.min(minX, vx);
      maxX = Math.max(maxX, vx);
      minY = Math.min(minY, vy);
      maxY = Math.max(maxY, vy);
    }
    localOrigin = { x: (minX + maxX) * 0.5, y: (minY + maxY) * 0.5 };
  } else if (selAtt.kind === "region") {
    localOrigin = { x: detail?.x ?? 0, y: detail?.y ?? 0 };
  } else if (originWorld) {
    localOrigin = inverseTransformPoint(slotBone, originWorld.x, originWorld.y) ?? { x: 0, y: 0 };
  } else {
    localOrigin = { x: 0, y: 0 };
  }

  if (!originWorld) {
    originWorld = transformLocalPoint(slotBone, localOrigin.x, localOrigin.y);
  }

  const boneDir = getBoneDirectionWorld(slotBone, bones);
  const boneAngle = Math.atan2(boneDir.y, boneDir.x);
  const baseAttRotDeg = detail?.rotation ?? selAtt.meshInfo?.rotation ?? 0;
  const draftRotDeg = (draftAttachmentTransform && draftAttachmentTransform.slot === selAtt.slot && draftAttachmentTransform.name === selAtt.name)
    ? draftAttachmentTransform.dRot
    : 0;
  const worldAngle = boneAngle + ((baseAttRotDeg + draftRotDeg) * Math.PI) / 180;
  return {
    att: selAtt,
    slotBone,
    detail,
    batch,
    localOrigin,
    originWorld,
    axisXWorld: { x: Math.cos(worldAngle), y: Math.sin(worldAngle) },
  };
}

function activeGizmoTarget(bones = viewportBones, batches = lastBatches) {
  if (previewing || !currentSummary) return null;
  const uiScale = Math.min(window.devicePixelRatio || 1, 2);
  if (editorSelection?.type === "bone") {
    const bone = bones.find(b => b.source.name === editorSelection.key);
    if (!bone) return null;
    const originWorld = { x: bone.x, y: bone.y };
    const axisXWorld = getBoneDirectionWorld(bone, bones);
    return {
      targetType: "bone",
      bone,
      originWorld,
      axisXWorld,
      gizmo: getScaleGizmoMetrics(originWorld, axisXWorld, worldToCanvas, uiScale),
    };
  }
  if (editorSelection?.type === "attachment") {
    const att = selectedValidAttachmentTarget();
    const info = getSelectedAttachmentCenterAndAxes(att, bones, batches);
    if (!info) return null;
    return {
      targetType: "attachment",
      ...info,
      gizmo: getScaleGizmoMetrics(info.originWorld, info.axisXWorld, worldToCanvas, uiScale),
    };
  }
  return null;
}

function transformAttachmentPointWorld(point, draft) {
  const ux = point.x - draft.originWorld.x;
  const uy = point.y - draft.originWorld.y;
  const ax = draft.axisXWorld.x;
  const ay = draft.axisXWorld.y;
  const bx = -ay;
  const by = ax;
  const lx = (ux * ax + uy * ay) * draft.scaleFx;
  const ly = (ux * bx + uy * by) * draft.scaleFy;
  const rotRad = (draft.dRot * Math.PI) / 180;
  const cosR = Math.cos(rotRad);
  const sinR = Math.sin(rotRad);
  const rx = lx * cosR - ly * sinR;
  const ry = lx * sinR + ly * cosR;
  return {
    ...point,
    x: draft.originWorld.x + draft.worldDx + rx * ax + ry * bx,
    y: draft.originWorld.y + draft.worldDy + rx * ay + ry * by,
  };
}

function buildPreviewAttachmentBatches(batches, draft = draftAttachmentTransform) {
  if (!draft || !batches?.length) return batches;
  const detail = findAttachmentDetail(draft.skin, draft.slot, draft.name);
  return batches.map(batch => {
    if (!attachmentMatchesBatch(batch, draft.slot, draft.name, draft.skin, detail)) return batch;
    return {
      ...batch,
      vertices: batch.vertices.map(v => transformAttachmentPointWorld(v, draft)),
    };
  });
}

function drawSingleBone(context, item, project, uiScale, selected, isPrimary) {
  const start = project({ x: item.x, y: item.y });
  const end = project({ x: item.endX, y: item.endY });
  const rgb = parseBoneRgb(item.bone.color || item.source.color) ?? { r: 155, g: 155, b: 155, a: 1 };
  const ringR = Math.round(rgb.r + (255 - rgb.r) * 0.62);
  const ringG = Math.round(rgb.g + (255 - rgb.g) * 0.62);
  const ringB = Math.round(rgb.b + (255 - rgb.b) * 0.62);
  const ringColor = `rgba(${ringR}, ${ringG}, ${ringB}, 0.94)`;
  const hasLength = (item.source.length ?? 0) > 0.001;
  const axis1End = project({ x: item.x + item.a * 10, y: item.y + item.c * 10 });
  const axis2End = project({ x: item.x + item.b * 10, y: item.y + item.d * 10 });

  drawBoneGeometry(context, start, end, axis1End, axis2End, {
    hasLength,
    rgb,
    bodyAlpha: selected ? 0.96 : 0.88,
    ringColor,
    selected,
    isIk: Boolean(item.source.ik),
    uiScale,
  });

  if ((!previewing && isPrimary) || workspaceOptions.bones.showName) {
    const labelX = start.x + 10 * uiScale;
    const labelY = start.y - 8 * uiScale;
    context.font = `${Math.round(11 * uiScale)}px Segoe UI`;
    context.textAlign = "left";
    context.lineWidth = 3 * uiScale;
    context.strokeStyle = "rgba(15, 17, 22, 0.85)";
    context.strokeText(item.source.name, labelX, labelY);
    context.fillStyle = selected ? "#e5ffac" : "#eef0f7";
    context.fillText(item.source.name, labelX, labelY);
  }
  if (!previewing && isPrimary && ["rotate", "move", "scale"].includes(activeTool)) {
    drawTransformGizmo(
      context,
      { x: item.x, y: item.y },
      getBoneDirectionWorld(item),
      activeTool,
      project,
      uiScale,
      hoveredScaleHandle,
    );
  }
}

function drawMeshOverlay(context, selAtt, project, uiScale, batches = lastBatches) {
  const mesh = selAtt.meshInfo;
  const detail = findAttachmentDetail(selAtt.skin, selAtt.slot, selAtt.name);
  const batch = batches.find(
    b => b.is_mesh && attachmentMatchesBatch(b, selAtt.slot, selAtt.name, selAtt.skin, detail),
  );
  const batchMatchesMesh = Boolean(batch && (!mesh || !mesh.vertex_count || batch.vertices.length === mesh.vertex_count));
  if (batchMatchesMesh && batch.indices.length >= 3) {
    const projected = batch.vertices.map(v => project({ x: v.x, y: v.y }));
    const seenEdges = new Set();
    context.beginPath();
    for (let i = 0; i + 2 < batch.indices.length; i += 3) {
      const i0 = batch.indices[i];
      const i1 = batch.indices[i + 1];
      const i2 = batch.indices[i + 2];
      for (const [a, b] of [[i0, i1], [i1, i2], [i2, i0]]) {
        if (!projected[a] || !projected[b]) continue;
        const key = a < b ? `${a}:${b}` : `${b}:${a}`;
        if (seenEdges.has(key)) continue;
        seenEdges.add(key);
        context.moveTo(projected[a].x, projected[a].y);
        context.lineTo(projected[b].x, projected[b].y);
      }
    }
    context.strokeStyle = "rgba(74, 226, 245, 0.78)";
    context.lineWidth = 1.15 * uiScale;
    context.stroke();

    if (previewing || !mesh?.editable) {
      for (const screen of projected) {
        context.fillStyle = "#54e9ff";
        context.strokeStyle = "#121620";
        context.lineWidth = 1.2 * uiScale;
        context.beginPath();
        context.arc(screen.x, screen.y, 3.2 * uiScale, 0, Math.PI * 2);
        context.fill();
        context.stroke();
      }
    }
  }

  if (!previewing && mesh?.editable && (!batchMatchesMesh || batch.vertices.length === mesh.vertices.length)) {
    const transform = getMeshWorldTransform(mesh);
    const useLiveBatch = batchMatchesMesh && batch.vertices.length === mesh.vertices.length;
    mesh.vertices.forEach((vertex, index) => {
      const isDraggingVert = draftMeshVertex?.meshId === mesh.id && draftMeshVertex.index === index;
      const local = isDraggingVert
        ? draftMeshVertex
        : { x: vertex[0], y: vertex[1] };
      const world = (!isDraggingVert && useLiveBatch)
        ? { x: batch.vertices[index].x, y: batch.vertices[index].y }
        : transformLocalPoint(transform, local.x, local.y);
      const screen = project(world);
      viewportMeshVertices.push({ mesh, index, local: { ...local }, world, screen });
      context.fillStyle = isDraggingVert ? "#ffcf5b" : "#ff8fc8";
      context.strokeStyle = "#231822";
      context.lineWidth = 1.5 * uiScale;
      context.beginPath();
      context.arc(screen.x, screen.y, 4.8 * uiScale, 0, Math.PI * 2);
      context.fill();
      context.stroke();
    });
  }
}

function drawEditorOverlay(context, batches = lastBatches, bonesOverride = null, precomputedBones = null) {
  viewportBones = precomputedBones ?? buildBoneWorldTransforms(bonesOverride);
  viewportMeshVertices = [];
  if (!currentSummary) return;
  const project = worldToCanvas;
  const uiScale = Math.min(window.devicePixelRatio || 1, 2);
  context.save();
  context.lineCap = "round";
  context.lineJoin = "round";

  if (workspaceOptions.images.visible && workspaceOptions.images.showName) {
    context.font = `${Math.round(10 * uiScale)}px Segoe UI`;
    context.textAlign = "center";
    context.lineWidth = 2.8 * uiScale;
    for (const batch of batches) {
      const label = batch.attachment_name || batch.slot_name;
      if (!label || !batch.vertices.length) continue;
      let sx = 0;
      let sy = 0;
      for (const v of batch.vertices) {
        const p = project({ x: v.x, y: v.y });
        sx += p.x;
        sy += p.y;
      }
      const cx = sx / batch.vertices.length;
      const cy = sy / batch.vertices.length;
      context.strokeStyle = "rgba(12, 14, 20, 0.88)";
      context.strokeText(label, cx, cy);
      context.fillStyle = "#8fe8ff";
      context.fillText(label, cx, cy);
    }
  }

  const selAtt = selectedMeshOverlayInfo();
  if (selAtt) {
    drawMeshOverlay(context, selAtt, project, uiScale, batches);
  }

  if (workspaceOptions.bones.visible) {
    const primaryBoneName = !previewing && editorSelection?.type === "bone" ? editorSelection.key : null;
    for (const item of viewportBones) {
      if (!isBoneVisibleInTree(item.source.name)) continue;
      if (previewing || !selectedBoneNames.has(item.source.name)) {
        drawSingleBone(context, item, project, uiScale, false, false);
      }
    }
    if (!previewing) {
      for (const item of viewportBones) {
        if (!isBoneVisibleInTree(item.source.name)) continue;
        if (selectedBoneNames.has(item.source.name)) {
          drawSingleBone(context, item, project, uiScale, true, item.source.name === primaryBoneName);
        }
      }
    }
  }

  if (!previewing && editorSelection?.type === "attachment" && ["rotate", "move", "scale"].includes(activeTool)) {
    const targetAtt = selectedValidAttachmentTarget();
    const attTf = getSelectedAttachmentCenterAndAxes(targetAtt, viewportBones, batches);
    if (attTf) {
      drawTransformGizmo(
        context,
        attTf.originWorld,
        attTf.axisXWorld,
        activeTool,
        project,
        uiScale,
        hoveredScaleHandle,
      );
    }
  }

  if (!previewing && activeTool === "create-bone" && dragState?.kind === "create-bone" && dragState.end) {
    const start = project(dragState.start);
    const end = project(dragState.end);
    const dist = Math.hypot(end.x - start.x, end.y - start.y);
    drawBoneGeometry(
      context,
      start,
      end,
      { x: start.x + 10, y: start.y },
      { x: start.x, y: start.y - 10 },
      {
        hasLength: dist > 2 * uiScale,
        rgb: { r: 74, g: 226, b: 245, a: 0.95 },
        bodyAlpha: 0.9,
        ringColor: "#e5ffac",
        selected: true,
        isIk: false,
        uiScale,
      },
    );
  }
  if (!previewing && activeTool === "select" && dragState?.kind === "box-select" && dragState.endScreen) {
    const x = Math.min(dragState.startScreen.x, dragState.endScreen.x);
    const y = Math.min(dragState.startScreen.y, dragState.endScreen.y);
    const w = Math.abs(dragState.endScreen.x - dragState.startScreen.x);
    const h = Math.abs(dragState.endScreen.y - dragState.startScreen.y);
    context.fillStyle = "rgba(114, 201, 255, 0.14)";
    context.strokeStyle = "rgba(114, 201, 255, 0.85)";
    context.lineWidth = 1.2 * uiScale;
    context.setLineDash([4 * uiScale, 3 * uiScale]);
    context.fillRect(x, y, w, h);
    context.strokeRect(x, y, w, h);
    context.setLineDash([]);
  }
  context.restore();
}

function drawFrameOn(canvas, batches) {
  const transformedBatches = draftAttachmentTransform
    ? buildPreviewAttachmentBatches(batches, draftAttachmentTransform)
    : batches;
  const { batches: effectiveBatches, modified: treeBatchesModified } = canvas === elements.workspaceCanvas
    ? applyTreeVisibilityAndDrawOrderToBatches(transformedBatches)
    : { batches: transformedBatches, modified: false };
  const poseBonesSnapshot = lastPoseBones ?? currentSummary?.bones ?? null;
  const context = canvas.getContext("2d");
  const boneTransforms = buildBoneWorldTransforms(poseBonesSnapshot);
  let hasBatchVerts = false;
  for (let i = 0; i < effectiveBatches.length; i += 1) {
    if (effectiveBatches[i]?.vertices?.length) {
      hasBatchVerts = true;
      break;
    }
  }
  if (!hasBatchVerts && !boneTransforms.length) {
    context.setTransform(1, 0, 0, 1, 0, 0);
    context.clearRect(0, 0, canvas.width, canvas.height);
    if (canvas === elements.workspaceCanvas) {
      if (isDesktopEnv()) {
        clearDesktopGpuCanvas();
      } else {
        window.spineGpuRenderer?.clear();
      }
    }
    drawEmptyPreview("Animation produced no render mesh", canvas);
    viewportTransform = null;
    return;
  }
  if (!baseViewportBounds || baseViewportBounds.width <= 1 || baseViewportBounds.height <= 1) {
    let minX = Infinity;
    let maxX = -Infinity;
    let minY = Infinity;
    let maxY = -Infinity;
    for (let b = 0; b < effectiveBatches.length; b += 1) {
      const verts = effectiveBatches[b]?.vertices;
      if (!verts) continue;
      for (let i = 0; i < verts.length; i += 1) {
        const vx = verts[i].x;
        const vy = verts[i].y;
        if (vx < minX) minX = vx;
        if (vx > maxX) maxX = vx;
        if (vy < minY) minY = vy;
        if (vy > maxY) maxY = vy;
      }
    }
    for (let i = 0; i < boneTransforms.length; i += 1) {
      const bone = boneTransforms[i];
      if (bone.x < minX) minX = bone.x;
      if (bone.x > maxX) maxX = bone.x;
      if (bone.y < minY) minY = bone.y;
      if (bone.y > maxY) maxY = bone.y;
      if (bone.endX < minX) minX = bone.endX;
      if (bone.endX > maxX) maxX = bone.endX;
      if (bone.endY < minY) minY = bone.endY;
      if (bone.endY > maxY) maxY = bone.endY;
    }
    const mesh = selectedAttachmentTarget()?.meshInfo ?? null;
    if (mesh?.editable && activeTool === "mesh") {
      const transform = getMeshWorldTransform(mesh, boneTransforms);
      for (let index = 0; index < mesh.vertices.length; index += 1) {
        const vx = draftMeshVertex?.meshId === mesh.id && draftMeshVertex.index === index
          ? draftMeshVertex.x
          : mesh.vertices[index][0];
        const vy = draftMeshVertex?.meshId === mesh.id && draftMeshVertex.index === index
          ? draftMeshVertex.y
          : mesh.vertices[index][1];
        const pt = transformLocalPoint(transform, vx, vy);
        if (pt.x < minX) minX = pt.x;
        if (pt.x > maxX) maxX = pt.x;
        if (pt.y < minY) minY = pt.y;
        if (pt.y > maxY) maxY = pt.y;
      }
    }
    const frameWidth = Number.isFinite(minX) ? Math.max(maxX - minX, 1) : 1;
    const frameHeight = Number.isFinite(minY) ? Math.max(maxY - minY, 1) : 1;
    if (
      !baseViewportBounds
      || ((baseViewportBounds.width <= 1 || baseViewportBounds.height <= 1) && (frameWidth > 1 || frameHeight > 1))
    ) {
      baseViewportBounds = {
        width: frameWidth,
        height: frameHeight,
        centerX: Number.isFinite(minX) ? (minX + maxX) / 2 : 0,
        centerY: Number.isFinite(minY) ? (minY + maxY) / 2 : 0,
      };
    }
  }
  const width = baseViewportBounds.width;
  const height = baseViewportBounds.height;
  const centerX = baseViewportBounds.centerX;
  const centerY = baseViewportBounds.centerY;
  const fitScale = Math.min((canvas.width - 80) / width, (canvas.height - 80) / height);
  const locked = dragState?.camera;
  const camera = locked ?? viewportCamera;
  const scale = locked && locked.width === canvas.width && locked.height === canvas.height
    ? locked.scale
    : fitScale * (camera?.zoom ?? 1);
  viewportTransform = {
    scale,
    centerX: camera?.centerX ?? centerX,
    centerY: camera?.centerY ?? centerY,
    width: canvas.width,
    height: canvas.height,
  };
  const project = worldToCanvas;
  let gpuRendered = false;
  if (canvas === elements.workspaceCanvas) {
    if (isDesktopEnv()) {
      const overlayPayload = {
        batches: effectiveBatches,
        poseBones: poseBonesSnapshot,
      };
      const gpuStatus = scheduleDesktopGpuRender(
        effectiveBatches,
        viewportTransform,
        workspaceOptions.images.visible,
        true,
        treeBatchesModified || effectiveBatches !== batches || batches !== lastBatches,
        overlayPayload,
      );
      if (gpuStatus === "deferred") {
        // Keep the previous locked bone + attachment canvases untouched until
        // paintDesktopGpuBuffer updates both #workspaceGpuCanvas and #workspaceCanvas atomically.
        return;
      }
      gpuRendered = Boolean(gpuStatus);
    } else if (window.spineGpuRenderer?.isActive()) {
      gpuRendered = window.spineGpuRenderer.render(
        effectiveBatches,
        viewportTransform,
        workspaceOptions.images.visible,
        true,
      );
    }
  }
  context.setTransform(1, 0, 0, 1, 0, 0);
  context.clearRect(0, 0, canvas.width, canvas.height);
  if (!gpuRendered) {
    if (canvas === elements.workspaceCanvas) {
      if (isDesktopEnv()) {
        clearDesktopGpuCanvas();
      } else {
        window.spineGpuRenderer?.clear();
      }
      drawViewportAxes(context);
    }
    if (canvas !== elements.workspaceCanvas || workspaceOptions.images.visible) {
      for (const batch of effectiveBatches) {
        const image = previewTextures[batch.page_index] ?? null;
        for (let index = 0; index + 2 < batch.indices.length; index += 3) {
          const triangle = batch.indices.slice(index, index + 3).map(vertexIndex => batch.vertices[vertexIndex]);
          if (triangle.some(vertex => !vertex)) continue;
          drawTriangle(context, image, triangle, triangle.map(project));
        }
      }
    }
  }
  if (!hasBatchVerts) drawEmptyPreview("", canvas);
  if (canvas === elements.workspaceCanvas) {
    drawEditorOverlay(context, effectiveBatches, poseBonesSnapshot, boneTransforms);
  }
}

function drawFrame(batches) {
  lastBatches = batches;
  drawFrameOn(elements.previewCanvas, batches);
  if (elements.previewCanvas !== elements.workspaceCanvas) {
    drawFrameOn(elements.workspaceCanvas, batches);
  }
}

async function loadPreviewTextures(textures) {
  tintedTextureCache.clear();
  previewTextures = await Promise.all(
    textures.map(texture => new Promise((resolve, reject) => {
      const image = new Image();
      image.onload = () => resolve(image);
      image.onerror = () => reject(new Error("Failed to load texture atlas for preview."));
      image.src = texture.data_url;
    })),
  );
  if (isDesktopEnv()) {
    desktopGpuState.generation += 1;
    desktopGpuState.paintedPoseRev = 0;
    desktopGpuState.lastScheduledSig = "";
  } else {
    window.spineGpuRenderer?.setTextures(previewTextures);
  }
}

async function renderSetupPose(input, redraw = true) {
  const atlas = selectedAtlas();
  const texKey = `${input}|${atlas || ""}`;
  const needTextures = !previewTextures.length || loadedTexturesKey !== texKey;
  const frame = await invoke("workspace_frame", {
    input,
    atlas,
    includeTextures: needTextures,
  });
  if (needTextures && frame.textures?.length) {
    await loadPreviewTextures(frame.textures);
    loadedTexturesKey = texKey;
  }
  if (frame.bones) syncSummaryBones(frame.bones);
  if (activeSkinNames.size > 0) {
    await applyActiveSkins(!redraw);
    return;
  }
  lastBatches = frame.batches;
  if (redraw) {
    drawFrame(frame.batches);
  }
}

async function refreshWorkspacePose(inputPath = requireInput()) {
  if (
    poseMode === "animate"
    && elements.workspaceAnimation?.value
    && currentSummary?.animations?.some(a => a.name === elements.workspaceAnimation.value)
  ) {
    await renderSetupPose(inputPath, false);
    await seekTimeline(timelineCurrentTime);
  } else {
    await renderSetupPose(inputPath, true);
  }
}

async function previewTick(timestamp) {
  if (!previewing) return;
  if (document.hidden) {
    lastPreviewTick = 0;
    animationFrame = requestAnimationFrame(previewTick);
    return;
  }
  const fps = clampFps($("#previewFps")?.value);
  const interval = 1000 / fps;
  if (timestamp - lastPreviewTick >= interval) {
    const delta = Math.min((timestamp - (lastPreviewTick || timestamp)) / 1000, 0.1);
    lastPreviewTick = timestamp;
    const gen = previewGeneration;
    try {
      const frame = await invoke("next_preview_frame", { delta });
      if (!previewing || gen !== previewGeneration) return;
      if (frame?.bones) syncSummaryBones(frame.bones);
      drawFrame(frame.batches);
      const anim = elements.workspaceAnimation.value;
      const animTimelines = getAnimationTimelines(anim);
      const { lastKeyTime, animDuration } = lastKeyframeInfo(anim, animTimelines);
      const playEnd = lastKeyTime;
      const loop = $("#workspaceLoop").checked;
      let nextTime = timelineCurrentTime + delta;
      if (playEnd > 0.0005) {
        if (nextTime >= playEnd - 1e-4) {
          if (loop) {
            nextTime = nextTime % playEnd;
            if (Math.abs(playEnd - animDuration) > 0.004) {
              try {
                await invoke("start_preview", {
                  input: requireInput(),
                  atlas: selectedAtlas(),
                  animation: anim,
                  looping: true,
                  startTime: nextTime,
                  includeTextures: false,
                });
              } catch (_) {}
              if (!previewing || gen !== previewGeneration) return;
            }
          } else {
            stopPreview();
            await seekTimeline(playEnd);
            return;
          }
        }
      } else {
        stopPreview();
        await seekTimeline(0);
        return;
      }
      setTimelineTime(nextTime);
    } catch (error) {
      stopPreview();
      setMessage(String(error), true);
      return;
    }
  }
  if (previewing) animationFrame = requestAnimationFrame(previewTick);
}

function distanceToSegment(point, start, end) {
  const dx = end.x - start.x;
  const dy = end.y - start.y;
  const lengthSquared = dx * dx + dy * dy;
  const t = lengthSquared === 0
    ? 0
    : Math.max(0, Math.min(1, ((point.x - start.x) * dx + (point.y - start.y) * dy) / lengthSquared));
  return Math.hypot(point.x - (start.x + t * dx), point.y - (start.y + t * dy));
}

function pointInTriangle(pt, p0, p1, p2) {
  const s = (p0.x - p2.x) * (pt.y - p2.y) - (p0.y - p2.y) * (pt.x - p2.x);
  const t = (p1.x - p0.x) * (pt.y - p0.y) - (p1.y - p0.y) * (pt.x - p0.x);
  if ((s < 0) !== (t < 0) && s !== 0 && t !== 0) return false;
  const d = (p2.x - p1.x) * (pt.y - p1.y) - (p2.y - p1.y) * (pt.x - p1.x);
  return d === 0 || (d < 0) === (s + t <= 0);
}

function pickAttachment(screenPoint) {
  const { batches: visibleBatches } = applyTreeVisibilityAndDrawOrderToBatches(lastBatches);
  for (let b = visibleBatches.length - 1; b >= 0; b--) {
    const batch = visibleBatches[b];
    if (!batch.attachment_name && !batch.slot_name) continue;
    for (let i = 0; i + 2 < batch.indices.length; i += 3) {
      const v0 = batch.vertices[batch.indices[i]];
      const v1 = batch.vertices[batch.indices[i + 1]];
      const v2 = batch.vertices[batch.indices[i + 2]];
      if (!v0 || !v1 || !v2) continue;
      const p0 = worldToCanvas(v0);
      const p1 = worldToCanvas(v1);
      const p2 = worldToCanvas(v2);
      if (pointInTriangle(screenPoint, p0, p1, p2)) {
        const skinPriority = [...[...activeSkinNames].reverse(), "default"];
        const skinRank = skin => {
          const idx = skinPriority.indexOf(skin);
          return idx === -1 ? 9999 : idx;
        };
        const details = (currentSummary?.attachment_details ?? [])
          .filter(d => d.slot === batch.slot_name && (d.name === batch.attachment_name || d.actual_name === batch.attachment_name))
          .sort((a, b) => skinRank(a.skin) - skinRank(b.skin));
        const detail = details[0] ?? null;
        const entries = (currentSummary?.skin_attachments ?? [])
          .filter(e => e.slot_name === batch.slot_name && e.attachment_name === batch.attachment_name)
          .sort((a, b) => skinRank(a.skin_name) - skinRank(b.skin_name));
        const entry = entries[0] ?? null;
        return {
          slot: batch.slot_name,
          name: detail?.name ?? entry?.attachment_name ?? batch.attachment_name,
          kind: detail?.kind ?? entry?.attachment_type ?? (batch.is_mesh ? "mesh" : "region"),
          skin: detail?.skin ?? entry?.skin_name ?? "default",
        };
      }
    }
  }
  return null;
}

function pickBone(screenPoint) {
  let closest = null;
  for (const bone of viewportBones) {
    if (!isBoneVisibleInTree(bone.source.name)) continue;
    const start = worldToCanvas({ x: bone.x, y: bone.y });
    const distance = (bone.source.length ?? 0) > 0.001
      ? distanceToSegment(screenPoint, start, worldToCanvas({ x: bone.endX, y: bone.endY }))
      : Math.hypot(screenPoint.x - start.x, screenPoint.y - start.y);
    if (distance <= 12 && (!closest || distance < closest.distance)) {
      closest = { bone, distance };
    }
  }
  return closest?.bone ?? null;
}

function inverseTransformVector(matrix, x, y) {
  const determinant = matrix.a * matrix.d - matrix.b * matrix.c;
  if (Math.abs(determinant) < 1e-8) return null;
  return {
    x: (matrix.d * x - matrix.b * y) / determinant,
    y: (-matrix.c * x + matrix.a * y) / determinant,
  };
}

function selectedParentTransform(bone) {
  if (bone.source.parent_index === null) {
    return { x: 0, y: 0, a: 1, b: 0, c: 0, d: 1 };
  }
  return viewportBones[bone.source.parent_index] ?? { x: 0, y: 0, a: 1, b: 0, c: 0, d: 1 };
}

function eventPointToWorld(event) {
  return canvasToWorld(getCanvasPoint(event));
}

function initScaleDragFields(gizmo, startScreen, scaleMode = "xy") {
  const svx = startScreen.x - gizmo.originScreen.x;
  const svy = startScreen.y - gizmo.originScreen.y;
  return {
    scaleMode,
    originScreen: gizmo.originScreen,
    scaleAxisX: gizmo.axisX,
    scaleAxisY: gizmo.axisY,
    startProjX: svx * gizmo.axisX.x + svy * gizmo.axisX.y,
    startProjY: svx * gizmo.axisY.x + svy * gizmo.axisY.y,
    startRadial: Math.hypot(svx, svy),
  };
}

function computeScaleDragFactors(drag, screenPoint, uiScale = Math.min(window.devicePixelRatio || 1, 2)) {
  const cvx = screenPoint.x - drag.originScreen.x;
  const cvy = screenPoint.y - drag.originScreen.y;
  if (drag.scaleMode === "x") {
    const curProj = cvx * drag.scaleAxisX.x + cvy * drag.scaleAxisX.y;
    const ref = Math.max(Math.abs(drag.startProjX), 52 * uiScale);
    return { factorX: 1 + (curProj - drag.startProjX) / ref, factorY: 1 };
  }
  if (drag.scaleMode === "y") {
    const curProj = cvx * drag.scaleAxisY.x + cvy * drag.scaleAxisY.y;
    const ref = Math.max(Math.abs(drag.startProjY), 52 * uiScale);
    return { factorX: 1, factorY: 1 + (curProj - drag.startProjY) / ref };
  }
  const curRadial = Math.hypot(cvx, cvy);
  const denom = Math.max(drag.startRadial, 32 * uiScale);
  const factor = Math.max(0.01, (denom + (curRadial - drag.startRadial)) / denom);
  return { factorX: factor, factorY: factor };
}

function startAttachmentTransformDrag(event, attCtx, scaleMode, hitOnStart, additive, screen, world, camera) {
  const startAngleDeg = Math.hypot(world.x - attCtx.originWorld.x, world.y - attCtx.originWorld.y) > 1e-6
    ? Math.atan2(world.y - attCtx.originWorld.y, world.x - attCtx.originWorld.x) * 180 / Math.PI
    : 0;
  dragState = {
    kind: "attachment",
    tool: activeTool,
    att: attCtx.att,
    slotBone: attCtx.slotBone,
    localOrigin: attCtx.localOrigin,
    originWorld: attCtx.originWorld,
    axisXWorld: attCtx.axisXWorld,
    baseValues: getAttachmentLocalTransformValues(attCtx.att),
    start: world,
    startAngleDeg,
    startClientX: event.clientX,
    startClientY: event.clientY,
    lastClientX: event.clientX,
    lastClientY: event.clientY,
    hitOnStart,
    hasMoved: false,
    additive,
    camera,
    ...initScaleDragFields(attCtx.gizmo, screen, scaleMode),
  };
  elements.workspaceCanvas.setPointerCapture(event.pointerId);
}

function startCanvasDrag(event) {
  if (!currentSummary || !viewportTransform) return;
  cachedCanvasRect = elements.workspaceCanvas.getBoundingClientRect();
  if (event.button === 2) {
    event.preventDefault();
    dragState = {
      kind: "pan",
      lastClientX: event.clientX,
      lastClientY: event.clientY,
    };
    elements.workspaceCanvas.setPointerCapture(event.pointerId);
    return;
  }
  if (event.button !== 0) return;
  if (previewing) {
    setMessage("Pause animation playback before editing in the viewport.", true);
    return;
  }
  lastInteractionScope = "viewport";
  const screen = getCanvasPoint(event);
  const world = canvasToWorld(screen);
  const camera = { ...viewportTransform };
  if (activeTool === "create-bone") {
    if (!currentSummary.editable) return;
    const parentName = editorSelection?.type === "bone" ? editorSelection.key : null;
    dragState = { kind: "create-bone", start: world, end: world, parentName, camera };
    elements.workspaceCanvas.setPointerCapture(event.pointerId);
    drawFrame(lastBatches);
    return;
  }
  const selMeshAtt = selectedMeshOverlayInfo();
  if (selMeshAtt?.meshInfo?.editable && (activeTool === "mesh" || activeTool === "select")) {
    const vertex = viewportMeshVertices
      .map(item => ({ ...item, distance: Math.hypot(item.screen.x - screen.x, item.screen.y - screen.y) }))
      .filter(item => item.mesh.id === selMeshAtt.meshInfo.id && item.distance <= 10)
      .sort((left, right) => left.distance - right.distance)[0];
    if (vertex) {
      draftMeshVertex = { meshId: selMeshAtt.meshInfo.id, index: vertex.index, ...vertex.local };
      dragState = {
        kind: "mesh",
        mesh: selMeshAtt.meshInfo,
        index: vertex.index,
        transform: getMeshWorldTransform(selMeshAtt.meshInfo),
        camera,
      };
      elements.workspaceCanvas.setPointerCapture(event.pointerId);
      drawFrame(lastBatches);
      return;
    }
  }
  if (activeTool === "mesh") {
    const hitAtt = pickAttachment(screen);
    if (!selMeshAtt || !hitAtt || hitAtt.slot !== selMeshAtt.slot || hitAtt.name !== selMeshAtt.name) {
      if (editorSelection) {
        clearEditorSelection();
      } else {
        setMessage("Select an unweighted mesh attachment in the Tree to move vertices.", true);
      }
    }
    return;
  }

  const hit = workspaceOptions.bones.selectable ? pickBone(screen) : null;
  const additive = event.ctrlKey || event.metaKey || event.shiftKey;
  if (activeTool === "select") {
    if (hit) {
      selectBone(currentSummary.bones[hit.index], { mode: additive ? "toggle" : "replace" });
      return;
    }
    if (!additive && workspaceOptions.images.selectable && workspaceOptions.images.visible) {
      const hitAtt = pickAttachment(screen);
      if (hitAtt) {
        selectAttachment(hitAtt);
        return;
      }
    }
    dragState = { kind: "box-select", startScreen: screen, endScreen: screen, additive };
    elements.workspaceCanvas.setPointerCapture(event.pointerId);
    return;
  }
  if (!["move", "rotate", "scale"].includes(activeTool) || !currentSummary.editable) return;

  const uiScale = Math.min(window.devicePixelRatio || 1, 2);
  const currentGizmo = activeTool === "scale" ? activeGizmoTarget() : null;
  const scaleHandleHit = currentGizmo ? pickScaleHandle(screen, currentGizmo.gizmo) : null;
  if (scaleHandleHit && currentGizmo) {
    if (currentGizmo.targetType === "attachment") {
      startAttachmentTransformDrag(event, currentGizmo, scaleHandleHit, true, additive, screen, world, camera);
      return;
    }
    if (currentGizmo.targetType === "bone" && currentGizmo.bone) {
      const selected = currentBone() ?? currentSummary.bones[currentGizmo.bone.index];
      const selectedTransform = currentGizmo.bone;
      const parent = selectedParentTransform(selectedTransform);
      const activeBones = selectedBoneNames.has(selected.name) ? selectedBoneObjects() : [selected];
      const dragBones = activeBones.map(item => {
        const tf = viewportBones.find(vb => vb.source.name === item.name);
        return {
          bone: item,
          parent: tf ? selectedParentTransform(tf) : { x: 0, y: 0, a: 1, b: 0, c: 0, d: 1 },
          origin: tf ? { x: tf.x, y: tf.y } : { x: 0, y: 0 },
          original: {
            x: item.x,
            y: item.y,
            rotation: item.rotation,
            scale_x: item.scale_x,
            scale_y: item.scale_y,
          },
        };
      });
      dragState = {
        kind: "bone",
        tool: activeTool,
        bone: selected,
        bones: dragBones,
        preservedBoneNames: dragBones.map(db => db.bone.name),
        parent,
        origin: { x: selectedTransform.x, y: selectedTransform.y },
        generation: ++bonePreviewGeneration,
        start: world,
        startAngleDeg: 0,
        totalScaleFactor: 1,
        startClientX: event.clientX,
        startClientY: event.clientY,
        lastClientX: event.clientX,
        lastClientY: event.clientY,
        hitOnStart: true,
        hasMoved: false,
        additive,
        original: { ...selected },
        camera,
        ...initScaleDragFields(currentGizmo.gizmo, screen, scaleHandleHit),
      };
      elements.workspaceCanvas.setPointerCapture(event.pointerId);
      return;
    }
  }

  let selected = editorSelection?.type === "bone"
    ? currentSummary.bones.find(bone => bone.name === editorSelection.key)
    : null;
  const hitBone = hit ? currentSummary.bones[hit.index] : null;
  if (hitBone) {
    if (selectedBoneNames.has(hitBone.name)) {
      selected = hitBone;
      selectedBoneName = hitBone.name;
      editorSelection = { type: "bone", key: hitBone.name };
      lastSelectedTreeBoneName = hitBone.name;
      markTreeSelection();
      updateEditorTools();
    } else if (!selected || selected.name !== hitBone.name) {
      selected = hitBone;
      selectBone(selected);
    }
  }
  if (!selected && editorSelection?.type === "attachment") {
    const attCtx = activeGizmoTarget();
    if (attCtx?.targetType === "attachment") {
      const hitAtt = workspaceOptions.images.visible ? pickAttachment(screen) : null;
      const hitSelf = Boolean(hitAtt && hitAtt.slot === attCtx.att.slot && hitAtt.name === attCtx.att.name);
      startAttachmentTransformDrag(event, attCtx, "xy", hitSelf, additive, screen, world, camera);
      return;
    }
  }
  if (!selected) {
    if (!additive && workspaceOptions.images.selectable && workspaceOptions.images.visible) {
      const hitAtt = pickAttachment(screen);
      if (hitAtt) {
        selectAttachment(hitAtt);
        return;
      }
    }
    if (editorSelection) {
      clearEditorSelection();
    } else {
      setMessage("Select a bone or attachment before using Transform.", true);
    }
    return;
  }
  const selectedTransform = viewportBones.find(bone => bone.source.name === selected.name);
  if (!selectedTransform) return;
  const parent = selectedParentTransform(selectedTransform);
  const startDir = inverseTransformVector(
    parent,
    world.x - selectedTransform.x,
    world.y - selectedTransform.y,
  );
  const startAngleDeg = startDir && Math.hypot(startDir.x, startDir.y) > 1e-6
    ? Math.atan2(startDir.y, startDir.x) * 180 / Math.PI
    : 0;
  const activeBones = selectedBoneNames.has(selected.name) ? selectedBoneObjects() : [selected];
  const dragBones = activeBones.map(item => {
    const tf = viewportBones.find(vb => vb.source.name === item.name);
    return {
      bone: item,
      parent: tf ? selectedParentTransform(tf) : { x: 0, y: 0, a: 1, b: 0, c: 0, d: 1 },
      origin: tf ? { x: tf.x, y: tf.y } : { x: 0, y: 0 },
      original: {
        x: item.x,
        y: item.y,
        rotation: item.rotation,
        scale_x: item.scale_x,
        scale_y: item.scale_y,
      },
    };
  });
  const boneGizmo = getScaleGizmoMetrics(
    { x: selectedTransform.x, y: selectedTransform.y },
    getBoneDirectionWorld(selectedTransform),
    worldToCanvas,
    uiScale,
  );
  dragState = {
    kind: "bone",
    tool: activeTool,
    bone: selected,
    bones: dragBones,
    preservedBoneNames: dragBones.map(db => db.bone.name),
    parent,
    origin: { x: selectedTransform.x, y: selectedTransform.y },
    generation: ++bonePreviewGeneration,
    start: world,
    startAngleDeg,
    totalScaleFactor: 1,
    startClientX: event.clientX,
    startClientY: event.clientY,
    lastClientX: event.clientX,
    lastClientY: event.clientY,
    hitOnStart: Boolean(hitBone),
    hasMoved: false,
    additive,
    original: {
      x: selected.x,
      y: selected.y,
      rotation: selected.rotation,
      scale_x: selected.scale_x,
      scale_y: selected.scale_y,
    },
    camera,
    ...initScaleDragFields(boneGizmo, screen, "xy"),
  };
  elements.workspaceCanvas.setPointerCapture(event.pointerId);
}

function moveCanvasDrag(event) {
  if (!dragState) {
    if (!previewing && activeTool === "scale" && currentSummary && viewportTransform) {
      const gizmoCtx = activeGizmoTarget();
      const nextHover = gizmoCtx ? pickScaleHandle(getCanvasPoint(event), gizmoCtx.gizmo) : null;
      elements.workspaceCanvas.style.cursor = nextHover ? "pointer" : "";
      if (nextHover !== hoveredScaleHandle) {
        hoveredScaleHandle = nextHover;
        drawFrame(lastBatches);
      }
    } else if (hoveredScaleHandle || elements.workspaceCanvas.style.cursor) {
      const hadHover = hoveredScaleHandle !== null;
      hoveredScaleHandle = null;
      elements.workspaceCanvas.style.cursor = "";
      if (hadHover && currentSummary) drawFrame(lastBatches);
    }
    return;
  }
  if (dragState.kind === "box-select") {
    dragState.endScreen = getCanvasPoint(event);
    scheduleCanvasRedraw();
    return;
  }
  if (dragState.kind === "pan") {
    const dx = event.clientX - dragState.lastClientX;
    const dy = event.clientY - dragState.lastClientY;
    dragState.lastClientX = event.clientX;
    dragState.lastClientY = event.clientY;
    const canvasRect = cachedCanvasRect || elements.workspaceCanvas.getBoundingClientRect();
    const scaleX = elements.workspaceCanvas.width / (canvasRect.width || 1);
    const scaleY = elements.workspaceCanvas.height / (canvasRect.height || 1);
    const deltaX = (dx * scaleX) / viewportTransform.scale;
    const deltaY = (dy * scaleY) / viewportTransform.scale;
    const zoom = viewportCamera?.zoom ?? 1;
    viewportCamera = {
      zoom,
      centerX: (viewportCamera?.centerX ?? viewportTransform.centerX) - deltaX,
      centerY: (viewportCamera?.centerY ?? viewportTransform.centerY) + deltaY,
    };
    scheduleCanvasRedraw();
    return;
  }
  const world = eventPointToWorld(event);
  if (dragState.kind === "create-bone") {
    dragState.end = world;
  } else if (dragState.kind === "bone") {
    if (!dragState.hasMoved && Math.hypot(event.clientX - dragState.startClientX, event.clientY - dragState.startClientY) < 4) {
      return;
    }
    dragState.hasMoved = true;
    const worldDx = world.x - dragState.start.x;
    const worldDy = world.y - dragState.start.y;
    let deltaAngle = 0;
    let scaleFactors = { factorX: 1, factorY: 1 };
    if (dragState.tool === "rotate") {
      const direction = inverseTransformVector(
        dragState.parent,
        world.x - dragState.origin.x,
        world.y - dragState.origin.y,
      );
      if (direction && Math.hypot(direction.x, direction.y) > 1e-6) {
        const curAngleDeg = Math.atan2(direction.y, direction.x) * 180 / Math.PI;
        deltaAngle = ((curAngleDeg - dragState.startAngleDeg + 180) % 360 + 360) % 360 - 180;
      }
    } else if (dragState.tool === "scale") {
      const uiScale = Math.min(window.devicePixelRatio || 1, 2);
      scaleFactors = computeScaleDragFactors(dragState, getCanvasPoint(event), uiScale);
    }
    const transforms = (dragState.bones ?? []).map(db => {
      const entry = { name: db.bone.name, ...db.original };
      if (dragState.tool === "move") {
        const localDelta = inverseTransformVector(db.parent, worldDx, worldDy);
        if (localDelta) {
          entry.x += localDelta.x;
          entry.y += localDelta.y;
        }
      } else if (dragState.tool === "rotate") {
        entry.rotation += deltaAngle;
      } else if (dragState.tool === "scale") {
        entry.scale_x = Math.abs(entry.scale_x) > 1e-6
          ? entry.scale_x * scaleFactors.factorX
          : (scaleFactors.factorX - 1);
        entry.scale_y = Math.abs(entry.scale_y) > 1e-6
          ? entry.scale_y * scaleFactors.factorY
          : (scaleFactors.factorY - 1);
      }
      return entry;
    });
    dragState.lastClientX = event.clientX;
    dragState.lastClientY = event.clientY;
    draftBoneTransforms = transforms;
    draftBoneTransform = transforms.find(t => t.name === dragState.bone.name) ?? transforms[0] ?? null;
    if (draftBoneTransform) updateTransformControls(draftBoneTransform);
    if (transforms.length && (dragState.tool === "rotate" || dragState.tool === "move" || dragState.tool === "scale")) {
      queueBonePreview(transforms, dragState.generation);
    }
    return;
  } else if (dragState.kind === "attachment") {
    if (!dragState.hasMoved && Math.hypot(event.clientX - dragState.startClientX, event.clientY - dragState.startClientY) < 4) {
      return;
    }
    dragState.hasMoved = true;
    if (!isAttachmentTransformEditable(dragState.att)) {
      dragState.blockedReason = `Attachment type "${dragState.att.kind}" does not support direct Transform.`;
      return;
    }
    let worldDx = 0;
    let worldDy = 0;
    let dx = 0;
    let dy = 0;
    let dRot = 0;
    let scaleFx = 1;
    let scaleFy = 1;
    if (dragState.tool === "move") {
      worldDx = world.x - dragState.start.x;
      worldDy = world.y - dragState.start.y;
      const localDelta = inverseTransformVector(dragState.slotBone, worldDx, worldDy);
      if (localDelta) {
        dx = localDelta.x;
        dy = localDelta.y;
      }
    } else if (dragState.tool === "rotate") {
      const vx = world.x - dragState.originWorld.x;
      const vy = world.y - dragState.originWorld.y;
      if (Math.hypot(vx, vy) > 1e-6) {
        const curAngleDeg = Math.atan2(vy, vx) * 180 / Math.PI;
        let delta = ((curAngleDeg - dragState.startAngleDeg + 180) % 360 + 360) % 360 - 180;
        const det = dragState.slotBone.a * dragState.slotBone.d - dragState.slotBone.b * dragState.slotBone.c;
        if (det < 0) delta = -delta;
        dRot = delta;
      }
    } else if (dragState.tool === "scale") {
      const uiScale = Math.min(window.devicePixelRatio || 1, 2);
      const factors = computeScaleDragFactors(dragState, getCanvasPoint(event), uiScale);
      scaleFx = factors.factorX;
      scaleFy = factors.factorY;
    }
    const base = dragState.baseValues ?? { x: 0, y: 0, rotation: 0, scale_x: 1, scale_y: 1 };
    draftAttachmentTransform = {
      slot: dragState.att.slot,
      name: dragState.att.name,
      skin: dragState.att.skin,
      originWorld: dragState.originWorld,
      axisXWorld: dragState.axisXWorld,
      worldDx,
      worldDy,
      dx,
      dy,
      dRot,
      scaleFx,
      scaleFy,
      previewValues: {
        x: base.x + dx,
        y: base.y + dy,
        rotation: base.rotation + dRot,
        scale_x: base.scale_x * scaleFx,
        scale_y: base.scale_y * scaleFy,
      },
    };
    dragState.lastClientX = event.clientX;
    dragState.lastClientY = event.clientY;
    updateTransformControls(null, dragState.att);
  } else if (dragState.kind === "mesh") {
    const local = inverseTransformPoint(dragState.transform, world.x, world.y);
    if (local) draftMeshVertex = { meshId: dragState.mesh.id, index: dragState.index, ...local };
  }
  scheduleCanvasRedraw();
}

function queueBonePreview(transforms, generation) {
  const list = Array.isArray(transforms) ? transforms : [transforms];
  pendingBonePreview = { transforms: list, generation };
  if (bonePreviewPromise) return;
  bonePreviewPromise = (async () => {
    while (pendingBonePreview) {
      const request = pendingBonePreview;
      pendingBonePreview = null;
      try {
        const anim = poseMode === "animate" ? (elements.workspaceAnimation?.value || null) : null;
        const frame = await invoke("preview_pose_bone_transforms", {
          input: requireInput(),
          atlas: selectedAtlas(),
          animation: anim,
          time: anim ? timelineCurrentTime : null,
          transforms: request.transforms.map(t => ({
            bone: t.name,
            x: t.x,
            y: t.y,
            rotation: t.rotation,
            scale_x: t.scale_x,
            scale_y: t.scale_y,
          })),
        });
        if (request.generation === bonePreviewGeneration && dragState?.kind === "bone") {
          if (frame?.bones) syncSummaryBones(frame.bones);
          lastBatches = frame.batches;
          drawFrame(lastBatches);
        }
      } catch (error) {
        if (request.generation === bonePreviewGeneration) setMessage(String(error), true);
      }
    }
  })().finally(() => {
    bonePreviewPromise = null;
    if (pendingBonePreview) {
      queueBonePreview(pendingBonePreview.transforms, pendingBonePreview.generation);
    }
  });
}

async function stopLiveBonePreview() {
  bonePreviewGeneration += 1;
  pendingBonePreview = null;
  if (bonePreviewPromise) await bonePreviewPromise;
}

async function resetWorkspacePose() {
  const frame = await invoke("workspace_frame", {
    input: requireInput(),
    atlas: selectedAtlas(),
    includeTextures: false,
  });
  if (frame.bones) syncSummaryBones(frame.bones);
  lastBatches = frame.batches;
  drawFrame(lastBatches);
}

function uniqueBoneName() {
  const names = new Set((currentSummary?.bones ?? []).map(bone => bone.name));
  let suffix = names.size + 1;
  let name = `bone_${suffix}`;
  while (names.has(name)) name = `bone_${++suffix}`;
  return name;
}

async function finishCanvasDrag(event) {
  cachedCanvasRect = null;
  if (!dragState) return;
  const drag = dragState;
  if (drag.kind === "pan") {
    dragState = null;
    try { elements.workspaceCanvas.releasePointerCapture(event.pointerId); } catch (_) {}
    return;
  }
  if (drag.kind === "box-select") {
    const endScreen = getCanvasPoint(event);
    dragState = null;
    try { elements.workspaceCanvas.releasePointerCapture(event.pointerId); } catch (_) {}
    const moved = Math.hypot(endScreen.x - drag.startScreen.x, endScreen.y - drag.startScreen.y);
    if (moved < 5) {
      if (!drag.additive) clearEditorSelection();
      else drawFrame(lastBatches);
      return;
    }
    const minX = Math.min(drag.startScreen.x, endScreen.x);
    const maxX = Math.max(drag.startScreen.x, endScreen.x);
    const minY = Math.min(drag.startScreen.y, endScreen.y);
    const maxY = Math.max(drag.startScreen.y, endScreen.y);
    const inRect = p => p.x >= minX && p.x <= maxX && p.y >= minY && p.y <= maxY;
    const matched = [];
    if (workspaceOptions.bones.selectable) {
      for (const bone of viewportBones) {
        const start = worldToCanvas({ x: bone.x, y: bone.y });
        if ((bone.source.length ?? 0) <= 0.001) {
          if (inRect(start)) matched.push(bone.source.name);
          continue;
        }
        const end = worldToCanvas({ x: bone.endX, y: bone.endY });
        let hitBox = false;
        for (let t = 0; t <= 1.001; t += 0.25) {
          const pt = { x: start.x + (end.x - start.x) * t, y: start.y + (end.y - start.y) * t };
          if (inRect(pt)) {
            hitBox = true;
            break;
          }
        }
        if (hitBox) matched.push(bone.source.name);
      }
    }
    selectMultipleBones(matched, drag.additive);
    return;
  }
  const world = eventPointToWorld(event);
  dragState = null;
  if (drag.kind === "bone") await stopLiveBonePreview();
  try {
    if (drag.kind === "create-bone") {
      const parent = drag.parentName
        ? viewportBones.find(item => item.source.name === drag.parentName)
        : null;
      const parentMatrix = parent ?? { x: 0, y: 0, a: 1, b: 0, c: 0, d: 1 };
      const start = inverseTransformPoint(parentMatrix, drag.start.x, drag.start.y);
      const end = inverseTransformPoint(parentMatrix, world.x, world.y);
      if (!start || !end) throw new Error("Cannot create bone in parent coordinate space.");
      const dx = end.x - start.x;
      const dy = end.y - start.y;
      const length = Math.hypot(dx, dy);
      if (length < 0.01) throw new Error("Drag a bit farther to create a bone.");
      openBoneCreateModal({
        parentName: drag.parentName,
        x: start.x,
        y: start.y,
        rotation: Math.atan2(dy, dx) * 180 / Math.PI,
        length,
      });
      setMessage("Enter a name for the new bone.");
    } else if (drag.kind === "bone" && !draftBoneTransform) {
      if (!drag.hitOnStart && !drag.additive) {
        const hitAtt = (workspaceOptions.images.selectable && workspaceOptions.images.visible)
          ? pickAttachment(getCanvasPoint(event))
          : null;
        if (hitAtt) selectAttachment(hitAtt);
        else clearEditorSelection();
      }
    } else if (drag.kind === "attachment") {
      if (drag.blockedReason && drag.hasMoved) {
        draftAttachmentTransform = null;
        setMessage(drag.blockedReason, true);
        drawFrame(lastBatches);
        return;
      }
      if (!draftAttachmentTransform) {
        if (!drag.hitOnStart && !drag.additive) {
          const hitAtt = (workspaceOptions.images.selectable && workspaceOptions.images.visible)
            ? pickAttachment(getCanvasPoint(event))
            : null;
          if (hitAtt) selectAttachment(hitAtt);
          else clearEditorSelection();
        }
        return;
      }
      const draft = draftAttachmentTransform;
      draftAttachmentTransform = null;
      const summary = await invoke("apply_attachment_transform", {
        input: requireInput(),
        atlas: selectedAtlas(),
        skin: draft.skin,
        slot: draft.slot,
        attachment: draft.name,
        dx: draft.dx,
        dy: draft.dy,
        dRot: draft.dRot,
        scaleFx: draft.scaleFx,
        scaleFy: draft.scaleFy,
        pivotX: drag.localOrigin.x,
        pivotY: drag.localOrigin.y,
      });
      renderSummary(summary);
      await refreshWorkspacePose(summary.source);
      selectAttachment(drag.att);
      setMessage(`Updated attachment "${draft.name}" Transform from viewport.`);
    } else if (drag.kind === "bone" && draftBoneTransform) {
      const transforms = draftBoneTransforms?.length ? draftBoneTransforms : [draftBoneTransform];
      draftBoneTransform = null;
      draftBoneTransforms = null;
      if (poseMode === "animate") {
        const prop = drag.tool === "move" ? "translate" : drag.tool;
        const rawAnim = elements.workspaceAnimation?.value || null;
        const anim = rawAnim && rawAnim !== "__new__" ? rawAnim : null;
        const frame = await invoke("preview_pose_bone_transforms", {
          input: requireInput(),
          atlas: selectedAtlas(),
          animation: anim,
          time: anim ? timelineCurrentTime : null,
          transforms: transforms.map(t => ({
            bone: t.name,
            x: t.x,
            y: t.y,
            rotation: t.rotation,
            scale_x: t.scale_x,
            scale_y: t.scale_y,
          })),
        });
        if (frame?.bones) syncSummaryBones(frame.bones);
        lastBatches = frame.batches;
        drawFrame(lastBatches);
        if (autoKeyEnabled && anim && ["rotate", "translate", "scale"].includes(prop)) {
          await saveMultipleBoneKeyframeProps(
            transforms.map(t => ({ boneState: t, props: [prop] })),
            { auto: true },
          );
          return;
        }
        if (["rotate", "translate", "scale"].includes(prop)) {
          for (const t of transforms) markDirtyBoneProp(t.name, prop);
        }
        updateTransformControls(currentBone());
        updateKeyButtonsState(currentBone());
        setMessage(
          transforms.length > 1
            ? `Adjusted pose for ${transforms.length} bones. Click Key in Transform to save keyframes.`
            : `Adjusted pose for "${transforms[0].name}". Click Key in Transform to save keyframes.`,
        );
      } else {
        const preservedNames = drag.preservedBoneNames?.length ? drag.preservedBoneNames : transforms.map(t => t.name);
        const summary = await invoke("apply_bone_transforms", {
          input: requireInput(),
          atlas: selectedAtlas(),
          transforms: transforms.map(t => ({
            bone: t.name,
            x: t.x,
            y: t.y,
            rotation: t.rotation,
            scale_x: t.scale_x,
            scale_y: t.scale_y,
          })),
        });
        renderSummary(summary);
        await renderSetupPose(summary.source);
        restoreBoneSelection(preservedNames, drag.bone.name);
        setMessage(
          transforms.length > 1
            ? `Updated ${transforms.length} bones from viewport.`
            : `Updated bone "${drag.bone.name}" from viewport.`,
        );
      }
    } else if (drag.kind === "mesh" && draftMeshVertex) {
      const vertex = draftMeshVertex;
      const summary = await invoke("apply_mesh_vertex_transform", {
        input: requireInput(),
        atlas: selectedAtlas(),
        skin: drag.mesh.skin,
        slot: drag.mesh.slot,
        attachment: drag.mesh.name,
        vertexIndex: drag.index,
        x: vertex.x,
        y: vertex.y,
      });
      draftMeshVertex = null;
      renderSummary(summary);
      await refreshWorkspacePose(summary.source);
      const mesh = summary.meshes.find(item => item.skin === drag.mesh.skin && item.slot === drag.mesh.slot && item.name === drag.mesh.name);
      if (mesh) {
        selectAttachment({ slot: mesh.slot, name: mesh.name, kind: "mesh", skin: mesh.skin });
        if (mesh.editable) setActiveTool("mesh");
      }
      setMessage(`Moved vertex ${drag.index + 1} of mesh "${drag.mesh.name}".`);
    }
  } catch (error) {
    draftBoneTransform = null;
    draftBoneTransforms = null;
    draftMeshVertex = null;
    draftAttachmentTransform = null;
    let message = String(error);
    if (drag.kind === "bone") {
      try {
        await resetWorkspacePose();
      } catch (resetError) {
        message += `; failed to reset viewport: ${resetError}`;
      }
    }
    setMessage(message, true);
    drawFrame(lastBatches);
  }
}

async function cancelCanvasDrag() {
  const drag = dragState;
  dragState = null;
  draftBoneTransform = null;
  draftBoneTransforms = null;
  draftMeshVertex = null;
  draftAttachmentTransform = null;
  hoveredScaleHandle = null;
  if (drag?.kind === "bone") {
    try {
      await stopLiveBonePreview();
      if (poseMode === "animate" && elements.workspaceAnimation?.value) {
        await seekTimeline(timelineCurrentTime);
      } else {
        await resetWorkspacePose();
      }
    } catch (error) {
      setMessage(String(error), true);
    }
  }
  drawFrame(lastBatches);
}

async function deleteCurrentSelection() {
  if (!editorSelection || !currentSummary?.editable) return;
  let confirmPrompt = "Are you sure you want to delete the selected item?";
  if (editorSelection.type === "bone") {
    confirmPrompt = `Are you sure you want to delete bone "${editorSelection.key}"?`;
  } else if (editorSelection.type === "constraint") {
    const c = currentSummary.constraints.find(item => item.id === editorSelection.key);
    confirmPrompt = `Are you sure you want to delete constraint "${c?.name || editorSelection.key}"?`;
  } else if (editorSelection.type === "attachment") {
    const att = selectedAttachmentTarget();
    confirmPrompt = `Are you sure you want to delete attachment "${att?.name || editorSelection.name || ""}"?`;
  }
  if (!(await confirmDeleteIfNeeded(confirmPrompt))) return;
  try {
    if (editorSelection.type === "bone") {
      const bone = currentBone();
      const parent = bone?.parent_index === null || bone?.parent_index === undefined
        ? null
        : currentSummary.bones[bone.parent_index];
      const summary = await invoke("edit_bone_structure", {
        input: requireInput(),
        atlas: selectedAtlas(),
        operation: "delete",
        name: editorSelection.key,
        parent: null,
        x: 0,
        y: 0,
        rotation: 0,
        length: 0,
      });
      renderSummary(summary);
      await refreshWorkspacePose(summary.source);
      selectBone(parent ? summary.bones.find(item => item.name === parent.name) : null);
      setMessage(`Deleted bone "${editorSelection?.key ?? bone?.name ?? ""}".`);
    } else if (editorSelection.type === "constraint") {
      const constraint = currentSummary.constraints.find(item => item.id === editorSelection.key);
      if (!constraint) return;
      const summary = await invoke("edit_constraint_structure", {
        input: requireInput(),
        atlas: selectedAtlas(),
        operation: "delete",
        kind: constraint.kind,
        name: constraint.name,
        bone: "",
        target: "",
      });
      renderSummary(summary);
      await refreshWorkspacePose(summary.source);
      editorSelection = null;
      updateEditorTools();
      setMessage(`Deleted constraint "${constraint.name}".`);
    } else if (editorSelection.type === "attachment") {
      const att = selectedAttachmentTarget();
      if (!att) return;
      const summary = await invoke("delete_attachment", {
        input: requireInput(),
        atlas: selectedAtlas(),
        skin: att.skin,
        slot: att.slot,
        attachment: att.name,
      });
      editorSelection = null;
      attEditMeshExpanded = false;
      renderSummary(summary);
      await refreshWorkspacePose(summary.source);
      updateEditorTools();
      setMessage(`Deleted attachment "${att.name}".`);
    }
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
}

elements.workspaceCanvas.addEventListener("pointerdown", startCanvasDrag);
elements.workspaceCanvas.addEventListener("pointermove", moveCanvasDrag);
elements.workspaceCanvas.addEventListener("pointerup", finishCanvasDrag);
elements.workspaceCanvas.addEventListener("pointercancel", () => {
  cancelCanvasDrag();
});
elements.workspaceCanvas.addEventListener("pointerleave", () => {
  if (!dragState && (hoveredScaleHandle || elements.workspaceCanvas.style.cursor)) {
    const hadHover = hoveredScaleHandle !== null;
    hoveredScaleHandle = null;
    elements.workspaceCanvas.style.cursor = "";
    if (hadHover && currentSummary) drawFrame(lastBatches);
  }
});
elements.workspaceCanvas.addEventListener("wheel", event => {
  if (!currentSummary || !viewportTransform) return;
  event.preventDefault();
  const point = getCanvasPoint(event);
  const anchoredWorld = canvasToWorld(point);
  const fitScale = viewportTransform.scale / (viewportCamera?.zoom ?? 1);
  const zoom = Math.max(
    0.1,
    Math.min(20, (viewportCamera?.zoom ?? 1) * Math.exp(-event.deltaY * 0.001)),
  );
  const scale = fitScale * zoom;
  viewportCamera = {
    zoom,
    centerX: anchoredWorld.x - (point.x - viewportTransform.width / 2) / scale,
    centerY: anchoredWorld.y + (point.y - viewportTransform.height / 2) / scale,
  };
  drawFrame(lastBatches);
}, { passive: false });
for (const button of document.querySelectorAll(".tool-button[data-tool]")) {
  button.addEventListener("click", () => {
    const tool = button.dataset.tool;
    setActiveTool(tool !== "select" && activeTool === tool ? "select" : tool);
  });
}
function initDockedPanels() {
  const leftPanel = $("#dockedLeftPanel");
  const timelinePanel = $("#dockedTimelinePanel");
  const leftResizer = $("#leftResizer");
  const bottomResizer = $("#bottomResizer");

  const contentTree = $("#dockTreeContent");
  const contentSkins = $("#dockSkinsContent");
  const contentGraph = $("#dockGraphContent");
  const collapseTimelineBtn = $("#collapseTimelineBtn");

  const toggleTreeBtn = $("#toggleTreeBtn");
  const toggleSkinsBtn = $("#toggleSkinsBtn");
  const toggleTimelineBtn = $("#toggleTimelineBtn");
  const toggleGraphBtn = $("#toggleGraphBtn");

  const DOCK_TABS = [
    { key: "tree", content: contentTree, toggle: toggleTreeBtn },
    { key: "skins", content: contentSkins, toggle: toggleSkinsBtn },
    { key: "graph", content: contentGraph, toggle: toggleGraphBtn },
  ];

  function updateDockNavState() {
    const isLeftOpen = leftPanel && !leftPanel.classList.contains("collapsed");
    for (const item of DOCK_TABS) {
      const isActive = item.content && item.content.classList.contains("active");
      if (item.toggle) {
        item.toggle.classList.toggle("active", Boolean(isLeftOpen && isActive));
      }
    }

    const isAnimate = poseMode === "animate";
    const isTimelineOpen = isAnimate && timelinePanel && !timelinePanel.classList.contains("collapsed");
    if (toggleTimelineBtn) {
      toggleTimelineBtn.classList.toggle("active", Boolean(isTimelineOpen));
    }
  }

  function setDockTab(tab) {
    if (!leftPanel) return;
    const valid = DOCK_TABS.some(t => t.key === tab) ? tab : "tree";
    for (const item of DOCK_TABS) {
      const isMatch = item.key === valid;
      item.content?.classList.toggle("active", isMatch);
    }
    leftPanel.classList.remove("collapsed");
    leftResizer?.classList.remove("collapsed");
    updateDockNavState();
    resizeWorkspaceCanvas();
    if (valid === "graph") {
      requestAnimationFrame(() => { refreshGraphViewFn(false); });
    }
  }

  for (const item of DOCK_TABS) {
    item.toggle?.addEventListener("click", () => {
      const isLeftOpen = leftPanel && !leftPanel.classList.contains("collapsed");
      const isActive = item.content && item.content.classList.contains("active");
      if (isLeftOpen && isActive) {
        leftPanel?.classList.add("collapsed");
        leftResizer?.classList.add("collapsed");
      } else {
        setDockTab(item.key);
      }
      updateDockNavState();
      resizeWorkspaceCanvas();
    });
  }

  collapseTimelineBtn?.addEventListener("click", () => {
    timelinePanel?.classList.add("collapsed");
    bottomResizer?.classList.add("collapsed");
    updateDockNavState();
    resizeWorkspaceCanvas();
  });

  toggleTimelineBtn?.addEventListener("click", () => {
    if (!timelinePanel || poseMode !== "animate") return;
    const isTimelineOpen = !timelinePanel.classList.contains("collapsed");
    timelinePanel.classList.toggle("collapsed", isTimelineOpen);
    bottomResizer?.classList.toggle("collapsed", isTimelineOpen);
    updateDockNavState();
    resizeWorkspaceCanvas();
  });

  // Resizing state
  let isResizingLeft = false;
  let startX = 0;
  let startWidth = 0;

  leftResizer?.addEventListener("pointerdown", event => {
    isResizingLeft = true;
    startX = event.clientX;
    startWidth = leftPanel?.getBoundingClientRect().width || 300;
    leftResizer.setPointerCapture?.(event.pointerId);
    document.body.classList.add("resizing-v");
    leftResizer.classList.add("resizing");
    event.preventDefault();
  });

  let isResizingBottom = false;
  let startY = 0;
  let startHeight = 0;

  bottomResizer?.addEventListener("pointerdown", event => {
    isResizingBottom = true;
    startY = event.clientY;
    startHeight = timelinePanel?.getBoundingClientRect().height || 220;
    bottomResizer.setPointerCapture?.(event.pointerId);
    document.body.classList.add("resizing-h");
    bottomResizer.classList.add("resizing");
    event.preventDefault();
  });

  document.addEventListener("pointermove", event => {
    if (isResizingLeft && leftPanel) {
      const dx = event.clientX - startX;
      const minW = 200;
      const maxW = Math.max(minW, window.innerWidth - 320);
      const newWidth = Math.max(minW, Math.min(maxW, startWidth - dx));
      leftPanel.style.width = `${newWidth}px`;
      resizeWorkspaceCanvas();
    }
    if (isResizingBottom && timelinePanel) {
      const dy = event.clientY - startY;
      const minH = 90;
      const maxH = Math.max(minH, window.innerHeight - 200);
      const newHeight = Math.max(minH, Math.min(maxH, startHeight - dy));
      timelinePanel.style.height = `${newHeight}px`;
      resizeWorkspaceCanvas();
    }
  });

  const stopResize = () => {
    if (isResizingLeft) {
      isResizingLeft = false;
      document.body.classList.remove("resizing-v");
      leftResizer?.classList.remove("resizing");
      resizeWorkspaceCanvas();
    }
    if (isResizingBottom) {
      isResizingBottom = false;
      document.body.classList.remove("resizing-h");
      bottomResizer?.classList.remove("resizing");
      resizeWorkspaceCanvas();
    }
  };

  document.addEventListener("pointerup", stopResize);
  document.addEventListener("pointercancel", stopResize);

  syncDockNavState = updateDockNavState;
  setDockTabFn = setDockTab;
  updateDockNavState();
}

initDockedPanels();

async function handleUndo() {
  if (!currentSummary?.can_undo) return;
  try {
    const summary = await invoke("undo_spine", {
      input: requireInput(),
      atlas: selectedAtlas(),
    });
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    setMessage("Undone.");
  } catch (error) {
    setMessage(String(error), true);
  }
}

async function handleRedo() {
  if (!currentSummary?.can_redo) return;
  try {
    const summary = await invoke("redo_spine", {
      input: requireInput(),
      atlas: selectedAtlas(),
    });
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    setMessage("Redone.");
  } catch (error) {
    setMessage(String(error), true);
  }
}

$("#undoBtn").addEventListener("click", handleUndo);
$("#redoBtn").addEventListener("click", handleRedo);

window.addEventListener("keydown", event => {
  if (matchesAppHotkey(event, "settings", "F12")) {
    event.preventDefault();
    toggleSettingsModal();
    return;
  }
  if (matchesAppHotkey(event, "import_data", "Ctrl+I")) {
    event.preventDefault();
    openImportModal();
    return;
  }
  if (matchesAppHotkey(event, "export", "Ctrl+E")) {
    event.preventDefault();
    openExportModal();
    return;
  }
  const anyModalOpen = !$("#boneCreateModal")?.classList.contains("hidden")
    || !$("#inspectorActionModal")?.classList.contains("hidden")
    || !$("#importDataModal")?.classList.contains("hidden")
    || !$("#exportModal")?.classList.contains("hidden")
    || !$("#settingsModal")?.classList.contains("hidden");
  if (anyModalOpen || ["INPUT", "TEXTAREA"].includes(document.activeElement?.tagName)) {
    return;
  }
  if (matchesAppHotkey(event, "undo", "Ctrl+Z")) {
    event.preventDefault();
    handleUndo();
    return;
  }
  if (matchesAppHotkey(event, "redo", "Ctrl+Y")
      || ((event.ctrlKey || event.metaKey) && event.shiftKey && !event.altKey && event.key.toLowerCase() === "z")) {
    event.preventDefault();
    handleRedo();
    return;
  }
  if (matchesAppHotkey(event, "play_toggle", "Space")
      && currentSummary
      && !elements.previewToggle?.disabled
      && document.activeElement?.tagName !== "BUTTON"
      && document.activeElement?.tagName !== "SELECT") {
    event.preventDefault();
    elements.previewToggle.click();
  }
});
for (const button of document.querySelectorAll("[data-transform-tool]")) {
  button.addEventListener("click", () => {
    const tool = button.dataset.transformTool;
    setActiveTool(activeTool === tool ? "select" : tool);
  });
}
for (const input of document.querySelectorAll("[data-transform-field]")) {
  input.addEventListener("change", applyTransformFields);
}
for (const button of document.querySelectorAll("[data-key-prop]")) {
  button.addEventListener("click", () => saveBoneKeyframe(button.dataset.keyProp));
}
for (const dot of document.querySelectorAll(".opt-dot")) {
  dot.addEventListener("click", () => {
    const group = dot.dataset.optGroup;
    const key = dot.dataset.optKey;
    if (!workspaceOptions[group]) return;
    workspaceOptions[group][key] = !workspaceOptions[group][key];
    syncWorkspaceOptionDots();
    drawFrame(lastBatches);
  });
}
$("#autoMeshBtn")?.addEventListener("click", runAutoMeshForSelection);
$("#deleteMeshBtn")?.addEventListener("click", removeMeshFromSelection);
document.addEventListener("pointerdown", event => {
  const menu = $("#inspBoneNewMenu");
  if (!menu || menu.classList.contains("hidden")) return;
  if (!event.target.closest("#inspBoneNewMenu, #inspBoneNewBtn")) {
    menu.classList.add("hidden");
    $("#inspBoneNewBtn")?.classList.remove("open");
    $("#inspBoneNewBtn")?.setAttribute("aria-expanded", "false");
  }
});
$("#poseModeToggle")?.addEventListener("click", () => {
  setPoseMode(poseMode === "animate" ? "setup" : "animate");
});
$("#deleteKeyframeBtn")?.addEventListener("click", deleteSelectedKeyframe);
$("#timelineRuler").addEventListener("pointerdown", scrubTimelineStart);
$(".layer-timeline")?.addEventListener("scroll", () => {
  if (!currentSummary || poseMode !== "animate" || timelineScrollRaf) return;
  timelineScrollRaf = requestAnimationFrame(() => {
    timelineScrollRaf = 0;
    const metrics = timelineMetrics();
    renderVisibleRulerAndGuides(metrics);
  });
}, { passive: true });
if ($(".layer-timeline") && typeof ResizeObserver !== "undefined") {
  new ResizeObserver(() => {
    if (poseMode === "animate" && currentSummary) {
      lastTimelineRulerWindow = null;
      renderVisibleRulerAndGuides(timelineMetrics(), true);
    }
  }).observe($(".layer-timeline"));
}
$(".layer-timeline")?.addEventListener("wheel", event => {
  if (!currentSummary || poseMode !== "animate") return;
  const layerEl = event.currentTarget;
  if (event.shiftKey) {
    event.preventDefault();
    layerEl.scrollLeft += event.deltaY;
    renderVisibleRulerAndGuides(timelineMetrics());
    return;
  }
  if (!event.target.closest("#timelineRuler")) {
    return;
  }
  event.preventDefault();
  const factor = event.deltaY < 0 ? 1.16 : 1 / 1.16;
  const oldPx = timelinePxPerFrame;
  const nextPx = Math.max(
    TIMELINE_MIN_PX_PER_FRAME,
    Math.min(TIMELINE_MAX_PX_PER_FRAME, Math.round(oldPx * factor * 100) / 100),
  );
  if (Math.abs(nextPx - oldPx) < 0.01) return;

  const layerRect = layerEl.getBoundingClientRect();
  const sidebarW = $(".layer-name-heading")?.getBoundingClientRect().width || 205;
  const viewTrackX = Math.max(0, event.clientX - layerRect.left - sidebarW);
  const rulerX = viewTrackX + layerEl.scrollLeft;
  const anchorFrame = Math.max(0, (rulerX - TIMELINE_PAD_LEFT) / oldPx);

  timelinePxPerFrame = nextPx;
  lastTimelineRulerWindow = null;
  const anim = elements.workspaceAnimation?.value ?? "";
  const metrics = timelineMetrics(anim);
  const newScrollLeft = Math.max(0, TIMELINE_PAD_LEFT + anchorFrame * nextPx - viewTrackX);
  renderWorkspaceTimeline(anim);
  layerEl.scrollLeft = newScrollLeft;
  renderVisibleRulerAndGuides(timelineMetrics(anim), true);
}, { passive: false });
document.addEventListener("pointermove", event => {
  if (keyDragState) {
    const { track, startClientX } = keyDragState;
    const { fps, totalFrames } = timelineMetrics();
    const cursorFrame = timelineClientXToFrame(track, event.clientX);
    if (Math.abs(event.clientX - startClientX) >= 3) {
      keyDragState.moved = true;
    }
    if (keyDragState.moved) {
      $("#workspaceTimeline")?.querySelectorAll(".timeline-connector").forEach(el => el.remove());
      const deltaFrames = Math.max(-keyDragState.minOrigFrame, cursorFrame - keyDragState.anchorOrigFrame);
      keyDragState.deltaFrames = deltaFrames;
      let maxTargetFrame = totalFrames;
      const seenEls = new Set();
      for (const item of keyDragState.movingItems) {
        const targetFrame = Math.max(0, item.origFrame + deltaFrames);
        if (targetFrame > maxTargetFrame) maxTargetFrame = targetFrame;
        for (const el of item.els) {
          if (!seenEls.has(el)) {
            seenEls.add(el);
            el.style.left = timelineFrameLeftCss(targetFrame);
          }
        }
      }
      if (maxTargetFrame + 16 > timelineDisplayHorizonFrames) {
        timelineDisplayHorizonFrames = maxTargetFrame + 30;
        renderVisibleRulerAndGuides(timelineMetrics(), true);
      }
      const targetAnchorFrame = Math.max(0, keyDragState.anchorOrigFrame + deltaFrames);
      $("#timelineTime").textContent = keyDragState.movingItems.length > 1
        ? `Move ${keyDragState.movingItems.length} keys (${deltaFrames >= 0 ? "+" : ""}${deltaFrames}f → F${targetAnchorFrame})`
        : `Frame ${targetAnchorFrame} / ${totalFrames}`;
    }
    return;
  }
  if (timelineMarqueeState) {
    const m = timelineMarqueeState;
    if (!m.active && Math.hypot(event.clientX - m.startClientX, event.clientY - m.startClientY) >= 4) {
      m.active = true;
      const box = document.createElement("div");
      box.className = "timeline-marquee-box";
      m.container.append(box);
      m.boxEl = box;
    }
    if (m.active && m.boxEl && m.container) {
      const cRect = m.container.getBoundingClientRect();
      const minX = Math.max(cRect.left, Math.min(m.startClientX, event.clientX));
      const maxX = Math.min(cRect.right, Math.max(m.startClientX, event.clientX));
      const minY = Math.max(cRect.top, Math.min(m.startClientY, event.clientY));
      const maxY = Math.min(cRect.bottom, Math.max(m.startClientY, event.clientY));
      m.boxEl.style.left = `${minX - cRect.left + m.container.scrollLeft}px`;
      m.boxEl.style.top = `${minY - cRect.top + m.container.scrollTop}px`;
      m.boxEl.style.width = `${Math.max(1, maxX - minX)}px`;
      m.boxEl.style.height = `${Math.max(1, maxY - minY)}px`;

      const picked = [];
      for (const el of m.container.querySelectorAll(".timeline-key")) {
        const kRect = el.getBoundingClientRect();
        if (kRect.right < minX || kRect.left > maxX || kRect.bottom < minY || kRect.top > maxY) continue;
        if (el._groupEntries) {
          for (const g of el._groupEntries) {
            picked.push({ timeline: g.timeline, frame: g.frame, index: g.index, time: g.time });
          }
        } else if (el._kfEntry) {
          picked.push(el._kfEntry);
        }
      }
      setSelectedKeyframes([...m.initialItems, ...picked], { seek: false, syncInspector: true });
    }
    return;
  }
  scrubTimelineMove(event);
});
async function finishKeyDrag(event) {
  if (!keyDragState) return;
  const drag = keyDragState;
  keyDragState = null;
  try { drag.keyEl.releasePointerCapture?.(event.pointerId); } catch (_) {}
  const animation = drag.movingItems[0]?.timeline.animation ?? elements.workspaceAnimation.value;
  if (drag.moved && drag.deltaFrames !== 0) {
    try {
      const { fps } = timelineMetrics(animation);
      const moves = drag.movingItems.map(item => {
        const targetFrame = Math.max(0, item.origFrame + drag.deltaFrames);
        return {
          path: item.timeline.path,
          frame_index: item.index,
          new_time: Math.round((targetFrame / fps) * 10000) / 10000,
        };
      });
      const res = await invoke("move_keyframes", {
        input: requireInput(),
        atlas: selectedAtlas(),
        animation,
        moves,
      });
      renderSummary(res.summary);
      const timelineByPathKey = new Map(
        res.summary.timelines
          .filter(tl => tl.animation === animation)
          .map(tl => [tl.path.join("\u0000"), tl]),
      );
      const nextSelected = [];
      for (const moved of res.moved ?? []) {
        const tl = timelineByPathKey.get((moved.path ?? []).join("\u0000"));
        if (!tl || moved.frame_index < 0 || moved.frame_index >= tl.keyframe_count) continue;
        const f = tl.frames[moved.frame_index];
        const t = typeof f?.time === "number" ? f.time : moved.time;
        nextSelected.push({ timeline: tl, frame: f, index: moved.frame_index, time: t });
      }
      setSelectedKeyframes(nextSelected, { seek: false, syncInspector: true });
      const targetAnchorFrame = Math.max(0, drag.anchorOrigFrame + drag.deltaFrames);
      await seekTimeline(targetAnchorFrame / fps);
      setMessage(
        moves.length > 1
          ? `Moved ${moves.length} keyframes to Frame ${targetAnchorFrame}.`
          : `Moved keyframe to Frame ${targetAnchorFrame}.`,
      );
    } catch (error) {
      setMessage(String(error), true);
      renderWorkspaceTimeline(animation);
    }
  } else {
    if (drag.moved) {
      renderWorkspaceTimeline(animation);
    }
    setSelectedKeyframes(drag.ownItems, { seek: true, syncInspector: true });
  }
}
function finishTimelineMarquee(event, cancelled = false) {
  if (!timelineMarqueeState) return;
  const marquee = timelineMarqueeState;
  timelineMarqueeState = null;
  try { marquee.track.releasePointerCapture?.(event.pointerId); } catch (_) {}
  marquee.boxEl?.remove();
  if (cancelled) {
    if (marquee.active) {
      setSelectedKeyframes(marquee.initialItems, { seek: false, syncInspector: true });
    }
    return;
  }
  if (!marquee.active) {
    if (!marquee.additive && selectedKeyframes.length > 0) {
      setSelectedKeyframes([], { seek: false, syncInspector: true });
    }
    scrubToTrackClientX(marquee.track, event.clientX);
  }
}
document.addEventListener("pointerup", event => {
  if (keyDragState) {
    finishKeyDrag(event);
  }
  if (timelineMarqueeState) {
    finishTimelineMarquee(event, false);
  }
  timelineScrubbing = false;
  timelineScrubTrack = null;
});
document.addEventListener("pointercancel", event => {
  if (keyDragState) {
    const drag = keyDragState;
    keyDragState = null;
    try { drag.keyEl.releasePointerCapture?.(event.pointerId); } catch (_) {}
    renderWorkspaceTimeline(drag.movingItems[0]?.timeline.animation ?? elements.workspaceAnimation.value);
  }
  if (timelineMarqueeState) {
    finishTimelineMarquee(event, true);
  }
  timelineScrubbing = false;
  timelineScrubTrack = null;
});
document.addEventListener("keydown", event => {
  const boneModalOpen = !$("#boneCreateModal")?.classList.contains("hidden");
  const inspModalOpen = !$("#inspectorActionModal")?.classList.contains("hidden");
  const importModalOpen = !$("#importDataModal")?.classList.contains("hidden");
  const exportModalOpen = !$("#exportModal")?.classList.contains("hidden");
  const gifProgressOpen = !$("#gifExportProgressModal")?.classList.contains("hidden");
  const settingsModalOpen = !$("#settingsModal")?.classList.contains("hidden");
  if (gifProgressOpen) {
    if (event.key === "Escape") {
      event.preventDefault();
      $("#gifProgressCancelBtn")?.click();
    }
    return;
  }
  if (settingsModalOpen) {
    if (event.key === "Escape") {
      event.preventDefault();
      closeSettingsModal();
    }
    return;
  }
  if (importModalOpen) {
    if (event.key === "Escape") {
      event.preventDefault();
      closeImportModal();
    } else if (event.key === "Enter" && event.target?.id === "importFolderInput") {
      event.preventDefault();
      importFolderAssets($("#importFolderInput")?.value).catch(() => {});
    }
    return;
  }
  if (exportModalOpen) {
    if (event.key === "Escape") {
      event.preventDefault();
      closeExportModal();
    } else if (
      event.code === "Space"
      && gifPreviewState?.open
      && !["INPUT", "SELECT", "TEXTAREA", "BUTTON"].includes(event.target?.tagName || "")
    ) {
      event.preventDefault();
      gifPreviewState.playing = !gifPreviewState.playing;
      if (gifPreviewState.playing) startGifPreviewLoop();
      else stopGifPreviewLoop();
    }
    return;
  }
  if (boneModalOpen) {
    if (event.key === "Escape") {
      event.preventDefault();
      cancelBoneCreate();
    } else if (event.key === "Enter") {
      event.preventDefault();
      confirmBoneCreate();
    }
    return;
  }
  if (inspModalOpen) {
    if (event.key === "Escape") {
      event.preventDefault();
      closeInspectorModal();
    } else if (event.key === "Enter" && event.target?.tagName !== "SELECT") {
      event.preventDefault();
      inspectorModalHandler?.();
    }
    return;
  }
  if (matchesAppHotkey(event, "select_tool", "Escape")) {
    closeHeaderPopovers();
    if (dragState) {
      cancelCanvasDrag();
      return;
    }
    if (activeTool !== "select") {
      setActiveTool("select");
      setMessage("Switched to Select mode.");
      return;
    }
  }
  if ((event.key === "ArrowRight" || event.key === "ArrowLeft")
      && poseMode === "animate"
      && currentSummary
      && !previewing
      && !["INPUT", "SELECT", "TEXTAREA"].includes(document.activeElement?.tagName)) {
    event.preventDefault();
    const metrics = timelineMetrics();
    const step = event.shiftKey ? 5 : 1;
    const curFrame = Math.max(0, Math.round(timelineCurrentTime * metrics.fps));
    const nextFrame = Math.max(0, curFrame + (event.key === "ArrowRight" ? step : -step));
    seekTimeline(nextFrame / metrics.fps).then(() => {
      ensurePlayheadVisibleInTimeline(timelineMetrics());
    });
    return;
  }
  if (event.key === "/"
      && currentSummary
      && !["INPUT", "SELECT", "TEXTAREA"].includes(document.activeElement?.tagName)) {
    event.preventDefault();
    revealSelectedInTree(true);
    return;
  }
  if (event.key === "F3" && treeState.searchMatches.length > 0) {
    event.preventDefault();
    stepTreeSearchMatch(event.shiftKey ? -1 : 1);
    return;
  }
  if ((event.key === "+" || event.key === "=" || event.key === "-")
      && !event.ctrlKey && !event.metaKey && !event.altKey
      && currentSummary?.editable
      && !previewing
      && (editorSelection?.type === "slot" || editorSelection?.type === "attachment")
      && !["INPUT", "SELECT", "TEXTAREA"].includes(document.activeElement?.tagName)) {
    const slotToMove = editorSelection.type === "slot" ? editorSelection.key : editorSelection.slot;
    if (slotToMove) {
      event.preventDefault();
      nudgeSlotDrawOrder(slotToMove, event.key === "-" ? -1 : 1);
      return;
    }
  }
  if (matchesAppHotkey(event, "keyframe", "K")
      && poseMode === "animate"
      && currentSummary?.editable
      && !previewing
      && selectedBoneNames.size > 0
      && !["INPUT", "SELECT", "TEXTAREA"].includes(document.activeElement?.tagName)) {
    event.preventDefault();
    const curFrame = Math.max(0, Math.round(timelineCurrentTime * timelineMetrics().fps));
    createKeyframesAtFrameForTrack(curFrame, null);
    return;
  }
  if ((matchesAppHotkey(event, "delete", "Delete") || event.key === "Backspace")
      && !["INPUT", "SELECT", "TEXTAREA"].includes(document.activeElement?.tagName)) {
    const canDeleteSelection = Boolean(
      currentSummary?.editable
      && !previewing
      && (editorSelection?.type === "constraint"
        || editorSelection?.type === "attachment"
        || (editorSelection?.type === "bone" && selectedBoneNames.size === 1)),
    );
    if ((lastInteractionScope === "timeline" || !canDeleteSelection) && !$("#deleteKeyframeBtn")?.disabled) {
      event.preventDefault();
      deleteSelectedKeyframe();
      return;
    }
    if (canDeleteSelection) {
      event.preventDefault();
      deleteCurrentSelection();
    }
  }
});

$("#workspaceAutoKey")?.addEventListener("click", () => {
  autoKeyEnabled = !autoKeyEnabled;
  updateAutoKeyUi();
  setMessage(
    autoKeyEnabled
      ? "Auto Key ON: edits in Animate mode will automatically save keyframes."
      : "Auto Key OFF.",
  );
});
$("#previewFps").addEventListener("input", () => {
  const anim = elements.workspaceAnimation.value;
  renderWorkspaceTimeline(anim);
  updateTimelineReadout();
});
const enforcePreviewFpsBounds = () => {
  const inputEl = $("#previewFps");
  if (!inputEl) return;
  const clamped = clampFps(inputEl.value);
  if (String(clamped) !== inputEl.value) {
    inputEl.value = String(clamped);
  }
  const anim = elements.workspaceAnimation.value;
  renderWorkspaceTimeline(anim);
  updateTimelineReadout();
};
$("#previewFps").addEventListener("change", enforcePreviewFpsBounds);
$("#previewFps").addEventListener("blur", enforcePreviewFpsBounds);
elements.workspaceAnimation.addEventListener("change", () => {
  if (elements.workspaceAnimation.value === "__new__") {
    elements.workspaceAnimation.value = lastSelectedAnimation || "";
    openAnimationCreateModal();
    return;
  }
  const wasPlaying = previewing || previewStarting;
  lastSelectedAnimation = elements.workspaceAnimation.value;
  refreshAnimationTimelines(!wasPlaying);
  if (wasPlaying && elements.workspaceAnimation.value) {
    startAnimationPreview({ startTime: 0 });
  }
});
$("#constraintProperty").addEventListener("change", updateConstraintEditor);
$("#timelineSelect").addEventListener("change", updateKeyframeEditor);
$("#keyframeIndex").addEventListener("input", updateKeyframeEditor);
$("#keyframeProperty").addEventListener("change", updateKeyframeEditor);

$("#applySlotEdit").addEventListener("click", async () => {
  try {
    const slotKey = editorSelection?.type === "slot" ? editorSelection.key : selectedSlotName;
    if (!slotKey) throw new Error("Select a slot to edit.");
    const rgb = hexToRgb($("#slotColor").value);
    const alpha = Number($("#slotAlpha").value);
    if (!Number.isFinite(alpha) || alpha < 0 || alpha > 1) {
      throw new Error("Alpha must be between 0 and 1.");
    }
    const summary = await invoke("apply_slot_edit", {
      input: requireInput(),
      atlas: selectedAtlas(),
      slot: slotKey,
      color: [...rgb, alpha],
      attachment: $("#slotAttachment").value || null,
    });
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    setMessage("Applied slot changes.");
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
});

$("#applyConstraintEdit").addEventListener("click", async () => {
  try {
    const constraint = selectedConstraint();
    if (!constraint) throw new Error("Select a constraint to edit.");
    const summary = await invoke("apply_constraint_edit", {
      input: requireInput(),
      atlas: selectedAtlas(),
      kind: constraint.kind,
      name: constraint.name,
      property: $("#constraintProperty").value,
      value: $("#constraintValue").value,
    });
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    setMessage("Updated constraint in skeleton JSON.");
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
});

$("#applyMeshEdit").addEventListener("click", async () => {
  try {
    const attTarget = selectedAttachmentTarget();
    const mesh = attTarget?.meshInfo ?? null;
    if (!attTarget || !mesh?.editable) {
      throw new Error("Mesh vertex edits only apply to a selected unweighted mesh attachment.");
    }
    const componentIndex = Number($("#meshComponent").value);
    const value = Number($("#meshValue").value);
    if (!Number.isInteger(componentIndex) || componentIndex < 0 || componentIndex >= mesh.vertex_count * 2) {
      throw new Error("Component index is out of mesh bounds.");
    }
    if (!Number.isFinite(value)) throw new Error("Vertex value must be a finite number.");
    const summary = await invoke("apply_mesh_vertex_edit", {
      input: requireInput(),
      atlas: selectedAtlas(),
      skin: mesh.skin,
      slot: mesh.slot,
      attachment: mesh.name,
      componentIndex,
      value,
    });
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    selectAttachment({ slot: attTarget.slot, name: attTarget.name, kind: "mesh", skin: attTarget.skin });
    setMessage("Updated mesh vertex.");
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
});

$("#applyKeyframeEdit").addEventListener("click", async () => {
  try {
    const timeline = selectedTimeline();
    const frameIndex = Number($("#keyframeIndex").value);
    const prop = $("#keyframeProperty").value;
    const rawValue = $("#keyframeValue").value;
    const preservedBones = [...selectedBoneNames];
    const preservedPrimary = editorSelection?.type === "bone" ? editorSelection.key : preservedBones.at(-1) ?? null;

    let targets = selectedKeyframes.filter(
      it => it.timeline && Number.isInteger(it.index) && it.index >= 0 && it.index < it.timeline.keyframe_count
        && (it.frame && Object.prototype.hasOwnProperty.call(it.frame, prop) || prop === "time" || prop === "curve" || it.timeline.id === timeline?.id),
    );
    if (targets.length === 0) {
      if (!timeline) throw new Error("Select a timeline to edit.");
      if (!Number.isInteger(frameIndex) || frameIndex < 0 || frameIndex >= timeline.keyframe_count) {
        throw new Error("Frame index is out of timeline bounds.");
      }
      targets = [{ timeline, index: frameIndex }];
    }

    let lastSummary = null;
    for (const target of targets) {
      lastSummary = await invoke("apply_keyframe_edit", {
        input: requireInput(),
        atlas: selectedAtlas(),
        animation: target.timeline.animation,
        path: target.timeline.path,
        frameIndex: target.index,
        property: prop,
        value: rawValue,
      });
    }
    if (lastSummary) {
      renderSummary(lastSummary);
      if (preservedBones.length) {
        restoreBoneSelection(preservedBones, preservedPrimary);
      }
      await refreshWorkspacePose(lastSummary.source);
      setMessage(
        targets.length > 1
          ? `Updated ${targets.length} keyframes in animation.`
          : "Updated keyframe/curve in animation.",
      );
    }
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
});

async function startAnimationPreview({ startTime = null } = {}) {
  const gen = ++previewGeneration;
  previewStarting = true;
  previewing = false;
  cancelAnimationFrame(animationFrame);
  seekGeneration += 1;
  pendingScrubTime = null;
  elements.previewToggle.textContent = "Pause";
  elements.workspacePlay.textContent = "Pause";
  try {
    if (seekPromise) {
      try {
        await seekPromise;
      } catch (_) {}
      if (gen !== previewGeneration) return;
    }
    if (poseMode !== "animate") {
      await setPoseMode("animate", false);
      if (gen !== previewGeneration) return;
    }
    const animation = elements.workspaceAnimation.value;
    if (!animation) {
      stopPreview();
      return;
    }
    const loop = $("#workspaceLoop").checked;
    const timelines = getAnimationTimelines(animation);
    const { lastKeyTime } = lastKeyframeInfo(animation, timelines);
    if (lastKeyTime <= 0.0005) {
      stopPreview();
      await seekTimeline(0);
      setMessage("Animation only has keyframes at Frame 0 or has no keyframes.");
      return;
    }
    const resolvedStart = typeof startTime === "number"
      ? Math.max(0, startTime)
      : (timelineCurrentTime >= lastKeyTime - 0.0005 ? 0 : timelineCurrentTime);
    setTimelineTime(resolvedStart);
    const input = requireInput();
    const atlas = selectedAtlas();
    const texKey = `${input}|${atlas || ""}`;
    const needTextures = !previewTextures.length || loadedTexturesKey !== texKey;
    const frame = await invoke("start_preview", {
      input,
      atlas,
      animation,
      looping: loop,
      startTime: resolvedStart,
      includeTextures: needTextures,
    });
    if (gen !== previewGeneration) return;
    if (needTextures && frame.textures?.length) {
      await loadPreviewTextures(frame.textures);
      loadedTexturesKey = texKey;
    }
    if (gen !== previewGeneration) return;
    if (frame.bones) syncSummaryBones(frame.bones);
    previewStarting = false;
    previewing = true;
    updateKeyButtonsState();
    drawFrame(frame.batches);
    updateEditorTools();
    lastPreviewTick = 0;
    elements.previewToggle.textContent = "Pause";
    elements.workspacePlay.textContent = "Pause";
    animationFrame = requestAnimationFrame(previewTick);
    setMessage(`Playing animation "${animation}".`);
  } catch (error) {
    if (gen === previewGeneration) {
      stopPreview();
      setMessage(String(error), true);
    }
  }
}

elements.previewToggle.addEventListener("click", async () => {
  if (previewing || previewStarting) {
    const stoppedTime = timelineCurrentTime;
    stopPreview();
    timelineCurrentTime = stoppedTime;
    updateTimelineReadout();
    try {
      await seekTimeline(stoppedTime);
    } catch (error) {
      setMessage(String(error), true);
    }
    return;
  }
  await startAnimationPreview();
});

const DESKTOP_RENDERER_STORAGE_KEY = "spineToolkitDesktopRendererMode";

function isDesktopEnv() {
  return window.__SPINE_ENV_MODE__ === "desktop";
}

const desktopGpuState = {
  modePreference: "auto",
  activeBackend: "2d",
  active: false,
  adapterName: "",
  driverInfo: "",
  inFlight: false,
  pending: null,
  generation: 0,
  batchRev: 0,
  lastBatchesRef: null,
  lastScheduledSig: "",
  paintedVt: null,
};

function loadDesktopRendererMode() {
  try {
    const v = localStorage.getItem(DESKTOP_RENDERER_STORAGE_KEY);
    if (v === "vulkan" || v === "opengl" || v === "auto") return v;
  } catch {}
  return "auto";
}

function saveDesktopRendererMode(mode) {
  try {
    localStorage.setItem(DESKTOP_RENDERER_STORAGE_KEY, mode);
  } catch {}
}

function getRendererModeOptions() {
  return isDesktopEnv()
    ? [
        { value: "auto", label: "Auto" },
        { value: "vulkan", label: "Vulkan" },
        { value: "opengl", label: "OpenGL" },
      ]
    : [
        { value: "auto", label: "Auto" },
        { value: "webgpu", label: "WebGPU" },
        { value: "webgl", label: "WebGL" },
      ];
}

function syncRendererModeOptions(selectedPref = null) {
  const menu = $("#settingsRendererMenu");
  const lbl = $("#settingsRendererLabel");
  const options = getRendererModeOptions();
  const activePref = selectedPref
    || (isDesktopEnv() ? desktopGpuState.modePreference : window.spineGpuRenderer?.modePreference)
    || "auto";
  if (menu) {
    menu.replaceChildren(
      ...options.map(opt => {
        const btn = document.createElement("button");
        btn.type = "button";
        btn.className = "spine-select-opt";
        btn.dataset.rendererMode = opt.value;
        btn.textContent = opt.label;
        btn.classList.toggle("selected", opt.value === activePref);
        btn.addEventListener("click", () => {
          closeExportSelectDropdown("#settingsRendererMenu", "#settingsRendererBtn");
          initViewportGpuRenderer(opt.value);
        });
        return btn;
      }),
    );
  }
  const activeOpt = options.find(o => o.value === activePref) || options[0];
  if (lbl && activeOpt) lbl.textContent = activeOpt.label;
  return options.map(opt => opt.value);
}

function clearDesktopGpuCanvas() {
  desktopGpuState.generation += 1;
  desktopGpuState.pending = null;
  desktopGpuState.lastScheduledSig = "";
  desktopGpuState.paintedVt = null;
  desktopGpuState.inFlightPose = false;
  desktopGpuState.lastBonesRef = null;
  desktopGpuState.poseRev = 0;
  desktopGpuState.paintedPoseRev = 0;
  desktopGpuState.lastPaintedOverlay = null;
  const gpuCanvas = $("#workspaceGpuCanvas");
  if (!gpuCanvas) return;
  gpuCanvas.style.transform = "";
  const ctx = gpuCanvas.getContext("2d");
  if (ctx) {
    ctx.clearRect(0, 0, gpuCanvas.width, gpuCanvas.height);
  }
}

function applyDesktopGpuViewportTransform(liveVt) {
  const gpuCanvas = $("#workspaceGpuCanvas");
  if (!gpuCanvas || !desktopGpuState.active) return;
  const painted = desktopGpuState.paintedVt;
  if (!painted || !liveVt || !liveVt.width || !liveVt.height || !painted.scale || !liveVt.scale) {
    if (gpuCanvas.style.transform) gpuCanvas.style.transform = "";
    return;
  }
  const rect = elements.workspaceCanvas.getBoundingClientRect();
  const cssW = rect.width || 1;
  const cssH = rect.height || 1;
  const k = (liveVt.scale / liveVt.width) / (painted.scale / painted.width);
  const tx = ((painted.centerX - liveVt.centerX) * liveVt.scale / liveVt.width) * cssW;
  const ty = -((painted.centerY - liveVt.centerY) * liveVt.scale / liveVt.height) * cssH;
  if (Math.abs(tx) < 0.05 && Math.abs(ty) < 0.05 && Math.abs(k - 1) < 1e-4) {
    if (gpuCanvas.style.transform) gpuCanvas.style.transform = "";
  } else {
    gpuCanvas.style.transform = `translate(${tx.toFixed(2)}px, ${ty.toFixed(2)}px) scale(${k.toFixed(5)})`;
  }
}

function paintDesktopGpuBuffer(rawBuffer, gen, renderedVt = null, overlay = null, poseRev = null) {
  if (gen !== desktopGpuState.generation || !desktopGpuState.active) return;
  const u8 = rawBuffer instanceof ArrayBuffer
    ? new Uint8Array(rawBuffer)
    : ArrayBuffer.isView(rawBuffer)
      ? new Uint8Array(rawBuffer.buffer, rawBuffer.byteOffset, rawBuffer.byteLength)
      : Array.isArray(rawBuffer)
        ? new Uint8Array(rawBuffer)
        : null;
  if (!u8 || u8.byteLength < 8) return;
  const dv = new DataView(u8.buffer, u8.byteOffset, u8.byteLength);
  const w = dv.getUint32(0, true);
  const h = dv.getUint32(4, true);
  const expected = 8 + w * h * 4;
  if (w <= 0 || h <= 0 || u8.byteLength < expected) return;

  const gpuCanvas = $("#workspaceGpuCanvas");
  if (!gpuCanvas) return;
  if (gpuCanvas.width !== w || gpuCanvas.height !== h) {
    gpuCanvas.width = w;
    gpuCanvas.height = h;
  }
  gpuCanvas.classList.remove("hidden");
  const ctx = gpuCanvas.getContext("2d");
  if (!ctx) return;
  const pixels = new Uint8ClampedArray(u8.buffer, u8.byteOffset + 8, w * h * 4);
  ctx.putImageData(new ImageData(pixels, w, h), 0, 0);
  if (renderedVt) {
    desktopGpuState.paintedVt = renderedVt;
  }
  if (poseRev !== null && poseRev !== undefined) {
    desktopGpuState.paintedPoseRev = poseRev;
  }
  if (overlay) {
    desktopGpuState.lastPaintedOverlay = overlay;
  }
  applyDesktopGpuViewportTransform(viewportTransform);

  // Repaint bone/mesh overlay on #workspaceCanvas synchronously in the exact same frame
  // right after #workspaceGpuCanvas receives its matching attachment buffer.
  const wsCanvas = elements.workspaceCanvas;
  const activeOverlay = overlay || desktopGpuState.lastPaintedOverlay;
  if (wsCanvas && currentInputPath.trim() && viewportTransform && activeOverlay) {
    const wsCtx = wsCanvas.getContext("2d");
    if (wsCtx) {
      wsCtx.setTransform(1, 0, 0, 1, 0, 0);
      wsCtx.clearRect(0, 0, wsCanvas.width, wsCanvas.height);
      const vertsCount = activeOverlay.batches?.reduce((sum, b) => sum + (b.vertices?.length || 0), 0) || 0;
      if (!vertsCount) drawEmptyPreview("", wsCanvas);
      drawEditorOverlay(wsCtx, activeOverlay.batches, activeOverlay.poseBones);
    }
  }
}

async function flushDesktopGpuQueue() {
  if (desktopGpuState.inFlight || !desktopGpuState.pending || !desktopGpuState.active) return;
  desktopGpuState.inFlight = true;
  try {
    while (desktopGpuState.pending && desktopGpuState.active) {
      const job = desktopGpuState.pending;
      desktopGpuState.pending = null;
      if (!currentInputPath.trim() || job.gen !== desktopGpuState.generation) continue;
      desktopGpuState.inFlightPose = Boolean(job.poseChanged);
      const raw = await invoke("render_desktop_frame", {
        width: job.width,
        height: job.height,
        centerX: job.centerX,
        centerY: job.centerY,
        scale: job.scale,
        showImages: job.showImages,
        showAxes: job.showAxes,
        batches: job.batches,
      });
      desktopGpuState.inFlightPose = false;
      paintDesktopGpuBuffer(raw, job.gen, job.canvasVt, job.overlay, job.poseRev);
    }
  } catch (err) {
    desktopGpuState.inFlightPose = false;
    desktopGpuState.lastScheduledSig = "";
    desktopGpuState.poseRev = desktopGpuState.paintedPoseRev || 0;
    if (desktopGpuState.active) {
      console.warn("Desktop GPU render error:", err);
    }
  } finally {
    desktopGpuState.inFlight = false;
    desktopGpuState.inFlightPose = false;
    if (desktopGpuState.pending && desktopGpuState.active) {
      queueMicrotask(() => { flushDesktopGpuQueue(); });
    }
  }
}

function sanitizeBatchesForDesktopGpu(batches) {
  return (batches || []).map(b => ({
    page_index: typeof b.page_index === "number" ? (b.page_index | 0) : -1,
    blend_mode: Number.isInteger(b.blend_mode) ? (b.blend_mode & 3) : 0,
    slot_name: typeof b.slot_name === "string" ? b.slot_name : "",
    attachment_name: typeof b.attachment_name === "string" ? b.attachment_name : "",
    is_mesh: Boolean(b.is_mesh),
    vertices: (b.vertices || []).map(v => ({
      x: Number(v.x) || 0,
      y: Number(v.y) || 0,
      u: Number(v.u) || 0,
      v: Number(v.v) || 0,
      color: ((v.color ?? 0xffffffff) >>> 0),
    })),
    indices: (b.indices || []).map(i => (i >>> 0) & 0xffff),
  }));
}

function scheduleDesktopGpuRender(batches, vt, showImages, showAxes, isDraft = false, overlay = null) {
  if (!desktopGpuState.active || !currentInputPath.trim() || !vt) return false;
  const poseBonesRef = lastPoseBones ?? currentSummary?.bones ?? null;
  const poseChanged = Boolean(
    isDraft
    || batches !== desktopGpuState.lastBatchesRef
    || poseBonesRef !== desktopGpuState.lastBonesRef,
  );
  if (isDraft) {
    desktopGpuState.batchRev += 1;
    desktopGpuState.poseRev = (desktopGpuState.poseRev || 0) + 1;
  } else if (poseChanged) {
    desktopGpuState.lastBatchesRef = batches;
    desktopGpuState.lastBonesRef = poseBonesRef;
    desktopGpuState.batchRev += 1;
    desktopGpuState.poseRev = (desktopGpuState.poseRev || 0) + 1;
  }

  applyDesktopGpuViewportTransform(vt);

  const rect = elements.workspaceCanvas.getBoundingClientRect();
  const cssW = Math.max(1, rect.width || vt.width);
  const cssH = Math.max(1, rect.height || vt.height);
  const cssRatio = Math.min(cssW / Math.max(1, vt.width), cssH / Math.max(1, vt.height));
  const maxGpuDim = effectiveMemoryLimitMb() > 0 && effectiveMemoryLimitMb() <= 512 ? 1024 : 1280;
  const capScale = Math.min(1, maxGpuDim / Math.max(1, vt.width * cssRatio, vt.height * cssRatio));
  const resFactor = Math.max(0.1, cssRatio * capScale);
  const gpuW = Math.max(1, Math.round(vt.width * resFactor));
  const gpuH = Math.max(1, Math.round(vt.height * resFactor));
  const gpuScale = vt.scale * (gpuW / Math.max(1, vt.width));

  const sig = `${gpuW}x${gpuH}|${vt.centerX.toFixed(3)}|${vt.centerY.toFixed(3)}|${vt.scale.toFixed(6)}|${showImages ? 1 : 0}|${showAxes ? 1 : 0}|${desktopGpuState.batchRev}|${desktopGpuState.poseRev || 0}|${desktopGpuState.generation}|${isDraft ? 1 : 0}`;
  const hasAttachments = Boolean(showImages && batches && batches.length > 0);
  const waitingForPosePaint = hasAttachments && (
    poseChanged
    || Boolean(desktopGpuState.inFlightPose)
    || Boolean(desktopGpuState.pending?.poseChanged)
    || (desktopGpuState.paintedPoseRev || 0) !== (desktopGpuState.poseRev || 0)
  );
  if (sig === desktopGpuState.lastScheduledSig && desktopGpuState.paintedVt) {
    if (desktopGpuState.pending && overlay) {
      desktopGpuState.pending.overlay = overlay;
    } else if (!waitingForPosePaint && overlay) {
      desktopGpuState.lastPaintedOverlay = overlay;
    }
    return waitingForPosePaint ? "deferred" : true;
  }
  desktopGpuState.lastScheduledSig = sig;

  const nextPoseRev = desktopGpuState.poseRev || 0;
  const keepPendingPoseChanged = Boolean(poseChanged || desktopGpuState.pending?.poseChanged || (desktopGpuState.paintedPoseRev || 0) !== nextPoseRev);
  desktopGpuState.pending = {
    gen: desktopGpuState.generation,
    width: gpuW,
    height: gpuH,
    centerX: vt.centerX,
    centerY: vt.centerY,
    scale: gpuScale,
    showImages: Boolean(showImages),
    showAxes: Boolean(showAxes),
    batches: isDraft ? sanitizeBatchesForDesktopGpu(batches) : null,
    poseChanged: keepPendingPoseChanged,
    poseRev: nextPoseRev,
    overlay,
    canvasVt: {
      centerX: vt.centerX,
      centerY: vt.centerY,
      scale: vt.scale,
      width: vt.width,
      height: vt.height,
    },
  };
  flushDesktopGpuQueue();
  return waitingForPosePaint ? "deferred" : true;
}

function resizeWorkspaceCanvas() {
  const rect = elements.workspaceCanvas.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return;
  const scale = Math.min(window.devicePixelRatio || 1, 2);
  const width = Math.round(rect.width * scale);
  const height = Math.round(rect.height * scale);
  if (elements.workspaceCanvas.width === width && elements.workspaceCanvas.height === height) return;
  elements.workspaceCanvas.width = width;
  elements.workspaceCanvas.height = height;
  if (!isDesktopEnv()) {
    window.spineGpuRenderer?.resize(width, height);
  }
  drawFrame(lastBatches);
}

async function initViewportGpuRenderer(mode = null) {
  const badge = $("#rendererActiveBadge");
  const infoEl = $("#settingsRendererInfo");

  if (isDesktopEnv()) {
    const saved = loadDesktopRendererMode();
    const pref = mode === "vulkan" || mode === "opengl" || mode === "auto" ? mode : saved;
    desktopGpuState.modePreference = pref;
    saveDesktopRendererMode(pref);
    syncRendererModeOptions(pref);
    try {
      const info = await invoke("init_desktop_renderer", { mode: pref });
      desktopGpuState.active = true;
      desktopGpuState.activeBackend = info?.activeBackend || "vulkan";
      desktopGpuState.adapterName = info?.adapterName || "";
      desktopGpuState.driverInfo = info?.driverInfo || "";
      desktopGpuState.generation += 1;
      const backendLabel = desktopGpuState.activeBackend === "opengl" ? "OpenGL" : "Vulkan";
      if (badge) badge.textContent = backendLabel;
      if (infoEl) {
        const gpuDesc = [backendLabel, desktopGpuState.adapterName, desktopGpuState.driverInfo]
          .filter(Boolean)
          .join(" — ");
        infoEl.textContent = gpuDesc ? `(${gpuDesc})` : "";
      }
      const gpuCanvas = $("#workspaceGpuCanvas");
      if (gpuCanvas) {
        gpuCanvas.width = Math.max(1, elements.workspaceCanvas.width);
        gpuCanvas.height = Math.max(1, elements.workspaceCanvas.height);
        gpuCanvas.classList.remove("hidden");
      }
      drawFrame(lastBatches);
      if (info?.warning && (pref === "vulkan" || pref === "opengl")) {
        setMessage(info.warning);
      }
    } catch (error) {
      desktopGpuState.active = false;
      desktopGpuState.activeBackend = "2d";
      if (badge) badge.textContent = "2D";
      if (infoEl) infoEl.textContent = "(Canvas 2D fallback)";
      clearDesktopGpuCanvas();
      $("#workspaceGpuCanvas")?.classList.add("hidden");
      drawFrame(lastBatches);
      setMessage(`Failed to initialize Desktop OpenGL/Vulkan (${error}) — using Canvas 2D fallback.`, true);
    }
    return;
  }

  const webPref = mode || window.spineGpuRenderer?.modePreference || "auto";
  syncRendererModeOptions(webPref);
  if (!window.spineGpuRenderer) {
    if (badge) badge.textContent = "2D";
    if (infoEl) infoEl.textContent = "(Canvas 2D)";
    return;
  }
  const result = await window.spineGpuRenderer.init(webPref);
  const labelMap = { webgpu: "WebGPU", webgl2: "WebGL2", webgl: "WebGL", "2d": "2D" };
  const activeLabel = labelMap[result.activeBackend] ?? "2D";
  if (badge) badge.textContent = activeLabel;
  if (infoEl) infoEl.textContent = `(Active: ${activeLabel})`;
  window.spineGpuRenderer.resize(elements.workspaceCanvas.width, elements.workspaceCanvas.height);
  if (previewTextures.length) window.spineGpuRenderer.setTextures(previewTextures);
  drawFrame(lastBatches);
  if (result.warning && (webPref === "webgpu" || webPref === "webgl")) {
    setMessage(result.warning);
  }
}

new ResizeObserver(() => {
  resizeWorkspaceCanvas();
  if (typeof applyToolbarLayoutSettings === "function") applyToolbarLayoutSettings();
}).observe(elements.workspaceCanvas);
window.addEventListener("resize", () => {
  resizeWorkspaceCanvas();
  if (typeof applyToolbarLayoutSettings === "function") applyToolbarLayoutSettings();
});
resizeWorkspaceCanvas();
updateAutoKeyUi();
updateEditorTools();
updatePoseModeUi();
initViewportGpuRenderer();

invoke("default_export_dir")
  .then(path => {
    defaultOutputDir = path;
    if ($("#exportOutputFolder") && !$("#exportOutputFolder").value.trim()) {
      $("#exportOutputFolder").value = path;
    }
  })
  .catch(error => setMessage(`Failed to get default output folder: ${error}`, true));

drawEmptyPreview();

// Canvas contextmenu prevention
elements.workspaceCanvas.addEventListener("contextmenu", event => {
  event.preventDefault();
});

// Protection: disable text selection/copy and right click outside Spine Workspace
document.addEventListener("contextmenu", event => {
  if (!event.target.closest("#workspaceCanvas, .viewport-stage")) {
    event.preventDefault();
  }
});
document.addEventListener("copy", event => {
  if (!event.target.closest("input, textarea")) {
    event.preventDefault();
  }
});
document.addEventListener("selectstart", event => {
  if (!event.target.closest("input, textarea")) {
    event.preventDefault();
  }
});

// Wire up skin batch action buttons
$("#applyAllSkinsBtn")?.addEventListener("click", async () => {
  if (!currentSummary) return;
  for (const s of currentSummary.skins) {
    activeSkinNames.add(s.name);
  }
  document.querySelectorAll(".skin-checkbox").forEach(cb => cb.checked = true);
  document.querySelectorAll(".skin-tab-item").forEach(item => item.classList.add("active-applied"));
  await applyActiveSkins();
});

$("#clearAllSkinsBtn")?.addEventListener("click", async () => {
  activeSkinNames.clear();
  document.querySelectorAll(".skin-checkbox").forEach(cb => cb.checked = false);
  document.querySelectorAll(".skin-tab-item").forEach(item => item.classList.remove("active-applied"));
  await applyActiveSkins();
});

// Bone-create modal & Inspector action modal
$("#boneCreateOkBtn")?.addEventListener("click", confirmBoneCreate);
$("#boneCreateCancelBtn")?.addEventListener("click", cancelBoneCreate);
$("#boneCreateModal")?.addEventListener("click", event => {
  if (event.target === $("#boneCreateModal")) cancelBoneCreate();
});
$("#inspectorModalOkBtn")?.addEventListener("click", () => {
  inspectorModalHandler?.();
});
$("#inspectorModalCancelBtn")?.addEventListener("click", closeInspectorModal);
$("#inspectorActionModal")?.addEventListener("click", event => {
  if (event.target === $("#inspectorActionModal")) closeInspectorModal();
});

async function applyAttachmentInspectorUpdate(patch, nextName = null) {
  const att = selectedAttachmentTarget();
  if (!att || !currentSummary?.editable) return null;
  const summary = await invoke("update_attachment_properties", {
    input: requireInput(),
    atlas: selectedAtlas(),
    skin: att.skin,
    slot: att.slot,
    attachment: att.name,
    ...patch,
  });
  renderSummary(summary);
  await refreshWorkspacePose(summary.source);
  const targetName = nextName ?? att.name;
  const updated = findAttachmentDetail(att.skin, att.slot, targetName);
  selectAttachment({ slot: att.slot, name: targetName, kind: updated?.kind ?? att.kind, skin: att.skin });
  return summary;
}

// Attachment Inspector listeners
$("#inspAttDupBtn")?.addEventListener("click", async () => {
  const att = selectedAttachmentTarget();
  if (!att || !currentSummary?.editable) return;
  try {
    const beforeNames = new Set(
      (currentSummary.attachment_details ?? [])
        .filter(a => a.skin === att.skin && a.slot === att.slot)
        .map(a => a.name),
    );
    const summary = await invoke("duplicate_attachment", {
      input: requireInput(),
      atlas: selectedAtlas(),
      skin: att.skin,
      slot: att.slot,
      attachment: att.name,
    });
    const duplicated = (summary.attachment_details ?? []).find(
      a => a.skin === att.skin && a.slot === att.slot && !beforeNames.has(a.name),
    );
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    selectAttachment({
      slot: att.slot,
      name: duplicated?.name ?? att.name,
      kind: duplicated?.kind ?? att.kind,
      skin: att.skin,
    });
    setMessage(`Duplicated attachment "${att.name}" to "${duplicated?.name ?? att.name}".`);
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
});

$("#inspAttRenameBtn")?.addEventListener("click", () => {
  const att = selectedAttachmentTarget();
  if (!att || !currentSummary?.editable) return;
  openInspectorModal({
    title: `Enter a new name for "${att.name}":`,
    fields: [{ id: "inspAttNewName", type: "text", value: att.name }],
    onConfirm: async () => {
      const nextName = $("#inspAttNewName")?.value?.trim();
      if (!nextName) {
        setMessage("Attachment name cannot be empty.", true);
        $("#inspAttNewName")?.focus();
        return;
      }
      try {
        await applyAttachmentInspectorUpdate({ newName: nextName }, nextName);
        closeInspectorModal();
        setMessage(`Renamed attachment to "${nextName}".`);
      } catch (error) {
        setMessage(String(error), true);
      }
    },
  });
});

$("#inspAttDeleteBtn")?.addEventListener("click", deleteCurrentSelection);

$("#inspAttPath")?.addEventListener("change", async () => {
  const att = selectedAttachmentTarget();
  if (!att || !currentSummary?.editable) return;
  try {
    const raw = $("#inspAttPath").value.trim();
    await applyAttachmentInspectorUpdate({ path: raw || null, clearPath: !raw });
    setMessage(`Updated Image path for "${att.name}".`);
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
});

$("#inspAttOptSelect")?.addEventListener("change", () => {
  workspaceOptions.images.selectable = Boolean($("#inspAttOptSelect").checked);
  syncWorkspaceOptionDots();
  drawFrame(lastBatches);
});

$("#inspAttOptName")?.addEventListener("change", () => {
  workspaceOptions.images.showName = Boolean($("#inspAttOptName").checked);
  syncWorkspaceOptionDots();
  drawFrame(lastBatches);
});

$("#inspAttOptExport")?.addEventListener("change", async () => {
  const att = selectedAttachmentTarget();
  if (!att || !currentSummary?.editable) return;
  try {
    await applyAttachmentInspectorUpdate({ export: Boolean($("#inspAttOptExport").checked) });
    setMessage(`Updated Export option for "${att.name}".`);
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
});

$("#inspAttOptMesh")?.addEventListener("change", async () => {
  const att = selectedAttachmentTarget();
  if (!att || !currentSummary?.editable) {
    updateInspectorPanel();
    return;
  }
  const wantMesh = Boolean($("#inspAttOptMesh").checked);
  if (wantMesh) {
    if (att.kind === "region") {
      await runAutoMeshForSelection();
    } else {
      updateInspectorPanel();
    }
  } else if (att.kind === "mesh" || att.kind === "linkedmesh") {
    await removeMeshFromSelection();
  }
});

let attColorInputTimer = null;
async function handleAttachmentColorChange() {
  const att = selectedAttachmentTarget();
  if (!att || !currentSummary?.editable) return;
  const alpha = Number($("#inspAttAlpha").value);
  if (!Number.isFinite(alpha) || alpha < 0 || alpha > 1) {
    setMessage("Alpha must be between 0 and 1.", true);
    updateInspectorPanel();
    return;
  }
  try {
    const rgba = inputsToRgbaHex($("#inspAttColor").value, alpha);
    await applyAttachmentInspectorUpdate({ color: rgba, clearColor: rgba === "ffffffff" });
    setMessage(`Updated color for "${att.name}".`);
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
}
$("#inspAttColor")?.addEventListener("change", () => {
  clearTimeout(attColorInputTimer);
  handleAttachmentColorChange();
});
$("#inspAttColor")?.addEventListener("input", () => {
  clearTimeout(attColorInputTimer);
  attColorInputTimer = setTimeout(() => { handleAttachmentColorChange(); }, 80);
});
$("#inspAttAlpha")?.addEventListener("change", handleAttachmentColorChange);

$("#inspAttEditMeshBtn")?.addEventListener("click", () => {
  const att = selectedAttachmentTarget();
  if (!att) return;
  attEditMeshExpanded = !attEditMeshExpanded;
  if (!attEditMeshExpanded && activeTool === "mesh") {
    setActiveTool("select");
  } else {
    updateInspectorPanel();
  }
});

$("#inspMeshVertToolBtn")?.addEventListener("click", () => {
  setActiveTool(activeTool === "mesh" ? "select" : "mesh");
});

$("#inspAttResetBtn")?.addEventListener("click", async () => {
  const att = selectedAttachmentTarget();
  if (!att || !currentSummary?.editable) return;
  try {
    const summary = await invoke("reset_attachment_mesh", {
      input: requireInput(),
      atlas: selectedAtlas(),
      skin: att.skin,
      slot: att.slot,
      attachment: att.name,
    });
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    const updated = findAttachmentDetail(att.skin, att.slot, att.name);
    selectAttachment({ slot: att.slot, name: att.name, kind: updated?.kind ?? att.kind, skin: att.skin });
    setMessage(`Reset "${att.name}".`);
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
});

$("#inspAttSetParentBtn")?.addEventListener("click", () => {
  const att = selectedAttachmentTarget();
  if (!att || !currentSummary?.editable) return;
  const slot = currentSummary.slots.find(s => s.name === att.slot);
  openInspectorModal({
    title: `Select a parent bone for slot "${att.slot}":`,
    fields: [{
      id: "inspModalParentBone",
      type: "select",
      options: currentSummary.bones.map(b => ({ value: b.name, label: b.name })),
      value: slot?.bone_name ?? currentSummary.bones[0]?.name ?? "",
    }],
    onConfirm: async () => {
      const targetBone = $("#inspModalParentBone")?.value;
      if (!targetBone) return;
      try {
        const summary = await invoke("set_slot_bone", {
          input: requireInput(),
          atlas: selectedAtlas(),
          slot: att.slot,
          bone: targetBone,
        });
        closeInspectorModal();
        renderSummary(summary);
        await refreshWorkspacePose(summary.source);
        selectAttachment({ slot: att.slot, name: att.name, kind: att.kind, skin: att.skin });
        setMessage(`Assigned parent bone "${targetBone}" to slot "${att.slot}".`);
      } catch (error) {
        setMessage(String(error), true);
      }
    },
  });
});

// Bone Inspector listeners
$("#inspBoneSetParentBtn")?.addEventListener("click", () => {
  const bone = currentBone();
  if (!bone || !currentSummary?.editable) return;
  const currentParent = bone.parent_index !== null && bone.parent_index !== undefined
    ? (currentSummary.bones[bone.parent_index]?.name ?? "")
    : "";
  const options = [
    { value: "", label: "(none / root level)" },
    ...currentSummary.bones.filter(b => b.name !== bone.name).map(b => ({ value: b.name, label: b.name })),
  ];
  openInspectorModal({
    title: `Select parent bone for "${bone.name}":`,
    fields: [{ id: "inspModalBoneParent", type: "select", options, value: currentParent }],
    onConfirm: async () => {
      const parentVal = $("#inspModalBoneParent")?.value ?? "";
      try {
        const summary = await invoke("apply_bone_properties", {
          input: requireInput(),
          atlas: selectedAtlas(),
          bone: bone.name,
          parent: parentVal || null,
          clearParent: !parentVal,
        });
        closeInspectorModal();
        renderSummary(summary);
        await refreshWorkspacePose(summary.source);
        selectBone(summary.bones.find(b => b.name === bone.name));
        setMessage(parentVal ? `Set parent bone "${parentVal}" for "${bone.name}".` : `Removed parent bone from "${bone.name}".`);
      } catch (error) {
        setMessage(String(error), true);
      }
    },
  });
});

$("#inspBoneRenameBtn")?.addEventListener("click", () => {
  const bone = currentBone();
  if (!bone || !currentSummary?.editable) return;
  openInspectorModal({
    title: `Enter a new name for bone "${bone.name}":`,
    fields: [{ id: "inspModalBoneName", type: "text", value: bone.name }],
    onConfirm: async () => {
      const newName = $("#inspModalBoneName")?.value?.trim();
      if (!newName) {
        setMessage("Bone name cannot be empty.", true);
        $("#inspModalBoneName")?.focus();
        return;
      }
      try {
        const summary = await invoke("apply_bone_properties", {
          input: requireInput(),
          atlas: selectedAtlas(),
          bone: bone.name,
          newName,
        });
        closeInspectorModal();
        renderSummary(summary);
        await refreshWorkspacePose(summary.source);
        selectBone(summary.bones.find(b => b.name === newName));
        setMessage(`Renamed bone to "${newName}".`);
      } catch (error) {
        setMessage(String(error), true);
      }
    },
  });
});

$("#inspBoneDeleteBtn")?.addEventListener("click", deleteCurrentSelection);

async function handleBoneInheritChange() {
  const bone = currentBone();
  if (!bone || !currentSummary?.editable) return;
  const rot = Boolean($("#inspBoneInhRot").checked);
  const scale = Boolean($("#inspBoneInhScale").checked);
  const reflect = Boolean($("#inspBoneInhReflect").checked);
  const transformMode = checksToTransformMode(rot, scale, reflect);
  try {
    const summary = await invoke("apply_bone_properties", {
      input: requireInput(),
      atlas: selectedAtlas(),
      bone: bone.name,
      transformMode,
    });
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    selectBone(summary.bones.find(b => b.name === bone.name));
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
}
$("#inspBoneInhRot")?.addEventListener("change", handleBoneInheritChange);
$("#inspBoneInhScale")?.addEventListener("change", handleBoneInheritChange);
$("#inspBoneInhReflect")?.addEventListener("change", handleBoneInheritChange);

$("#inspBoneLength")?.addEventListener("change", async () => {
  const bone = currentBone();
  if (!bone || !currentSummary?.editable) return;
  const value = Number($("#inspBoneLength").value);
  if (!Number.isFinite(value) || value < 0) {
    setMessage("Bone length must be >= 0.", true);
    updateInspectorPanel();
    return;
  }
  try {
    const summary = await invoke("apply_bone_edit", {
      input: requireInput(),
      atlas: selectedAtlas(),
      bone: bone.name,
      property: "length",
      value,
    });
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    selectBone(summary.bones.find(b => b.name === bone.name));
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
});

$("#inspBoneOptName")?.addEventListener("change", () => {
  workspaceOptions.bones.showName = Boolean($("#inspBoneOptName").checked);
  syncWorkspaceOptionDots();
  drawFrame(lastBatches);
});

$("#inspBoneOptSelect")?.addEventListener("change", () => {
  workspaceOptions.bones.selectable = Boolean($("#inspBoneOptSelect").checked);
  syncWorkspaceOptionDots();
  drawFrame(lastBatches);
});

let boneColorInputTimer = null;
async function handleBoneColorChange() {
  const bone = currentBone();
  if (!bone || !currentSummary?.editable) return;
  const alpha = Number($("#inspBoneAlpha").value);
  if (!Number.isFinite(alpha) || alpha < 0 || alpha > 1) {
    setMessage("Alpha must be between 0 and 1.", true);
    updateInspectorPanel();
    return;
  }
  try {
    const color = inputsToRgbaHex($("#inspBoneColor").value, alpha);
    const summary = await invoke("apply_bone_properties", {
      input: requireInput(),
      atlas: selectedAtlas(),
      bone: bone.name,
      color,
    });
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    selectBone(summary.bones.find(b => b.name === bone.name));
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
}
$("#inspBoneColor")?.addEventListener("change", () => {
  clearTimeout(boneColorInputTimer);
  handleBoneColorChange();
});
$("#inspBoneColor")?.addEventListener("input", () => {
  clearTimeout(boneColorInputTimer);
  boneColorInputTimer = setTimeout(() => { handleBoneColorChange(); }, 80);
});
$("#inspBoneAlpha")?.addEventListener("change", handleBoneColorChange);
for (const el of document.querySelectorAll(".spine-insp-input, .spine-alpha-input, [data-transform-field]")) {
  el.addEventListener("keydown", event => {
    if (event.key === "Enter") {
      event.preventDefault();
      el.blur();
    }
  });
}

$("#inspBoneNewBtn")?.addEventListener("click", event => {
  event.stopPropagation();
  const btn = $("#inspBoneNewBtn");
  const menu = $("#inspBoneNewMenu");
  if (!btn || !menu || btn.disabled) return;
  const willOpen = menu.classList.contains("hidden");
  menu.classList.toggle("hidden", !willOpen);
  btn.classList.toggle("open", willOpen);
  btn.setAttribute("aria-expanded", String(willOpen));
});

for (const item of document.querySelectorAll("button[data-new-constraint]")) {
  item.addEventListener("click", () => {
    const kind = item.dataset.newConstraint;
    $("#inspBoneNewMenu")?.classList.add("hidden");
    $("#inspBoneNewBtn")?.classList.remove("open");
    $("#inspBoneNewBtn")?.setAttribute("aria-expanded", "false");
    const bone = currentBone();
    if (!bone || !currentSummary?.editable) return;
    const targets = currentSummary.bones.filter(b => b.name !== bone.name);
    if (targets.length === 0) {
      setMessage("Another bone is required as the constraint target.", true);
      return;
    }
    const existing = new Set((currentSummary.constraints ?? []).map(c => c.name));
    let suffix = (currentSummary.constraints?.length ?? 0) + 1;
    let suggested = `${kind}_${suffix}`;
    while (existing.has(suggested)) suggested = `${kind}_${++suffix}`;
    const labelMap = { ik: "IK Constraint", path: "Path Constraint", transform: "Transform Constraint" };
    openInspectorModal({
      title: `New ${labelMap[kind] ?? kind} for "${bone.name}":`,
      fields: [
        { id: "inspNewConName", label: "Constraint name:", type: "text", value: suggested },
        {
          id: "inspNewConTarget",
          label: "Target bone:",
          type: "select",
          options: targets.map(b => ({ value: b.name, label: b.name })),
          value: targets[0].name,
        },
      ],
      onConfirm: async () => {
        const name = $("#inspNewConName")?.value?.trim();
        const target = $("#inspNewConTarget")?.value;
        if (!name || !target) {
          setMessage("Enter a constraint name and choose a target.", true);
          return;
        }
        try {
          const summary = await invoke("edit_constraint_structure", {
            input: requireInput(),
            atlas: selectedAtlas(),
            operation: "create",
            kind,
            name,
            bone: bone.name,
            target,
          });
          closeInspectorModal();
          renderSummary(summary);
          await refreshWorkspacePose(summary.source);
          selectConstraint(summary.constraints.find(c => c.name === name));
          setMessage(`Created ${labelMap[kind] ?? kind} "${name}".`);
        } catch (error) {
          setMessage(String(error), true);
        }
      },
    });
  });
}

// Slot & Constraint Inspector listeners
$("#inspSlotBone")?.addEventListener("change", async () => {
  const slotKey = editorSelection?.type === "slot" ? editorSelection.key : selectedSlotName;
  const slot = currentSummary?.slots.find(s => s.name === slotKey);
  const bone = $("#inspSlotBone")?.value;
  if (!slot || !bone || !currentSummary?.editable) return;
  try {
    const summary = await invoke("set_slot_bone", {
      input: requireInput(),
      atlas: selectedAtlas(),
      slot: slot.name,
      bone,
    });
    renderSummary(summary);
    await refreshWorkspacePose(summary.source);
    selectSlot(summary.slots.find(s => s.name === slot.name));
    setMessage(`Changed bone of slot "${slot.name}" to "${bone}".`);
  } catch (error) {
    setMessage(String(error), true);
    updateInspectorPanel();
  }
});

$("#inspConstraintDeleteBtn")?.addEventListener("click", deleteCurrentSelection);

// ── File Menu, Import Data Dialog & Export Dialog ─────────────────────────────
const JSON_FORMAT_LABELS = { json: "JSON", javascript: "JavaScript", minimal: "Minimal" };
let exportSettingsInitialized = false;

function closeHeaderPopovers() {
  const filePop = $("#fileMenuPopover");
  const brandBtn = $("#brandMenuBtn");
  if (filePop && !filePop.classList.contains("hidden")) {
    filePop.classList.add("hidden");
    brandBtn?.classList.remove("active");
    brandBtn?.setAttribute("aria-expanded", "false");
  }
  closeAllExportSelectDropdowns();
  $("#importRecentMenu")?.classList.add("hidden");
  $("#exportRecentMenu")?.classList.add("hidden");
  $("#treeFilterPopover")?.classList.add("hidden");
  $("#treeFilterMenuBtn")?.setAttribute("aria-expanded", "false");
  $("#treeOptionsPopover")?.classList.add("hidden");
  $("#treeOptionsMenuBtn")?.setAttribute("aria-expanded", "false");
  if (typeof closeAnimationRecycledMenu === "function") {
    closeAnimationRecycledMenu();
  }
}

function showRecentFolderMenu(menuEl, storageKey, onPick) {
  if (!menuEl) return;
  const wasHidden = menuEl.classList.contains("hidden");
  closeHeaderPopovers();
  if (!wasHidden) return;
  const folders = getRecentFolders(storageKey);
  menuEl.replaceChildren();
  if (folders.length === 0) {
    const empty = document.createElement("div");
    empty.className = "spine-recent-item";
    empty.textContent = "(No recent folders)";
    menuEl.append(empty);
  } else {
    for (const dir of folders) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = "spine-recent-item";
      btn.textContent = dir;
      btn.title = dir;
      btn.addEventListener("click", () => {
        onPick(dir);
        menuEl.classList.add("hidden");
      });
      menuEl.append(btn);
    }
  }
  menuEl.classList.remove("hidden");
}

function openImportModal() {
  closeHeaderPopovers();
  const modal = $("#importDataModal");
  const input = $("#importFolderInput");
  if (!modal || !input) return;
  if (!input.value.trim()) {
    const currentDir = currentInputPath ? currentInputPath.replace(/[\\/][^\\/]+$/, "") : "";
    input.value = currentDir || getRecentFolders("spineToolkitRecentImportFolders")[0] || "";
  }
  modal.classList.remove("hidden");
  refreshImportFolderInspection(input.value);
  requestAnimationFrame(() => {
    input.focus();
    input.select();
  });
}

function closeImportModal() {
  $("#importRecentMenu")?.classList.add("hidden");
  $("#importDataModal")?.classList.add("hidden");
}

const EXPORT_SELECT_DROPDOWNS = [
  ["#exportJsonFormatMenu", "#exportJsonFormatBtn"],
  ["#exportVersionMenu", "#exportVersionBtn"],
  ["#settingsMemoryUnitMenu", "#settingsMemoryUnitBtn"],
  ["#settingsToolbarPosMenu", "#settingsToolbarPosBtn"],
  ["#settingsToolbarLabelsMenu", "#settingsToolbarLabelsBtn"],
  ["#settingsBgModeMenu", "#settingsBgModeBtn"],
  ["#settingsRendererMenu", "#settingsRendererBtn"],
  ["#settingsMsaaMenu", "#settingsMsaaBtn"],
];

function closeExportSelectDropdown(menuSel, btnSel) {
  const menu = $(menuSel);
  const btn = $(btnSel);
  if (menu && !menu.classList.contains("hidden")) {
    menu.classList.add("hidden");
    btn?.classList.remove("open");
    btn?.setAttribute("aria-expanded", "false");
  }
}

function closeAllExportSelectDropdowns(exceptMenuSel = null) {
  for (const [menuSel, btnSel] of EXPORT_SELECT_DROPDOWNS) {
    if (menuSel !== exceptMenuSel) closeExportSelectDropdown(menuSel, btnSel);
  }
}

function toggleExportSelectDropdown(menuSel, btnSel) {
  const menu = $(menuSel);
  const btn = $(btnSel);
  if (!menu || !btn) return;
  const openMenu = menu.classList.contains("hidden");
  closeAllExportSelectDropdowns(openMenu ? menuSel : null);
  menu.classList.toggle("hidden", !openMenu);
  btn.classList.toggle("open", openMenu);
  btn.setAttribute("aria-expanded", String(openMenu));
}

function normalizeExportVersion(raw) {
  const trimmed = String(raw || "").trim();
  if (trimmed.startsWith("4.1")) return "4.1.24";
  if (trimmed.startsWith("4.3")) return "4.3.26";
  return "3.8.75";
}

function currentExportDataType() {
  return document.querySelector('input[name="exportDataType"]:checked')?.value || "binary";
}

const GIF_QUALITY_LABELS = [
  "Minimum (fastest)",
  "Very low",
  "Low",
  "Below medium",
  "Medium",
  "Above medium",
  "High",
  "Very high",
  "Near maximum",
  "Maximum (slowest)",
];

function formatSecondsPerFrame(fps) {
  const sec = 1 / clampFps(fps);
  const rounded = Number(sec.toFixed(4));
  return `${rounded} seconds/frame`;
}

function updateSpineSliderVisual(fieldEl) {
  if (!fieldEl) return;
  const input = fieldEl.querySelector(".spine-slider-num");
  const fill = fieldEl.querySelector(".spine-slider-fill");
  const thumb = fieldEl.querySelector(".spine-slider-thumb");
  const track = fieldEl.querySelector(".spine-slider-track");
  if (!input || !fill || !thumb) return;
  const min = Number(fieldEl.dataset.min ?? input.min ?? 0);
  const max = Number(fieldEl.dataset.max ?? input.max ?? 100);
  const rawVal = Number(input.value);
  const clamped = Number.isFinite(rawVal) ? Math.max(min, Math.min(max, rawVal)) : min;
  const pct = max > min ? ((clamped - min) / (max - min)) * 100 : 0;
  fill.style.width = `${pct.toFixed(2)}%`;
  thumb.style.left = `calc(${pct.toFixed(2)}% + ${(2.5 - 0.05 * pct).toFixed(2)}px)`;
  if (track) {
    track.setAttribute("aria-valuemin", String(min));
    track.setAttribute("aria-valuemax", String(max));
    track.setAttribute("aria-valuenow", String(clamped));
  }
}

function syncGifDynamicLabels() {
  const qVal = Math.max(1, Math.min(10, Math.round(Number($("#gifQuality")?.value) || 10)));
  const qLbl = $("#gifQualityLabel");
  if (qLbl) qLbl.textContent = GIF_QUALITY_LABELS[qVal - 1] ?? "Maximum (slowest)";

  const fpsVal = clampFps($("#gifFps")?.value);
  const fpsLbl = $("#gifFpsLabel");
  if (fpsLbl) fpsLbl.textContent = formatSecondsPerFrame(fpsVal);

  const bgColor = $("#gifBgColor")?.value || "#19e09b";
  const swatch = $("#gifBgSwatch");
  if (swatch) swatch.style.backgroundColor = bgColor;
  $("#gifBgSwatchWrap")?.classList.toggle("is-transparent", Boolean($("#gifTransparentBg")?.checked));

  const outType = $("#gifOutputType")?.value || "single_file";
  const outLbl = $("#gifOutputLabel");
  if (outLbl) outLbl.textContent = outType === "single_file" ? "Output file:" : "Output folder:";
  const browseBtn = $("#gifBrowseBtn");
  if (browseBtn) {
    browseBtn.title = outType === "single_file" ? "Choose GIF file path" : "Choose GIF output folder";
  }

  // Crop fields ONLY appear when Crop is enabled!
  const cropOn = Boolean($("#gifCropEnable")?.checked);
  $("#gifCropFields")?.classList.toggle("hidden", !cropOn);

  const rangeOn = Boolean($("#gifRangeEnable")?.checked);
  $("#gifRangeFields")?.classList.toggle("hidden", !rangeOn);
}

function syncGifSizeSliderBounds(resetDefault = false) {
  const slider = $("#gifSizeSlider");
  const input = $("#gifSizeValue");
  const mode = $("#gifSizeMode")?.value || "scale";
  if (!slider || !input) return;
  if (mode === "scale") {
    slider.dataset.min = "10";
    slider.dataset.max = "400";
    slider.dataset.step = "1";
    input.min = "10";
    input.max = "400";
    if (resetDefault) input.value = "100";
  } else {
    slider.dataset.min = "16";
    slider.dataset.max = "2048";
    slider.dataset.step = "1";
    input.min = "16";
    input.max = "2048";
    if (resetDefault) {
      const defDim = mode === "height"
        ? Math.round(baseViewportBounds?.height || 512)
        : Math.round(baseViewportBounds?.width || 512);
      input.value = String(Math.max(16, Math.min(2048, defDim)));
    }
  }
  updateSpineSliderVisual(slider);
}

function populateGifCropDefaults(force = false) {
  const xEl = $("#gifCropX");
  const yEl = $("#gifCropY");
  const wEl = $("#gifCropWidth");
  const hEl = $("#gifCropHeight");
  if (!xEl || !yEl || !wEl || !hEl) return;
  if (!force && xEl.value !== "" && yEl.value !== "" && wEl.value !== "" && hEl.value !== "") return;
  if (gifPreviewState?.hasAutoBounds && gifPreviewState.autoBounds.width > 1 && gifPreviewState.autoBounds.height > 1) {
    xEl.value = String(Math.round(gifPreviewState.autoBounds.minX));
    yEl.value = String(Math.round(gifPreviewState.autoBounds.minY));
    wEl.value = String(Math.max(1, Math.round(gifPreviewState.autoBounds.width)));
    hEl.value = String(Math.max(1, Math.round(gifPreviewState.autoBounds.height)));
  } else if (baseViewportBounds && baseViewportBounds.width > 1 && baseViewportBounds.height > 1) {
    xEl.value = String(Math.round(baseViewportBounds.centerX - baseViewportBounds.width / 2));
    yEl.value = String(Math.round(baseViewportBounds.centerY - baseViewportBounds.height / 2));
    wEl.value = String(Math.max(1, Math.round(baseViewportBounds.width)));
    hEl.value = String(Math.max(1, Math.round(baseViewportBounds.height)));
  } else {
    xEl.value = "-160";
    yEl.value = "-40";
    wEl.value = "320";
    hEl.value = "256";
  }
}

function populateGifRangeDefaults(force = false) {
  const startEl = $("#gifRangeStart");
  const endEl = $("#gifRangeEnd");
  if (!startEl || !endEl) return;
  if (!force && Number(endEl.value) > 0) return;
  const mode = document.querySelector('input[name="gifAnimationsMode"]:checked')?.value || "current";
  const animName = mode === "single"
    ? ($("#gifAnimSelect")?.value || elements.workspaceAnimation?.value || "")
    : (elements.workspaceAnimation?.value || currentSummary?.animations?.[0]?.name || "");
  const animInfo = currentSummary?.animations?.find(a => a.name === animName);
  const fps = clampFps($("#gifFps")?.value);
  const frames = Math.max(0, Math.round((Number(animInfo?.duration) || 0) * fps));
  startEl.value = "0";
  endEl.value = String(frames);
}

function populateGifSelectors() {
  const animSel = $("#gifAnimSelect");
  if (animSel) {
    const prev = animSel.value;
    animSel.replaceChildren();
    const anims = currentSummary?.animations ?? [];
    if (!anims.length) {
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = "<none>";
      animSel.append(opt);
    } else {
      for (const anim of anims) {
        const opt = document.createElement("option");
        opt.value = anim.name;
        opt.textContent = anim.name;
        animSel.append(opt);
      }
      const preferred = (prev && anims.some(a => a.name === prev))
        ? prev
        : (elements.workspaceAnimation?.value || anims[0].name);
      animSel.value = preferred;
    }
  }

  const skinSel = $("#gifSkinSelect");
  if (skinSel) {
    const prev = skinSel.value;
    skinSel.replaceChildren();
    const noneOpt = document.createElement("option");
    noneOpt.value = "<none>";
    noneOpt.textContent = "<none>";
    skinSel.append(noneOpt);
    const skins = (currentSummary?.skins ?? []).filter(s => s.name && s.name.toLowerCase() !== "default");
    for (const skin of skins) {
      const opt = document.createElement("option");
      opt.value = skin.name;
      opt.textContent = skin.name;
      skinSel.append(opt);
    }
    if (prev && [...skinSel.options].some(o => o.value === prev)) {
      skinSel.value = prev;
    } else {
      skinSel.value = "<none>";
    }
  }

  const outInput = $("#gifOutputPath");
  if (outInput && !outInput.value.trim()) {
    const baseDir = ($("#exportOutputFolder")?.value.trim() || defaultOutputDir || getRecentFolders("spineToolkitRecentExportFolders")[0] || "").replace(/[\\/]+$/, "");
    const rawSource = currentSummary?.source || currentInputPath || "export";
    const stem = rawSource.split(/[\\/]/).pop()?.replace(/\.[^.]+$/, "") || "export";
    const outType = $("#gifOutputType")?.value || "single_file";
    if (baseDir) {
      outInput.value = outType === "single_file" ? `${baseDir}\\${stem}.gif` : baseDir;
    } else if (outType === "single_file") {
      outInput.value = `${stem}.gif`;
    }
  }

  for (const field of document.querySelectorAll("#exportGifForm .spine-slider-field")) {
    updateSpineSliderVisual(field);
  }
  syncGifDynamicLabels();
}

function initGifSpineSliders() {
  for (const field of document.querySelectorAll("#exportGifForm .spine-slider-field")) {
    const input = field.querySelector(".spine-slider-num");
    const track = field.querySelector(".spine-slider-track");
    if (!input || !track) continue;

    const applyValueFromRatio = ratio => {
      const min = Number(field.dataset.min ?? input.min ?? 0);
      const max = Number(field.dataset.max ?? input.max ?? 100);
      const step = Number(field.dataset.step ?? input.step ?? 1) || 1;
      const clampedRatio = Math.max(0, Math.min(1, ratio));
      const raw = min + clampedRatio * (max - min);
      const snapped = Math.round((raw - min) / step) * step + min;
      const decimals = step < 1 ? Math.max(0, String(step).split(".")[1]?.length || 1) : 0;
      const finalVal = Math.max(min, Math.min(max, Number(snapped.toFixed(decimals))));
      input.value = String(finalVal);
      updateSpineSliderVisual(field);
      syncGifDynamicLabels();
      onGifSettingChanged(input.id);
    };

    const scrubAtEvent = ev => {
      const rect = track.getBoundingClientRect();
      if (rect.width <= 0) return;
      applyValueFromRatio((ev.clientX - rect.left) / rect.width);
    };

    track.addEventListener("pointerdown", ev => {
      ev.preventDefault();
      track.setPointerCapture(ev.pointerId);
      scrubAtEvent(ev);
    });
    track.addEventListener("pointermove", ev => {
      if (!track.hasPointerCapture(ev.pointerId)) return;
      scrubAtEvent(ev);
    });
    track.addEventListener("keydown", ev => {
      const step = Number(field.dataset.step ?? input.step ?? 1) || 1;
      const cur = Number(input.value) || 0;
      const min = Number(field.dataset.min ?? input.min ?? 0);
      const max = Number(field.dataset.max ?? input.max ?? 100);
      if (ev.key === "ArrowRight" || ev.key === "ArrowUp") {
        ev.preventDefault();
        const next = Math.min(max, Number((cur + step).toFixed(2)));
        input.value = String(next);
        updateSpineSliderVisual(field);
        syncGifDynamicLabels();
        onGifSettingChanged(input.id);
      } else if (ev.key === "ArrowLeft" || ev.key === "ArrowDown") {
        ev.preventDefault();
        const next = Math.max(min, Number((cur - step).toFixed(2)));
        input.value = String(next);
        updateSpineSliderVisual(field);
        syncGifDynamicLabels();
        onGifSettingChanged(input.id);
      }
    });

    input.addEventListener("input", () => {
      updateSpineSliderVisual(field);
      syncGifDynamicLabels();
      onGifSettingChanged(input.id);
    });
    const clampInput = () => {
      const min = Number(field.dataset.min ?? input.min ?? 0);
      const max = Number(field.dataset.max ?? input.max ?? 100);
      const step = Number(field.dataset.step ?? input.step ?? 1) || 1;
      const n = Number(input.value);
      const clamped = Number.isFinite(n) ? Math.max(min, Math.min(max, n)) : min;
      const decimals = step < 1 ? Math.max(0, String(step).split(".")[1]?.length || 1) : 0;
      input.value = String(Number(clamped.toFixed(decimals)));
      updateSpineSliderVisual(field);
      syncGifDynamicLabels();
      onGifSettingChanged(input.id);
    };
    input.addEventListener("change", clampInput);
    input.addEventListener("blur", clampInput);
    updateSpineSliderVisual(field);
  }
}

function collectGifSettings() {
  const animationsMode = document.querySelector('input[name="gifAnimationsMode"]:checked')?.value || "current";
  const skinsMode = document.querySelector('input[name="gifSkinsMode"]:checked')?.value || "current";
  return {
    animationsMode,
    animationName: $("#gifAnimSelect")?.value || null,
    skinsMode,
    skinName: $("#gifSkinSelect")?.value || "<none>",
    outputType: $("#gifOutputType")?.value || "single_file",
    outputPath: $("#gifOutputPath")?.value.trim() || "",
    animationRepeat: Math.max(1, Math.min(10, Math.round(Number($("#gifRepeat")?.value) || 1))),
    pauseAfter: Math.max(0, Math.min(10, Number($("#gifPauseAfter")?.value) || 0)),
    renderBones: Boolean($("#gifRenderBones")?.checked),
    renderImages: Boolean($("#gifRenderImages")?.checked),
    renderOthers: Boolean($("#gifRenderOthers")?.checked),
    linearFiltering: Boolean($("#gifLinearFiltering")?.checked),
    multisampleAa: Number($("#gifMsaa")?.value) || 1,
    cropEnabled: Boolean($("#gifCropEnable")?.checked),
    cropX: Number($("#gifCropX")?.value) || 0,
    cropY: Number($("#gifCropY")?.value) || 0,
    cropWidth: Math.max(1, Number($("#gifCropWidth")?.value) || 0),
    cropHeight: Math.max(1, Number($("#gifCropHeight")?.value) || 0),
    sizeMode: $("#gifSizeMode")?.value || "scale",
    sizeValue: Number($("#gifSizeValue")?.value) || 100,
    rangeEnabled: Boolean($("#gifRangeEnable")?.checked),
    rangeStart: Math.max(0, Math.round(Number($("#gifRangeStart")?.value) || 0)),
    rangeEnd: Math.max(0, Math.round(Number($("#gifRangeEnd")?.value) || 0)),
    colors: Math.max(2, Math.min(256, Math.round(Number($("#gifColors")?.value) || 256))),
    colorDither: Math.max(0, Math.min(100, Math.round(Number($("#gifColorDither")?.value) || 50))),
    alphaThreshold: Math.max(0, Math.min(255, Math.round(Number($("#gifAlphaThreshold")?.value) || 8))),
    alphaDither: Math.max(0, Math.min(100, Math.round(Number($("#gifAlphaDither")?.value) || 40))),
    transparentBg: Boolean($("#gifTransparentBg")?.checked),
    backgroundColor: $("#gifBgColor")?.value || "#19e09b",
    quality: Math.max(1, Math.min(10, Math.round(Number($("#gifQuality")?.value) || 10))),
    fps: clampFps($("#gifFps")?.value),
    forever: Boolean($("#gifForever")?.checked),
    includeLastFrame: Boolean($("#gifIncludeLastFrame")?.checked),
  };
}

function applyGifSettings(g) {
  if (!g || typeof g !== "object") return;
  if (g.animationsMode) {
    const r = document.querySelector(`input[name="gifAnimationsMode"][value="${g.animationsMode}"]`);
    if (r) r.checked = true;
  }
  if (typeof g.animationName === "string" && $("#gifAnimSelect") && [...$("#gifAnimSelect").options].some(o => o.value === g.animationName)) {
    $("#gifAnimSelect").value = g.animationName;
  }
  if (g.skinsMode) {
    const r = document.querySelector(`input[name="gifSkinsMode"][value="${g.skinsMode}"]`);
    if (r) r.checked = true;
  }
  if (typeof g.skinName === "string" && $("#gifSkinSelect") && [...$("#gifSkinSelect").options].some(o => o.value === g.skinName)) {
    $("#gifSkinSelect").value = g.skinName;
  }
  if (g.outputType && $("#gifOutputType")) $("#gifOutputType").value = g.outputType;
  if (typeof g.outputPath === "string" && g.outputPath.trim() && $("#gifOutputPath")) $("#gifOutputPath").value = g.outputPath;
  if (typeof g.animationRepeat === "number" && $("#gifRepeat")) $("#gifRepeat").value = String(Math.max(1, Math.min(10, Math.round(g.animationRepeat))));
  if (typeof g.pauseAfter === "number" && $("#gifPauseAfter")) $("#gifPauseAfter").value = String(Math.max(0, Math.min(10, g.pauseAfter)));
  if (typeof g.renderBones === "boolean" && $("#gifRenderBones")) $("#gifRenderBones").checked = g.renderBones;
  if (typeof g.renderImages === "boolean" && $("#gifRenderImages")) $("#gifRenderImages").checked = g.renderImages;
  if (typeof g.renderOthers === "boolean" && $("#gifRenderOthers")) $("#gifRenderOthers").checked = g.renderOthers;
  if (typeof g.linearFiltering === "boolean" && $("#gifLinearFiltering")) $("#gifLinearFiltering").checked = g.linearFiltering;
  if (typeof g.multisampleAa === "number" && $("#gifMsaa")) $("#gifMsaa").value = String(g.multisampleAa);
  if (typeof g.cropEnabled === "boolean" && $("#gifCropEnable")) $("#gifCropEnable").checked = g.cropEnabled;
  if (typeof g.cropX === "number" && $("#gifCropX")) $("#gifCropX").value = String(Math.round(g.cropX));
  if (typeof g.cropY === "number" && $("#gifCropY")) $("#gifCropY").value = String(Math.round(g.cropY));
  if (typeof g.cropWidth === "number" && g.cropWidth > 0 && $("#gifCropWidth")) $("#gifCropWidth").value = String(Math.round(g.cropWidth));
  if (typeof g.cropHeight === "number" && g.cropHeight > 0 && $("#gifCropHeight")) $("#gifCropHeight").value = String(Math.round(g.cropHeight));
  if (g.sizeMode && $("#gifSizeMode")) {
    $("#gifSizeMode").value = g.sizeMode;
    syncGifSizeSliderBounds(false);
  }
  if (typeof g.sizeValue === "number" && $("#gifSizeValue")) $("#gifSizeValue").value = String(g.sizeValue);
  if (typeof g.rangeEnabled === "boolean" && $("#gifRangeEnable")) $("#gifRangeEnable").checked = g.rangeEnabled;
  if (typeof g.rangeStart === "number" && $("#gifRangeStart")) $("#gifRangeStart").value = String(Math.max(0, Math.round(g.rangeStart)));
  if (typeof g.rangeEnd === "number" && $("#gifRangeEnd")) $("#gifRangeEnd").value = String(Math.max(0, Math.round(g.rangeEnd)));
  if (typeof g.colors === "number" && $("#gifColors")) $("#gifColors").value = String(Math.max(2, Math.min(256, Math.round(g.colors))));
  if (typeof g.colorDither === "number" && $("#gifColorDither")) $("#gifColorDither").value = String(Math.max(0, Math.min(100, Math.round(g.colorDither))));
  if (typeof g.alphaThreshold === "number" && $("#gifAlphaThreshold")) $("#gifAlphaThreshold").value = String(Math.max(0, Math.min(255, Math.round(g.alphaThreshold))));
  if (typeof g.alphaDither === "number" && $("#gifAlphaDither")) $("#gifAlphaDither").value = String(Math.max(0, Math.min(100, Math.round(g.alphaDither))));
  if (typeof g.transparentBg === "boolean" && $("#gifTransparentBg")) $("#gifTransparentBg").checked = g.transparentBg;
  if (typeof g.backgroundColor === "string" && $("#gifBgColor")) $("#gifBgColor").value = g.backgroundColor;
  if (typeof g.quality === "number" && $("#gifQuality")) $("#gifQuality").value = String(Math.max(1, Math.min(10, Math.round(g.quality))));
  if (typeof g.fps === "number" && $("#gifFps")) $("#gifFps").value = String(clampFps(g.fps));
  if (typeof g.forever === "boolean" && $("#gifForever")) $("#gifForever").checked = g.forever;
  if (typeof g.includeLastFrame === "boolean" && $("#gifIncludeLastFrame")) $("#gifIncludeLastFrame").checked = g.includeLastFrame;
  for (const field of document.querySelectorAll("#exportGifForm .spine-slider-field")) {
    updateSpineSliderVisual(field);
  }
  syncGifDynamicLabels();
}

function syncExportModalUi() {
  exportVersion = normalizeExportVersion(exportVersion);

  const isV41 = exportVersion.startsWith("4.1");
  const jsonRadio = document.querySelector('input[name="exportDataType"][value="json"]');
  const binRadio = document.querySelector('input[name="exportDataType"][value="binary"]');
  const jsonLabel = jsonRadio?.closest(".export-radio-item");
  if (jsonRadio) {
    jsonRadio.disabled = isV41;
    if (isV41 && jsonRadio.checked && binRadio) {
      binRadio.checked = true;
    }
  }
  if (jsonLabel) {
    jsonLabel.classList.toggle("disabled", isV41);
    jsonLabel.title = isV41 ? "Spine 4.1 JSON export is not yet supported; select Binary (.skel) or switch Format Version to 3.8.75 / 4.3.26" : "";
  }

  const dtype = currentExportDataType();
  const isJson = dtype === "json";
  const isGif = dtype === "gif";
  $("#exportDialogCard")?.classList.toggle("is-gif", isGif);
  $("#exportDataForm")?.classList.toggle("hidden", isGif);
  $("#exportGifForm")?.classList.toggle("hidden", !isGif);
  if (isGif) {
    $("#exportPackInfo")?.classList.add("hidden");
  } else {
    setGifPreviewOpen(false);
  }
  $("#exportPaneTitle").textContent = isGif ? "Export GIF" : (isJson ? "Export JSON" : "Export Binary");
  $("#exportFormatLabel")?.classList.toggle("hidden", !isJson);
  $("#exportFormatRow")?.classList.toggle("hidden", !isJson);
  if (isGif) {
    populateGifSelectors();
  }
  if (!isGif && !exportExtCustom) {
    $("#exportExtensionInput").value = isJson ? ".json" : ".skel";
  }
  const fmtLbl = $("#exportJsonFormatLabel");
  if (fmtLbl) fmtLbl.textContent = JSON_FORMAT_LABELS[exportJsonFormat] ?? "JSON";
  for (const opt of document.querySelectorAll("button[data-json-format]")) {
    opt.classList.toggle("selected", opt.dataset.jsonFormat === exportJsonFormat);
  }
  const verLbl = $("#exportVersionLabel");
  if (verLbl) verLbl.textContent = exportVersion;
  for (const opt of document.querySelectorAll("button[data-export-version]")) {
    const optVer = opt.dataset.exportVersion || "";
    opt.disabled = false;
    opt.title = "";
    opt.classList.toggle("selected", optVer === exportVersion);
  }
}

function collectExportSettings() {
  return {
    type: currentExportDataType(),
    outputDir: $("#exportOutputFolder")?.value.trim() || "",
    extension: $("#exportExtensionInput")?.value.trim() || "",
    jsonFormat: exportJsonFormat,
    version: exportVersion,
    prettyPrint: Boolean($("#exportPrettyPrint")?.checked),
    nonessential: Boolean($("#exportNonessential")?.checked),
    animCleanup: Boolean($("#exportAnimCleanup")?.checked),
    warnings: Boolean($("#exportWarnings")?.checked),
    packAtlas: Boolean($("#exportPackAtlas")?.checked),
    openAfter: Boolean($("#exportOpenAfter")?.checked),
    gif: collectGifSettings(),
  };
}

function applyExportSettings(cfg, markVersionManual = false) {
  if (!cfg || typeof cfg !== "object") return;
  if (cfg.type === "json" || cfg.type === "binary" || cfg.type === "gif") {
    const radio = document.querySelector(`input[name="exportDataType"][value="${cfg.type}"]`);
    if (radio) radio.checked = true;
  }
  if (typeof cfg.outputDir === "string" && cfg.outputDir.trim() && $("#exportOutputFolder")) {
    $("#exportOutputFolder").value = cfg.outputDir;
  }
  if (typeof cfg.extension === "string" && $("#exportExtensionInput")) {
    const ext = cfg.extension.trim();
    $("#exportExtensionInput").value = ext;
    exportExtCustom = Boolean(ext && ext !== ".json" && ext !== ".skel");
  }
  if (cfg.jsonFormat && JSON_FORMAT_LABELS[cfg.jsonFormat]) {
    exportJsonFormat = cfg.jsonFormat;
  }
  if (typeof cfg.version === "string" && (markVersionManual || !currentSummary?.export_version)) {
    exportVersion = normalizeExportVersion(cfg.version);
    if (markVersionManual) exportVersionManual = true;
  }
  if (typeof cfg.prettyPrint === "boolean" && $("#exportPrettyPrint")) $("#exportPrettyPrint").checked = cfg.prettyPrint;
  if (typeof cfg.nonessential === "boolean" && $("#exportNonessential")) $("#exportNonessential").checked = cfg.nonessential;
  if (typeof cfg.animCleanup === "boolean" && $("#exportAnimCleanup")) $("#exportAnimCleanup").checked = cfg.animCleanup;
  if (typeof cfg.warnings === "boolean" && $("#exportWarnings")) $("#exportWarnings").checked = cfg.warnings;
  if (typeof cfg.packAtlas === "boolean" && $("#exportPackAtlas")) $("#exportPackAtlas").checked = cfg.packAtlas;
  if (typeof cfg.openAfter === "boolean" && $("#exportOpenAfter")) $("#exportOpenAfter").checked = cfg.openAfter;
  if (cfg.gif) applyGifSettings(cfg.gif);
  syncExportModalUi();
}

function openExportModal() {
  closeHeaderPopovers();
  const modal = $("#exportModal");
  if (!modal) return;
  if (gifPreviewState) {
    gifPreviewState.hasAutoBounds = false;
    gifPreviewState.frameCache.clear();
  }
  populateGifSelectors();
  if (!exportSettingsInitialized) {
    exportSettingsInitialized = true;
    try {
      const saved = localStorage.getItem("spineToolkitLastExportSettings");
      if (saved) applyExportSettings(JSON.parse(saved), false);
    } catch {
      // ignore invalid preset storage
    }
  }
  if (!exportVersionManual && currentSummary?.export_version) {
    exportVersion = normalizeExportVersion(currentSummary.export_version);
  }
  const outInput = $("#exportOutputFolder");
  if (outInput && !outInput.value.trim()) {
    outInput.value = defaultOutputDir || getRecentFolders("spineToolkitRecentExportFolders")[0] || "";
  }
  $("#exportPackInfo")?.classList.add("hidden");
  syncExportModalUi();
  modal.classList.remove("hidden");
  requestAnimationFrame(() => {
    $("#exportConfirmBtn")?.focus();
  });
}

function closeExportModal() {
  setGifPreviewOpen(false);
  closeAllExportSelectDropdowns();
  $("#exportRecentMenu")?.classList.add("hidden");
  $("#gifRecentMenu")?.classList.add("hidden");
  $("#exportModal")?.classList.add("hidden");
}

$("#brandMenuBtn")?.addEventListener("click", event => {
  event.stopPropagation();
  const pop = $("#fileMenuPopover");
  const btn = $("#brandMenuBtn");
  if (!pop || !btn) return;
  const openMenu = pop.classList.contains("hidden");
  closeHeaderPopovers();
  if (openMenu) {
    pop.classList.remove("hidden");
    btn.classList.add("active");
    btn.setAttribute("aria-expanded", "true");
  }
});

$("#menuImportDataBtn")?.addEventListener("click", openImportModal);
$("#menuExportBtn")?.addEventListener("click", openExportModal);
$("#menuSettingsBtn")?.addEventListener("click", openSettingsModal);

document.addEventListener("pointerdown", event => {
  if (!event.target.closest(".file-menu-wrap")) {
    const pop = $("#fileMenuPopover");
    const btn = $("#brandMenuBtn");
    if (pop && !pop.classList.contains("hidden")) {
      pop.classList.add("hidden");
      btn?.classList.remove("active");
      btn?.setAttribute("aria-expanded", "false");
    }
  }
  if (!event.target.closest(".spine-select-wrap")) {
    closeAllExportSelectDropdowns();
  }
  if (!event.target.closest("#importRecentMenu, #importRecentBtn")) {
    $("#importRecentMenu")?.classList.add("hidden");
  }
  if (!event.target.closest("#exportRecentMenu, #exportRecentBtn")) {
    $("#exportRecentMenu")?.classList.add("hidden");
  }
  if (!event.target.closest("#gifRecentMenu, #gifRecentBtn")) {
    $("#gifRecentMenu")?.classList.add("hidden");
  }
});

// Import Data Modal listeners
$("#importFolderInput")?.addEventListener("input", event => {
  clearTimeout(importInspectTimer);
  const val = event.target.value;
  importInspectTimer = setTimeout(() => {
    refreshImportFolderInspection(val);
  }, 140);
});

$("#importFolderInput")?.addEventListener("change", event => {
  clearTimeout(importInspectTimer);
  refreshImportFolderInspection(event.target.value);
});

$("#importFolderInput")?.addEventListener("spine:folder-dropped", async event => {
  clearTimeout(importInspectTimer);
  const folder = event.detail?.folder || $("#importFolderInput")?.value || "";
  const inspect = await refreshImportFolderInspection(folder);
  if (inspect?.canImport) {
    importFolderAssets(folder).catch(() => {});
  }
});

$("#importBrowseBtn")?.addEventListener("click", async () => {
  const selected = await open({ directory: true, multiple: false });
  if (selected && $("#importFolderInput")) {
    $("#importFolderInput").value = selected;
    clearTimeout(importInspectTimer);
    await refreshImportFolderInspection(selected);
  }
});

$("#importRecentBtn")?.addEventListener("click", event => {
  event.stopPropagation();
  showRecentFolderMenu($("#importRecentMenu"), "spineToolkitRecentImportFolders", dir => {
    if ($("#importFolderInput")) $("#importFolderInput").value = dir;
    clearTimeout(importInspectTimer);
    refreshImportFolderInspection(dir);
  });
});

$("#importConfirmBtn")?.addEventListener("click", () => {
  importFolderAssets($("#importFolderInput")?.value).catch(() => {});
});
$("#importCancelBtn")?.addEventListener("click", closeImportModal);
$("#importModalCloseBtn")?.addEventListener("click", closeImportModal);
$("#importDataModal")?.addEventListener("click", event => {
  if (event.target === $("#importDataModal")) closeImportModal();
});

// Export Modal listeners
for (const radio of document.querySelectorAll('input[name="exportDataType"]')) {
  radio.addEventListener("change", syncExportModalUi);
}

$("#exportExtensionInput")?.addEventListener("input", () => {
  const val = $("#exportExtensionInput").value.trim();
  exportExtCustom = Boolean(val);
});

$("#exportJsonFormatBtn")?.addEventListener("click", event => {
  event.stopPropagation();
  toggleExportSelectDropdown("#exportJsonFormatMenu", "#exportJsonFormatBtn");
});

for (const opt of document.querySelectorAll("button[data-json-format]")) {
  opt.addEventListener("click", () => {
    exportJsonFormat = opt.dataset.jsonFormat || "json";
    syncExportModalUi();
    closeExportSelectDropdown("#exportJsonFormatMenu", "#exportJsonFormatBtn");
  });
}

$("#exportVersionBtn")?.addEventListener("click", event => {
  event.stopPropagation();
  toggleExportSelectDropdown("#exportVersionMenu", "#exportVersionBtn");
});

for (const opt of document.querySelectorAll("button[data-export-version]")) {
  opt.addEventListener("click", () => {
    exportVersion = normalizeExportVersion(opt.dataset.exportVersion);
    exportVersionManual = true;
    syncExportModalUi();
    closeExportSelectDropdown("#exportVersionMenu", "#exportVersionBtn");
  });
}

$("#exportBrowseBtn")?.addEventListener("click", async () => {
  const selected = await open({ directory: true, multiple: false });
  if (selected && $("#exportOutputFolder")) {
    $("#exportOutputFolder").value = selected;
  }
});

$("#exportRecentBtn")?.addEventListener("click", event => {
  event.stopPropagation();
  showRecentFolderMenu($("#exportRecentMenu"), "spineToolkitRecentExportFolders", dir => {
    if ($("#exportOutputFolder")) $("#exportOutputFolder").value = dir;
  });
});

$("#exportPackSettingsBtn")?.addEventListener("click", () => {
  $("#exportPackInfo")?.classList.toggle("hidden");
});

$("#exportSavePresetBtn")?.addEventListener("click", async () => {
  const settings = collectExportSettings();
  const content = JSON.stringify(settings, null, 2);
  try {
    localStorage.setItem("spineToolkitLastExportSettings", content);
  } catch {
    // ignore
  }
  try {
    if (typeof save === "function") {
      const target = await save({
        filters: [{ name: "Export settings", extensions: ["json"] }],
        defaultPath: "export.json",
      });
      if (target) {
        await invoke("save_export_preset", { path: target, content });
        setMessage(`Saved export preset to "${target}".`);
        return;
      }
    }
    setMessage("Saved default export settings.");
  } catch (error) {
    setMessage(String(error), true);
  }
});

$("#exportLoadPresetBtn")?.addEventListener("click", async () => {
  try {
    const selected = await open({
      multiple: false,
      filters: [{ name: "Export settings", extensions: ["json"] }],
    });
    if (!selected) return;
    const content = await invoke("load_export_preset", { path: selected });
    applyExportSettings(JSON.parse(content), true);
    setMessage(`Loaded export preset from "${selected}".`);
  } catch (error) {
    setMessage(String(error), true);
  }
});

// ── GIF Export Preview Viewport, Interactive Crop Resize & Progress Modal (Hình 1-4) ──

const GIF_PREVIEW_MIN_ZOOM = 0.25;
const GIF_PREVIEW_MAX_ZOOM = 8.0;

const gifPreviewState = {
  open: false,
  playing: true,
  zoom: 1.0,
  viewCenterX: 0,
  viewCenterY: 0,
  hasAutoBounds: false,
  autoBounds: { minX: -64, minY: -64, width: 128, height: 128 },
  totalFrames: 1,
  startFrame: 0,
  frameIndex: 0,
  fps: 50,
  duration: 0,
  bytesPerPixel: 0.22,
  frameCache: new Map(),
  currentFrame: null,
  fetchingFrame: false,
  rafId: 0,
  lastTick: 0,
  accumMs: 0,
  refreshTimer: 0,
  refreshSeq: 0,
  hoverHandle: null,
  drag: null,
};

let activeGifExportJobId = null;
let gifExportPollTimer = 0;

function buildGifBackendOptions(cfg, input) {
  const g = cfg.gif;
  return {
    input,
    atlas: selectedAtlas(),
    animationsMode: g.animationsMode,
    animationName: g.animationName,
    currentAnimation: elements.workspaceAnimation?.value || null,
    skinsMode: g.skinsMode,
    skinName: g.skinName,
    currentSkins: [...activeSkinNames],
    outputType: g.outputType,
    outputPath: g.outputPath,
    animationRepeat: g.animationRepeat,
    pauseAfter: g.pauseAfter,
    renderBones: g.renderBones,
    renderImages: g.renderImages,
    renderOthers: g.renderOthers,
    linearFiltering: g.linearFiltering,
    multisampleAa: g.multisampleAa,
    cropEnabled: g.cropEnabled,
    cropX: g.cropX,
    cropY: g.cropY,
    cropWidth: g.cropWidth,
    cropHeight: g.cropHeight,
    sizeMode: g.sizeMode,
    sizeValue: g.sizeValue,
    rangeEnabled: g.rangeEnabled,
    rangeStart: g.rangeStart,
    rangeEnd: g.rangeEnd,
    colors: g.colors,
    colorDither: g.colorDither,
    alphaThreshold: g.alphaThreshold,
    alphaDither: g.alphaDither,
    transparentBg: g.transparentBg,
    backgroundColor: g.backgroundColor,
    quality: g.quality,
    fps: g.fps,
    forever: g.forever,
    includeLastFrame: g.includeLastFrame,
    openAfterExport: cfg.openAfter,
  };
}

function resetGifSettingsToDefaults() {
  const keepPath = $("#gifOutputPath")?.value || "";
  applyGifSettings({
    animationsMode: "current",
    skinsMode: "current",
    outputType: "single_file",
    outputPath: keepPath,
    animationRepeat: 1,
    pauseAfter: 0,
    renderBones: false,
    renderImages: true,
    renderOthers: false,
    linearFiltering: true,
    multisampleAa: 1,
    cropEnabled: false,
    sizeMode: "scale",
    sizeValue: 100,
    rangeEnabled: false,
    rangeStart: 0,
    rangeEnd: 0,
    colors: 256,
    colorDither: 50,
    alphaThreshold: 8,
    alphaDither: 40,
    transparentBg: false,
    backgroundColor: "#19e09b",
    quality: 10,
    fps: 50,
    forever: true,
    includeLastFrame: false,
  });
  populateGifCropDefaults(true);
  populateGifRangeDefaults(true);
  if (gifPreviewState.open) {
    refreshGifPreview(true);
  }
}

function gifPreviewEffectiveViewport() {
  if ($("#gifCropEnable")?.checked) {
    const x = Number($("#gifCropX")?.value);
    const y = Number($("#gifCropY")?.value);
    const w = Number($("#gifCropWidth")?.value);
    const h = Number($("#gifCropHeight")?.value);
    if (Number.isFinite(w) && Number.isFinite(h) && w >= 1 && h >= 1) {
      return {
        minX: Number.isFinite(x) ? x : 0,
        minY: Number.isFinite(y) ? y : 0,
        width: w,
        height: h,
      };
    }
  }
  return { ...gifPreviewState.autoBounds };
}

function gifPreviewComputeOutputSize(vp) {
  const mode = ($("#gifSizeMode")?.value || "scale").toLowerCase();
  const rawVal = Number($("#gifSizeValue")?.value);
  const val = Number.isFinite(rawVal) && rawVal > 0 ? rawVal : 100;
  let w = vp.width;
  let h = vp.height;
  if (mode === "width") {
    w = val;
    h = w * (vp.height / Math.max(1e-4, vp.width));
  } else if (mode === "height") {
    h = val;
    w = h * (vp.width / Math.max(1e-4, vp.height));
  } else if (mode === "fit") {
    const scale = Math.min(val / Math.max(1e-4, vp.width), val / Math.max(1e-4, vp.height));
    w = vp.width * scale;
    h = vp.height * scale;
  } else {
    const pct = Math.max(0.05, Math.min(8.0, val / 100));
    w = vp.width * pct;
    h = vp.height * pct;
  }
  return {
    outW: Math.max(1, Math.min(2048, Math.round(w))),
    outH: Math.max(1, Math.min(2048, Math.round(h))),
  };
}

function formatApproxBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes <= 0) return "~0.0 kB";
  if (bytes >= 1024 * 1024) return `~${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  return `~${(bytes / 1024).toFixed(1)} kB`;
}

function updateGifPreviewBadge() {
  const badge = $("#gifPreviewMetaBadge");
  if (!badge) return;
  const vp = gifPreviewEffectiveViewport();
  const { outW, outH } = gifPreviewComputeOutputSize(vp);
  const repeat = Math.max(1, Math.min(10, Math.round(Number($("#gifRepeat")?.value) || 1)));
  const frames = Math.max(1, gifPreviewState.totalFrames || 1);
  const est = Math.max(512, Math.round(781 + gifPreviewState.bytesPerPixel * outW * outH * frames * repeat * 0.85));
  badge.textContent = `${outW}x${outH}, ${formatApproxBytes(est)}`;
}

function updateGifZoomSliderVisual() {
  const track = $("#gifPreviewZoomTrack");
  const thumb = $("#gifPreviewZoomThumb");
  if (!track || !thumb) return;
  const logMin = Math.log(GIF_PREVIEW_MIN_ZOOM);
  const logMax = Math.log(GIF_PREVIEW_MAX_ZOOM);
  const z = Math.max(GIF_PREVIEW_MIN_ZOOM, Math.min(GIF_PREVIEW_MAX_ZOOM, gifPreviewState.zoom));
  const t = (Math.log(z) - logMin) / (logMax - logMin); // 0 = bottom (-), 1 = top (+)
  const topPct = (1 - t) * 100;
  thumb.style.top = `${topPct.toFixed(2)}%`;
  track.setAttribute("aria-valuenow", String(Math.round(z * 100)));
}

function setGifPreviewZoom(nextZoom, anchorCssX = null, anchorCssY = null) {
  const canvas = $("#gifPreviewCanvas");
  const clamped = Math.max(GIF_PREVIEW_MIN_ZOOM, Math.min(GIF_PREVIEW_MAX_ZOOM, nextZoom));
  if (canvas && anchorCssX !== null && anchorCssY !== null) {
    const rect = canvas.getBoundingClientRect();
    const cssW = Math.max(1, rect.width);
    const cssH = Math.max(1, rect.height);
    const worldXBefore = gifPreviewState.viewCenterX + (anchorCssX - cssW * 0.5) / gifPreviewState.zoom;
    const worldYBefore = gifPreviewState.viewCenterY - (anchorCssY - cssH * 0.5) / gifPreviewState.zoom;
    gifPreviewState.zoom = clamped;
    gifPreviewState.viewCenterX = worldXBefore - (anchorCssX - cssW * 0.5) / clamped;
    gifPreviewState.viewCenterY = worldYBefore + (anchorCssY - cssH * 0.5) / clamped;
  } else {
    gifPreviewState.zoom = clamped;
  }
  updateGifZoomSliderVisual();
  renderGifPreviewCanvas();
}

function fitGifPreviewViewport() {
  const stage = $("#gifPreviewStage");
  const vp = gifPreviewEffectiveViewport();
  gifPreviewState.viewCenterX = vp.minX + vp.width * 0.5;
  gifPreviewState.viewCenterY = vp.minY + vp.height * 0.5;
  if (stage && stage.clientWidth > 32 && stage.clientHeight > 32) {
    const availW = Math.max(40, stage.clientWidth - 76);
    const availH = Math.max(40, stage.clientHeight - 72);
    const fitZ = Math.min(availW / Math.max(1, vp.width), availH / Math.max(1, vp.height));
    gifPreviewState.zoom = Math.max(GIF_PREVIEW_MIN_ZOOM, Math.min(GIF_PREVIEW_MAX_ZOOM, fitZ));
  } else {
    gifPreviewState.zoom = 1.0;
  }
  updateGifZoomSliderVisual();
  renderGifPreviewCanvas();
}

function gifPreviewWorldToCss(wx, wy, cssW, cssH) {
  return {
    x: cssW * 0.5 + (wx - gifPreviewState.viewCenterX) * gifPreviewState.zoom,
    y: cssH * 0.5 - (wy - gifPreviewState.viewCenterY) * gifPreviewState.zoom,
  };
}

function gifPreviewGetCropRectCss(cssW, cssH) {
  const vp = gifPreviewEffectiveViewport();
  const tl = gifPreviewWorldToCss(vp.minX, vp.minY + vp.height, cssW, cssH);
  const br = gifPreviewWorldToCss(vp.minX + vp.width, vp.minY, cssW, cssH);
  return {
    left: tl.x,
    top: tl.y,
    right: br.x,
    bottom: br.y,
    width: br.x - tl.x,
    height: br.y - tl.y,
  };
}

function hitTestGifCropHandle(cssX, cssY, rect) {
  if (!$("#gifCropEnable")?.checked) return null;
  const cornerR = 13;
  const edgeT = 7;
  const corners = [
    ["nw", rect.left, rect.top],
    ["ne", rect.right, rect.top],
    ["sw", rect.left, rect.bottom],
    ["se", rect.right, rect.bottom],
  ];
  for (const [name, cx, cy] of corners) {
    if (Math.abs(cssX - cx) <= cornerR && Math.abs(cssY - cy) <= cornerR) {
      return name;
    }
  }
  const withinY = cssY >= rect.top - edgeT && cssY <= rect.bottom + edgeT;
  const withinX = cssX >= rect.left - edgeT && cssX <= rect.right + edgeT;
  if (withinY && Math.abs(cssX - rect.left) <= edgeT) return "w";
  if (withinY && Math.abs(cssX - rect.right) <= edgeT) return "e";
  if (withinX && Math.abs(cssY - rect.top) <= edgeT) return "n";
  if (withinX && Math.abs(cssY - rect.bottom) <= edgeT) return "s";
  if (cssX > rect.left + edgeT && cssX < rect.right - edgeT && cssY > rect.top + edgeT && cssY < rect.bottom - edgeT) {
    return "move";
  }
  return null;
}

function cursorForGifHandle(handle) {
  switch (handle) {
    case "nw":
    case "se":
      return "nwse-resize";
    case "ne":
    case "sw":
      return "nesw-resize";
    case "n":
    case "s":
      return "ns-resize";
    case "w":
    case "e":
      return "ew-resize";
    case "move":
      return "move";
    default:
      return "default";
  }
}

function drawGifPreviewBones(ctx, bones, project, dpr) {
  if (!Array.isArray(bones) || !bones.length) return;
  for (const bone of bones) {
    const start = project({ x: bone.world_x, y: bone.world_y });
    const end = project({
      x: bone.world_x + (bone.a || 1) * (bone.length || 0),
      y: bone.world_y + (bone.c || 0) * (bone.length || 0),
    });
    const fill = parseBoneColor(bone.color, 0.72) || "rgba(182, 206, 224, 0.72)";
    const stroke = parseBoneColor(bone.color, 0.95) || "rgba(230, 240, 250, 0.92)";
    const dx = end.x - start.x;
    const dy = end.y - start.y;
    const dist = Math.hypot(dx, dy);
    if ((bone.length || 0) > 0.5 && dist > 2 * dpr) {
      const ux = dx / dist;
      const uy = dy / dist;
      const px = -uy;
      const py = ux;
      const halfW = Math.max(1.8 * dpr, Math.min(4.5 * dpr, dist * 0.18));
      const shoulder = Math.min(dist * 0.22, halfW * 2.2);
      ctx.beginPath();
      ctx.moveTo(start.x, start.y);
      ctx.lineTo(start.x + ux * shoulder + px * halfW, start.y + uy * shoulder + py * halfW);
      ctx.lineTo(end.x, end.y);
      ctx.lineTo(start.x + ux * shoulder - px * halfW, start.y + uy * shoulder - py * halfW);
      ctx.closePath();
      ctx.fillStyle = fill;
      ctx.fill();
      ctx.strokeStyle = stroke;
      ctx.lineWidth = 1 * dpr;
      ctx.stroke();
    }
    ctx.beginPath();
    ctx.arc(start.x, start.y, 2.8 * dpr, 0, Math.PI * 2);
    ctx.fillStyle = stroke;
    ctx.fill();
  }
}

function renderGifPreviewCanvas() {
  if (!gifPreviewState.open) return;
  const canvas = $("#gifPreviewCanvas");
  const stage = $("#gifPreviewStage");
  if (!canvas || !stage) return;
  const cssW = Math.max(1, stage.clientWidth);
  const cssH = Math.max(1, stage.clientHeight);
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  const pxW = Math.max(1, Math.round(cssW * dpr));
  const pxH = Math.max(1, Math.round(cssH * dpr));
  if (canvas.width !== pxW || canvas.height !== pxH) {
    canvas.width = pxW;
    canvas.height = pxH;
  }
  const ctx = canvas.getContext("2d");
  if (!ctx) return;

  // 1. Dark Spine checkerboard background (matching Hình 2 & Hình 3)
  const tile = Math.max(24, Math.round(52 * dpr));
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.fillStyle = "#4d4f55";
  ctx.fillRect(0, 0, pxW, pxH);
  ctx.fillStyle = "#56585e";
  for (let y = 0; y < pxH; y += tile) {
    const rowOdd = Math.floor(y / tile) & 1;
    for (let x = rowOdd ? tile : 0; x < pxW; x += tile * 2) {
      ctx.fillRect(x, y, tile, tile);
    }
  }

  const cropCss = gifPreviewGetCropRectCss(cssW, cssH);
  const boxL = cropCss.left * dpr;
  const boxT = cropCss.top * dpr;
  const boxW = cropCss.width * dpr;
  const boxH = cropCss.height * dpr;
  const boxR = boxL + boxW;
  const boxB = boxT + boxH;

  // 2. Solid background fill inside export box when Transparent is OFF
  const transparentBg = Boolean($("#gifTransparentBg")?.checked);
  if (!transparentBg) {
    ctx.fillStyle = $("#gifBgColor")?.value || "#19e09b";
    ctx.fillRect(boxL, boxT, boxW, boxH);
  }

  const project = v => ({
    x: (cssW * 0.5 + (v.x - gifPreviewState.viewCenterX) * gifPreviewState.zoom) * dpr,
    y: (cssH * 0.5 - (v.y - gifPreviewState.viewCenterY) * gifPreviewState.zoom) * dpr,
  });

  // 3. Draw sampled Spine frame (Images, Bones, Others)
  const frame = gifPreviewState.currentFrame;
  const renderImages = Boolean($("#gifRenderImages")?.checked);
  const renderBones = Boolean($("#gifRenderBones")?.checked);
  const renderOthers = Boolean($("#gifRenderOthers")?.checked);
  const linearFiltering = Boolean($("#gifLinearFiltering")?.checked);

  ctx.imageSmoothingEnabled = linearFiltering;
  if ("imageSmoothingQuality" in ctx) {
    ctx.imageSmoothingQuality = linearFiltering ? "high" : "low";
  }

  if (frame && renderImages && Array.isArray(frame.batches)) {
    for (const batch of frame.batches) {
      const image = previewTextures[batch.page_index] ?? null;
      ctx.save();
      if (batch.blend_mode === 1) ctx.globalCompositeOperation = "lighter";
      else if (batch.blend_mode === 2) ctx.globalCompositeOperation = "multiply";
      else if (batch.blend_mode === 3) ctx.globalCompositeOperation = "screen";
      else ctx.globalCompositeOperation = "source-over";
      for (let i = 0; i + 2 < batch.indices.length; i += 3) {
        const tri = [
          batch.vertices[batch.indices[i]],
          batch.vertices[batch.indices[i + 1]],
          batch.vertices[batch.indices[i + 2]],
        ];
        if (!tri[0] || !tri[1] || !tri[2]) continue;
        drawTriangle(ctx, image, tri, tri.map(project));
      }
      ctx.restore();
    }
  }

  if (frame && renderBones && Array.isArray(frame.bones)) {
    ctx.save();
    drawGifPreviewBones(ctx, frame.bones, project, dpr);
    ctx.restore();
  }

  if (renderOthers) {
    const origin = project({ x: 0, y: 0 });
    ctx.save();
    ctx.strokeStyle = "rgba(98, 216, 229, 0.75)";
    ctx.lineWidth = 1.2 * dpr;
    ctx.beginPath();
    ctx.moveTo(origin.x - 10 * dpr, origin.y);
    ctx.lineTo(origin.x + 10 * dpr, origin.y);
    ctx.moveTo(origin.x, origin.y - 10 * dpr);
    ctx.lineTo(origin.x, origin.y + 10 * dpr);
    ctx.stroke();
    ctx.restore();
  }

  // 4. Subtle outer veil outside the export box
  ctx.save();
  ctx.fillStyle = "rgba(22, 24, 29, 0.26)";
  ctx.beginPath();
  ctx.rect(0, 0, pxW, pxH);
  ctx.rect(boxL, boxT, boxW, boxH);
  ctx.fill("evenodd");
  ctx.restore();

  // 5. Crisp export box frame + 4 L-shaped corner brackets (White when Crop OFF, Orange-red when Crop ON)
  const cropOn = Boolean($("#gifCropEnable")?.checked);
  ctx.save();
  ctx.strokeStyle = "rgba(240, 244, 250, 0.62)";
  ctx.lineWidth = Math.max(1, dpr);
  ctx.strokeRect(Math.round(boxL) + 0.5, Math.round(boxT) + 0.5, Math.round(boxW), Math.round(boxH));

  const arm = Math.min(13 * dpr, Math.max(4 * dpr, Math.min(boxW, boxH) * 0.35));
  const activeHandle = gifPreviewState.drag?.mode || gifPreviewState.hoverHandle;
  const drawCorner = (id, cx, cy, dx, dy) => {
    const hot = cropOn && (activeHandle === id || activeHandle === "move");
    ctx.strokeStyle = cropOn ? (hot ? "#ff7d47" : "#ec5824") : "#ffffff";
    ctx.lineWidth = (hot ? 2.6 : 2.1) * dpr;
    ctx.beginPath();
    ctx.moveTo(cx + dx * arm, cy);
    ctx.lineTo(cx, cy);
    ctx.lineTo(cx, cy + dy * arm);
    ctx.stroke();
  };
  drawCorner("nw", boxL, boxT, 1, 1);
  drawCorner("ne", boxR, boxT, -1, 1);
  drawCorner("sw", boxL, boxB, 1, -1);
  drawCorner("se", boxR, boxB, -1, -1);
  ctx.restore();
}

function syncGifPreviewFrameSliderUi() {
  const slider = $("#gifPreviewFrameSlider");
  const num = $("#gifPreviewFrameNum");
  if (!slider || !num) return;
  const maxIdx = Math.max(0, (gifPreviewState.totalFrames || 1) - 1);
  slider.dataset.min = "0";
  slider.dataset.max = String(maxIdx);
  slider.dataset.step = "1";
  num.min = "0";
  num.max = String(maxIdx);
  num.value = String(Math.max(0, Math.min(maxIdx, gifPreviewState.frameIndex)));
  updateSpineSliderVisual(slider);
}

async function showGifPreviewFrame(frameIdx) {
  if (!gifPreviewState.open) return;
  const maxIdx = Math.max(0, (gifPreviewState.totalFrames || 1) - 1);
  const target = Math.max(0, Math.min(maxIdx, Math.round(frameIdx)));
  gifPreviewState.frameIndex = target;
  syncGifPreviewFrameSliderUi();

  const cached = gifPreviewState.frameCache.get(target);
  if (cached) {
    gifPreviewState.currentFrame = cached;
    renderGifPreviewCanvas();
    return;
  }
  if (gifPreviewState.fetchingFrame) return;
  gifPreviewState.fetchingFrame = true;
  const seq = gifPreviewState.refreshSeq;
  try {
    const data = await invoke("gif_preview_frame", { frameIndex: target });
    if (seq !== gifPreviewState.refreshSeq || !gifPreviewState.open) return;
    if (data) {
      gifPreviewState.frameCache.set(target, data);
      gifPreviewState.currentFrame = data;
      renderGifPreviewCanvas();
    }
  } catch {
    // ignore stale frame fetch
  } finally {
    gifPreviewState.fetchingFrame = false;
  }
}

function stopGifPreviewLoop() {
  if (gifPreviewState.rafId) {
    cancelAnimationFrame(gifPreviewState.rafId);
    gifPreviewState.rafId = 0;
  }
}

function startGifPreviewLoop() {
  stopGifPreviewLoop();
  if (!gifPreviewState.open || !gifPreviewState.playing || gifPreviewState.totalFrames <= 1) return;
  gifPreviewState.lastTick = performance.now();
  gifPreviewState.accumMs = 0;

  const tick = now => {
    if (!gifPreviewState.open || !gifPreviewState.playing) {
      gifPreviewState.rafId = 0;
      return;
    }
    const dt = Math.min(100, Math.max(0, now - gifPreviewState.lastTick));
    gifPreviewState.lastTick = now;
    const frameDelayMs = Math.max(10, (gifPreviewState.currentFrame?.delayCs || Math.round(100 / Math.max(24, gifPreviewState.fps))) * 10);
    gifPreviewState.accumMs += dt;
    if (gifPreviewState.accumMs >= frameDelayMs) {
      gifPreviewState.accumMs %= frameDelayMs;
      const next = (gifPreviewState.frameIndex + 1) % Math.max(1, gifPreviewState.totalFrames);
      showGifPreviewFrame(next);
    }
    gifPreviewState.rafId = requestAnimationFrame(tick);
  };
  gifPreviewState.rafId = requestAnimationFrame(tick);
}

async function refreshGifPreview(refitViewport = false) {
  if (!gifPreviewState.open || !currentInputPath) return;
  const seq = ++gifPreviewState.refreshSeq;
  $("#gifPreviewLoading")?.classList.remove("hidden");
  try {
    const cfg = collectExportSettings();
    const opts = buildGifBackendOptions(cfg, currentInputPath);
    const init = await invoke("gif_preview_init", { options: opts });
    if (seq !== gifPreviewState.refreshSeq || !gifPreviewState.open || !init) return;

    gifPreviewState.autoBounds = {
      minX: Number(init.autoBounds?.minX ?? -64),
      minY: Number(init.autoBounds?.minY ?? -64),
      width: Math.max(1, Number(init.autoBounds?.width ?? 128)),
      height: Math.max(1, Number(init.autoBounds?.height ?? 128)),
    };
    gifPreviewState.hasAutoBounds = true;
    gifPreviewState.totalFrames = Math.max(1, Number(init.totalFrames) || 1);
    gifPreviewState.startFrame = Number(init.startFrame) || 0;
    gifPreviewState.fps = clampFps(init.fps || $("#gifFps")?.value);
    gifPreviewState.duration = Number(init.duration) || 0;
    gifPreviewState.bytesPerPixel = Number(init.bytesPerPixel) || 0.22;
    gifPreviewState.frameCache.clear();
    if (init.frame) {
      gifPreviewState.frameCache.set(0, init.frame);
      gifPreviewState.currentFrame = init.frame;
    }
    gifPreviewState.frameIndex = Math.min(gifPreviewState.frameIndex, gifPreviewState.totalFrames - 1);
    if (refitViewport) gifPreviewState.frameIndex = 0;

    syncGifPreviewFrameSliderUi();
    updateGifPreviewBadge();
    if (refitViewport) {
      fitGifPreviewViewport();
    } else {
      renderGifPreviewCanvas();
    }
    if (gifPreviewState.frameIndex > 0) {
      showGifPreviewFrame(gifPreviewState.frameIndex);
    }
    if (gifPreviewState.playing) {
      startGifPreviewLoop();
    }
  } catch (err) {
    console.warn("GIF preview failed:", err);
  } finally {
    if (seq === gifPreviewState.refreshSeq) {
      $("#gifPreviewLoading")?.classList.add("hidden");
    }
  }
}

function scheduleGifPreviewRefresh(delayMs = 120) {
  if (!gifPreviewState.open) return;
  clearTimeout(gifPreviewState.refreshTimer);
  gifPreviewState.refreshTimer = setTimeout(() => {
    refreshGifPreview(false);
  }, delayMs);
}

function onGifSettingChanged(controlId = "") {
  if (!gifPreviewState.open) return;
  const visualOnly = new Set([
    "gifSizeValue",
    "gifSizeMode",
    "gifCropX",
    "gifCropY",
    "gifCropWidth",
    "gifCropHeight",
    "gifCropEnable",
    "gifRenderImages",
    "gifRenderBones",
    "gifRenderOthers",
    "gifLinearFiltering",
    "gifTransparentBg",
    "gifBgColor",
  ]);
  updateGifPreviewBadge();
  renderGifPreviewCanvas();
  if (!visualOnly.has(controlId)) {
    scheduleGifPreviewRefresh(130);
  }
}

function setGifPreviewOpen(open) {
  const next = Boolean(open) && currentExportDataType() === "gif";
  gifPreviewState.open = next;
  $("#gifPreviewToggleBtn")?.classList.toggle("active", next);
  $("#gifPreviewToggleBtn")?.setAttribute("aria-pressed", String(next));
  $("#exportDialogCard")?.classList.toggle("has-gif-preview", next);
  $("#gifPreviewPane")?.classList.toggle("hidden", !next);

  if (next) {
    gifPreviewState.playing = true;
    requestAnimationFrame(() => {
      refreshGifPreview(true);
    });
  } else {
    clearTimeout(gifPreviewState.refreshTimer);
    stopGifPreviewLoop();
    gifPreviewState.frameCache.clear();
  }
}

// Progress Modal helpers (Hình 4)
function showGifProgressModal(label, current, total, percent) {
  $("#gifProgressLabel").textContent = label || "export";
  $("#gifProgressCount").textContent = `${current}/${total}`;
  const pct = Math.max(0, Math.min(100, Math.round(percent)));
  $("#gifProgressPct").textContent = `${pct}%`;
  const bar = $("#gifProgressBar");
  if (bar) bar.style.width = `${pct}%`;
  const cancelBtn = $("#gifProgressCancelBtn");
  if (cancelBtn) {
    cancelBtn.disabled = false;
    const span = cancelBtn.querySelector("span");
    if (span) span.textContent = "Cancel";
  }
  $("#gifExportProgressModal")?.classList.remove("hidden");
}

function updateGifProgressModal(prog) {
  if (!prog) return;
  if ($("#gifProgressLabel") && prog.label) $("#gifProgressLabel").textContent = prog.label;
  const cur = Number(prog.current) || 0;
  const tot = Math.max(1, Number(prog.total) || 1);
  const pct = Math.max(0, Math.min(100, Math.round(Number(prog.percent) || 0)));
  if ($("#gifProgressCount")) $("#gifProgressCount").textContent = `${cur}/${tot}`;
  if ($("#gifProgressPct")) $("#gifProgressPct").textContent = `${pct}%`;
  if ($("#gifProgressBar")) $("#gifProgressBar").style.width = `${pct}%`;
}

function hideGifProgressModal() {
  clearTimeout(gifExportPollTimer);
  gifExportPollTimer = 0;
  activeGifExportJobId = null;
  $("#gifExportProgressModal")?.classList.add("hidden");
}

// Export GIF listeners
initGifSpineSliders();

$("#gifDefaultsBtn")?.addEventListener("click", () => {
  resetGifSettingsToDefaults();
});

$("#gifPreviewToggleBtn")?.addEventListener("click", () => {
  if (!currentSummary || !currentInputPath) {
    setMessage("Please import Spine data before previewing GIF.", true);
    return;
  }
  setGifPreviewOpen(!gifPreviewState.open);
});

for (const r of document.querySelectorAll('input[name="gifAnimationsMode"]')) {
  r.addEventListener("change", () => {
    if ($("#gifRangeEnable")?.checked) populateGifRangeDefaults(true);
    scheduleGifPreviewRefresh(60);
  });
}
for (const r of document.querySelectorAll('input[name="gifSkinsMode"]')) {
  r.addEventListener("change", () => scheduleGifPreviewRefresh(60));
}

$("#gifAnimSelect")?.addEventListener("change", () => {
  const r = document.querySelector('input[name="gifAnimationsMode"][value="single"]');
  if (r) r.checked = true;
  if ($("#gifRangeEnable")?.checked) populateGifRangeDefaults(true);
  scheduleGifPreviewRefresh(40);
});

$("#gifSkinSelect")?.addEventListener("change", () => {
  const r = document.querySelector('input[name="gifSkinsMode"][value="single"]');
  if (r) r.checked = true;
  scheduleGifPreviewRefresh(40);
});

$("#gifOutputType")?.addEventListener("change", () => {
  const outInput = $("#gifOutputPath");
  const outType = $("#gifOutputType").value;
  if (outInput && outInput.value.trim()) {
    const val = outInput.value.trim();
    if (outType === "single_file" && !/\.gif$/i.test(val)) {
      const stem = (currentSummary?.source || currentInputPath || "export").split(/[\\/]/).pop()?.replace(/\.[^.]+$/, "") || "export";
      outInput.value = `${val.replace(/[\\/]+$/, "")}\\${stem}.gif`;
    } else if (outType !== "single_file" && /\.gif$/i.test(val)) {
      const idx = Math.max(val.lastIndexOf("\\"), val.lastIndexOf("/"));
      if (idx > 0) outInput.value = val.slice(0, idx);
    }
  }
  syncGifDynamicLabels();
});

$("#gifBrowseBtn")?.addEventListener("click", async () => {
  const outType = $("#gifOutputType")?.value || "single_file";
  const current = $("#gifOutputPath")?.value.trim() || "";
  let selected = null;
  if (outType === "single_file" && typeof save === "function") {
    selected = await save({
      filters: [{ name: "GIF Image", extensions: ["gif"] }],
      defaultPath: current || "export.gif",
    });
  } else {
    selected = await open({ directory: true, multiple: false });
  }
  if (selected && $("#gifOutputPath")) {
    $("#gifOutputPath").value = selected;
  }
});

$("#gifRecentBtn")?.addEventListener("click", event => {
  event.stopPropagation();
  showRecentFolderMenu($("#gifRecentMenu"), "spineToolkitRecentGifOutputs", path => {
    if ($("#gifOutputPath")) $("#gifOutputPath").value = path;
  });
});

$("#gifCropEnable")?.addEventListener("change", () => {
  if ($("#gifCropEnable").checked) {
    populateGifCropDefaults(false);
  }
  syncGifDynamicLabels();
  onGifSettingChanged("gifCropEnable");
});

for (const id of ["#gifCropX", "#gifCropY", "#gifCropWidth", "#gifCropHeight"]) {
  $(id)?.addEventListener("input", () => onGifSettingChanged(id.slice(1)));
  $(id)?.addEventListener("change", () => onGifSettingChanged(id.slice(1)));
}

$("#gifRangeEnable")?.addEventListener("change", () => {
  if ($("#gifRangeEnable").checked) {
    populateGifRangeDefaults(false);
  }
  syncGifDynamicLabels();
  scheduleGifPreviewRefresh(60);
});

for (const id of ["#gifRangeStart", "#gifRangeEnd"]) {
  $(id)?.addEventListener("change", () => scheduleGifPreviewRefresh(80));
}

for (const id of ["#gifRenderBones", "#gifRenderImages", "#gifRenderOthers", "#gifLinearFiltering"]) {
  $(id)?.addEventListener("change", () => onGifSettingChanged(id.slice(1)));
}

$("#gifIncludeLastFrame")?.addEventListener("change", () => scheduleGifPreviewRefresh(60));
$("#gifMsaa")?.addEventListener("change", () => onGifSettingChanged("gifMsaa"));

$("#gifSizeMode")?.addEventListener("change", () => {
  syncGifSizeSliderBounds(true);
  onGifSettingChanged("gifSizeMode");
});

$("#gifTransparentBg")?.addEventListener("change", () => {
  syncGifDynamicLabels();
  onGifSettingChanged("gifTransparentBg");
});
$("#gifBgColor")?.addEventListener("input", () => {
  syncGifDynamicLabels();
  onGifSettingChanged("gifBgColor");
});
$("#gifBgColor")?.addEventListener("change", () => {
  syncGifDynamicLabels();
  onGifSettingChanged("gifBgColor");
});

// GIF Preview Viewport Canvas, Crop Resize, Zoom & Frame Bar listeners
(() => {
  const canvas = $("#gifPreviewCanvas");
  const stage = $("#gifPreviewStage");
  const zoomTrack = $("#gifPreviewZoomTrack");
  const frameSlider = $("#gifPreviewFrameSlider");
  const frameInput = $("#gifPreviewFrameNum");
  const frameTrack = frameSlider?.querySelector(".spine-slider-track");

  if (stage && typeof ResizeObserver !== "undefined") {
    new ResizeObserver(() => {
      if (gifPreviewState.open) renderGifPreviewCanvas();
    }).observe(stage);
  }

  // Frame slider scrub & input
  const setPreviewFrameFromRatio = ratio => {
    gifPreviewState.playing = false;
    stopGifPreviewLoop();
    const maxIdx = Math.max(0, (gifPreviewState.totalFrames || 1) - 1);
    const idx = Math.round(Math.max(0, Math.min(1, ratio)) * maxIdx);
    showGifPreviewFrame(idx);
  };
  if (frameTrack) {
    const scrubFrame = ev => {
      const rect = frameTrack.getBoundingClientRect();
      if (rect.width <= 0) return;
      setPreviewFrameFromRatio((ev.clientX - rect.left) / rect.width);
    };
    frameTrack.addEventListener("pointerdown", ev => {
      ev.preventDefault();
      frameTrack.setPointerCapture(ev.pointerId);
      scrubFrame(ev);
    });
    frameTrack.addEventListener("pointermove", ev => {
      if (!frameTrack.hasPointerCapture(ev.pointerId)) return;
      scrubFrame(ev);
    });
  }
  frameInput?.addEventListener("input", () => {
    gifPreviewState.playing = false;
    stopGifPreviewLoop();
    const n = Number(frameInput.value);
    if (frameInput.value.trim() !== "" && Number.isFinite(n)) {
      showGifPreviewFrame(n);
    }
  });
  frameInput?.addEventListener("change", () => {
    const n = Number(frameInput.value);
    showGifPreviewFrame(Number.isFinite(n) ? n : 0);
  });

  $("#gifPreviewPrevBtn")?.addEventListener("click", () => {
    gifPreviewState.playing = false;
    stopGifPreviewLoop();
    const total = Math.max(1, gifPreviewState.totalFrames || 1);
    showGifPreviewFrame((gifPreviewState.frameIndex - 1 + total) % total);
  });
  $("#gifPreviewNextBtn")?.addEventListener("click", () => {
    gifPreviewState.playing = false;
    stopGifPreviewLoop();
    const total = Math.max(1, gifPreviewState.totalFrames || 1);
    showGifPreviewFrame((gifPreviewState.frameIndex + 1) % total);
  });

  // Vertical zoom slider
  if (zoomTrack) {
    const scrubZoom = ev => {
      const rect = zoomTrack.getBoundingClientRect();
      if (rect.height <= 0) return;
      const ratioTopToBottom = Math.max(0, Math.min(1, (ev.clientY - rect.top) / rect.height));
      const t = 1 - ratioTopToBottom;
      const logMin = Math.log(GIF_PREVIEW_MIN_ZOOM);
      const logMax = Math.log(GIF_PREVIEW_MAX_ZOOM);
      setGifPreviewZoom(Math.exp(logMin + t * (logMax - logMin)));
    };
    zoomTrack.addEventListener("pointerdown", ev => {
      ev.preventDefault();
      zoomTrack.setPointerCapture(ev.pointerId);
      scrubZoom(ev);
    });
    zoomTrack.addEventListener("pointermove", ev => {
      if (!zoomTrack.hasPointerCapture(ev.pointerId)) return;
      scrubZoom(ev);
    });
  }
  $("#gifPreviewZoomInBtn")?.addEventListener("click", () => setGifPreviewZoom(gifPreviewState.zoom * 1.25));
  $("#gifPreviewZoomOutBtn")?.addEventListener("click", () => setGifPreviewZoom(gifPreviewState.zoom / 1.25));
  $("#gifPreviewZoomResetBtn")?.addEventListener("click", () => {
    const vp = gifPreviewEffectiveViewport();
    gifPreviewState.viewCenterX = vp.minX + vp.width * 0.5;
    gifPreviewState.viewCenterY = vp.minY + vp.height * 0.5;
    setGifPreviewZoom(1.0);
  });
  $("#gifPreviewZoomFitBtn")?.addEventListener("click", () => fitGifPreviewViewport());

  // Canvas pointer interaction: Crop Resize (Hình 3) + Wheel Zoom + Pan + Double-click Play/Pause
  if (canvas) {
    canvas.addEventListener("contextmenu", ev => ev.preventDefault());
    canvas.addEventListener("wheel", ev => {
      if (!gifPreviewState.open) return;
      ev.preventDefault();
      const rect = canvas.getBoundingClientRect();
      const factor = ev.deltaY < 0 ? 1.14 : 1 / 1.14;
      setGifPreviewZoom(gifPreviewState.zoom * factor, ev.clientX - rect.left, ev.clientY - rect.top);
    }, { passive: false });

    canvas.addEventListener("dblclick", ev => {
      const rect = canvas.getBoundingClientRect();
      const cropRect = gifPreviewGetCropRectCss(rect.width, rect.height);
      const hit = hitTestGifCropHandle(ev.clientX - rect.left, ev.clientY - rect.top, cropRect);
      if (hit && hit !== "move") return;
      gifPreviewState.playing = !gifPreviewState.playing;
      if (gifPreviewState.playing) startGifPreviewLoop();
      else stopGifPreviewLoop();
    });

    canvas.addEventListener("pointerdown", ev => {
      if (!gifPreviewState.open) return;
      const rect = canvas.getBoundingClientRect();
      const cssX = ev.clientX - rect.left;
      const cssY = ev.clientY - rect.top;

      // Right or middle mouse button -> Pan
      if (ev.button === 1 || ev.button === 2) {
        ev.preventDefault();
        canvas.setPointerCapture(ev.pointerId);
        gifPreviewState.drag = {
          mode: "pan",
          startClientX: ev.clientX,
          startClientY: ev.clientY,
          origCenterX: gifPreviewState.viewCenterX,
          origCenterY: gifPreviewState.viewCenterY,
        };
        canvas.style.cursor = "grabbing";
        return;
      }

      if (ev.button !== 0) return;
      const cropRect = gifPreviewGetCropRectCss(rect.width, rect.height);
      const handle = hitTestGifCropHandle(cssX, cssY, cropRect);
      if (handle) {
        ev.preventDefault();
        canvas.setPointerCapture(ev.pointerId);
        const vp = gifPreviewEffectiveViewport();
        gifPreviewState.drag = {
          mode: handle,
          startClientX: ev.clientX,
          startClientY: ev.clientY,
          origX: Math.round(vp.minX),
          origY: Math.round(vp.minY),
          origW: Math.max(1, Math.round(vp.width)),
          origH: Math.max(1, Math.round(vp.height)),
        };
        canvas.style.cursor = cursorForGifHandle(handle);
        renderGifPreviewCanvas();
      } else {
        // Left-drag outside crop handles pans viewport cleanly
        ev.preventDefault();
        canvas.setPointerCapture(ev.pointerId);
        gifPreviewState.drag = {
          mode: "pan",
          startClientX: ev.clientX,
          startClientY: ev.clientY,
          origCenterX: gifPreviewState.viewCenterX,
          origCenterY: gifPreviewState.viewCenterY,
        };
        canvas.style.cursor = "grabbing";
      }
    });

    canvas.addEventListener("pointermove", ev => {
      if (!gifPreviewState.open) return;
      const rect = canvas.getBoundingClientRect();
      const cssX = ev.clientX - rect.left;
      const cssY = ev.clientY - rect.top;

      if (gifPreviewState.drag) {
        const d = gifPreviewState.drag;
        if (d.mode === "pan") {
          gifPreviewState.viewCenterX = d.origCenterX - (ev.clientX - d.startClientX) / gifPreviewState.zoom;
          gifPreviewState.viewCenterY = d.origCenterY + (ev.clientY - d.startClientY) / gifPreviewState.zoom;
          renderGifPreviewCanvas();
          return;
        }
        const dxWorld = (ev.clientX - d.startClientX) / gifPreviewState.zoom;
        const dyWorld = -(ev.clientY - d.startClientY) / gifPreviewState.zoom;
        let nx = d.origX;
        let ny = d.origY;
        let nw = d.origW;
        let nh = d.origH;
        const origRight = d.origX + d.origW;
        const origTop = d.origY + d.origH;

        if (d.mode === "move") {
          nx = Math.round(d.origX + dxWorld);
          ny = Math.round(d.origY + dyWorld);
        } else {
          if (d.mode.includes("w")) {
            nx = Math.min(origRight - 1, Math.round(d.origX + dxWorld));
            nw = Math.max(1, origRight - nx);
          }
          if (d.mode.includes("e")) {
            nw = Math.max(1, Math.round(d.origW + dxWorld));
          }
          if (d.mode.includes("s")) {
            ny = Math.min(origTop - 1, Math.round(d.origY + dyWorld));
            nh = Math.max(1, origTop - ny);
          }
          if (d.mode.includes("n")) {
            nh = Math.max(1, Math.round(d.origH + dyWorld));
          }
        }
        if ($("#gifCropX")) $("#gifCropX").value = String(nx);
        if ($("#gifCropY")) $("#gifCropY").value = String(ny);
        if ($("#gifCropWidth")) $("#gifCropWidth").value = String(nw);
        if ($("#gifCropHeight")) $("#gifCropHeight").value = String(nh);
        updateGifPreviewBadge();
        renderGifPreviewCanvas();
        return;
      }

      const cropRect = gifPreviewGetCropRectCss(rect.width, rect.height);
      const hit = hitTestGifCropHandle(cssX, cssY, cropRect);
      if (hit !== gifPreviewState.hoverHandle) {
        gifPreviewState.hoverHandle = hit;
        canvas.style.cursor = cursorForGifHandle(hit);
        renderGifPreviewCanvas();
      }
    });

    const endDrag = ev => {
      if (!gifPreviewState.drag) return;
      if (canvas.hasPointerCapture(ev.pointerId)) {
        canvas.releasePointerCapture(ev.pointerId);
      }
      gifPreviewState.drag = null;
      const rect = canvas.getBoundingClientRect();
      const cropRect = gifPreviewGetCropRectCss(rect.width, rect.height);
      gifPreviewState.hoverHandle = hitTestGifCropHandle(ev.clientX - rect.left, ev.clientY - rect.top, cropRect);
      canvas.style.cursor = cursorForGifHandle(gifPreviewState.hoverHandle);
      renderGifPreviewCanvas();
    };
    canvas.addEventListener("pointerup", endDrag);
    canvas.addEventListener("pointercancel", endDrag);
    canvas.addEventListener("pointerleave", () => {
      if (!gifPreviewState.drag && gifPreviewState.hoverHandle) {
        gifPreviewState.hoverHandle = null;
        canvas.style.cursor = "default";
        renderGifPreviewCanvas();
      }
    });
  }
})();

// Cancel button on GIF Export Progress modal (Hình 4)
$("#gifProgressCancelBtn")?.addEventListener("click", async () => {
  if (activeGifExportJobId === null) return;
  const btn = $("#gifProgressCancelBtn");
  if (btn) {
    btn.disabled = true;
    const span = btn.querySelector("span");
    if (span) span.textContent = "Cancelling...";
  }
  try {
    await invoke("cancel_gif_export", { jobId: activeGifExportJobId });
  } catch {
    // poll loop will finish cleanup
  }
});

$("#exportConfirmBtn")?.addEventListener("click", async () => {
  try {
    const input = requireInput();
    const cfg = collectExportSettings();

    if (cfg.type === "gif") {
      const g = cfg.gif;
      if (!g.outputPath) {
        setMessage("Please choose an Output file/folder for GIF.", true);
        $("#gifOutputPath")?.focus();
        return;
      }
      if (!g.renderImages && !g.renderBones && !g.renderOthers) {
        setMessage("Enable at least one Render layer (Images, Bones, or Others).", true);
        return;
      }

      // Pause preview playback while exporting
      const wasPlaying = gifPreviewState.playing;
      gifPreviewState.playing = false;
      stopGifPreviewLoop();

      const stem = (g.outputPath.split(/[\\/]/).pop() || currentSummary?.source || "export")
        .replace(/\.gif$/i, "")
        .replace(/\.[^.]+$/, "") || "export";
      showGifProgressModal(stem, 0, Math.max(1, gifPreviewState.totalFrames || 1), 0);

      let started;
      try {
        started = await invoke("start_gif_export", {
          options: buildGifBackendOptions(cfg, input),
        });
      } catch (err) {
        hideGifProgressModal();
        if (wasPlaying && gifPreviewState.open) {
          gifPreviewState.playing = true;
          startGifPreviewLoop();
        }
        setMessage(String(err), true);
        return;
      }

      activeGifExportJobId = started.jobId;
      updateGifProgressModal(started);

      await new Promise(resolve => {
        const poll = async () => {
          if (activeGifExportJobId === null) {
            resolve();
            return;
          }
          try {
            const prog = await invoke("get_gif_export_progress", { jobId: activeGifExportJobId });
            updateGifProgressModal(prog);

            if (prog.status === "done") {
              setTimeout(() => {
                hideGifProgressModal();
                pushRecentFolder("spineToolkitRecentGifOutputs", g.outputPath);
                try {
                  localStorage.setItem("spineToolkitLastExportSettings", JSON.stringify(cfg));
                } catch {}
                closeExportModal();
                const fileCount = prog.files?.length ?? 0;
                const warnNote = prog.warnings?.length ? ` (${prog.warnings.join(" ")})` : "";
                setMessage(`Exported ${fileCount} GIF file${fileCount === 1 ? "" : "s"} (${g.fps} FPS) -> ${prog.files?.[0] || g.outputPath}.${warnNote}`);
                resolve();
              }, 220);
              return;
            }
            if (prog.status === "cancelled") {
              hideGifProgressModal();
              if (wasPlaying && gifPreviewState.open) {
                gifPreviewState.playing = true;
                startGifPreviewLoop();
              }
              setMessage("GIF export cancelled.");
              resolve();
              return;
            }
            if (prog.status === "error") {
              hideGifProgressModal();
              if (wasPlaying && gifPreviewState.open) {
                gifPreviewState.playing = true;
                startGifPreviewLoop();
              }
              setMessage(prog.error || "GIF export encountered an unknown error.", true);
              resolve();
              return;
            }
            gifExportPollTimer = setTimeout(poll, 60);
          } catch (pollErr) {
            hideGifProgressModal();
            if (wasPlaying && gifPreviewState.open) {
              gifPreviewState.playing = true;
              startGifPreviewLoop();
            }
            setMessage(String(pollErr), true);
            resolve();
          }
        };
        gifExportPollTimer = setTimeout(poll, 50);
      });
      return;
    }

    if (!cfg.outputDir) {
      setMessage("Please select an Output folder.", true);
      $("#exportOutputFolder")?.focus();
      return;
    }
    if (cfg.type !== "json" && cfg.type !== "binary") {
      setMessage("Currently only JSON, Binary, and GIF export are supported.", true);
      return;
    }
    setBusy(true);
    setMessage("Exporting...");
    const result = await invoke("export_spine", {
      input,
      atlas: selectedAtlas(),
      outputDir: cfg.outputDir,
      format: cfg.type,
      copyTextures: cfg.packAtlas,
      extension: cfg.extension || null,
      jsonFormat: cfg.jsonFormat,
      spineVersion: cfg.version,
      prettyPrint: cfg.prettyPrint,
      nonessential: cfg.nonessential,
      animationCleanup: cfg.animCleanup,
      warnings: cfg.warnings,
      openAfterExport: cfg.openAfter,
    });
    pushRecentFolder("spineToolkitRecentExportFolders", cfg.outputDir);
    try {
      localStorage.setItem("spineToolkitLastExportSettings", JSON.stringify(cfg));
    } catch {
      // ignore
    }
    closeExportModal();
    const fileCount = result?.files?.length ?? 0;
    const warnNote = result?.warnings?.length ? ` (${result.warnings.join(" ")})` : "";
    setMessage(`Exported ${fileCount} file${fileCount === 1 ? "" : "s"} (${cfg.version}) to ${cfg.outputDir}.${warnNote}`);
  } catch (error) {
    setMessage(String(error), true);
  } finally {
    setBusy(false);
  }
});

$("#exportCancelBtn")?.addEventListener("click", closeExportModal);
$("#exportModalCloseBtn")?.addEventListener("click", closeExportModal);
$("#exportModal")?.addEventListener("click", event => {
  if (event.target === $("#exportModal")) closeExportModal();
});

// ── Animation Selector: Recycled List UI ───────────────────────────────────────
const ANIM_RECYCLED_ROW_HEIGHT = 26;
const ANIM_RECYCLED_OVERSCAN = 3;
let _animRecycledState = null;

function getAnimRecycledState() {
  if (!_animRecycledState) {
    _animRecycledState = {
      allItems: [],
      filteredItems: [],
      pool: [],
      focusedIndex: -1,
      open: false,
      rafPending: false,
      emptyEl: null,
    };
  }
  return _animRecycledState;
}

function createRecycledAnimRow() {
  const row = document.createElement("button");
  row.type = "button";
  row.className = "recycled-list-item";
  row.setAttribute("role", "option");
  const nameEl = document.createElement("span");
  nameEl.className = "recycled-list-name";
  const metaEl = document.createElement("span");
  metaEl.className = "recycled-list-meta";
  row.append(nameEl, metaEl);
  return row;
}

function positionAnimationRecycledMenu() {
  const trigger = $("#workspaceAnimationTrigger");
  const menu = $("#workspaceAnimationMenu");
  if (!trigger || !menu) return;
  const rect = trigger.getBoundingClientRect();
  const width = Math.max(248, Math.round(rect.width));
  menu.style.width = `${width}px`;
  const left = Math.max(8, Math.min(rect.left, window.innerWidth - width - 8));
  menu.style.left = `${left}px`;

  const estimatedHeight = Math.min(242, Math.max(82, getAnimRecycledState().filteredItems.length * ANIM_RECYCLED_ROW_HEIGHT + 44));
  const spaceBelow = window.innerHeight - rect.bottom - 8;
  const spaceAbove = rect.top - 8;
  if (spaceBelow < estimatedHeight && spaceAbove > spaceBelow) {
    menu.style.top = `${Math.max(8, rect.top - menu.offsetHeight - 4)}px`;
  } else {
    menu.style.top = `${Math.min(window.innerHeight - menu.offsetHeight - 8, rect.bottom + 4)}px`;
  }
}

function renderRecycledAnimationRows() {
  const state = getAnimRecycledState();
  const viewport = $("#workspaceAnimViewport");
  const spacer = $("#workspaceAnimSpacer");
  const poolEl = $("#workspaceAnimPool");
  if (!viewport || !spacer || !poolEl) return;

  const total = state.filteredItems.length;
  spacer.style.height = `${Math.max(ANIM_RECYCLED_ROW_HEIGHT, total * ANIM_RECYCLED_ROW_HEIGHT)}px`;

  if (total === 0) {
    for (const node of state.pool) node.style.display = "none";
    if (!state.emptyEl) {
      state.emptyEl = document.createElement("div");
      state.emptyEl.className = "recycled-list-empty";
      state.emptyEl.textContent = "No animations found";
    }
    if (!state.emptyEl.parentNode) spacer.append(state.emptyEl);
    return;
  }
  state.emptyEl?.remove();

  const viewHeight = viewport.clientHeight || 182;
  const scrollTop = viewport.scrollTop;
  const start = Math.max(0, Math.floor(scrollTop / ANIM_RECYCLED_ROW_HEIGHT) - ANIM_RECYCLED_OVERSCAN);
  const visibleCount = Math.ceil(viewHeight / ANIM_RECYCLED_ROW_HEIGHT) + ANIM_RECYCLED_OVERSCAN * 2;
  const end = Math.min(total - 1, start + visibleCount);
  const needed = Math.max(0, end - start + 1);

  while (state.pool.length < needed) {
    const row = createRecycledAnimRow();
    state.pool.push(row);
    poolEl.append(row);
  }

  const currentVal = elements.workspaceAnimation?.value ?? "";
  for (let i = 0; i < state.pool.length; i += 1) {
    const row = state.pool[i];
    const idx = start + i;
    if (idx > end) {
      row.style.display = "none";
      continue;
    }
    const item = state.filteredItems[idx];
    row.style.display = "flex";
    row.style.transform = `translateY(${idx * ANIM_RECYCLED_ROW_HEIGHT}px)`;
    row.dataset.index = String(idx);
    row.dataset.value = item.value;
    const selected = !item.isCreateNew && item.value === currentVal;
    const focused = idx === state.focusedIndex;
    row.classList.toggle("selected", selected);
    row.classList.toggle("focused", focused);
    row.classList.toggle("is-new", Boolean(item.isCreateNew));
    row.setAttribute("aria-selected", String(selected));
    row.title = item.meta ? `${item.label} (${item.meta})` : item.label;
    row.firstElementChild.textContent = item.label;
    row.lastElementChild.textContent = item.meta ?? "";
  }
}

function applyAnimationRecycledFilter(query = "") {
  const state = getAnimRecycledState();
  const q = String(query || "").trim().toLowerCase();
  if (!q) {
    state.filteredItems = [...state.allItems];
  } else {
    state.filteredItems = state.allItems.filter(
      item => item.isCreateNew || item.label.toLowerCase().includes(q),
    );
  }
  const currentVal = elements.workspaceAnimation?.value ?? "";
  const activeIdx = state.filteredItems.findIndex(item => !item.isCreateNew && item.value === currentVal);
  state.focusedIndex = activeIdx >= 0 ? activeIdx : (state.filteredItems.length ? 0 : -1);
  if (state.open) renderRecycledAnimationRows();
}

function syncAnimationTriggerLabel() {
  const trigger = $("#workspaceAnimationTrigger");
  const label = $("#workspaceAnimationLabel");
  if (!trigger || !label) return;
  const val = elements.workspaceAnimation?.value ?? "";
  const state = getAnimRecycledState();
  const found = state.allItems.find(item => !item.isCreateNew && item.value === val);
  if (found) {
    label.textContent = found.meta ? `${found.label} (${found.meta})` : found.label;
    trigger.title = label.textContent;
  } else if (val && val !== "__new__") {
    label.textContent = val;
    trigger.title = val;
  } else {
    label.textContent = currentSummary?.animations?.length ? "Select animation..." : "(No animation)";
    trigger.title = label.textContent;
  }
  trigger.disabled = Boolean(elements.workspaceAnimation?.disabled);
  if (state.open) renderRecycledAnimationRows();
}

function syncAnimationRecycledPicker(summary, selectedValue) {
  const state = getAnimRecycledState();
  const animations = summary?.animations ?? [];
  const items = animations.map(anim => ({
    value: anim.name,
    label: anim.name,
    meta: `${Number(anim.duration ?? 0).toFixed(2)}s`,
    isCreateNew: false,
  }));
  if (summary?.editable) {
    items.push({
      value: "__new__",
      label: "+ New animation...",
      meta: "New",
      isCreateNew: true,
    });
  }
  state.allItems = items;
  if ($("#workspaceAnimationCount")) {
    $("#workspaceAnimationCount").textContent = String(animations.length);
  }
  applyAnimationRecycledFilter($("#workspaceAnimationFilter")?.value ?? "");
  syncAnimationTriggerLabel();
  if (selectedValue !== undefined && elements.workspaceAnimation) {
    elements.workspaceAnimation.value = selectedValue;
    syncAnimationTriggerLabel();
  }
}

function resetAnimationRecycledPicker() {
  const state = getAnimRecycledState();
  state.allItems = [];
  state.filteredItems = [];
  state.focusedIndex = -1;
  closeAnimationRecycledMenu();
  if ($("#workspaceAnimationFilter")) $("#workspaceAnimationFilter").value = "";
  if ($("#workspaceAnimationCount")) $("#workspaceAnimationCount").textContent = "0";
  if ($("#workspaceAnimationLabel")) $("#workspaceAnimationLabel").textContent = "(No animation)";
  if ($("#workspaceAnimationTrigger")) $("#workspaceAnimationTrigger").disabled = true;
}

function closeAnimationRecycledMenu() {
  const state = getAnimRecycledState();
  if (!state.open) return;
  state.open = false;
  $("#workspaceAnimationMenu")?.classList.add("hidden");
  const trigger = $("#workspaceAnimationTrigger");
  trigger?.classList.remove("open");
  trigger?.setAttribute("aria-expanded", "false");
}

function selectAnimationFromRecycledItem(item) {
  if (!item) return;
  closeAnimationRecycledMenu();
  if (item.isCreateNew || item.value === "__new__") {
    openAnimationCreateModal();
    return;
  }
  if (!elements.workspaceAnimation) return;
  const wasPlaying = previewing || previewStarting;
  elements.workspaceAnimation.value = item.value;
  lastSelectedAnimation = item.value;
  syncAnimationTriggerLabel();
  refreshAnimationTimelines(!wasPlaying);
  if (wasPlaying && item.value) {
    startAnimationPreview({ startTime: 0 });
  }
}

function openAnimationRecycledMenu() {
  const trigger = $("#workspaceAnimationTrigger");
  const menu = $("#workspaceAnimationMenu");
  const viewport = $("#workspaceAnimViewport");
  const filter = $("#workspaceAnimationFilter");
  if (!trigger || !menu || trigger.disabled) return;
  const state = getAnimRecycledState();
  if (state.open) {
    closeAnimationRecycledMenu();
    return;
  }
  closeHeaderPopovers();
  state.open = true;
  if (filter) filter.value = "";
  applyAnimationRecycledFilter("");
  menu.classList.remove("hidden");
  trigger.classList.add("open");
  trigger.setAttribute("aria-expanded", "true");
  positionAnimationRecycledMenu();
  if (viewport && state.focusedIndex >= 0) {
    const targetTop = Math.max(0, state.focusedIndex * ANIM_RECYCLED_ROW_HEIGHT - Math.floor((viewport.clientHeight || 182) / 2));
    viewport.scrollTop = targetTop;
  }
  renderRecycledAnimationRows();
  requestAnimationFrame(() => {
    positionAnimationRecycledMenu();
    filter?.focus();
    filter?.select();
  });
}

$("#workspaceAnimationTrigger")?.addEventListener("click", event => {
  event.stopPropagation();
  openAnimationRecycledMenu();
});

$("#workspaceAnimPool")?.addEventListener("click", event => {
  const row = event.target.closest(".recycled-list-item");
  if (!row) return;
  const idx = Number(row.dataset.index);
  const item = getAnimRecycledState().filteredItems[idx];
  selectAnimationFromRecycledItem(item);
});

$("#workspaceAnimViewport")?.addEventListener("scroll", () => {
  const state = getAnimRecycledState();
  if (!state.open || state.rafPending) return;
  state.rafPending = true;
  requestAnimationFrame(() => {
    state.rafPending = false;
    if (state.open) renderRecycledAnimationRows();
  });
}, { passive: true });

$("#workspaceAnimationFilter")?.addEventListener("input", event => {
  applyAnimationRecycledFilter(event.target.value);
  const viewport = $("#workspaceAnimViewport");
  if (viewport) viewport.scrollTop = 0;
  renderRecycledAnimationRows();
});

$("#workspaceAnimationMenu")?.addEventListener("keydown", event => {
  const state = getAnimRecycledState();
  if (!state.open) return;
  if (event.key === "Escape") {
    event.preventDefault();
    event.stopPropagation();
    closeAnimationRecycledMenu();
    $("#workspaceAnimationTrigger")?.focus();
    return;
  }
  if (!state.filteredItems.length) return;
  if (event.key === "ArrowDown") {
    event.preventDefault();
    state.focusedIndex = Math.min(state.filteredItems.length - 1, state.focusedIndex + 1);
    const viewport = $("#workspaceAnimViewport");
    if (viewport) {
      const bottom = (state.focusedIndex + 1) * ANIM_RECYCLED_ROW_HEIGHT;
      if (bottom > viewport.scrollTop + viewport.clientHeight) {
        viewport.scrollTop = bottom - viewport.clientHeight;
      }
    }
    renderRecycledAnimationRows();
  } else if (event.key === "ArrowUp") {
    event.preventDefault();
    state.focusedIndex = Math.max(0, state.focusedIndex - 1);
    const viewport = $("#workspaceAnimViewport");
    if (viewport) {
      const top = state.focusedIndex * ANIM_RECYCLED_ROW_HEIGHT;
      if (top < viewport.scrollTop) viewport.scrollTop = top;
    }
    renderRecycledAnimationRows();
  } else if (event.key === "Enter") {
    event.preventDefault();
    const item = state.filteredItems[state.focusedIndex];
    if (item) selectAnimationFromRecycledItem(item);
  }
});

document.addEventListener("pointerdown", event => {
  const state = getAnimRecycledState();
  if (!state.open) return;
  if (!event.target.closest("#workspaceAnimationPicker")) {
    closeAnimationRecycledMenu();
  }
});

window.addEventListener("resize", () => {
  if (getAnimRecycledState().open) positionAnimationRecycledMenu();
});

// ── Spine Graph Curve Editor (Views > Graph - classic normalized 0..1 curve) ──
(function initGraphTabController() {
  const CUSTOM_PRESETS_KEY = "spineToolkitGraphCustomPresets";
  const DEFAULT_CURVE_KEY = "spineToolkitGraphDefaultCurve";

  const BUILTIN_PRESETS = [
    { id: "linear", name: "Linear", curveType: "linear", c1: 0, c2: 0, c3: 1, c4: 1 },
    { id: "stepped", name: "Stepped", curveType: "stepped", c1: 0, c2: 0, c3: 1, c4: 1 },
    { id: "slow-out", name: "Slow Out", curveType: "bezier", c1: 0, c2: 0, c3: 0.5, c4: 1 },
    { id: "slow-in", name: "Slow In", curveType: "bezier", c1: 0.5, c2: 0, c3: 1, c4: 1 },
    { id: "smooth", name: "Slow In-Out", curveType: "bezier", c1: 0.45, c2: 0, c3: 0.55, c4: 1 },
    { id: "sharp-s", name: "Sharp S", curveType: "bezier", c1: 0.78, c2: 0, c3: 0.22, c4: 1 },
    { id: "fast-ends", name: "Fast Ends", curveType: "bezier", c1: 0.2, c2: 0.8, c3: 0.8, c4: 0.2 },
    { id: "anticipate", name: "Anticipate", curveType: "bezier", c1: 0.4, c2: -0.35, c3: 0.85, c4: 1 },
    { id: "overshoot", name: "Overshoot", curveType: "bezier", c1: 0.2, c2: 0, c3: 0.65, c4: 1.35 },
    { id: "spring", name: "Spring", curveType: "bezier", c1: 0.35, c2: -0.3, c3: 0.65, c4: 1.3 },
  ];

  const graphState = {
    lockEnabled: false,
    lockedKeys: [], // [{ timelineId, animation, path, index }]
    primaryUid: null,
    activeChannel: null, // "rotate" | "translate" | "scale" | "shear" | "all"
    dirty: false,
    clipboardCurve: null,
    storedCurve: null,
    autoFit: true,
    zoomPad: 0.28,
    draftCurve: null,
    dragHandle: 0, // 0 = none, 1 = (c1,c2), 2 = (c3,c4)
    hoverHandle: 0,
    viewBox: null, // { xMin, xMax, yMin, yMax, left, top, plotW, plotH }
    secondaryPolylines: [],
    previewTimer: 0,
    previewInFlight: false,
    pendingPreviewSpec: null,
  };

  function isGraphTabVisible() {
    const content = $("#dockGraphContent");
    const panel = $("#dockedLeftPanel");
    return Boolean(content?.classList.contains("active") && !panel?.classList.contains("collapsed"));
  }

  function timelineChannelKey(timeline) {
    const path = timeline?.path || [];
    if (path[0] === "bones") {
      const prop = path.at(-1) || "";
      if ([
        "rotate",
        "translate",
        "scale",
        "shear",
        "translatex",
        "translatey",
        "scalex",
        "scaley",
        "shearx",
        "sheary",
      ].includes(prop)) {
        return prop;
      }
    }
    return path.at(-1) || "other";
  }

  function channelDisplayLabel(ch) {
    if (ch === "rotate") return "↻ Rotate";
    if (ch === "translate") return "✥ Translate";
    if (ch === "translatex") return "✥ Translate X";
    if (ch === "translatey") return "✥ Translate Y";
    if (ch === "scale") return "▧ Scale";
    if (ch === "scalex") return "▧ Scale X";
    if (ch === "scaley") return "▧ Scale Y";
    if (ch === "shear") return "▱ Shear";
    if (ch === "shearx") return "▱ Shear X";
    if (ch === "sheary") return "▱ Shear Y";
    if (ch === "all") return "Chung";
    return ch;
  }

  function clamp01(v, fallback = 0) {
    const n = Number(v);
    if (!Number.isFinite(n)) return fallback;
    return Math.max(0, Math.min(1, n));
  }

  function clampY(v, fallback = 0) {
    const n = Number(v);
    if (!Number.isFinite(n)) return fallback;
    return Math.max(-10, Math.min(10, n));
  }

  function roundCoord(v) {
    return Math.round(v * 10000) / 10000;
  }

  function parseFrameCurve(timeline, index) {
    const frames = timeline?.frames;
    if (!Array.isArray(frames) || index < 0 || index >= frames.length) {
      return { curveType: "none", c1: 0, c2: 0, c3: 1, c4: 1 };
    }
    if (index + 1 >= frames.length) {
      return { curveType: "last", c1: 0, c2: 0, c3: 1, c4: 1 };
    }
    const f = frames[index];
    if (!f || f.curve === undefined || f.curve === null) {
      return { curveType: "linear", c1: 0, c2: 0, c3: 1, c4: 1 };
    }
    if (f.curve === "stepped") {
      return { curveType: "stepped", c1: 0, c2: 0, c3: 1, c4: 1 };
    }
    if (Array.isArray(f.curve) && f.curve.length >= 4) {
      return {
        curveType: "bezier",
        c1: clamp01(f.curve[0], 0),
        c2: clampY(f.curve[1], 0),
        c3: clamp01(f.curve[2], 1),
        c4: clampY(f.curve[3], 1),
      };
    }
    if (typeof f.curve === "number" && Number.isFinite(f.curve)) {
      return {
        curveType: "bezier",
        c1: clamp01(f.curve, 0),
        c2: clampY(f.c2, 0),
        c3: clamp01(f.c3, 1),
        c4: clampY(f.c4, 1),
      };
    }
    return { curveType: "linear", c1: 0, c2: 0, c3: 1, c4: 1 };
  }

  function curvesClose(a, b) {
    if (!a || !b || a.curveType !== b.curveType) return false;
    if (a.curveType !== "bezier") return true;
    return (
      Math.abs(a.c1 - b.c1) < 1e-3 &&
      Math.abs(a.c2 - b.c2) < 1e-3 &&
      Math.abs(a.c3 - b.c3) < 1e-3 &&
      Math.abs(a.c4 - b.c4) < 1e-3
    );
  }

  function evalCubicBezierPoint(c1, c2, c3, c4, t) {
    const u = 1 - t;
    const tt = t * t;
    const uu = u * u;
    const x = 3 * uu * t * c1 + 3 * u * tt * c3 + tt * t;
    const y = 3 * uu * t * c2 + 3 * u * tt * c4 + tt * t;
    return { x, y };
  }

  function sampleCurveYAtX(curve, targetX) {
    if (!curve || curve.curveType === "linear") return clamp01(targetX, 0);
    if (curve.curveType === "stepped") return targetX >= 1 ? 1 : 0;
    let lo = 0;
    let hi = 1;
    for (let i = 0; i < 14; i += 1) {
      const mid = (lo + hi) * 0.5;
      const pt = evalCubicBezierPoint(curve.c1, curve.c2, curve.c3, curve.c4, mid);
      if (pt.x < targetX) lo = mid;
      else hi = mid;
    }
    return evalCubicBezierPoint(curve.c1, curve.c2, curve.c3, curve.c4, (lo + hi) * 0.5).y;
  }

  function loadCustomPresets() {
    try {
      const raw = localStorage.getItem(CUSTOM_PRESETS_KEY);
      const parsed = raw ? JSON.parse(raw) : [];
      return Array.isArray(parsed)
        ? parsed.filter(p => p && typeof p.name === "string" && typeof p.curveType === "string")
        : [];
    } catch {
      return [];
    }
  }

  function saveCustomPresets(list) {
    try {
      localStorage.setItem(CUSTOM_PRESETS_KEY, JSON.stringify(list.slice(0, 24)));
    } catch {
      // ignore storage limits
    }
  }

  function buildPresetSvgMarkup(preset) {
    const x0 = 4, y0 = 21, w = 28, h = 16;
    const mapX = nx => (x0 + nx * w).toFixed(2);
    const mapY = ny => (y0 - ny * h).toFixed(2);
    let pathD = `M ${mapX(0)} ${mapY(0)} L ${mapX(1)} ${mapY(1)}`;
    if (preset.curveType === "stepped") {
      pathD = `M ${mapX(0)} ${mapY(0)} L ${mapX(1)} ${mapY(0)} L ${mapX(1)} ${mapY(1)}`;
    } else if (preset.curveType === "bezier") {
      const pts = [];
      for (let i = 0; i <= 16; i += 1) {
        const pt = evalCubicBezierPoint(preset.c1, preset.c2, preset.c3, preset.c4, i / 16);
        pts.push(`${i === 0 ? "M" : "L"} ${mapX(pt.x)} ${mapY(pt.y)}`);
      }
      pathD = pts.join(" ");
    }
    return `<svg viewBox="0 0 36 26" aria-hidden="true">
      <rect x="4" y="5" width="28" height="16" fill="none" stroke="rgba(255,255,255,0.14)" stroke-width="0.8" />
      <path d="${pathD}" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" />
    </svg>`;
  }

  function resolveGraphContext() {
    const activeAnim = elements.workspaceAnimation?.value || "";
    const timelines = (currentSummary?.timelines ?? []).filter(t => t.animation === activeAnim);
    let sourceEntries = selectedKeyframes;

    if (graphState.lockEnabled && graphState.lockedKeys.length > 0) {
      const reconciled = [];
      for (const ref of graphState.lockedKeys) {
        if (ref.animation !== activeAnim) continue;
        const tl = timelines.find(t => JSON.stringify(t.path) === JSON.stringify(ref.path));
        if (!tl || ref.index < 0 || ref.index >= tl.keyframe_count) continue;
        const f = tl.frames[ref.index];
        reconciled.push({ timeline: tl, frame: f, index: ref.index, time: Number(f?.time) || 0 });
      }
      if (reconciled.length > 0) {
        sourceEntries = reconciled;
      } else {
        graphState.lockEnabled = false;
        graphState.lockedKeys = [];
      }
    }

    const allEditable = sourceEntries.filter(
      it => it?.timeline && Number.isInteger(it.index) && it.index >= 0 && it.index + 1 < it.timeline.keyframe_count,
    );
    const rawChannels = new Map();
    for (const entry of allEditable) {
      const ch = timelineChannelKey(entry.timeline);
      if (!rawChannels.has(ch)) rawChannels.set(ch, []);
      rawChannels.get(ch).push(entry);
    }

    const focusEntry = allEditable.find(it => keyframeUid(it.timeline, it.index) === graphState.primaryUid)
      ?? allEditable[allEditable.length - 1]
      ?? sourceEntries[sourceEntries.length - 1]
      ?? null;
    const siblingMap = new Map();
    if (focusEntry?.timeline?.path?.[0] === "bones") {
      const boneName = focusEntry.timeline.path[1];
      const { fps } = timelineMetrics(activeAnim);
      const focusFrame = Math.round((Number(focusEntry.time) || 0) * fps);
      for (const tl of timelines) {
        if (tl.path[0] !== "bones" || tl.path[1] !== boneName || tl.keyframe_count < 2) continue;
        const ch = timelineChannelKey(tl);
        if (rawChannels.has(ch) || siblingMap.has(ch)) continue;
        const matchIdx = tl.frames.findIndex((fr, idx) =>
          idx + 1 < tl.keyframe_count && Math.round((Number(fr?.time) || 0) * fps) === focusFrame,
        );
        if (matchIdx >= 0) {
          const fr = tl.frames[matchIdx];
          siblingMap.set(ch, { timeline: tl, frame: fr, index: matchIdx, time: Number(fr?.time) || 0 });
        }
      }
    }

    const orderedKeys = ["rotate", "translate", "scale", "shear"];
    const allChannelKeys = [...new Set([
      ...orderedKeys.filter(k => rawChannels.has(k) || siblingMap.has(k)),
      ...[...rawChannels.keys(), ...siblingMap.keys()],
    ])];

    let effectiveChannel = graphState.activeChannel;
    if (effectiveChannel === "all") {
      if (rawChannels.size <= 1) {
        effectiveChannel = allChannelKeys[0] ?? null;
        graphState.activeChannel = effectiveChannel;
      }
    } else if (!effectiveChannel || !rawChannels.has(effectiveChannel)) {
      if (rawChannels.size === 1) {
        effectiveChannel = [...rawChannels.keys()][0];
      } else if (rawChannels.size > 1) {
        effectiveChannel = orderedKeys.find(k => rawChannels.has(k)) ?? [...rawChannels.keys()][0];
      } else {
        effectiveChannel = null;
      }
      graphState.activeChannel = effectiveChannel;
    }

    const editableEntries = effectiveChannel === "all" || !effectiveChannel
      ? allEditable
      : (rawChannels.get(effectiveChannel) ?? allEditable);

    const editableSet = new Set(editableEntries.map(e => keyframeUid(e.timeline, e.index)));
    const secondaryEntries = [
      ...allEditable.filter(it => !editableSet.has(keyframeUid(it.timeline, it.index))),
      ...[...siblingMap.values()],
    ];

    let primary = editableEntries.find(it => keyframeUid(it.timeline, it.index) === graphState.primaryUid)
      ?? editableEntries[editableEntries.length - 1]
      ?? null;
    if (primary) {
      graphState.primaryUid = keyframeUid(primary.timeline, primary.index);
    }
    return {
      activeAnim,
      timelines,
      sourceEntries,
      allEditable,
      editableEntries,
      secondaryEntries,
      rawChannels,
      siblingMap,
      allChannelKeys,
      effectiveChannel,
      primary,
    };
  }

  function selectGraphChannel(channel, ctx = null, preferredUid = null) {
    const resolved = ctx ?? resolveGraphContext();
    if (channel === "all") {
      graphState.activeChannel = "all";
      if (preferredUid) graphState.primaryUid = preferredUid;
      renderGraphView(false);
      return;
    }
    if (resolved.rawChannels.has(channel)) {
      const list = resolved.rawChannels.get(channel);
      graphState.activeChannel = channel;
      if (preferredUid && list?.some(e => keyframeUid(e.timeline, e.index) === preferredUid)) {
        graphState.primaryUid = preferredUid;
      } else if (list?.length) {
        graphState.primaryUid = keyframeUid(list[list.length - 1].timeline, list[list.length - 1].index);
      }
      renderGraphView(false);
      return;
    }
    const sib = resolved.siblingMap.get(channel);
    if (sib) {
      graphState.activeChannel = channel;
      graphState.primaryUid = keyframeUid(sib.timeline, sib.index);
      if (graphState.lockEnabled) {
        graphState.lockedKeys = [{
          timelineId: sib.timeline.id,
          animation: sib.timeline.animation,
          path: [...sib.timeline.path],
          index: sib.index,
        }];
        renderGraphView(false);
      } else {
        setSelectedKeyframes([sib], { seek: false, syncInspector: true });
      }
    }
  }

  function renderChannelTabs(ctx) {
    const bar = $("#graphChannelTabs");
    if (!bar) return;
    const channels = ctx.allChannelKeys || [];
    if (channels.length <= 1 && !ctx.effectiveChannel) {
      bar.classList.add("hidden");
      bar.replaceChildren();
      return;
    }
    const keys = channels.length > 0 ? [...channels] : [];
    if (ctx.rawChannels.size > 1) keys.push("all");
    bar.classList.toggle("hidden", keys.length <= 1);
    if (keys.length <= 1) {
      bar.replaceChildren();
      return;
    }
    bar.replaceChildren();
    for (const ch of keys) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `graph-channel-pill ch-${ch}`;
      if (ctx.effectiveChannel === ch) btn.classList.add("active");
      const lbl = document.createElement("span");
      lbl.textContent = channelDisplayLabel(ch);
      btn.append(lbl);
      if (ch !== "all") {
        const sample = ctx.rawChannels.get(ch)?.[0] ?? ctx.siblingMap.get(ch);
        const curve = sample ? parseFrameCurve(sample.timeline, sample.index) : null;
        if (curve && (curve.curveType === "bezier" || curve.curveType === "stepped")) {
          const badge = document.createElement("span");
          badge.className = "graph-channel-badge";
          badge.textContent = curve.curveType === "bezier" ? "〜" : "⊓";
          btn.append(badge);
        }
      }
      btn.addEventListener("click", () => selectGraphChannel(ch));
      bar.append(btn);
    }
  }

  function activeCurveForContext(ctx) {
    if (graphState.dragHandle && graphState.draftCurve) {
      return graphState.draftCurve;
    }
    if (!ctx.primary) return null;
    return parseFrameCurve(ctx.primary.timeline, ctx.primary.index);
  }

  function renderPresetButtons(activeCurve, canEdit) {
    const grid = $("#graphPresetsGrid");
    if (!grid) return;
    const customPresets = loadCustomPresets();
    const sig = JSON.stringify([canEdit, customPresets]);
    const all = [
      ...BUILTIN_PRESETS.map(p => ({ ...p, custom: false })),
      ...customPresets.map((p, idx) => ({ ...p, custom: true, customIdx: idx })),
    ];

    if (grid.dataset.presetSig === sig && grid.childElementCount === all.length) {
      const cards = grid.children;
      for (let i = 0; i < all.length; i += 1) {
        const card = cards[i];
        const preset = all[i];
        card.classList.toggle("active", Boolean(activeCurve && curvesClose(activeCurve, preset)));
        card.disabled = !canEdit;
      }
      return;
    }

    grid.dataset.presetSig = sig;
    grid.replaceChildren();
    for (const preset of all) {
      const card = document.createElement("button");
      card.type = "button";
      card.className = "graph-preset-card";
      if (activeCurve && curvesClose(activeCurve, preset)) {
        card.classList.add("active");
      }
      card.disabled = !canEdit;
      card.title = preset.curveType === "bezier"
        ? `${preset.name} (${preset.c1}, ${preset.c2}, ${preset.c3}, ${preset.c4})`
        : preset.name;
      card.innerHTML = buildPresetSvgMarkup(preset);
      const lbl = document.createElement("span");
      lbl.className = "graph-preset-label";
      lbl.textContent = preset.name;
      card.append(lbl);
      card.addEventListener("click", () => {
        applyCurveToActiveTargets(preset);
      });
      if (preset.custom) {
        const del = document.createElement("button");
        del.type = "button";
        del.className = "graph-preset-del";
        del.textContent = "×";
        del.title = `Delete preset ${preset.name}`;
        del.addEventListener("click", event => {
          event.stopPropagation();
          const list = loadCustomPresets();
          list.splice(preset.customIdx, 1);
          saveCustomPresets(list);
          renderGraphView(false);
        });
        card.append(del);
      }
      grid.append(card);
    }
  }

  function drawGraphCanvas(ctx, activeCurve) {
    const canvas = $("#graphCurveCanvas");
    const wrap = $("#graphCanvasWrap");
    if (!canvas || !wrap) return;
    const rect = wrap.getBoundingClientRect();
    const cssW = Math.max(180, Math.round(rect.width || 280));
    const cssH = Math.max(160, Math.round(rect.height || 240));
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    const pxW = Math.round(cssW * dpr);
    const pxH = Math.round(cssH * dpr);
    if (canvas.width !== pxW || canvas.height !== pxH) {
      canvas.width = pxW;
      canvas.height = pxH;
    }

    const g = canvas.getContext("2d");
    if (!g) return;
    g.save();
    g.scale(dpr, dpr);
    g.clearRect(0, 0, cssW, cssH);

    // Determine Y bounds (with overshoot / anticipation support + Auto fit)
    let yLo = 0;
    let yHi = 1;
    const curvesToMeasure = [];
    if (activeCurve && activeCurve.curveType === "bezier") curvesToMeasure.push(activeCurve);
    if (graphState.storedCurve?.curveType === "bezier") curvesToMeasure.push(graphState.storedCurve);
    for (const c of curvesToMeasure) {
      yLo = Math.min(yLo, c.c2, c.c4);
      yHi = Math.max(yHi, c.c2, c.c4);
      for (let i = 0; i <= 24; i += 1) {
        const pt = evalCubicBezierPoint(c.c1, c.c2, c.c3, c.c4, i / 24);
        yLo = Math.min(yLo, pt.y);
        yHi = Math.max(yHi, pt.y);
      }
    }
    const padRatio = graphState.autoFit ? Math.max(0.22, graphState.zoomPad) : Math.max(0.15, graphState.zoomPad);
    const yMin = graphState.autoFit
      ? Math.min(-padRatio, yLo - 0.12)
      : Math.min(-graphState.zoomPad, 0 - graphState.zoomPad);
    const yMax = graphState.autoFit
      ? Math.max(1 + padRatio, yHi + 0.12)
      : Math.max(1 + graphState.zoomPad, 1 + graphState.zoomPad);

    const padL = 36;
    const padR = 14;
    const padT = 14;
    const padB = 22;
    const plotW = Math.max(60, cssW - padL - padR);
    const plotH = Math.max(60, cssH - padT - padB);
    const xMin = -0.04;
    const xMax = 1.04;

    const toScreenX = nx => padL + ((nx - xMin) / (xMax - xMin)) * plotW;
    const toScreenY = ny => padT + ((yMax - ny) / Math.max(0.001, yMax - yMin)) * plotH;

    graphState.viewBox = { xMin, xMax, yMin, yMax, padL, padT, plotW, plotH, cssW, cssH };

    // Grid background
    g.fillStyle = "#161a23";
    g.fillRect(0, 0, cssW, cssH);

    // Normalized 0..1 box subtle fill
    const bx0 = toScreenX(0);
    const bx1 = toScreenX(1);
    const by0 = toScreenY(0);
    const by1 = toScreenY(1);
    g.fillStyle = "rgba(255, 255, 255, 0.025)";
    g.fillRect(bx0, by1, bx1 - bx0, by0 - by1);

    // Grid lines
    g.font = "10px Inter, system-ui, sans-serif";
    g.textBaseline = "middle";
    const yStep = (yMax - yMin) > 3.2 ? 0.5 : 0.25;
    const yStartTick = Math.ceil(yMin / yStep) * yStep;
    for (let yv = yStartTick; yv <= yMax + 1e-6; yv += yStep) {
      const sy = toScreenY(yv);
      const isZeroOrOne = Math.abs(yv) < 1e-4 || Math.abs(yv - 1) < 1e-4;
      g.strokeStyle = isZeroOrOne ? "rgba(255, 255, 255, 0.2)" : "rgba(255, 255, 255, 0.06)";
      g.lineWidth = 1;
      g.beginPath();
      g.moveTo(padL, sy);
      g.lineTo(cssW - padR, sy);
      g.stroke();
      g.fillStyle = isZeroOrOne ? "#b8c4db" : "#6c768e";
      g.textAlign = "right";
      g.fillText(`${Math.round(yv * 100)}%`, padL - 5, sy);
    }

    g.textBaseline = "top";
    g.textAlign = "center";
    for (let xv = 0; xv <= 1.001; xv += 0.25) {
      const sx = toScreenX(xv);
      const isBound = Math.abs(xv) < 1e-4 || Math.abs(xv - 1) < 1e-4;
      g.strokeStyle = isBound ? "rgba(255, 255, 255, 0.2)" : "rgba(255, 255, 255, 0.06)";
      g.lineWidth = 1;
      g.beginPath();
      g.moveTo(sx, padT);
      g.lineTo(sx, cssH - padB);
      g.stroke();
      g.fillStyle = isBound ? "#b8c4db" : "#6c768e";
      g.fillText(`${Math.round(xv * 100)}%`, sx, cssH - padB + 5);
    }

    // Diagonal linear guide
    g.save();
    g.setLineDash([4, 4]);
    g.strokeStyle = "rgba(255, 255, 255, 0.14)";
    g.beginPath();
    g.moveTo(bx0, by0);
    g.lineTo(bx1, by1);
    g.stroke();
    g.restore();

    const strokeCurveShape = (c, color, width, dashed = false) => {
      g.save();
      if (dashed) g.setLineDash([5, 4]);
      g.strokeStyle = color;
      g.lineWidth = width;
      g.lineCap = "round";
      g.lineJoin = "round";
      g.beginPath();
      if (c.curveType === "stepped") {
        g.moveTo(bx0, by0);
        g.lineTo(bx1, by0);
        g.stroke();
        g.setLineDash([3, 3]);
        g.beginPath();
        g.moveTo(bx1, by0);
        g.lineTo(bx1, by1);
        g.stroke();
      } else if (c.curveType === "bezier") {
        const steps = 64;
        for (let i = 0; i <= steps; i += 1) {
          const pt = evalCubicBezierPoint(c.c1, c.c2, c.c3, c.c4, i / steps);
          const sx = toScreenX(pt.x);
          const sy = toScreenY(pt.y);
          if (i === 0) g.moveTo(sx, sy);
          else g.lineTo(sx, sy);
        }
        g.stroke();
      } else {
        g.moveTo(bx0, by0);
        g.lineTo(bx1, by1);
        g.stroke();
      }
      g.restore();
    };

    // Stored ghost curve
    if (graphState.storedCurve) {
      strokeCurveShape(graphState.storedCurve, "rgba(92, 169, 255, 0.65)", 1.7, true);
    }

    // Secondary / sibling channel curves in grey (Spine multi-key & per-channel distinction)
    graphState.secondaryPolylines = [];
    for (const entry of (ctx.secondaryEntries ?? ctx.editableEntries)) {
      if (ctx.primary && keyframeUid(entry.timeline, entry.index) === keyframeUid(ctx.primary.timeline, ctx.primary.index)) {
        continue;
      }
      const secCurve = parseFrameCurve(entry.timeline, entry.index);
      strokeCurveShape(secCurve, "rgba(155, 165, 185, 0.45)", 1.5, false);
      const samples = [];
      for (let i = 0; i <= 16; i += 1) {
        const nx = i / 16;
        const ny = sampleCurveYAtX(secCurve, nx);
        samples.push({ x: toScreenX(nx), y: toScreenY(ny) });
      }
      graphState.secondaryPolylines.push({
        uid: keyframeUid(entry.timeline, entry.index),
        channel: timelineChannelKey(entry.timeline),
        pts: samples,
      });
    }

    // Active orange curve
    if (activeCurve) {
      strokeCurveShape(activeCurve, "#ff9b3d", 2.6, false);

      // Playhead live indicator when timelineCurrentTime lies inside interval
      if (ctx.primary) {
        const t0 = Number(ctx.primary.timeline.frames[ctx.primary.index]?.time) || 0;
        const t1 = Number(ctx.primary.timeline.frames[ctx.primary.index + 1]?.time) || 0;
        if (t1 > t0 && timelineCurrentTime >= t0 - 1e-4 && timelineCurrentTime <= t1 + 1e-4) {
          const u = clamp01((timelineCurrentTime - t0) / (t1 - t0), 0);
          const pyVal = sampleCurveYAtX(activeCurve, u);
          const px = toScreenX(u);
          const py = toScreenY(pyVal);
          g.save();
          g.strokeStyle = "rgba(125, 240, 165, 0.65)";
          g.lineWidth = 1.2;
          g.beginPath();
          g.moveTo(px, padT);
          g.lineTo(px, cssH - padB);
          g.stroke();
          g.fillStyle = "#85f5ac";
          g.beginPath();
          g.arc(px, py, 4, 0, Math.PI * 2);
          g.fill();
          g.restore();
        }
      }

      // Anchor squares at (0,0) and (1,1)
      for (const [ax, ay] of [[bx0, by0], [bx1, by1]]) {
        g.fillStyle = "#ffe6bf";
        g.strokeStyle = "#ff9b3d";
        g.lineWidth = 1.5;
        g.fillRect(ax - 3.5, ay - 3.5, 7, 7);
        g.strokeRect(ax - 3.5, ay - 3.5, 7, 7);
      }

      // Bezier handles
      if (activeCurve.curveType === "bezier") {
        const handles = [
          { idx: 1, ax: bx0, ay: by0, hx: toScreenX(activeCurve.c1), hy: toScreenY(activeCurve.c2) },
          { idx: 2, ax: bx1, ay: by1, hx: toScreenX(activeCurve.c3), hy: toScreenY(activeCurve.c4) },
        ];
        for (const h of handles) {
          const isHot = graphState.dragHandle === h.idx || graphState.hoverHandle === h.idx;
          g.strokeStyle = isHot ? "#9de1ff" : "#5cc4ff";
          g.lineWidth = isHot ? 1.8 : 1.3;
          g.beginPath();
          g.moveTo(h.ax, h.ay);
          g.lineTo(h.hx, h.hy);
          g.stroke();

          if (isHot) {
            g.fillStyle = "rgba(92, 196, 255, 0.25)";
            g.beginPath();
            g.arc(h.hx, h.hy, 9.5, 0, Math.PI * 2);
            g.fill();
          }
          g.fillStyle = isHot ? "#ffffff" : "#5cc4ff";
          g.strokeStyle = "#122130";
          g.lineWidth = 1.5;
          g.beginPath();
          g.arc(h.hx, h.hy, 5, 0, Math.PI * 2);
          g.fill();
          g.stroke();
        }
      }
    }

    g.restore();
  }

  function syncCoordInputs(activeCurve, canEdit) {
    const inputs = [
      [$("#graphC1Input"), activeCurve?.c1 ?? 0],
      [$("#graphC2Input"), activeCurve?.c2 ?? 0],
      [$("#graphC3Input"), activeCurve?.c3 ?? 1],
      [$("#graphC4Input"), activeCurve?.c4 ?? 1],
    ];
    const hasCurve = Boolean(activeCurve && activeCurve.curveType !== "none" && activeCurve.curveType !== "last");
    for (const [el, val] of inputs) {
      if (!el) continue;
      el.disabled = !(canEdit && hasCurve);
      if (document.activeElement !== el) {
        el.value = hasCurve ? String(roundCoord(val)) : "";
      }
    }
  }

  async function commitGraphCurveChange(editableEntries, curveSpec) {
    if (!currentSummary?.editable || !editableEntries.length) return;
    const animation = editableEntries[0].timeline.animation;
    const wasPlaying = previewing;
    const savedTime = timelineCurrentTime;
    const preservedBones = [...selectedBoneNames];
    const preservedPrimaryBone = editorSelection?.type === "bone" ? editorSelection.key : preservedBones.at(-1) ?? null;
    const preservedUids = selectedKeyframes.map(k => keyframeUid(k.timeline, k.index));

    const payloadItems = editableEntries.map(entry => ({
      path: entry.timeline.path,
      frameIndex: entry.index,
      curveType: curveSpec.curveType,
      c1: curveSpec.curveType === "bezier" ? roundCoord(clamp01(curveSpec.c1, 0.25)) : null,
      c2: curveSpec.curveType === "bezier" ? roundCoord(clampY(curveSpec.c2, 0)) : null,
      c3: curveSpec.curveType === "bezier" ? roundCoord(clamp01(curveSpec.c3, 0.75)) : null,
      c4: curveSpec.curveType === "bezier" ? roundCoord(clampY(curveSpec.c4, 1)) : null,
    }));

    try {
      const summary = await invoke("apply_keyframes_curve", {
        input: requireInput(),
        atlas: selectedAtlas(),
        animation,
        items: payloadItems,
      });
      renderSummary(summary);
      if (preservedBones.length) {
        restoreBoneSelection(preservedBones, preservedPrimaryBone);
      }
      // Restore keyframe selection mapped cleanly to new summary timelines
      const updatedTimelines = new Map(
        (summary.timelines ?? []).filter(t => t.animation === animation).map(t => [t.id, t]),
      );
      const nextSel = [];
      for (const uid of preservedUids) {
        const [tlId, idxStr] = uid.split("\u0000");
        const tl = updatedTimelines.get(tlId);
        const idx = Number(idxStr);
        if (tl && Number.isInteger(idx) && idx >= 0 && idx < tl.keyframe_count) {
          nextSel.push({ timeline: tl, frame: tl.frames[idx], index: idx, time: Number(tl.frames[idx]?.time) || 0 });
        }
      }
      if (nextSel.length) {
        setSelectedKeyframes(nextSel, { seek: false, syncInspector: true });
      }
      timelineCurrentTime = savedTime;
      renderWorkspaceTimeline(animation);
      updateTimelineReadout(animation);

      if (wasPlaying) {
        await invoke("start_preview", {
          input: requireInput(),
          atlas: selectedAtlas(),
          animation,
          looping: $("#workspaceLoop")?.checked ?? true,
          startTime: savedTime,
          includeTextures: false,
        });
        previewing = true;
        updateKeyButtonsState();
        previewGeneration += 1;
        elements.previewToggle.textContent = "Pause";
        lastPreviewTick = performance.now();
        animationFrame = requestAnimationFrame(previewTick);
      } else {
        await seekTimeline(savedTime);
      }
      renderGraphView(false);
    } catch (error) {
      setMessage(String(error), true);
    }
  }

  async function applyCurveToActiveTargets(curveSpec) {
    const ctx = resolveGraphContext();
    if (!ctx.editableEntries.length) return;
    await commitGraphCurveChange(ctx.editableEntries, curveSpec);
  }

  function flushLiveCurvePreview() {
    if (graphState.previewInFlight || !graphState.pendingPreviewSpec) return;
    const job = graphState.pendingPreviewSpec;
    graphState.pendingPreviewSpec = null;
    if (!currentSummary?.editable || previewing) return;
    graphState.previewInFlight = true;
    invoke("preview_keyframes_curve", job)
      .then(frame => {
        if (frame?.bones) syncSummaryBones(frame.bones);
        if (frame?.batches) drawFrame(frame.batches);
      })
      .catch(() => {})
      .finally(() => {
        graphState.previewInFlight = false;
        if (graphState.pendingPreviewSpec) {
          flushLiveCurvePreview();
        }
      });
  }

  function scheduleGraphLivePreview(ctx, curveSpec) {
    if (!currentSummary?.editable || !ctx.editableEntries.length || previewing) return;
    const animation = ctx.editableEntries[0].timeline.animation;
    const t0 = Number(ctx.primary?.timeline?.frames?.[ctx.primary.index]?.time) || 0;
    const t1 = Number(ctx.primary?.timeline?.frames?.[ctx.primary.index + 1]?.time) || t0;
    const evalTime = (timelineCurrentTime >= t0 && timelineCurrentTime <= t1)
      ? timelineCurrentTime
      : (t0 + t1) * 0.5;
    graphState.pendingPreviewSpec = {
      input: requireInput(),
      atlas: selectedAtlas(),
      animation,
      time: evalTime,
      items: ctx.editableEntries.map(entry => ({
        path: entry.timeline.path,
        frameIndex: entry.index,
        curveType: curveSpec.curveType,
        c1: roundCoord(clamp01(curveSpec.c1, 0.25)),
        c2: roundCoord(clampY(curveSpec.c2, 0)),
        c3: roundCoord(clamp01(curveSpec.c3, 0.75)),
        c4: roundCoord(clampY(curveSpec.c4, 1)),
      })),
    };
    if (!graphState.previewTimer) {
      graphState.previewTimer = setTimeout(() => {
        graphState.previewTimer = 0;
        flushLiveCurvePreview();
      }, 36);
    }
  }

  function stepGraphKeyframe(dir) {
    const activeAnim = elements.workspaceAnimation?.value || "";
    const timelines = (currentSummary?.timelines ?? []).filter(t => t.animation === activeAnim);
    if (!timelines.length) return;

    const ctx = resolveGraphContext();
    let tl = ctx.primary?.timeline
      || ctx.sourceEntries[0]?.timeline
      || timelines.find(t => t.path[0] === "bones" && selectedBoneNames.has(t.path[1]) && t.keyframe_count >= 2)
      || timelines.find(t => t.keyframe_count >= 2)
      || timelines[0];
    if (!tl || tl.keyframe_count === 0) return;

    const curIdx = ctx.primary?.timeline.id === tl.id
      ? ctx.primary.index
      : (ctx.sourceEntries.find(it => it.timeline.id === tl.id)?.index ?? -1);

    let nextIdx;
    if (curIdx >= 0) {
      nextIdx = Math.max(0, Math.min(tl.keyframe_count - 1, curIdx + dir));
    } else {
      const { fps } = timelineMetrics(activeAnim);
      const curTime = timelineCurrentTime;
      const idxBefore = tl.frames.reduce((acc, fr, i) => ((Number(fr.time) || 0) <= curTime + 0.5 / fps ? i : acc), 0);
      nextIdx = dir < 0 ? Math.max(0, idxBefore) : Math.min(tl.keyframe_count - 1, idxBefore);
    }

    // If stepping backwards onto an index >= len - 1 is avoided only when possible
    if (tl.keyframe_count >= 2 && nextIdx >= tl.keyframe_count - 1 && dir < 0 && curIdx < 0) {
      nextIdx = tl.keyframe_count - 2;
    }

    const fr = tl.frames[nextIdx];
    const t = Number(fr?.time) || 0;
    if (graphState.lockEnabled) {
      graphState.lockedKeys = [{
        timelineId: tl.id,
        animation: tl.animation,
        path: [...tl.path],
        index: nextIdx,
      }];
    }
    if (tl.path[0] === "bones") {
      restoreBoneSelection([tl.path[1]], tl.path[1]);
    }
    graphState.primaryUid = keyframeUid(tl, nextIdx);
    setSelectedKeyframes([{ timeline: tl, frame: fr, index: nextIdx, time: t }], { seek: true, syncInspector: true });
  }

  function renderGraphView(timeOnly = false) {
    if (!isGraphTabVisible()) {
      graphState.dirty = true;
      return;
    }
    const wasDirty = graphState.dirty;
    graphState.dirty = false;

    const ctx = resolveGraphContext();
    const activeCurve = activeCurveForContext(ctx);
    const isAnimate = poseMode === "animate";
    const canEdit = Boolean(currentSummary?.editable && isAnimate && ctx.editableEntries.length > 0);
    const { fps } = timelineMetrics(ctx.activeAnim);

    if (timeOnly && !wasDirty && activeCurve) {
      drawGraphCanvas(ctx, activeCurve);
      return;
    }

    renderChannelTabs(ctx);

    const labelEl = $("#graphSelectionLabel");
    if (labelEl) {
      if (!currentSummary) {
        labelEl.textContent = "No Spine data loaded";
      } else if (!isAnimate) {
        labelEl.textContent = "Setup mode (requires Animate)";
      } else if (ctx.editableEntries.length > 1) {
        const f0 = Math.round((Number(ctx.primary.frame?.time) || 0) * fps);
        const f1 = Math.round((Number(ctx.primary.timeline.frames[ctx.primary.index + 1]?.time) || 0) * fps);
        labelEl.textContent = `${ctx.primary.timeline.label} (F${f0}→F${f1}) · +${ctx.editableEntries.length - 1} keys`;
      } else if (ctx.primary) {
        const f0 = Math.round((Number(ctx.primary.frame?.time) || 0) * fps);
        const f1 = Math.round((Number(ctx.primary.timeline.frames[ctx.primary.index + 1]?.time) || 0) * fps);
        labelEl.textContent = `${ctx.primary.timeline.label} · Frame ${f0} → ${f1}`;
      } else if (ctx.sourceEntries.length > 0) {
        const last = ctx.sourceEntries[ctx.sourceEntries.length - 1];
        const fLast = Math.round((Number(last.time) || 0) * fps);
        labelEl.textContent = `${last.timeline.label} · Frame ${fLast} (Last key)`;
      } else {
        labelEl.textContent = "No keyframe selected";
      }
    }

    const lockBtn = $("#graphLockBtn");
    if (lockBtn) {
      lockBtn.classList.toggle("active", graphState.lockEnabled);
      lockBtn.textContent = graphState.lockEnabled ? "🔒" : "🔓";
      lockBtn.setAttribute("aria-pressed", String(graphState.lockEnabled));
    }

    const overlay = $("#graphOverlayNotice");
    const overlayText = $("#graphOverlayText");
    const switchBtn = $("#graphSwitchAnimateBtn");
    if (overlay && overlayText && switchBtn) {
      if (!currentSummary) {
        overlay.classList.remove("hidden");
        overlayText.textContent = "Import Spine data to use Graph.";
        switchBtn.classList.add("hidden");
      } else if (!isAnimate) {
        overlay.classList.remove("hidden");
        overlayText.textContent = "Switch to Animate mode and select a keyframe on the Timeline to edit its curve.";
        switchBtn.classList.remove("hidden");
      } else if (ctx.editableEntries.length === 0) {
        overlay.classList.remove("hidden");
        overlayText.textContent = ctx.sourceEntries.length > 0
          ? "The last keyframe has no following segment. Press ◀ or select an earlier keyframe to edit its curve."
          : "Select one or more keyframes on the Timeline (or press ◀ / ▶) to view & edit curves.";
        switchBtn.classList.add("hidden");
      } else {
        overlay.classList.add("hidden");
        switchBtn.classList.add("hidden");
      }
    }

    const btnLin = $("#graphTypeLinearBtn");
    const btnStep = $("#graphTypeSteppedBtn");
    const btnBez = $("#graphTypeBezierBtn");
    btnLin?.classList.toggle("active", activeCurve?.curveType === "linear");
    btnStep?.classList.toggle("active", activeCurve?.curveType === "stepped");
    btnBez?.classList.toggle("active", activeCurve?.curveType === "bezier");
    if (btnLin) btnLin.disabled = !canEdit;
    if (btnStep) btnStep.disabled = !canEdit;
    if (btnBez) btnBez.disabled = !canEdit;

    if ($("#graphCopyBtn")) $("#graphCopyBtn").disabled = !activeCurve || ctx.editableEntries.length === 0;
    if ($("#graphPasteBtn")) $("#graphPasteBtn").disabled = !(canEdit && graphState.clipboardCurve);
    if ($("#graphFlipBtn")) $("#graphFlipBtn").disabled = !canEdit;
    if ($("#graphStoreBtn")) $("#graphStoreBtn").disabled = !activeCurve || ctx.editableEntries.length === 0;
    if ($("#graphSwapBtn")) $("#graphSwapBtn").disabled = !(canEdit && graphState.storedCurve);
    if ($("#graphFlattenBtn")) $("#graphFlattenBtn").disabled = !canEdit;
    if ($("#graphSavePresetBtn")) $("#graphSavePresetBtn").disabled = !(activeCurve && activeCurve.curveType === "bezier");

    const hasAnyTl = ctx.timelines.some(t => t.keyframe_count > 0);
    if ($("#graphPrevKeyBtn")) $("#graphPrevKeyBtn").disabled = !(isAnimate && hasAnyTl);
    if ($("#graphNextKeyBtn")) $("#graphNextKeyBtn").disabled = !(isAnimate && hasAnyTl);

    syncCoordInputs(activeCurve, canEdit);
    renderPresetButtons(activeCurve, canEdit);
    drawGraphCanvas(ctx, activeCurve);
  }

  function pointerToGraphNormalized(clientX, clientY) {
    const canvas = $("#graphCurveCanvas");
    const vb = graphState.viewBox;
    if (!canvas || !vb) return { x: 0, y: 0, lx: 0, ly: 0 };
    const rect = canvas.getBoundingClientRect();
    const lx = clientX - rect.left;
    const ly = clientY - rect.top;
    const nx = vb.xMin + ((lx - vb.padL) / vb.plotW) * (vb.xMax - vb.xMin);
    const ny = vb.yMax - ((ly - vb.padT) / vb.plotH) * (vb.yMax - vb.yMin);
    return { x: nx, y: ny, lx, ly };
  }

  function hitTestHandles(lx, ly, activeCurve) {
    const vb = graphState.viewBox;
    if (!vb || !activeCurve) return 0;
    const toScreenX = nx => vb.padL + ((nx - vb.xMin) / (vb.xMax - vb.xMin)) * vb.plotW;
    const toScreenY = ny => vb.padT + ((vb.yMax - ny) / Math.max(0.001, vb.yMax - vb.yMin)) * vb.plotH;
    const p1x = activeCurve.curveType === "bezier" ? toScreenX(activeCurve.c1) : toScreenX(0);
    const p1y = activeCurve.curveType === "bezier" ? toScreenY(activeCurve.c2) : toScreenY(0);
    const p2x = activeCurve.curveType === "bezier" ? toScreenX(activeCurve.c3) : toScreenX(1);
    const p2y = activeCurve.curveType === "bezier" ? toScreenY(activeCurve.c4) : toScreenY(1);
    const d1 = Math.hypot(lx - p1x, ly - p1y);
    const d2 = Math.hypot(lx - p2x, ly - p2y);
    if (d1 <= 14 && d1 <= d2) return 1;
    if (d2 <= 14) return 2;
    return 0;
  }

  const canvasEl = $("#graphCurveCanvas");
  if (canvasEl) {
    canvasEl.addEventListener("pointerdown", event => {
      if (event.button !== 0) return;
      const ctx = resolveGraphContext();
      if (!currentSummary?.editable || poseMode !== "animate" || !ctx.editableEntries.length) return;
      const activeCurve = activeCurveForContext(ctx);
      if (!activeCurve) return;

      const pt = pointerToGraphNormalized(event.clientX, event.clientY);
      const hitH = hitTestHandles(pt.lx, pt.ly, activeCurve);
      if (hitH) {
        const init = activeCurve.curveType === "bezier"
          ? { ...activeCurve }
          : { curveType: "bezier", c1: 0.25, c2: 0, c3: 0.75, c4: 1 };
        graphState.dragHandle = hitH;
        graphState.draftCurve = init;
        canvasEl.setPointerCapture?.(event.pointerId);
        renderGraphView(false);
        return;
      }

      // Check clicking a grey secondary / sibling curve to focus its channel
      for (const sec of graphState.secondaryPolylines) {
        for (let i = 0; i + 1 < sec.pts.length; i += 1) {
          if (distanceToSegment({ x: pt.lx, y: pt.ly }, sec.pts[i], sec.pts[i + 1]) <= 6) {
            if (ctx.effectiveChannel === "all") {
              selectGraphChannel("all", ctx, sec.uid);
            } else {
              selectGraphChannel(sec.channel || "other", ctx, sec.uid);
            }
            return;
          }
        }
      }
    });

    canvasEl.addEventListener("pointermove", event => {
      const pt = pointerToGraphNormalized(event.clientX, event.clientY);
      if (!graphState.dragHandle) {
        const ctx = resolveGraphContext();
        const activeCurve = activeCurveForContext(ctx);
        const h = activeCurve ? hitTestHandles(pt.lx, pt.ly, activeCurve) : 0;
        if (h !== graphState.hoverHandle) {
          graphState.hoverHandle = h;
          canvasEl.style.cursor = h ? "grab" : "crosshair";
          drawGraphCanvas(ctx, activeCurve);
        }
        return;
      }
      const ctx = resolveGraphContext();
      const draft = graphState.draftCurve;
      if (!draft) return;
      canvasEl.style.cursor = "grabbing";

      let nx = clamp01(pt.x, 0);
      let ny = clampY(pt.y, 0);
      if (event.shiftKey) {
        nx = Math.round(nx * 20) / 20;
        ny = Math.abs(ny) < 0.06 ? 0 : Math.abs(ny - 1) < 0.06 ? 1 : Math.round(ny * 20) / 20;
      }
      if (graphState.dragHandle === 1) {
        draft.c1 = roundCoord(nx);
        draft.c2 = roundCoord(ny);
      } else {
        draft.c3 = roundCoord(nx);
        draft.c4 = roundCoord(ny);
      }
      syncCoordInputs(draft, true);
      drawGraphCanvas(ctx, draft);
      scheduleGraphLivePreview(ctx, draft);
    });

    const finishDrag = async event => {
      if (!graphState.dragHandle) return;
      try { canvasEl.releasePointerCapture?.(event.pointerId); } catch {}
      const finalCurve = graphState.draftCurve;
      graphState.dragHandle = 0;
      graphState.draftCurve = null;
      canvasEl.style.cursor = "crosshair";
      clearTimeout(graphState.previewTimer);
      graphState.previewTimer = 0;
      graphState.pendingPreviewSpec = null;
      if (finalCurve) {
        const ctx = resolveGraphContext();
        await commitGraphCurveChange(ctx.editableEntries, finalCurve);
      }
    };

    canvasEl.addEventListener("pointerup", finishDrag);
    canvasEl.addEventListener("pointercancel", finishDrag);

    canvasEl.addEventListener("wheel", event => {
      event.preventDefault();
      graphState.autoFit = false;
      $("#graphAutoFitBtn")?.classList.remove("active");
      $("#graphAutoFitBtn")?.setAttribute("aria-pressed", "false");
      const factor = event.deltaY > 0 ? 1.18 : 0.85;
      graphState.zoomPad = Math.max(0.12, Math.min(3.5, graphState.zoomPad * factor));
      renderGraphView(true);
    }, { passive: false });

    canvasEl.addEventListener("dblclick", event => {
      const ctx = resolveGraphContext();
      const activeCurve = activeCurveForContext(ctx);
      if (!activeCurve || activeCurve.curveType !== "bezier" || !ctx.editableEntries.length) return;
      const pt = pointerToGraphNormalized(event.clientX, event.clientY);
      const hitH = hitTestHandles(pt.lx, pt.ly, activeCurve);
      if (hitH === 1) {
        applyCurveToActiveTargets({ ...activeCurve, c2: 0 });
      } else if (hitH === 2) {
        applyCurveToActiveTargets({ ...activeCurve, c4: 1 });
      }
    });
  }

  // Toolbar buttons
  $("#graphSwitchAnimateBtn")?.addEventListener("click", () => setPoseMode("animate", true));
  $("#graphLockBtn")?.addEventListener("click", () => {
    const ctx = resolveGraphContext();
    if (!graphState.lockEnabled && ctx.editableEntries.length > 0) {
      graphState.lockEnabled = true;
      graphState.lockedKeys = ctx.editableEntries.map(it => ({
        timelineId: it.timeline.id,
        animation: it.timeline.animation,
        path: [...it.timeline.path],
        index: it.index,
      }));
    } else {
      graphState.lockEnabled = false;
      graphState.lockedKeys = [];
    }
    renderGraphView(false);
  });
  $("#graphPrevKeyBtn")?.addEventListener("click", () => stepGraphKeyframe(-1));
  $("#graphNextKeyBtn")?.addEventListener("click", () => stepGraphKeyframe(1));

  $("#graphTypeLinearBtn")?.addEventListener("click", () => {
    applyCurveToActiveTargets({ curveType: "linear", c1: 0, c2: 0, c3: 1, c4: 1 });
  });
  $("#graphTypeSteppedBtn")?.addEventListener("click", () => {
    applyCurveToActiveTargets({ curveType: "stepped", c1: 0, c2: 0, c3: 1, c4: 1 });
  });
  $("#graphTypeBezierBtn")?.addEventListener("click", () => {
    const ctx = resolveGraphContext();
    const cur = activeCurveForContext(ctx);
    const next = cur?.curveType === "bezier"
      ? cur
      : { curveType: "bezier", c1: 0.25, c2: 0, c3: 0.75, c4: 1 };
    applyCurveToActiveTargets(next);
  });

  $("#graphCopyBtn")?.addEventListener("click", () => {
    const ctx = resolveGraphContext();
    const cur = activeCurveForContext(ctx);
    if (!cur || cur.curveType === "none" || cur.curveType === "last") return;
    graphState.clipboardCurve = { ...cur };
    renderGraphView(false);
    setMessage("Copied curve from Graph.");
  });
  $("#graphPasteBtn")?.addEventListener("click", () => {
    if (!graphState.clipboardCurve) return;
    applyCurveToActiveTargets({ ...graphState.clipboardCurve });
  });
  $("#graphFlipBtn")?.addEventListener("click", () => {
    const ctx = resolveGraphContext();
    const cur = activeCurveForContext(ctx);
    if (!cur) return;
    if (cur.curveType === "bezier") {
      applyCurveToActiveTargets({
        curveType: "bezier",
        c1: roundCoord(1 - cur.c3),
        c2: roundCoord(1 - cur.c4),
        c3: roundCoord(1 - cur.c1),
        c4: roundCoord(1 - cur.c2),
      });
    } else if (cur.curveType === "linear") {
      applyCurveToActiveTargets({ curveType: "bezier", c1: 0.5, c2: 0, c3: 1, c4: 1 });
    }
  });
  $("#graphStoreBtn")?.addEventListener("click", () => {
    const ctx = resolveGraphContext();
    const cur = activeCurveForContext(ctx);
    if (!cur || cur.curveType === "none" || cur.curveType === "last") return;
    graphState.storedCurve = { ...cur };
    renderGraphView(false);
    setMessage("Stored reference curve (Ghost) in Graph.");
  });
  $("#graphSwapBtn")?.addEventListener("click", async () => {
    const ctx = resolveGraphContext();
    const cur = activeCurveForContext(ctx);
    if (!cur || !graphState.storedCurve || !ctx.editableEntries.length) return;
    const prevStored = { ...graphState.storedCurve };
    graphState.storedCurve = { ...cur };
    await commitGraphCurveChange(ctx.editableEntries, prevStored);
  });
  $("#graphFlattenBtn")?.addEventListener("click", () => {
    const ctx = resolveGraphContext();
    const cur = activeCurveForContext(ctx);
    if (!cur) return;
    if (cur.curveType === "bezier") {
      applyCurveToActiveTargets({ ...cur, c2: 0, c4: 1 });
    } else {
      applyCurveToActiveTargets({ curveType: "bezier", c1: 0.35, c2: 0, c3: 0.65, c4: 1 });
    }
  });
  $("#graphAutoFitBtn")?.addEventListener("click", () => {
    graphState.autoFit = !graphState.autoFit;
    if (graphState.autoFit) graphState.zoomPad = 0.28;
    $("#graphAutoFitBtn")?.classList.toggle("active", graphState.autoFit);
    $("#graphAutoFitBtn")?.setAttribute("aria-pressed", String(graphState.autoFit));
    renderGraphView(true);
  });

  // Coordinate inputs
  for (const [id, key, isX] of [
    ["#graphC1Input", "c1", true],
    ["#graphC2Input", "c2", false],
    ["#graphC3Input", "c3", true],
    ["#graphC4Input", "c4", false],
  ]) {
    $(id)?.addEventListener("change", () => {
      const ctx = resolveGraphContext();
      const cur = activeCurveForContext(ctx);
      if (!cur || !ctx.editableEntries.length) return;
      const val = Number($(id).value);
      if (!Number.isFinite(val)) return;
      const base = cur.curveType === "bezier"
        ? { ...cur }
        : { curveType: "bezier", c1: 0.25, c2: 0, c3: 0.75, c4: 1 };
      base[key] = roundCoord(isX ? clamp01(val, base[key]) : clampY(val, base[key]));
      applyCurveToActiveTargets(base);
    });
  }

  // Save custom preset
  $("#graphSavePresetBtn")?.addEventListener("click", () => {
    const ctx = resolveGraphContext();
    const cur = activeCurveForContext(ctx);
    if (!cur || cur.curveType !== "bezier") return;
    const modal = $("#boneCreateModal");
    const label = $("#boneCreateLabel");
    const input = $("#boneCreateNameInput");
    if (!modal || !input) return;
    if (label) label.textContent = "Enter Curve Preset name:";
    input.value = `Curve ${loadCustomPresets().length + 1}`;
    namePromptHandler = async name => {
      namePromptHandler = null;
      modal.classList.add("hidden");
      const list = loadCustomPresets();
      list.push({
        id: `custom-${Date.now()}`,
        name,
        curveType: "bezier",
        c1: roundCoord(cur.c1),
        c2: roundCoord(cur.c2),
        c3: roundCoord(cur.c3),
        c4: roundCoord(cur.c4),
      });
      saveCustomPresets(list);
      renderGraphView(false);
      setMessage(`Saved preset "${name}".`);
    };
    modal.classList.remove("hidden");
    requestAnimationFrame(() => {
      input.focus();
      input.select();
    });
  });

  // Default curve for newly created keys
  const defSelect = $("#graphDefaultCurveSelect");
  if (defSelect) {
    try {
      const saved = localStorage.getItem(DEFAULT_CURVE_KEY);
      if (saved && [...defSelect.options].some(o => o.value === saved)) {
        defSelect.value = saved;
      }
    } catch {}
    defSelect.addEventListener("change", () => {
      try {
        localStorage.setItem(DEFAULT_CURVE_KEY, defSelect.value);
      } catch {}
    });
  }

  graphDefaultCurveSpecFn = () => {
    const mode = $("#graphDefaultCurveSelect")?.value || "linear";
    if (mode === "linear") return null;
    if (mode === "stepped") return { curveType: "stepped" };
    if (mode === "smooth") return { curveType: "bezier", c1: 0.45, c2: 0, c3: 0.55, c4: 1 };
    if (mode === "graph") {
      const ctx = resolveGraphContext();
      const cur = activeCurveForContext(ctx);
      if (cur && ["linear", "stepped", "bezier"].includes(cur.curveType)) {
        return cur.curveType === "bezier"
          ? { curveType: "bezier", c1: cur.c1, c2: cur.c2, c3: cur.c3, c4: cur.c4 }
          : { curveType: cur.curveType };
      }
    }
    return null;
  };

  if (typeof ResizeObserver !== "undefined" && $("#graphCanvasWrap")) {
    new ResizeObserver(() => {
      if (isGraphTabVisible()) {
        renderGraphView(true);
      } else {
        graphState.dirty = true;
      }
    }).observe($("#graphCanvasWrap"));
  }

  refreshGraphViewFn = renderGraphView;
  renderGraphView(false);
})();

// ── Settings Modal (Files, General, Graphics) + Hotkeys + Auto-Backup + FPS Meter ──

const TOOLBAR_POS_LABELS = {
  center: "Center",
  left: "Left",
  right: "Right",
};

const MEMORY_UNIT_LABELS = {
  MB: "MB",
  GB: "GB",
};

function clampMemoryLimitMb(rawMb) {
  const num = Number(rawMb);
  if (!Number.isFinite(num)) return 1024;
  return Math.max(MIN_MEMORY_LIMIT_MB, Math.min(MAX_MEMORY_LIMIT_MB, Math.round(num)));
}

function memoryMbToGb(mb) {
  const clamped = clampMemoryLimitMb(mb);
  if (clamped <= MIN_MEMORY_LIMIT_MB) return 0.5;
  return Math.max(0.5, Math.min(2, Number((clamped / 1024).toFixed(2))));
}

function memoryGbToMb(gb) {
  const num = Number(gb);
  if (!Number.isFinite(num) || num <= 0.5) return MIN_MEMORY_LIMIT_MB;
  if (num >= 2) return MAX_MEMORY_LIMIT_MB;
  return clampMemoryLimitMb(Math.round(num * 1024));
}

function effectiveMemoryLimitMb() {
  if (!isDesktopEnv()) return MIN_MEMORY_LIMIT_MB;
  return appSettings.memoryLimitEnabled ? clampMemoryLimitMb(appSettings.memoryLimitMb) : 0;
}

function getMaxTintedTextureCacheEntries() {
  const limitMb = effectiveMemoryLimitMb();
  if (limitMb > 0 && limitMb <= 512) return 16;
  if (limitMb > 0 && limitMb <= 1024) return 48;
  return 96;
}

let lastSyncedMemoryLimitSig = "";

const TOOLBAR_LABEL_MODE_LABELS = {
  show: "Show",
  hide: "Hide",
  auto: "Automatic",
};

const BG_MODE_LABELS = {
  checkers: "Checkers",
  solid: "Solid",
};

const SETTINGS_MSAA_LABELS = {
  1: "None",
  2: "2x",
  4: "4x",
  8: "8x",
};

let activeSettingsTab = "files";
let autoBackupTimerId = 0;
let fpsMeterRafId = 0;
let fpsMeterFrames = 0;
let fpsMeterLastStamp = 0;

function saveAppSettings() {
  try {
    localStorage.setItem(APP_SETTINGS_STORAGE_KEY, JSON.stringify(appSettings));
  } catch {}
}

function applyToolbarLayoutSettings() {
  const bar = $(".viewport-bottom-left");
  if (!bar) return;
  const pos = TOOLBAR_POS_LABELS[appSettings.toolbarPosition] ? appSettings.toolbarPosition : "center";
  appSettings.toolbarPosition = pos;
  bar.classList.remove(
    "toolbar-pos-center",
    "toolbar-pos-left",
    "toolbar-pos-right",
  );
  bar.classList.add(`toolbar-pos-${pos}`);

  const mode = appSettings.toolbarLabels || "show";
  let hideLabels = mode === "hide";
  if (mode === "auto") {
    const vpWidth = $(".viewport-panel")?.clientWidth || window.innerWidth;
    hideLabels = vpWidth < 780;
  }
  bar.classList.toggle("toolbar-hide-labels", hideLabels);
}

function applyViewportBackgroundSettings() {
  const stage = $(".viewport-stage");
  if (!stage) return;
  const mode = appSettings.bgMode === "solid" ? "solid" : "checkers";
  const c1 = appSettings.bgColor1 || "#55565a";
  const c2 = appSettings.bgColor2 || "#5e5f63";
  const c3 = appSettings.bgColor3 || "#45474e";
  const tile = Math.max(10, Math.min(100, Math.round(Number(appSettings.bgCheckerSize) || 50)));
  const fullTile = tile * 2;
  stage.style.setProperty("--vp-bg-1", c1);
  stage.style.setProperty("--vp-bg-2", c2);
  stage.style.setProperty("--vp-bg-solid", c3);
  stage.style.setProperty("--vp-checker-size", `${fullTile}px`);
  stage.style.setProperty("--vp-checker-half", `${tile}px`);
  stage.classList.toggle("bg-solid", mode === "solid");
}

function syncAutoBackupTimer() {
  if (autoBackupTimerId) {
    clearInterval(autoBackupTimerId);
    autoBackupTimerId = 0;
  }
  if (!isDesktopEnv()) {
    appSettings.autoBackupMinutes = 0;
    return;
  }
  const mins = Math.max(0, Math.min(60, Math.round(Number(appSettings.autoBackupMinutes) || 0)));
  if (mins <= 0) return;
  autoBackupTimerId = setInterval(() => {
    if (!currentSummary || !currentInputPath.trim()) return;
    invoke("create_project_backup").catch(err => {
      console.warn("Automatic backup failed:", err);
    });
  }, mins * 60_000);
}

function syncShowFpsMeter() {
  const badge = $("#titleBarFpsBadge");
  if (fpsMeterRafId) {
    cancelAnimationFrame(fpsMeterRafId);
    fpsMeterRafId = 0;
  }
  if (!appSettings.showFps) {
    badge?.classList.add("hidden");
    return;
  }
  badge?.classList.remove("hidden");
  fpsMeterFrames = 0;
  fpsMeterLastStamp = performance.now();
  const tick = now => {
    if (!appSettings.showFps) {
      fpsMeterRafId = 0;
      return;
    }
    fpsMeterFrames += 1;
    const elapsed = now - fpsMeterLastStamp;
    if (elapsed >= 500) {
      const fps = Math.round((fpsMeterFrames * 1000) / elapsed);
      if (badge) badge.textContent = `${fps} FPS`;
      fpsMeterFrames = 0;
      fpsMeterLastStamp = now;
    }
    fpsMeterRafId = requestAnimationFrame(tick);
  };
  fpsMeterRafId = requestAnimationFrame(tick);
}

function syncMemoryLimitEnforcement() {
  const desktop = isDesktopEnv();
  if (!desktop) {
    appSettings.memoryLimitEnabled = true;
    appSettings.memoryLimitMb = MIN_MEMORY_LIMIT_MB;
    appSettings.memoryLimitUnit = "MB";
  } else {
    appSettings.memoryLimitEnabled = Boolean(appSettings.memoryLimitEnabled);
    appSettings.memoryLimitMb = clampMemoryLimitMb(appSettings.memoryLimitMb);
    appSettings.memoryLimitUnit = appSettings.memoryLimitUnit === "GB" ? "GB" : "MB";
  }

  const maxTintedCache = getMaxTintedTextureCacheEntries();
  while (tintedTextureCache.size > maxTintedCache) {
    const oldestKey = tintedTextureCache.keys().next().value;
    if (oldestKey === undefined) break;
    tintedTextureCache.delete(oldestKey);
  }

  const enabled = Boolean(appSettings.memoryLimitEnabled);
  const limitMb = enabled ? appSettings.memoryLimitMb : 0;
  const sig = `${enabled ? 1 : 0}:${limitMb}`;
  if (sig !== lastSyncedMemoryLimitSig) {
    lastSyncedMemoryLimitSig = sig;
    invoke("set_memory_limit", { enabled, limitMb }).catch(() => {});
  }
}

function applyAppSettings() {
  if (!isDesktopEnv()) {
    appSettings.autoBackupMinutes = 0;
  }
  syncMemoryLimitEnforcement();
  document.body.classList.toggle("smooth-scroll-enabled", Boolean(appSettings.smoothScrolling));
  applyToolbarLayoutSettings();
  applyViewportBackgroundSettings();
  syncAutoBackupTimer();
  syncShowFpsMeter();

  const wsCtx = elements.workspaceCanvas?.getContext("2d");
  if (wsCtx && "imageSmoothingQuality" in wsCtx) {
    wsCtx.imageSmoothingEnabled = true;
    wsCtx.imageSmoothingQuality = appSettings.msaa >= 4 ? "high" : appSettings.msaa >= 2 ? "medium" : "low";
  }

  saveAppSettings();
  if (currentSummary) drawFrame(lastBatches);
}

function setActiveSettingsTab(tabName) {
  activeSettingsTab = ["files", "general", "graphics"].includes(tabName) ? tabName : "files";
  closeAllExportSelectDropdowns();
  for (const btn of document.querySelectorAll(".settings-nav-btn[data-settings-tab]")) {
    const isAct = btn.dataset.settingsTab === activeSettingsTab;
    btn.classList.toggle("active", isAct);
    btn.setAttribute("aria-selected", String(isAct));
  }
  $("#settingsPaneFiles")?.classList.toggle("hidden", activeSettingsTab !== "files");
  $("#settingsPaneGeneral")?.classList.toggle("hidden", activeSettingsTab !== "general");
  $("#settingsPaneGraphics")?.classList.toggle("hidden", activeSettingsTab !== "graphics");
}

function syncSettingsModalUi() {
  const desktop = isDesktopEnv();

  // Files tab (disabled on Web)
  $("#settingsFilesWebNotice")?.classList.toggle("hidden", desktop);
  $("#settingsFilesRows")?.classList.toggle("is-disabled", !desktop);
  for (const id of ["#settingsOpenBackupsBtn", "#settingsOpenHotkeysBtn", "#settingsOpenLogBtn"]) {
    const btn = $(id);
    if (btn) {
      btn.disabled = !desktop;
      if (!desktop) btn.title = "This feature is only supported in the Desktop (PC) app.";
    }
  }
  if (desktop) {
    invoke("get_settings_paths")
      .then(info => {
        if (!info) return;
        if ($("#settingsOpenBackupsBtn") && info.backupsDir) $("#settingsOpenBackupsBtn").title = info.backupsDir;
        if ($("#settingsOpenHotkeysBtn") && info.hotkeysFile) $("#settingsOpenHotkeysBtn").title = info.hotkeysFile;
        if ($("#settingsOpenLogBtn") && info.logFile) $("#settingsOpenLogBtn").title = info.logFile;
      })
      .catch(() => {});
  }

  // General tab
  const backupVal = desktop ? Math.max(0, Math.min(60, Math.round(Number(appSettings.autoBackupMinutes) || 0))) : 0;
  if ($("#settingsAutoBackup")) {
    $("#settingsAutoBackup").value = String(backupVal);
    $("#settingsAutoBackup").disabled = !desktop;
  }
  $("#settingsAutoBackupRow")?.classList.toggle("is-disabled", !desktop);
  $("#settingsAutoBackupWebHint")?.classList.toggle("hidden", desktop);
  updateSpineSliderVisual($("#settingsAutoBackupSlider"));

  const memEnabled = desktop ? Boolean(appSettings.memoryLimitEnabled) : true;
  const memMb = desktop ? clampMemoryLimitMb(appSettings.memoryLimitMb) : MIN_MEMORY_LIMIT_MB;
  const memUnit = desktop && appSettings.memoryLimitUnit === "GB" ? "GB" : "MB";
  const memEnableEl = $("#settingsMemoryLimitEnable");
  if (memEnableEl) {
    memEnableEl.checked = memEnabled;
    memEnableEl.disabled = !desktop;
  }
  $("#settingsMemoryLimitRow")?.classList.toggle("is-web-locked", !desktop);
  $("#settingsMemoryLimitWebHint")?.classList.toggle("hidden", desktop);
  $("#settingsMemoryLimitControls")?.classList.toggle("hidden", !memEnabled);

  const memSlider = $("#settingsMemoryLimitSlider");
  const memInput = $("#settingsMemoryLimitValue");
  if (memSlider && memInput) {
    if (memUnit === "GB") {
      memSlider.dataset.min = "0.5";
      memSlider.dataset.max = "2";
      memSlider.dataset.step = "0.05";
      memInput.min = "0.5";
      memInput.max = "2";
      memInput.step = "0.01";
      memInput.value = String(memoryMbToGb(memMb));
    } else {
      memSlider.dataset.min = String(MIN_MEMORY_LIMIT_MB);
      memSlider.dataset.max = String(MAX_MEMORY_LIMIT_MB);
      memSlider.dataset.step = "1";
      memInput.min = String(MIN_MEMORY_LIMIT_MB);
      memInput.max = String(MAX_MEMORY_LIMIT_MB);
      memInput.step = "1";
      memInput.value = String(memMb);
    }
    memInput.disabled = !desktop || !memEnabled;
    updateSpineSliderVisual(memSlider);
  }
  const memUnitBtn = $("#settingsMemoryUnitBtn");
  if (memUnitBtn) {
    memUnitBtn.disabled = !desktop || !memEnabled;
    if (!desktop) {
      memUnitBtn.title = "Locked to 500 MB on Web.";
    } else {
      memUnitBtn.title = "Select RAM display unit (MB / GB)";
    }
  }
  if ($("#settingsMemoryUnitLabel")) {
    $("#settingsMemoryUnitLabel").textContent = MEMORY_UNIT_LABELS[memUnit] || "MB";
  }
  for (const opt of document.querySelectorAll("button[data-memory-unit]")) {
    opt.classList.toggle("selected", opt.dataset.memoryUnit === memUnit);
  }

  if ($("#settingsDeleteConfirm")) $("#settingsDeleteConfirm").checked = Boolean(appSettings.deleteConfirmation);
  if ($("#settingsSmoothScrolling")) $("#settingsSmoothScrolling").checked = Boolean(appSettings.smoothScrolling);

  const pos = TOOLBAR_POS_LABELS[appSettings.toolbarPosition] ? appSettings.toolbarPosition : "center";
  if ($("#settingsToolbarPosLabel")) $("#settingsToolbarPosLabel").textContent = TOOLBAR_POS_LABELS[pos];
  for (const opt of document.querySelectorAll("button[data-toolbar-pos]")) {
    opt.classList.toggle("selected", opt.dataset.toolbarPos === pos);
  }

  const lblMode = TOOLBAR_LABEL_MODE_LABELS[appSettings.toolbarLabels] ? appSettings.toolbarLabels : "show";
  if ($("#settingsToolbarLabelsLabel")) $("#settingsToolbarLabelsLabel").textContent = TOOLBAR_LABEL_MODE_LABELS[lblMode];
  for (const opt of document.querySelectorAll("button[data-toolbar-labels]")) {
    opt.classList.toggle("selected", opt.dataset.toolbarLabels === lblMode);
  }

  // Graphics tab
  const bgMode = appSettings.bgMode === "solid" ? "solid" : "checkers";
  if ($("#settingsBgModeLabel")) $("#settingsBgModeLabel").textContent = BG_MODE_LABELS[bgMode];
  for (const opt of document.querySelectorAll("button[data-bg-mode]")) {
    opt.classList.toggle("selected", opt.dataset.bgMode === bgMode);
  }
  if ($("#settingsBgColor1")) $("#settingsBgColor1").value = appSettings.bgColor1;
  if ($("#settingsBgColor1Preview")) $("#settingsBgColor1Preview").style.backgroundColor = appSettings.bgColor1;
  if ($("#settingsBgColor2")) $("#settingsBgColor2").value = appSettings.bgColor2;
  if ($("#settingsBgColor2Preview")) $("#settingsBgColor2Preview").style.backgroundColor = appSettings.bgColor2;
  if ($("#settingsBgColor3")) $("#settingsBgColor3").value = appSettings.bgColor3;
  if ($("#settingsBgColor3Preview")) $("#settingsBgColor3Preview").style.backgroundColor = appSettings.bgColor3;

  if ($("#settingsBgCheckerSize")) $("#settingsBgCheckerSize").value = String(appSettings.bgCheckerSize);
  updateSpineSliderVisual($("#settingsBgSizeSlider"));

  syncRendererModeOptions();

  if ($("#settingsEditorFps")) $("#settingsEditorFps").value = String(appSettings.editorFrameRate);
  updateSpineSliderVisual($("#settingsEditorFpsSlider"));

  if ($("#settingsMissingImages")) $("#settingsMissingImages").checked = Boolean(appSettings.missingImages);

  const msaa = [1, 2, 4, 8].includes(Number(appSettings.msaa)) ? Number(appSettings.msaa) : 1;
  if ($("#settingsMsaaLabel")) $("#settingsMsaaLabel").textContent = SETTINGS_MSAA_LABELS[msaa] ?? "None";
  for (const opt of document.querySelectorAll("button[data-settings-msaa]")) {
    opt.classList.toggle("selected", Number(opt.dataset.settingsMsaa) === msaa);
  }

  if ($("#settingsShowFps")) $("#settingsShowFps").checked = Boolean(appSettings.showFps);
}

function openSettingsModal() {
  closeHeaderPopovers();
  const modal = $("#settingsModal");
  if (!modal) return;
  syncSettingsModalUi();
  setActiveSettingsTab(activeSettingsTab);
  modal.classList.remove("hidden");
}

function closeSettingsModal() {
  closeAllExportSelectDropdowns();
  $("#settingsModal")?.classList.add("hidden");
}

function toggleSettingsModal() {
  const modal = $("#settingsModal");
  if (!modal) return;
  if (modal.classList.contains("hidden")) {
    openSettingsModal();
  } else {
    closeSettingsModal();
  }
}

async function refreshCustomHotkeys() {
  if (!isDesktopEnv()) return;
  try {
    const entries = await invoke("load_hotkeys");
    if (!Array.isArray(entries)) return;
    customHotkeysMap.clear();
    for (const item of entries) {
      if (item?.action && item?.keys) {
        customHotkeysMap.set(String(item.action).trim(), String(item.keys).trim());
      }
    }
    const settingsShortcutEl = $("#menuSettingsBtn .file-menu-shortcut");
    if (settingsShortcutEl && customHotkeysMap.has("settings")) {
      settingsShortcutEl.textContent = customHotkeysMap.get("settings");
    }
    const importShortcutEl = $("#menuImportDataBtn .file-menu-shortcut");
    if (importShortcutEl && customHotkeysMap.has("import_data")) {
      importShortcutEl.textContent = customHotkeysMap.get("import_data");
    }
    const exportShortcutEl = $("#menuExportBtn .file-menu-shortcut");
    if (exportShortcutEl && customHotkeysMap.has("export")) {
      exportShortcutEl.textContent = customHotkeysMap.get("export");
    }
  } catch {}
}

function bindSettingsSlider(fieldEl, onValue) {
  if (!fieldEl) return;
  const input = fieldEl.querySelector(".spine-slider-num");
  const track = fieldEl.querySelector(".spine-slider-track");
  if (!input || !track) return;

  const readParams = () => {
    const min = Number(fieldEl.dataset.min ?? input.min ?? 0);
    const max = Number(fieldEl.dataset.max ?? input.max ?? 100);
    const step = Number(fieldEl.dataset.step ?? input.step ?? 1) || 1;
    const stepText = String(fieldEl.dataset.step ?? input.step ?? "1");
    const decimals = stepText.includes(".") ? stepText.split(".")[1].length : 0;
    return { min, max, step, decimals };
  };

  const normalizeVal = (rawVal, snapToStep) => {
    const { min, max, step, decimals } = readParams();
    if (!Number.isFinite(rawVal)) return min;
    let val = rawVal;
    if (snapToStep) {
      val = Math.round((val - min) / step) * step + min;
    }
    val = Math.max(min, Math.min(max, val));
    return decimals > 0 ? Number(val.toFixed(decimals)) : Math.round(val);
  };

  const setFromRatio = ratio => {
    if (input.disabled) return;
    const { min, max } = readParams();
    const clampedRatio = Math.max(0, Math.min(1, ratio));
    const raw = min + clampedRatio * (max - min);
    const finalVal = normalizeVal(raw, true);
    input.value = String(finalVal);
    updateSpineSliderVisual(fieldEl);
    onValue(finalVal);
  };

  const scrub = ev => {
    const rect = track.getBoundingClientRect();
    if (rect.width <= 0) return;
    setFromRatio((ev.clientX - rect.left) / rect.width);
  };

  track.addEventListener("pointerdown", ev => {
    if (input.disabled) return;
    ev.preventDefault();
    track.setPointerCapture(ev.pointerId);
    scrub(ev);
  });
  track.addEventListener("pointermove", ev => {
    if (!track.hasPointerCapture(ev.pointerId)) return;
    scrub(ev);
  });
  track.addEventListener("keydown", ev => {
    if (input.disabled) return;
    const { step } = readParams();
    const cur = Number(input.value) || 0;
    if (ev.key === "ArrowRight" || ev.key === "ArrowUp") {
      ev.preventDefault();
      const next = normalizeVal(cur + step, false);
      input.value = String(next);
      updateSpineSliderVisual(fieldEl);
      onValue(next);
    } else if (ev.key === "ArrowLeft" || ev.key === "ArrowDown") {
      ev.preventDefault();
      const next = normalizeVal(cur - step, false);
      input.value = String(next);
      updateSpineSliderVisual(fieldEl);
      onValue(next);
    }
  });

  input.addEventListener("input", () => {
    updateSpineSliderVisual(fieldEl);
    if (input.value.trim() === "") return;
    const n = Number(input.value);
    if (Number.isFinite(n)) onValue(normalizeVal(n, false));
  });
  const clampOnCommit = () => {
    const { min } = readParams();
    const n = input.value.trim() === "" ? min : Number(input.value);
    const clamped = normalizeVal(n, false);
    input.value = String(clamped);
    updateSpineSliderVisual(fieldEl);
    onValue(clamped);
  };
  input.addEventListener("change", clampOnCommit);
  input.addEventListener("blur", clampOnCommit);
}

// Wire Settings modal events
for (const btn of document.querySelectorAll(".settings-nav-btn[data-settings-tab]")) {
  btn.addEventListener("click", () => setActiveSettingsTab(btn.dataset.settingsTab));
}

$("#settingsModalCloseBtn")?.addEventListener("click", closeSettingsModal);
$("#settingsCloseFooterBtn")?.addEventListener("click", closeSettingsModal);
$("#settingsModal")?.addEventListener("click", event => {
  if (event.target === $("#settingsModal")) closeSettingsModal();
});

$("#settingsResetBtn")?.addEventListener("click", () => {
  appSettings = { ...DEFAULT_APP_SETTINGS };
  applyAppSettings();
  syncSettingsModalUi();
  setMessage("Restored Settings to defaults.");
});

// Files tab Open buttons (Desktop only)
async function handleOpenSettingsFile(kind, label) {
  if (!isDesktopEnv()) {
    setMessage("Files is only supported in the Desktop (PC) app. Please download the Desktop build.", true);
    return;
  }
  try {
    const opened = await invoke("open_settings_file", { kind });
    setMessage(`Opened ${label}: ${opened}`);
  } catch (error) {
    setMessage(String(error), true);
  }
}
$("#settingsOpenBackupsBtn")?.addEventListener("click", () => handleOpenSettingsFile("backups", "Backups folder"));
$("#settingsOpenHotkeysBtn")?.addEventListener("click", () => handleOpenSettingsFile("hotkeys", "hotkeys.jsonl"));
$("#settingsOpenLogBtn")?.addEventListener("click", () => handleOpenSettingsFile("log", "This_is.log"));

// General tab bindings
bindSettingsSlider($("#settingsAutoBackupSlider"), val => {
  appSettings.autoBackupMinutes = isDesktopEnv() ? val : 0;
  applyAppSettings();
});
$("#settingsMemoryLimitEnable")?.addEventListener("change", () => {
  if (!isDesktopEnv()) {
    syncSettingsModalUi();
    return;
  }
  appSettings.memoryLimitEnabled = Boolean($("#settingsMemoryLimitEnable").checked);
  if (!appSettings.memoryLimitEnabled) {
    closeExportSelectDropdown("#settingsMemoryUnitMenu", "#settingsMemoryUnitBtn");
  }
  applyAppSettings();
  syncSettingsModalUi();
});
bindSettingsSlider($("#settingsMemoryLimitSlider"), val => {
  if (!isDesktopEnv()) {
    syncSettingsModalUi();
    return;
  }
  appSettings.memoryLimitMb = appSettings.memoryLimitUnit === "GB"
    ? memoryGbToMb(val)
    : clampMemoryLimitMb(val);
  applyAppSettings();
});
$("#settingsMemoryUnitBtn")?.addEventListener("click", ev => {
  ev.stopPropagation();
  if (!isDesktopEnv() || $("#settingsMemoryUnitBtn")?.disabled) return;
  toggleExportSelectDropdown("#settingsMemoryUnitMenu", "#settingsMemoryUnitBtn");
});
for (const opt of document.querySelectorAll("button[data-memory-unit]")) {
  opt.addEventListener("click", () => {
    if (!isDesktopEnv()) return;
    appSettings.memoryLimitUnit = opt.dataset.memoryUnit === "GB" ? "GB" : "MB";
    applyAppSettings();
    syncSettingsModalUi();
    closeExportSelectDropdown("#settingsMemoryUnitMenu", "#settingsMemoryUnitBtn");
  });
}
$("#settingsDeleteConfirm")?.addEventListener("change", () => {
  appSettings.deleteConfirmation = Boolean($("#settingsDeleteConfirm").checked);
  applyAppSettings();
});
$("#settingsSmoothScrolling")?.addEventListener("change", () => {
  appSettings.smoothScrolling = Boolean($("#settingsSmoothScrolling").checked);
  applyAppSettings();
});
$("#settingsToolbarPosBtn")?.addEventListener("click", ev => {
  ev.stopPropagation();
  toggleExportSelectDropdown("#settingsToolbarPosMenu", "#settingsToolbarPosBtn");
});
for (const opt of document.querySelectorAll("button[data-toolbar-pos]")) {
  opt.addEventListener("click", () => {
    appSettings.toolbarPosition = opt.dataset.toolbarPos || "center";
    applyAppSettings();
    syncSettingsModalUi();
    closeExportSelectDropdown("#settingsToolbarPosMenu", "#settingsToolbarPosBtn");
  });
}
$("#settingsToolbarLabelsBtn")?.addEventListener("click", ev => {
  ev.stopPropagation();
  toggleExportSelectDropdown("#settingsToolbarLabelsMenu", "#settingsToolbarLabelsBtn");
});
for (const opt of document.querySelectorAll("button[data-toolbar-labels]")) {
  opt.addEventListener("click", () => {
    appSettings.toolbarLabels = opt.dataset.toolbarLabels || "show";
    applyAppSettings();
    syncSettingsModalUi();
    closeExportSelectDropdown("#settingsToolbarLabelsMenu", "#settingsToolbarLabelsBtn");
  });
}

// Graphics tab bindings
$("#settingsBgModeBtn")?.addEventListener("click", ev => {
  ev.stopPropagation();
  toggleExportSelectDropdown("#settingsBgModeMenu", "#settingsBgModeBtn");
});
for (const opt of document.querySelectorAll("button[data-bg-mode]")) {
  opt.addEventListener("click", () => {
    appSettings.bgMode = opt.dataset.bgMode || "checkers";
    applyAppSettings();
    syncSettingsModalUi();
    closeExportSelectDropdown("#settingsBgModeMenu", "#settingsBgModeBtn");
  });
}
for (const [inputId, previewId, key] of [
  ["#settingsBgColor1", "#settingsBgColor1Preview", "bgColor1"],
  ["#settingsBgColor2", "#settingsBgColor2Preview", "bgColor2"],
  ["#settingsBgColor3", "#settingsBgColor3Preview", "bgColor3"],
]) {
  const onColor = () => {
    const val = $(inputId)?.value;
    if (!val) return;
    appSettings[key] = val;
    if ($(previewId)) $(previewId).style.backgroundColor = val;
    applyAppSettings();
  };
  $(inputId)?.addEventListener("input", onColor);
  $(inputId)?.addEventListener("change", onColor);
}
bindSettingsSlider($("#settingsBgSizeSlider"), val => {
  appSettings.bgCheckerSize = val;
  applyAppSettings();
});
$("#settingsRendererBtn")?.addEventListener("click", ev => {
  ev.stopPropagation();
  syncRendererModeOptions();
  toggleExportSelectDropdown("#settingsRendererMenu", "#settingsRendererBtn");
});
bindSettingsSlider($("#settingsEditorFpsSlider"), val => {
  appSettings.editorFrameRate = val;
  applyAppSettings();
});
$("#settingsMissingImages")?.addEventListener("change", () => {
  appSettings.missingImages = Boolean($("#settingsMissingImages").checked);
  applyAppSettings();
});
$("#settingsMsaaBtn")?.addEventListener("click", ev => {
  ev.stopPropagation();
  toggleExportSelectDropdown("#settingsMsaaMenu", "#settingsMsaaBtn");
});
for (const opt of document.querySelectorAll("button[data-settings-msaa]")) {
  opt.addEventListener("click", () => {
    appSettings.msaa = Number(opt.dataset.settingsMsaa) || 1;
    applyAppSettings();
    syncSettingsModalUi();
    closeExportSelectDropdown("#settingsMsaaMenu", "#settingsMsaaBtn");
  });
}
$("#settingsShowFps")?.addEventListener("change", () => {
  appSettings.showFps = Boolean($("#settingsShowFps").checked);
  applyAppSettings();
});

// Forward uncaught frontend errors into `This_is.log` on Desktop PC
if (isDesktopEnv()) {
  window.addEventListener("error", ev => {
    invoke("append_app_log_entry", {
      level: "ERROR",
      message: `Frontend error: ${ev.message || "unknown"} (${ev.filename || ""}:${ev.lineno || 0})`,
    }).catch(() => {});
  });
  window.addEventListener("unhandledrejection", ev => {
    invoke("append_app_log_entry", {
      level: "ERROR",
      message: `Unhandled promise rejection: ${String(ev.reason)}`,
    }).catch(() => {});
  });
  window.addEventListener("focus", () => {
    refreshCustomHotkeys();
  });
  refreshCustomHotkeys();
}

// Initialize saved Settings immediately on startup
applyAppSettings();
syncSettingsModalUi();

// ── Reworked Spine Tree Toolbar & Popover Controls ─────────────────────────
(function initSpineTreeControls() {
  const rerenderTree = () => {
    syncTreeToolbarUi();
    if (currentSummary) renderWorkspaceTree(currentSummary);
  };

  const searchInput = $("#treeSearchInput");
  if (searchInput) {
    searchInput.addEventListener("input", () => {
      treeState.searchQuery = searchInput.value;
      treeState.searchMatchIndex = treeState.searchQuery.trim() ? 0 : -1;
      rerenderTree();
    });
    searchInput.addEventListener("keydown", event => {
      if (event.key === "Enter") {
        event.preventDefault();
        stepTreeSearchMatch(event.shiftKey ? -1 : 1);
      } else if (event.key === "Escape") {
        event.preventDefault();
        searchInput.value = "";
        treeState.searchQuery = "";
        treeState.searchMatchIndex = -1;
        rerenderTree();
        searchInput.blur();
      }
    });
  }

  $("#treeSearchClearBtn")?.addEventListener("click", () => {
    if (searchInput) searchInput.value = "";
    treeState.searchQuery = "";
    treeState.searchMatchIndex = -1;
    rerenderTree();
    searchInput?.focus();
  });

  $("#treeHistoryBackBtn")?.addEventListener("click", () => navigateTreeSelectionHistory(-1));
  $("#treeHistoryFwdBtn")?.addEventListener("click", () => navigateTreeSelectionHistory(1));

  const toggleQuickFilter = key => {
    treeState.filtersEnabled = true;
    treeState[key] = !treeState[key];
    rerenderTree();
  };
  $("#treeHideBonesBtn")?.addEventListener("click", () => toggleQuickFilter("hideBones"));
  $("#treeHideSlotsBtn")?.addEventListener("click", () => toggleQuickFilter("hideSlots"));
  $("#treeHideAttachmentsBtn")?.addEventListener("click", () => toggleQuickFilter("hideAttachments"));

  const filterBtn = $("#treeFilterMenuBtn");
  const filterPop = $("#treeFilterPopover");
  filterBtn?.addEventListener("click", event => {
    event.stopPropagation();
    const opening = filterPop?.classList.contains("hidden");
    closeHeaderPopovers();
    if (opening && filterPop) {
      filterPop.classList.remove("hidden");
      filterBtn.setAttribute("aria-expanded", "true");
    }
  });
  // Right-click on Filter button toggles all active filters on/off (Spine Tree convention)
  filterBtn?.addEventListener("contextmenu", event => {
    event.preventDefault();
    event.stopPropagation();
    if (!hasAnyTreeFilterActive()) return;
    treeState.filtersEnabled = !treeState.filtersEnabled;
    rerenderTree();
    setMessage(treeState.filtersEnabled ? "Tree filters enabled." : "Tree filters paused.");
  });
  filterPop?.addEventListener("click", event => event.stopPropagation());

  for (const chk of document.querySelectorAll("input[data-tree-filter]")) {
    chk.addEventListener("change", () => {
      const k = chk.dataset.treeFilter;
      treeState.filtersEnabled = true;
      treeState[k] = Boolean(chk.checked);
      rerenderTree();
    });
  }

  $("#treeFilterResetBtn")?.addEventListener("click", () => {
    treeState.hideBones = false;
    treeState.hideSlots = false;
    treeState.hideAttachments = false;
    treeState.hideDrawOrder = false;
    treeState.hideConstraints = false;
    treeState.hideEvents = false;
    treeState.hideSkins = false;
    treeState.hideAnimations = false;
    treeState.hideImages = false;
    treeState.filtersEnabled = true;
    rerenderTree();
    setMessage("Tree filters cleared.");
  });

  const autoScrollBtn = $("#treeAutoScrollBtn");
  autoScrollBtn?.addEventListener("click", () => {
    treeState.autoScroll = !treeState.autoScroll;
    syncTreeToolbarUi();
    if (treeState.autoScroll) revealSelectedInTree(true);
    setMessage(treeState.autoScroll ? "Tree Auto Scroll ON." : "Tree Auto Scroll OFF.");
  });
  // Right-click Auto Scroll reveals current selection immediately even when Auto Scroll is OFF
  autoScrollBtn?.addEventListener("contextmenu", event => {
    event.preventDefault();
    event.stopPropagation();
    revealSelectedInTree(true);
  });

  $("#treeSearchFilterBtn")?.addEventListener("click", () => {
    treeState.textSearchFilters = !treeState.textSearchFilters;
    rerenderTree();
  });

  $("#treeCollapseBtn")?.addEventListener("click", () => expandOrCollapseTree(false, false));
  $("#treeCollapseBtn")?.addEventListener("dblclick", () => expandOrCollapseTree(false, true));
  $("#treeExpandBtn")?.addEventListener("click", () => expandOrCollapseTree(true, false));
  $("#treeExpandBtn")?.addEventListener("dblclick", () => expandOrCollapseTree(true, true));

  const showAllHiddenItems = () => {
    treeState.hiddenSkeleton = false;
    treeState.hiddenBones.clear();
    treeState.hiddenSlots.clear();
    rerenderTree();
    if (currentSummary) drawFrame(lastBatches);
    setMessage("All hidden bones and slots are now visible.");
  };
  $("#treeHeaderVisBtn")?.addEventListener("click", showAllHiddenItems);

  const optsPop = $("#treeOptionsPopover");
  const openOptsPopover = event => {
    event.stopPropagation();
    const opening = optsPop?.classList.contains("hidden");
    closeHeaderPopovers();
    if (opening && optsPop) {
      optsPop.classList.remove("hidden");
      $("#treeOptionsMenuBtn")?.setAttribute("aria-expanded", "true");
    }
  };
  $("#treeOptionsMenuBtn")?.addEventListener("click", openOptsPopover);
  $("#treeViewSettingsBtn")?.addEventListener("click", openOptsPopover);
  optsPop?.addEventListener("click", event => event.stopPropagation());

  $("#treeOptSearchFilters")?.addEventListener("change", () => {
    treeState.textSearchFilters = Boolean($("#treeOptSearchFilters").checked);
    rerenderTree();
  });
  $("#treeOptAutoScroll")?.addEventListener("change", () => {
    treeState.autoScroll = Boolean($("#treeOptAutoScroll").checked);
    syncTreeToolbarUi();
  });
  $("#treeOptShowAllVis")?.addEventListener("click", () => {
    closeHeaderPopovers();
    showAllHiddenItems();
  });
  $("#treeOptExpandAll")?.addEventListener("click", () => {
    closeHeaderPopovers();
    expandOrCollapseTree(true, true);
  });
  $("#treeOptCollapseAll")?.addEventListener("click", () => {
    closeHeaderPopovers();
    expandOrCollapseTree(false, true);
  });

  syncTreeToolbarUi();
})();
