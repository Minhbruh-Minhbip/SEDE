use crate::atlas_io::AtlasVersion;
use crate::codec_v43::{self, SpineVersion};
use crate::editor;
use crate::exporter::{self, ExportFormat};
use crate::loader::SpineAsset;
use crate::model::{AnimInfo, BoneInfo, RenderBatch, SlotInfo};
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

static APP_LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static MEMORY_LIMIT_MB: AtomicU64 = AtomicU64::new(0);

pub const MIN_MEMORY_LIMIT_MB: u32 = 500;
pub const MAX_MEMORY_LIMIT_MB: u32 = 2048;

pub const APP_LOG_FILENAME: &str = "This_is.log";
pub const HOTKEYS_FILENAME: &str = "hotkeys.jsonl";
pub const BACKUPS_DIRNAME: &str = "backups";

pub const DEFAULT_HOTKEYS_JSONL: &str = "\
{\"action\":\"settings\",\"keys\":\"F12\",\"description\":\"Open Settings dialog\"}\n\
{\"action\":\"import_data\",\"keys\":\"Ctrl+I\",\"description\":\"Import Spine data folder\"}\n\
{\"action\":\"export\",\"keys\":\"Ctrl+E\",\"description\":\"Open Export dialog\"}\n\
{\"action\":\"undo\",\"keys\":\"Ctrl+Z\",\"description\":\"Undo last edit\"}\n\
{\"action\":\"redo\",\"keys\":\"Ctrl+Y\",\"description\":\"Redo last edit\"}\n\
{\"action\":\"play_toggle\",\"keys\":\"Space\",\"description\":\"Play / Pause timeline animation\"}\n\
{\"action\":\"keyframe\",\"keys\":\"K\",\"description\":\"Create keyframe at current frame\"}\n\
{\"action\":\"delete\",\"keys\":\"Delete\",\"description\":\"Delete selected bone, attachment, constraint, or keyframe\"}\n\
{\"action\":\"select_tool\",\"keys\":\"Escape\",\"description\":\"Return to Select tool / close active dialog\"}\n";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPathsInfo {
    pub backups_dir: String,
    pub hotkeys_file: String,
    pub log_file: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyEntry {
    pub action: String,
    pub keys: String,
    #[serde(default)]
    pub description: String,
}

pub fn app_exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn app_log_path() -> PathBuf {
    app_exe_dir().join(APP_LOG_FILENAME)
}

pub fn app_hotkeys_path() -> PathBuf {
    app_exe_dir().join(HOTKEYS_FILENAME)
}

pub fn app_backups_dir() -> PathBuf {
    app_exe_dir().join(BACKUPS_DIRNAME)
}

fn unix_timestamp_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Overwrite `This_is.log` next to `spine_toolkit_gui.exe` on every application launch.
pub fn init_app_log() {
    let lock = APP_LOG_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock.lock();
    let path = app_log_path();
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "unknown".to_owned());
    let header = format!(
        "=== Spine Alternative Editor Log ===\n\
         Timestamp (Unix): {}\n\
         PID: {}\n\
         Executable: {}\n\
         OS: {} ({})\n\
         ====================================\n",
        unix_timestamp_secs(),
        std::process::id(),
        exe,
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let _ = fs::write(&path, header);
}

/// Append a log line into `This_is.log` next to `spine_toolkit_gui.exe`.
pub fn append_app_log(level: &str, message: &str) {
    let lock = APP_LOG_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock.lock();
    let path = app_log_path();
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let clean_level = level.trim().to_ascii_uppercase();
        let lvl = if clean_level.is_empty() {
            "INFO"
        } else {
            clean_level.as_str()
        };
        let clean_msg = message.replace('\r', " ").replace('\n', " ");
        let _ = writeln!(f, "[{}][{}] {}", unix_timestamp_secs(), lvl, clean_msg);
    }
}

pub fn ensure_hotkeys_file_at(path: &Path) -> Result<PathBuf, String> {
    if !path.is_file() {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
        }
        fs::write(path, DEFAULT_HOTKEYS_JSONL)
            .map_err(|e| format!("Không thể tạo file hotkeys `{}`: {e}", path.display()))?;
    }
    Ok(path.to_path_buf())
}

pub fn parse_hotkeys_jsonl(text: &str) -> Vec<HotkeyEntry> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            continue;
        }
        if let Ok(entry) = serde_json::from_str::<HotkeyEntry>(trimmed) {
            if !entry.action.trim().is_empty() && !entry.keys.trim().is_empty() {
                out.push(entry);
            }
        }
    }
    out
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryLimitStatus {
    pub enabled: bool,
    pub limit_mb: u32,
    pub max_undo_entries: usize,
}

/// Returns `Some(limit_mb)` when Memory Limit is active (`500..=2048`), or `None` when unlimited.
pub fn active_memory_limit_mb() -> Option<u32> {
    let raw = MEMORY_LIMIT_MB.load(Ordering::Relaxed);
    if raw == 0 {
        None
    } else {
        Some((raw as u32).clamp(MIN_MEMORY_LIMIT_MB, MAX_MEMORY_LIMIT_MB))
    }
}

fn max_undo_entries_for_limit(limit_mb: Option<u32>) -> usize {
    match limit_mb {
        None => 50,
        Some(mb) if mb <= 512 => 10,
        Some(mb) if mb <= 1024 => 24,
        Some(mb) if mb <= 1536 => 36,
        Some(_) => 50,
    }
}

pub fn set_memory_limit(
    enabled: bool,
    limit_mb: u32,
    state: &Mutex<GuiSession>,
) -> Result<MemoryLimitStatus, String> {
    let effective = if enabled {
        let clamped = limit_mb.clamp(MIN_MEMORY_LIMIT_MB, MAX_MEMORY_LIMIT_MB);
        MEMORY_LIMIT_MB.store(u64::from(clamped), Ordering::Relaxed);
        Some(clamped)
    } else {
        MEMORY_LIMIT_MB.store(0, Ordering::Relaxed);
        None
    };

    let max_undo = max_undo_entries_for_limit(effective);
    if let Ok(mut session) = state.lock() {
        while session.undo_stack.len() > max_undo {
            session.undo_stack.remove(0);
        }
        while session.redo_stack.len() > max_undo {
            session.redo_stack.remove(0);
        }
        if effective.is_some_and(|mb| mb <= 512) {
            // Release cached base64 textures on tight 500MB cap so RAM drops immediately.
            session.cached_texture_paths.clear();
            session.cached_textures.clear();
        }
    }

    Ok(MemoryLimitStatus {
        enabled: effective.is_some(),
        limit_mb: effective.unwrap_or(0),
        max_undo_entries: max_undo,
    })
}

pub fn get_settings_paths() -> SettingsPathsInfo {
    SettingsPathsInfo {
        backups_dir: app_backups_dir().to_string_lossy().into_owned(),
        hotkeys_file: app_hotkeys_path().to_string_lossy().into_owned(),
        log_file: app_log_path().to_string_lossy().into_owned(),
    }
}

pub fn load_hotkeys() -> Result<Vec<HotkeyEntry>, String> {
    let path = ensure_hotkeys_file_at(&app_hotkeys_path())?;
    let text = fs::read_to_string(&path)
        .map_err(|e| format!("Không thể đọc file hotkeys `{}`: {e}", path.display()))?;
    let parsed = parse_hotkeys_jsonl(&text);
    if parsed.is_empty() {
        Ok(parse_hotkeys_jsonl(DEFAULT_HOTKEYS_JSONL))
    } else {
        Ok(parsed)
    }
}

fn open_text_file_in_editor(path: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("notepad.exe").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").args(["-t"]).arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

pub fn open_settings_file(kind: String) -> Result<String, String> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "backups" => {
            let dir = app_backups_dir();
            fs::create_dir_all(&dir)
                .map_err(|e| format!("Không thể tạo thư mục backups `{}`: {e}", dir.display()))?;
            open_folder_in_explorer(&dir);
            append_app_log("INFO", &format!("Opened backups folder: {}", dir.display()));
            Ok(dir.to_string_lossy().into_owned())
        }
        "hotkeys" => {
            let path = ensure_hotkeys_file_at(&app_hotkeys_path())?;
            open_text_file_in_editor(&path);
            append_app_log("INFO", &format!("Opened hotkeys file: {}", path.display()));
            Ok(path.to_string_lossy().into_owned())
        }
        "log" => {
            let path = app_log_path();
            if !path.is_file() {
                init_app_log();
            }
            open_text_file_in_editor(&path);
            Ok(path.to_string_lossy().into_owned())
        }
        other => Err(format!("Loại file Settings không hợp lệ: `{other}`.")),
    }
}

pub fn create_project_backup(state: &Mutex<GuiSession>) -> Result<String, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    let Some(input_path) = session.input.clone() else {
        return Err("No Spine project is currently open to back up.".to_owned());
    };
    let atlas_opt = session.atlas.clone();
    let stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("spine");
    let ts = unix_timestamp_secs();
    let backup_folder = app_backups_dir().join(format!("{stem}_backup_{ts}"));
    let target_format = if session.source_version == SpineVersion::V41 {
        "binary"
    } else {
        "json"
    };
    let target_ver = session.source_version.export_str().to_owned();
    let res = export_spine_with_session(
        &mut session,
        &input_path.to_string_lossy(),
        atlas_opt.as_deref(),
        &backup_folder.to_string_lossy(),
        target_format,
        false,
        None,
        Some("json"),
        Some(false),
        Some(true),
        Some(false),
        Some(false),
        Some(false),
        Some(&target_ver),
    )?;
    let out = res
        .files
        .first()
        .cloned()
        .unwrap_or_else(|| backup_folder.to_string_lossy().into_owned());
    append_app_log("INFO", &format!("Automatic backup saved: {out}"));
    Ok(out)
}

static EDIT_FILE_ID: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize)]
pub struct AttachmentInspectorInfo {
    skin: String,
    slot: String,
    name: String,
    actual_name: Option<String>,
    resolved_path: String,
    weighted: bool,
    kind: String,
    path: Option<String>,
    color: Option<String>,
    export: bool,
    x: f64,
    y: f64,
    rotation: f64,
    scale_x: f64,
    scale_y: f64,
}

#[derive(Serialize)]
pub struct EventInfo {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    int_val: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    float_val: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    string_val: Option<String>,
}

#[derive(Serialize)]
pub struct SpineSummary {
    source: String,
    skeleton_name: String,
    spine_version: String,
    atlas_version: String,
    export_version: String,
    editable: bool,
    bone_count: usize,
    slot_count: usize,
    skin_count: usize,
    animation_count: usize,
    bones: Vec<BoneInfo>,
    setup_bones: Vec<BoneInfo>,
    bone_transforms: std::collections::HashMap<String, String>,
    slots: Vec<SlotInfo>,
    skins: Vec<SkinInfo>,
    skin_attachments: Vec<crate::model::SkinAttachmentEntry>,
    attachment_details: Vec<AttachmentInspectorInfo>,
    animations: Vec<AnimInfo>,
    constraints: Vec<ConstraintInfo>,
    events: Vec<EventInfo>,
    images_path: Option<String>,
    meshes: Vec<MeshInfo>,
    timelines: Vec<TimelineInfo>,
    textures: Vec<String>,
    can_undo: bool,
    can_redo: bool,
}

#[derive(Serialize)]
pub struct SkinInfo {
    name: String,
    slots: Vec<SkinSlotInfo>,
    attachment_count: usize,
    attachments_available: bool,
}

#[derive(Serialize)]
pub struct SkinSlotInfo {
    name: String,
    attachments: Vec<String>,
}

#[derive(Serialize)]
pub struct ConstraintInfo {
    id: String,
    kind: String,
    name: String,
    target: Option<String>,
    #[serde(default)]
    bones: Vec<String>,
    fields: Vec<ConstraintField>,
}

#[derive(Serialize)]
pub struct ConstraintField {
    name: String,
    value: serde_json::Value,
}

#[derive(Serialize)]
pub struct MeshInfo {
    id: String,
    skin: String,
    slot: String,
    name: String,
    vertex_count: usize,
    editable: bool,
    vertices: Vec<[f64; 2]>,
    uvs: Vec<[f64; 2]>,
    triangles: Vec<usize>,
    hull: usize,
    /// Manual orange internal constrained edges (vertex index pairs).
    edges: Vec<[usize; 2]>,
    width: f64,
    height: f64,
    is_linked: bool,
    parent_mesh: Option<String>,
    weighted: bool,
    x: f64,
    y: f64,
    rotation: f64,
    scale_x: f64,
    scale_y: f64,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MeshVertexMoveSpec {
    pub index: usize,
    pub x: f64,
    pub y: f64,
}

#[derive(Deserialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MeshTopologyParams {
    #[serde(default)]
    pub x: Option<f64>,
    #[serde(default)]
    pub y: Option<f64>,
    #[serde(default, alias = "hull_edge_index")]
    pub hull_edge_index: Option<usize>,
    #[serde(default, alias = "connect_from")]
    pub connect_from: Option<usize>,
    #[serde(default)]
    pub v0: Option<usize>,
    #[serde(default)]
    pub v1: Option<usize>,
    #[serde(default)]
    pub indices: Vec<usize>,
    #[serde(default)]
    pub moves: Vec<MeshVertexMoveSpec>,
    #[serde(default)]
    pub deformed: bool,
    #[serde(default)]
    pub density: Option<i32>,
    #[serde(default, alias = "target_skin")]
    pub target_skin: Option<String>,
    #[serde(default, alias = "new_name")]
    pub new_name: Option<String>,
    #[serde(default, alias = "inherit_deform")]
    pub inherit_deform: Option<bool>,
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Serialize)]
pub struct TimelineInfo {
    id: String,
    animation: String,
    path: Vec<String>,
    label: String,
    keyframe_count: usize,
    frames: Vec<serde_json::Value>,
}

#[derive(Serialize)]
pub struct MoveKeyframeResponse {
    summary: SpineSummary,
    frame_index: usize,
}

#[derive(Serialize)]
pub struct MovedKeyframeRef {
    pub path: Vec<String>,
    pub time: f32,
    pub frame_index: usize,
}

#[derive(Serialize)]
pub struct MoveKeyframesResponse {
    summary: SpineSummary,
    moved: Vec<MovedKeyframeRef>,
}

#[derive(Deserialize)]
pub struct KeyframeMoveSpec {
    pub path: Vec<String>,
    pub frame_index: usize,
    pub new_time: f32,
}

#[derive(Deserialize)]
pub struct KeyframeDeleteSpec {
    pub path: Vec<String>,
    pub frame_index: usize,
}

#[derive(Deserialize)]
pub struct BonePoseTransformSpec {
    bone: String,
    x: f32,
    y: f32,
    rotation: f32,
    scale_x: f32,
    scale_y: f32,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct DefaultKeyframeCurveSpec {
    pub curve_type: String,
    #[serde(default)]
    pub c1: Option<f64>,
    #[serde(default)]
    pub c2: Option<f64>,
    #[serde(default)]
    pub c3: Option<f64>,
    #[serde(default)]
    pub c4: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyframeCurveSpec {
    pub path: Vec<String>,
    #[serde(alias = "frame_index")]
    pub frame_index: usize,
    pub curve_type: String,
    #[serde(default)]
    pub c1: Option<f64>,
    #[serde(default)]
    pub c2: Option<f64>,
    #[serde(default)]
    pub c3: Option<f64>,
    #[serde(default)]
    pub c4: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphKeyframeEditSpec {
    pub path: Vec<String>,
    #[serde(alias = "frame_index")]
    pub frame_index: usize,
    #[serde(default, alias = "new_time")]
    pub new_time: Option<f32>,
    #[serde(default)]
    pub field: Option<String>,
    #[serde(default, alias = "new_value")]
    pub new_value: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoneKeyframeUpsertSpec {
    bone: String,
    property: String,
    time: f32,
    angle: Option<f32>,
    x: Option<f32>,
    y: Option<f32>,
    #[serde(default)]
    default_curve: Option<DefaultKeyframeCurveSpec>,
}

#[derive(Serialize)]
pub struct FolderImportResult {
    input: String,
    atlas: String,
    png_count: usize,
    summary: SpineSummary,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ImportFileVersionInfo {
    pub name: String,
    pub path: String,
    pub kind: String,
    pub version: String,
    pub version_family: String,
    pub is_selected: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FolderInspectResult {
    pub folder: String,
    pub can_import: bool,
    pub version_match: bool,
    pub error: Option<String>,
    pub png_count: usize,
    pub selected_skeleton: Option<ImportFileVersionInfo>,
    pub selected_atlas: Option<ImportFileVersionInfo>,
    pub skeletons: Vec<ImportFileVersionInfo>,
    pub atlases: Vec<ImportFileVersionInfo>,
}

#[derive(Serialize)]
pub struct ExportResponse {
    files: Vec<String>,
    warnings: Vec<String>,
}

#[derive(Default)]
pub struct GuiSession {
    input: Option<PathBuf>,
    atlas: Option<String>,
    asset: Option<SpineAsset>,
    source_json: Option<serde_json::Value>,
    source_version: SpineVersion,
    source_version_label: Option<String>,
    atlas_version_label: Option<String>,
    source_v43_json: Option<serde_json::Value>,
    source_v41_json: Option<serde_json::Value>,
    source_v41_nonessential: bool,
    source_edited: bool,
    bone_colors: std::collections::HashMap<String, String>,
    active_skins: Vec<String>,
    undo_stack: Vec<serde_json::Value>,
    redo_stack: Vec<serde_json::Value>,
    last_batches: Vec<RenderBatch>,
    cached_texture_paths: Vec<String>,
    cached_textures: Vec<PreviewTexture>,
}

impl GuiSession {
    fn active_native_doc(&self) -> Option<&serde_json::Value> {
        match self.source_version {
            SpineVersion::V43 => self.source_v43_json.as_ref().or(self.source_json.as_ref()),
            SpineVersion::V41 => self.source_v41_json.as_ref(),
            SpineVersion::V38 => self.source_json.as_ref(),
        }
    }

    fn reset_loaded_state(&mut self, clear_atlas: bool) {
        self.input = None;
        if clear_atlas {
            self.atlas = None;
        }
        self.asset = None;
        self.source_json = None;
        self.source_v43_json = None;
        self.source_v41_json = None;
        self.source_v41_nonessential = false;
        self.source_version = SpineVersion::V38;
        self.source_version_label = None;
        self.atlas_version_label = None;
        self.source_edited = false;
        self.last_batches.clear();
        self.cached_texture_paths.clear();
        self.cached_textures.clear();
    }
}

#[derive(Serialize, Clone)]
pub struct PreviewTexture {
    data_url: String,
}

#[derive(Serialize)]
pub struct PreviewFrame {
    batches: Vec<RenderBatch>,
    textures: Vec<PreviewTexture>,
    bones: Vec<BoneInfo>,
}

pub fn default_export_dir() -> String {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("output")
        .to_string_lossy()
        .into_owned()
}

pub fn session_page_paths(state: &Mutex<GuiSession>) -> Result<Vec<String>, String> {
    let session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data imported yet.".to_owned())?;
    Ok(asset.data.atlas_page_paths())
}

pub fn session_render_inputs(
    state: &Mutex<GuiSession>,
    override_batches: Option<Vec<RenderBatch>>,
) -> Result<(Vec<String>, Vec<RenderBatch>), String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data loaded for rendering.".to_owned())?;
    let page_paths = asset.data.atlas_page_paths();
    let batches = match override_batches {
        Some(b) => b,
        None => {
            if session.last_batches.is_empty() {
                let sampled = crate::preview::sample_frame(asset);
                session.last_batches = sampled.clone();
                sampled
            } else {
                session.last_batches.clone()
            }
        }
    };
    Ok((page_paths, batches))
}

pub fn import_folder_assets(
    folder: String,
    state: &Mutex<GuiSession>,
) -> Result<FolderImportResult, String> {
    let folder_path = PathBuf::from(folder.trim());
    let (input_path, atlas_path, png_count) = scan_import_folder(&folder_path)?;
    let input_str = input_path.to_string_lossy().into_owned();
    let atlas_str = atlas_path.to_string_lossy().into_owned();

    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    session.reset_loaded_state(true);
    ensure_session(&mut session, &input_str, Some(&atlas_str))?;
    Ok(FolderImportResult {
        summary: session_summary(&session, input_str.clone()),
        input: input_str,
        atlas: atlas_str,
        png_count,
    })
}

pub fn inspect_spine(
    input: String,
    atlas: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    Ok(session_summary(&session, input))
}

pub fn reload_spine(
    input: String,
    atlas: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    session.reset_loaded_state(false);
    ensure_session(&mut session, &input, atlas.as_deref())?;
    Ok(session_summary(&session, input))
}

pub fn create_animation(
    input: String,
    atlas: Option<String>,
    name: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        create_json_animation(json, &name)
    })?;
    Ok(session_summary(&session, input))
}

pub fn save_export_preset(path: String, content: String) -> Result<(), String> {
    let target = PathBuf::from(path.trim());
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Không thể tạo thư mục preset: {e}"))?;
    }
    fs::write(&target, content.as_bytes())
        .map_err(|e| format!("Không thể lưu preset vào {}: {e}", target.display()))
}

pub fn load_export_preset(path: String) -> Result<String, String> {
    let target = PathBuf::from(path.trim());
    fs::read_to_string(&target)
        .map_err(|e| format!("Không thể đọc preset từ {}: {e}", target.display()))
}

pub fn export_gif(
    options: crate::gif_export::GifExportOptions,
    state: &Mutex<GuiSession>,
) -> Result<ExportResponse, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &options.input, options.atlas.as_deref())?;
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data loaded.".to_owned())?;
    let outcome = crate::gif_export::export_spine_gif(
        asset,
        &session.bone_colors,
        &session.active_skins,
        &options,
    )?;
    if options.open_after_export {
        if let Some(ref target) = outcome.open_target {
            open_folder_in_explorer(target);
        }
    }
    Ok(ExportResponse {
        files: outcome.files,
        warnings: outcome.warnings,
    })
}

pub fn gif_preview_init(
    options: crate::gif_export::GifExportOptions,
    state: &Mutex<GuiSession>,
) -> Result<crate::gif_export::GifPreviewInit, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &options.input, options.atlas.as_deref())?;
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data loaded.".to_owned())?;
    crate::gif_export::prepare_gif_preview(
        asset,
        &session.bone_colors,
        &session.active_skins,
        &options,
    )
}

pub fn gif_preview_frame(frame_index: u32) -> Result<crate::gif_export::GifPreviewFrame, String> {
    crate::gif_export::get_cached_gif_preview_frame(frame_index)
}

pub fn start_gif_export(
    options: crate::gif_export::GifExportOptions,
    state: &Mutex<GuiSession>,
) -> Result<crate::gif_export::GifExportProgress, String> {
    let plan = {
        let mut session = state
            .lock()
            .map_err(|_| "GUI session is unavailable".to_owned())?;
        ensure_session(&mut session, &options.input, options.atlas.as_deref())?;
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "No Spine data loaded.".to_owned())?;
        crate::gif_export::prepare_gif_export_plan(
            asset,
            &session.bone_colors,
            &session.active_skins,
            &options,
        )?
    };
    Ok(crate::gif_export::start_gif_export_job(plan))
}

pub fn get_gif_export_progress(job_id: u64) -> Result<crate::gif_export::GifExportProgress, String> {
    crate::gif_export::get_gif_export_job(job_id)
}

pub fn cancel_gif_export(job_id: u64) -> Result<crate::gif_export::GifExportProgress, String> {
    crate::gif_export::cancel_gif_export_job(job_id)
}

#[allow(clippy::too_many_arguments)]
pub fn export_spine(
    input: String,
    atlas: Option<String>,
    output_dir: String,
    format: String,
    copy_textures: bool,
    extension: Option<String>,
    json_format: Option<String>,
    pretty_print: Option<bool>,
    nonessential: Option<bool>,
    animation_cleanup: Option<bool>,
    warnings: Option<bool>,
    open_after_export: Option<bool>,
    spine_version: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<ExportResponse, String> {
    export_spine_with_pack(
        input,
        atlas,
        output_dir,
        format,
        copy_textures,
        extension,
        json_format,
        pretty_print,
        nonessential,
        animation_cleanup,
        warnings,
        open_after_export,
        spine_version,
        None,
        None,
        state,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn export_spine_with_pack(
    input: String,
    atlas: Option<String>,
    output_dir: String,
    format: String,
    copy_textures: bool,
    extension: Option<String>,
    json_format: Option<String>,
    pretty_print: Option<bool>,
    nonessential: Option<bool>,
    animation_cleanup: Option<bool>,
    warnings: Option<bool>,
    open_after_export: Option<bool>,
    spine_version: Option<String>,
    pack_mode: Option<String>,
    pack_settings: Option<crate::texture_packer::TexturePackSettings>,
    state: &Mutex<GuiSession>,
) -> Result<ExportResponse, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    export_spine_with_session_pack(
        &mut session,
        &input,
        atlas.as_deref(),
        &output_dir,
        &format,
        copy_textures,
        extension.as_deref(),
        json_format.as_deref(),
        pretty_print,
        nonessential,
        animation_cleanup,
        warnings,
        open_after_export,
        spine_version.as_deref(),
        pack_mode.as_deref(),
        pack_settings.as_ref(),
    )
}

pub fn pack_texture_atlas(
    input_dir: String,
    output_dir: String,
    atlas_name: String,
    settings: Option<crate::texture_packer::TexturePackSettings>,
    spine_version: Option<String>,
) -> Result<crate::texture_packer::PackReport, String> {
    let in_path = PathBuf::from(input_dir.trim());
    let out_path = PathBuf::from(output_dir.trim());
    if output_dir.trim().is_empty() {
        return Err("Please select an output folder for Texture Packer.".to_owned());
    }
    let stem = if atlas_name.trim().is_empty() {
        in_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("atlas")
            .to_owned()
    } else {
        atlas_name.trim().to_owned()
    };
    let target_atlas = match spine_version.as_deref().map(str::trim) {
        Some(v) if v.starts_with("3.") => AtlasVersion::V38,
        _ => AtlasVersion::V43,
    };
    let cfg = settings.unwrap_or_default();
    crate::texture_packer::pack_image_folder(&in_path, &out_path, &stem, &cfg, target_atlas)
}

pub fn unpack_texture_atlas(
    atlas_path: String,
    output_dir: String,
) -> Result<Vec<String>, String> {
    let src = PathBuf::from(atlas_path.trim());
    let dst = PathBuf::from(output_dir.trim());
    if atlas_path.trim().is_empty() || !src.is_file() {
        return Err(format!("Atlas file not found: {atlas_path}"));
    }
    if output_dir.trim().is_empty() {
        return Err("Please select an output folder to unpack images.".to_owned());
    }
    let written = crate::texture_packer::unpack_atlas_to_folder(&src, &dst)?;
    Ok(written
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect())
}

#[allow(clippy::too_many_arguments)]
fn export_spine_with_session(
    session: &mut GuiSession,
    input: &str,
    atlas: Option<&str>,
    output_dir: &str,
    format: &str,
    copy_textures: bool,
    extension: Option<&str>,
    json_format: Option<&str>,
    pretty_print: Option<bool>,
    nonessential: Option<bool>,
    animation_cleanup: Option<bool>,
    warnings: Option<bool>,
    open_after_export: Option<bool>,
    spine_version: Option<&str>,
) -> Result<ExportResponse, String> {
    export_spine_with_session_pack(
        session,
        input,
        atlas,
        output_dir,
        format,
        copy_textures,
        extension,
        json_format,
        pretty_print,
        nonessential,
        animation_cleanup,
        warnings,
        open_after_export,
        spine_version,
        None,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn export_spine_with_session_pack(
    session: &mut GuiSession,
    input: &str,
    atlas: Option<&str>,
    output_dir: &str,
    format: &str,
    copy_textures: bool,
    extension: Option<&str>,
    json_format: Option<&str>,
    pretty_print: Option<bool>,
    nonessential: Option<bool>,
    animation_cleanup: Option<bool>,
    warnings: Option<bool>,
    open_after_export: Option<bool>,
    spine_version: Option<&str>,
    pack_mode: Option<&str>,
    pack_settings: Option<&crate::texture_packer::TexturePackSettings>,
) -> Result<ExportResponse, String> {
    let input_path = PathBuf::from(input);
    let output_path = PathBuf::from(output_dir.trim());
    if output_dir.trim().is_empty() {
        return Err("Please select an export folder.".to_owned());
    }
    fs::create_dir_all(&output_path)
        .map_err(|error| format!("Không thể tạo thư mục export: {error}"))?;

    ensure_session(session, input, atlas)?;
    let format = ExportFormat::from_str(format).map_err(|error| error.to_string())?;
    let atlas_path = resolve_atlas(&input_path, atlas);
    let noness = nonessential.unwrap_or(true);
    let anim_cleanup = animation_cleanup.unwrap_or(false);
    let pretty = pretty_print.unwrap_or(true);
    let want_warnings = warnings.unwrap_or(true);
    let jfmt = json_format.unwrap_or("json").trim().to_ascii_lowercase();
    let target_version = match spine_version.map(str::trim).filter(|s| !s.is_empty()) {
        Some(raw) => SpineVersion::from_arg(raw).map_err(|error| error.to_string())?,
        None => session.source_version,
    };

    let default_ext = match format {
        ExportFormat::Json => ".json",
        ExportFormat::Binary => ".skel",
    };
    let ext = normalize_export_extension(extension, default_ext)?;
    let stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Không xác định được tên file skeleton.".to_owned())?;
    let skel_out = output_path.join(format!("{stem}{ext}"));
    let skel_out_str = skel_out
        .to_str()
        .ok_or_else(|| "Đường dẫn output không phải UTF-8.".to_owned())?;

    let mut export_warnings = Vec::new();
    let mut written: Vec<PathBuf> = Vec::new();

    match target_version {
        SpineVersion::V41 => {
            if format != ExportFormat::Binary {
                return Err("Spine 4.1 JSON export is not supported yet; please select .skel.".to_owned());
            }
            let noness_v41 = if session.source_version == SpineVersion::V41 {
                nonessential.unwrap_or(session.source_v41_nonessential)
            } else {
                noness
            };
            if session.source_version == SpineVersion::V41 && !session.source_edited && !anim_cleanup
            {
                let asset = session
                    .asset
                    .as_ref()
                    .ok_or_else(|| "Chưa nạp dữ liệu Spine 4.1 để export.".to_owned())?;
                asset
                    .data
                    .export_binary_v41(
                        skel_out_str,
                        noness_v41,
                        Some(target_version.export_str()),
                    )
                    .map_err(|error| error.to_string())?;
            } else {
                let doc41 = build_v41_export_doc(session, target_version)?;
                let atlas_src = atlas_path
                    .as_ref()
                    .ok_or_else(|| "Phải có file .atlas khi xuất binary Spine 4.1.".to_owned())?;
                let mut prepared =
                    prepare_export_json(&doc41, noness_v41, anim_cleanup, &mut export_warnings);
                set_skeleton_spine_version(&mut prepared, target_version.export_str());
                let (effective_atlas, _tmp_atlas_guard) =
                    prepare_atlas_for_version(atlas_src, AtlasVersion::V43)?;
                let effective_atlas_str = effective_atlas
                    .to_str()
                    .ok_or_else(|| "Đường dẫn .atlas không phải UTF-8.".to_owned())?;
                let tmp_asset = SpineAsset::load_internal_json_v41(
                    effective_atlas_str,
                    &prepared,
                    Some(target_version.export_str().to_owned()),
                )
                .map_err(|error| error.to_string())?;
                drop(_tmp_atlas_guard);
                tmp_asset
                    .data
                    .export_binary_v41(
                        skel_out_str,
                        noness_v41,
                        Some(target_version.export_str()),
                    )
                    .map_err(|error| error.to_string())?;
            }
            written.push(skel_out.clone());
        }
        SpineVersion::V43 => {
            let doc43 = build_v43_export_doc(session, target_version)?;
            let prepared = prepare_export_json(&doc43, noness, anim_cleanup, &mut export_warnings);
            match format {
                ExportFormat::Json => {
                    let bytes = format_export_json_bytes(&prepared, &jfmt, pretty)?;
                    fs::write(&skel_out, bytes).map_err(|error| {
                        format!("Không thể ghi file vào {}: {error}", skel_out.display())
                    })?;
                    written.push(skel_out.clone());
                }
                ExportFormat::Binary => {
                    let bytes = codec_v43::write_json_to_skel_43(&prepared, noness)
                        .map_err(|error| error.to_string())?;
                    fs::write(&skel_out, bytes).map_err(|error| {
                        format!("Không thể ghi file vào {}: {error}", skel_out.display())
                    })?;
                    written.push(skel_out.clone());
                }
            }
        }
        SpineVersion::V38 => {
            let v38_doc_opt = build_v38_export_doc_opt(session)?;
            if let Some(source_json) = v38_doc_opt.as_ref() {
                let mut prepared =
                    prepare_export_json(source_json, noness, anim_cleanup, &mut export_warnings);
                set_skeleton_spine_version(&mut prepared, target_version.export_str());
                match format {
                    ExportFormat::Json => {
                        let bytes = format_export_json_bytes(&prepared, &jfmt, pretty)?;
                        fs::write(&skel_out, bytes).map_err(|error| {
                            format!("Không thể ghi file vào {}: {error}", skel_out.display())
                        })?;
                        written.push(skel_out.clone());
                    }
                    ExportFormat::Binary => {
                        let atlas_src = atlas_path
                            .as_ref()
                            .ok_or_else(|| "Phải có file .atlas khi xuất binary.".to_owned())?;
                        let (effective_atlas, _tmp_atlas_guard) =
                            prepare_atlas_for_version(atlas_src, AtlasVersion::V38)?;
                        let effective_atlas_str = effective_atlas
                            .to_str()
                            .ok_or_else(|| "Đường dẫn .atlas không phải UTF-8.".to_owned())?;
                        let tmp_json = std::env::temp_dir().join(format!(
                            "spine-toolkit-export-{}-{}.json",
                            std::process::id(),
                            EDIT_FILE_ID.fetch_add(1, Ordering::Relaxed)
                        ));
                        let _tmp_json_guard = TempFileGuard(Some(tmp_json.clone()));
                        let tmp_bytes = serde_json::to_vec(&prepared).map_err(|e| e.to_string())?;
                        fs::write(&tmp_json, tmp_bytes).map_err(|e| e.to_string())?;
                        let tmp_asset = load_asset(&tmp_json, Some(effective_atlas_str))?;
                        drop(_tmp_json_guard);
                        drop(_tmp_atlas_guard);
                        tmp_asset
                            .data
                            .export_binary_with_options(skel_out_str, noness)
                            .map_err(|e| e.to_string())?;
                        written.push(skel_out.clone());
                    }
                }
            } else {
                let asset = session
                    .asset
                    .as_ref()
                    .ok_or_else(|| "No Spine data loaded.".to_owned())?;
                match format {
                    ExportFormat::Json => {
                        asset
                            .data
                            .export_json(skel_out_str)
                            .map_err(|e| e.to_string())?;
                        if let Ok(raw_text) = fs::read_to_string(&skel_out) {
                            if let Ok(mut parsed) =
                                serde_json::from_str::<serde_json::Value>(&raw_text)
                            {
                                set_skeleton_spine_version(
                                    &mut parsed,
                                    target_version.export_str(),
                                );
                                let bytes = format_export_json_bytes(&parsed, &jfmt, pretty)?;
                                fs::write(&skel_out, bytes).map_err(|e| e.to_string())?;
                            }
                        }
                        written.push(skel_out.clone());
                    }
                    ExportFormat::Binary => {
                        asset
                            .data
                            .export_binary_with_options(skel_out_str, noness)
                            .map_err(|e| e.to_string())?;
                        written.push(skel_out.clone());
                    }
                }
            }
        }
    }

    if copy_textures {
        if let Some(atlas_src) = atlas_path.as_deref() {
            let target_atlas = match target_version {
                SpineVersion::V38 => AtlasVersion::V38,
                SpineVersion::V41 => AtlasVersion::V43,
                SpineVersion::V43 => AtlasVersion::V43,
            };
            if let Some(cfg) = pack_settings.filter(|c| c.repack) {
                let atlas_stem = atlas_src
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(stem);
                let used_regions = if pack_mode
                    .map(|m| m.eq_ignore_ascii_case("attachments"))
                    .unwrap_or(true)
                {
                    session.active_native_doc().map(collect_used_attachment_regions)
                } else {
                    None
                };
                let report = crate::texture_packer::repack_atlas(
                    atlas_src,
                    &output_path,
                    atlas_stem,
                    used_regions.as_ref(),
                    cfg,
                    target_atlas,
                )?;
                written.extend(report.files.into_iter().map(PathBuf::from));
                export_warnings.extend(report.warnings);
            } else {
                written.extend(
                    exporter::copy_atlas_and_textures_for_version(
                        atlas_src,
                        &output_path,
                        Some(target_atlas),
                    )
                    .map_err(|error| error.to_string())?,
                );
            }
        } else {
            export_warnings.push("No .atlas file found to pack textures.".to_owned());
        }
    }

    if open_after_export.unwrap_or(false) {
        open_folder_in_explorer(&output_path);
    }

    Ok(ExportResponse {
        files: written
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect(),
        warnings: if want_warnings {
            export_warnings
        } else {
            Vec::new()
        },
    })
}

fn collect_used_attachment_regions(doc: &serde_json::Value) -> std::collections::HashSet<String> {
    let mut used = std::collections::HashSet::new();
    let mut collect_skin = |atts: &serde_json::Value| {
        let Some(slots) = atts.as_object() else {
            return;
        };
        for slot_map in slots.values() {
            let Some(slot_obj) = slot_map.as_object() else {
                continue;
            };
            for (att_key, att_val) in slot_obj {
                let Some(obj) = att_val.as_object() else {
                    continue;
                };
                if obj.get("export").and_then(serde_json::Value::as_bool) == Some(false) {
                    continue;
                }
                let kind = obj
                    .get("type")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("region");
                if matches!(kind, "region" | "mesh" | "linkedmesh") {
                    let region_name = crate::pipeline::effective_region_name(att_key, obj);
                    used.insert(region_name);
                }
            }
        }
    };
    if let Some(skins) = doc.get("skins").and_then(serde_json::Value::as_array) {
        for sk in skins {
            if let Some(atts) = sk.get("attachments") {
                collect_skin(atts);
            }
        }
    } else if let Some(skins) = doc.get("skins").and_then(serde_json::Value::as_object) {
        for sk in skins.values() {
            collect_skin(sk);
        }
    }
    used
}

fn set_skeleton_spine_version(doc: &mut serde_json::Value, version: &str) {
    if let Some(root) = doc.as_object_mut() {
        let skel = root
            .entry("skeleton".to_owned())
            .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
        if let Some(obj) = skel.as_object_mut() {
            obj.insert(
                "spine".to_owned(),
                serde_json::Value::String(version.to_owned()),
            );
        }
    }
}

fn export_runtime_asset_v38_json(asset: &SpineAsset) -> Result<serde_json::Value, String> {
    let tmp_json = std::env::temp_dir().join(format!(
        "spine-toolkit-rt-export-{}-{}.json",
        std::process::id(),
        EDIT_FILE_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp_str = tmp_json
        .to_str()
        .ok_or_else(|| "Đường dẫn tạm không phải UTF-8.".to_owned())?;
    let export_res = asset.data.export_json(tmp_str);
    let content_res = if export_res.is_ok() {
        fs::read_to_string(&tmp_json).map_err(|e| e.to_string())
    } else {
        Err(export_res.unwrap_err().to_string())
    };
    let _ = fs::remove_file(&tmp_json);
    let raw = content_res?;
    serde_json::from_str(&raw).map_err(|e| e.to_string())
}

struct TempFileGuard(Option<PathBuf>);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = fs::remove_file(p);
        }
    }
}

fn prepare_atlas_for_version(
    atlas_src: &Path,
    target_atlas: AtlasVersion,
) -> Result<(PathBuf, TempFileGuard), String> {
    let text = fs::read_to_string(atlas_src)
        .map_err(|e| format!("Không thể đọc file atlas `{}`: {e}", atlas_src.display()))?;
    let detected = crate::atlas_io::detect_atlas_version(&text);
    if detected == target_atlas {
        return Ok((atlas_src.to_path_buf(), TempFileGuard(None)));
    }
    let doc = crate::atlas_io::AtlasDoc::parse(&text)
        .map_err(|e| format!("Không thể phân tích file atlas `{}`: {e}", atlas_src.display()))?;
    let rendered = doc.render(target_atlas);
    let parent = atlas_src
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let tmp_atlas = parent.join(format!(
        ".spine-toolkit-tmp-atlas-{}-{}.atlas",
        std::process::id(),
        EDIT_FILE_ID.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&tmp_atlas, rendered).map_err(|e| {
        format!(
            "Không thể tạo file .atlas tạm `{}` khi chuyển đổi phiên bản: {e}",
            tmp_atlas.display()
        )
    })?;
    Ok((tmp_atlas.clone(), TempFileGuard(Some(tmp_atlas))))
}

fn build_v38_export_doc_opt(session: &GuiSession) -> Result<Option<serde_json::Value>, String> {
    if session.source_version == SpineVersion::V41 {
        if let Some(v41) = session.source_v41_json.as_ref() {
            return Ok(Some(crate::codec_v41::convert_41_to_38(v41)));
        }
    }
    Ok(session.source_json.clone())
}

fn build_v41_export_doc(
    session: &GuiSession,
    target_version: SpineVersion,
) -> Result<serde_json::Value, String> {
    if session.source_version == SpineVersion::V41 {
        if let Some(doc41) = session.source_v41_json.as_ref() {
            let mut cloned = doc41.clone();
            set_skeleton_spine_version(&mut cloned, target_version.export_str());
            return Ok(cloned);
        }
    }
    if session.source_version == SpineVersion::V43 {
        if let Some(raw_v43) = session.source_v43_json.as_ref() {
            return Ok(crate::codec_v41::convert_43_to_41(
                raw_v43,
                target_version.export_str(),
            ));
        }
    }
    if let Some(src38) = session.source_json.as_ref() {
        return Ok(crate::codec_v41::convert_38_to_41(
            src38,
            target_version.export_str(),
        ));
    }
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "Chưa nạp dữ liệu Spine để export.".to_owned())?;
    let v38 = export_runtime_asset_v38_json(asset)?;
    Ok(crate::codec_v41::convert_38_to_41(
        &v38,
        target_version.export_str(),
    ))
}

fn build_v43_export_doc(
    session: &GuiSession,
    target_version: SpineVersion,
) -> Result<serde_json::Value, String> {
    if session.source_version == SpineVersion::V41 {
        if let Some(raw_v41) = session.source_v41_json.as_ref() {
            return Ok(crate::codec_v41::convert_41_to_43(
                raw_v41,
                target_version.export_str(),
            ));
        }
    }
    if session.source_version == SpineVersion::V43 {
        if let Some(raw_v43) = session.source_v43_json.as_ref() {
            let mut cloned = raw_v43.clone();
            set_skeleton_spine_version(&mut cloned, target_version.export_str());
            return Ok(cloned);
        }
    }
    if let Some(src38) = session.source_json.as_ref() {
        return Ok(codec_v43::convert_38_to_43(
            src38,
            session.source_v43_json.as_ref(),
            target_version.export_str(),
        ));
    }
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "Chưa nạp dữ liệu Spine để export.".to_owned())?;
    let v38 = export_runtime_asset_v38_json(asset)?;
    Ok(codec_v43::convert_38_to_43(
        &v38,
        session.source_v43_json.as_ref(),
        target_version.export_str(),
    ))
}

pub fn apply_bone_edit(
    input: String,
    atlas: Option<String>,
    bone: String,
    property: String,
    value: f32,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !value.is_finite() {
        return Err("Giá trị bone phải là số hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    if !matches!(
        property.as_str(),
        "length" | "x" | "y" | "rotation" | "scale_x" | "scale_y" | "shear_x" | "shear_y"
    ) {
        return Err(format!("Thuộc tính bone không được hỗ trợ: {property}"));
    }
    update_source_json(&mut session, &input, |json| {
        set_json_number(json, "bones", &bone, &property, value)
    })?;
    Ok(session_summary(&session, input))
}

pub fn apply_bone_transform(
    input: String,
    atlas: Option<String>,
    bone: String,
    x: f32,
    y: f32,
    rotation: f32,
    scale_x: f32,
    scale_y: f32,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if ![x, y, rotation, scale_x, scale_y]
        .into_iter()
        .all(f32::is_finite)
    {
        return Err("Bone transform phải chứa các giá trị hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        set_json_number(json, "bones", &bone, "x", x)?;
        set_json_number(json, "bones", &bone, "y", y)?;
        set_json_number(json, "bones", &bone, "rotation", rotation)?;
        set_json_number(json, "bones", &bone, "scale_x", scale_x)?;
        set_json_number(json, "bones", &bone, "scale_y", scale_y)
    })?;
    Ok(session_summary(&session, input))
}

pub fn apply_bone_transforms(
    input: String,
    atlas: Option<String>,
    transforms: Vec<BonePoseTransformSpec>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if transforms.is_empty() {
        return Err("Chưa có bone nào để cập nhật Transform.".to_owned());
    }
    for t in &transforms {
        if ![t.x, t.y, t.rotation, t.scale_x, t.scale_y]
            .into_iter()
            .all(f32::is_finite)
        {
            return Err("Bone transform phải chứa các giá trị hữu hạn.".to_owned());
        }
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        for t in &transforms {
            set_json_number(json, "bones", &t.bone, "x", t.x)?;
            set_json_number(json, "bones", &t.bone, "y", t.y)?;
            set_json_number(json, "bones", &t.bone, "rotation", t.rotation)?;
            set_json_number(json, "bones", &t.bone, "scale_x", t.scale_x)?;
            set_json_number(json, "bones", &t.bone, "scale_y", t.scale_y)?;
        }
        Ok(())
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn apply_bone_properties(
    input: String,
    atlas: Option<String>,
    bone: String,
    transform_mode: Option<String>,
    color: Option<String>,
    clear_color: Option<bool>,
    parent: Option<String>,
    clear_parent: Option<bool>,
    new_name: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => crate::pipeline::v38::set_bone_properties(
            doc,
            &bone,
            transform_mode.as_deref(),
            color.as_deref(),
            clear_color.unwrap_or(false),
            parent.as_deref(),
            clear_parent.unwrap_or(false),
            new_name.as_deref(),
        ),
        SpineVersion::V41 => crate::pipeline::v41::set_bone_properties(
            doc,
            &bone,
            transform_mode.as_deref(),
            color.as_deref(),
            clear_color.unwrap_or(false),
            parent.as_deref(),
            clear_parent.unwrap_or(false),
            new_name.as_deref(),
        ),
        SpineVersion::V43 => crate::pipeline::v43::set_bone_properties(
            doc,
            &bone,
            transform_mode.as_deref(),
            color.as_deref(),
            clear_color.unwrap_or(false),
            parent.as_deref(),
            clear_parent.unwrap_or(false),
            new_name.as_deref(),
        ),
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn update_attachment_properties(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    path: Option<String>,
    clear_path: Option<bool>,
    color: Option<String>,
    clear_color: Option<bool>,
    export: Option<bool>,
    new_name: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    if !clear_path.unwrap_or(false) {
        if let Some(p) = path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(doc) = session.active_native_doc() {
                let att_val = get_json_attachment(doc, &skin, &slot, &attachment)?;
                if let Some(obj) = att_val.as_object() {
                    let kind = obj
                        .get("type")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("region");
                    if matches!(kind, "region" | "mesh") {
                        if let Some(asset) = session.asset.as_ref() {
                            if asset.data.find_region(p).is_none() {
                                return Err(format!(
                                    "Không tìm thấy region `{p}` trong atlas cho attachment `{attachment}`."
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    update_versioned_json(&mut session, &input, |ver, doc| {
        crate::pipeline::set_attachment_properties_shared(
            doc,
            &skin,
            &slot,
            &attachment,
            path.as_deref(),
            clear_path.unwrap_or(false),
            color.as_deref(),
            clear_color.unwrap_or(false),
            export,
            new_name.as_deref(),
            |anim, sk, sl, old_n, new_n| match ver {
                SpineVersion::V38 => {
                    crate::pipeline::v38::rename_deform_timelines(anim, sk, sl, old_n, new_n)
                }
                SpineVersion::V43 => {
                    crate::pipeline::v43::rename_deform_timelines(anim, sk, sl, old_n, new_n)
                }
                SpineVersion::V41 => {
                    crate::pipeline::v41::rename_deform_timelines(anim, sk, sl, old_n, new_n)
                }
            },
        )
    })?;
    Ok(session_summary(&session, input))
}

pub fn reset_attachment_mesh(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let (img_w, img_h) = {
        let json = session.active_native_doc().ok_or_else(|| {
            "File .skel đang ở chế độ chỉ xem; chỉnh sửa cần file .json.".to_owned()
        })?;
        let att_val = get_json_attachment(json, &skin, &slot, &attachment)?;
        let att_obj = att_val
            .as_object()
            .ok_or_else(|| "Attachment không phải object hợp lệ.".to_owned())?;
        if crate::pipeline::is_linked_mesh_obj(att_obj) {
            return Err(format!(
                "Không thể Reset linkedmesh `{attachment}`; hãy chỉnh sửa mesh gốc."
            ));
        }
        if att_obj.get("type").and_then(serde_json::Value::as_str) == Some("mesh")
            && crate::auto_mesh::is_weighted_mesh_obj(att_obj)
        {
            return Err(format!(
                "Không thể Reset weighted mesh `{attachment}` vì mesh đang gắn trọng số bone."
            ));
        }
        let region_key = crate::pipeline::effective_region_name(&attachment, att_obj);
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "No Spine data loaded.".to_owned())?;
        asset
            .data
            .find_region(&region_key)
            .map(|r| {
                (
                    r.original_width.max(r.width).max(1) as u32,
                    r.original_height.max(r.height).max(1) as u32,
                )
            })
            .unwrap_or((100, 100))
    };
    update_versioned_json(&mut session, &input, |ver, doc| {
        reset_json_attachment_for_version(ver, doc, &skin, &slot, &attachment, img_w, img_h)
    })?;
    Ok(session_summary(&session, input))
}

pub fn delete_attachment(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| {
        crate::pipeline::delete_attachment_shared(
            doc,
            &skin,
            &slot,
            &attachment,
            |d, sk, sl, ak| match ver {
                SpineVersion::V38 => {
                    crate::pipeline::v38::prune_deform_timelines_for_attachment(d, sk, sl, ak)
                }
                SpineVersion::V43 => {
                    crate::pipeline::v43::prune_deform_timelines_for_attachment(d, sk, sl, ak)
                }
                SpineVersion::V41 => {
                    crate::pipeline::v41::prune_deform_timelines_for_attachment(d, sk, sl, ak)
                }
            },
        )
    })?;
    Ok(session_summary(&session, input))
}

pub fn duplicate_attachment(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |_ver, doc| {
        crate::pipeline::duplicate_attachment_shared(doc, &skin, &slot, &attachment).map(|_| ())
    })?;
    Ok(session_summary(&session, input))
}

pub fn set_slot_bone(
    input: String,
    atlas: Option<String>,
    slot: String,
    bone: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        set_json_slot_bone(json, &slot, &bone)
    })?;
    Ok(session_summary(&session, input))
}

pub fn preview_bone_transform(
    input: String,
    atlas: Option<String>,
    bone: String,
    x: f32,
    y: f32,
    rotation: f32,
    scale_x: f32,
    scale_y: f32,
    state: &Mutex<GuiSession>,
) -> Result<ScrubFrame, String> {
    if ![x, y, rotation, scale_x, scale_y]
        .into_iter()
        .all(f32::is_finite)
    {
        return Err("Bone transform phải chứa các giá trị hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data loaded.".to_owned())?;
    asset.skel.set_to_setup_pose();
    asset
        .skel
        .set_bone_pose_transform(&bone, x, y, rotation, scale_x, scale_y)
        .map_err(|error| error.to_string())?;
    asset.skel.update_world_transform();
    let batches = crate::preview::sample_frame(asset);
    let bones = collect_bones(asset, &session.bone_colors);
    session.last_batches = batches.clone();
    Ok(ScrubFrame { batches, bones })
}

#[allow(clippy::too_many_arguments)]
pub fn preview_pose_bone_transform(
    input: String,
    atlas: Option<String>,
    animation: Option<String>,
    time: Option<f32>,
    bone: String,
    x: f32,
    y: f32,
    rotation: f32,
    scale_x: f32,
    scale_y: f32,
    state: &Mutex<GuiSession>,
) -> Result<ScrubFrame, String> {
    if ![x, y, rotation, scale_x, scale_y]
        .into_iter()
        .all(f32::is_finite)
    {
        return Err("Bone transform phải chứa các giá trị hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data loaded.".to_owned())?;
    asset.skel.set_to_setup_pose();
    if !session.active_skins.is_empty() {
        let skin_refs: Vec<&str> = session.active_skins.iter().map(|s| s.as_str()).collect();
        let _ = asset.skel.set_skins(&skin_refs);
    }
    if let (Some(anim_name), Some(t)) = (animation.as_deref(), time) {
        if !anim_name.is_empty() && t.is_finite() {
            asset
                .anim
                .set_time(&asset.skel, anim_name, t.max(0.0))
                .map_err(|e| e.to_string())?;
        }
    }
    asset
        .skel
        .set_bone_pose_transform(&bone, x, y, rotation, scale_x, scale_y)
        .map_err(|error| error.to_string())?;
    asset.skel.update_world_transform();
    let batches = crate::preview::sample_frame(asset);
    let bones = collect_bones(asset, &session.bone_colors);
    session.last_batches = batches.clone();
    Ok(ScrubFrame { batches, bones })
}

pub fn preview_pose_bone_transforms(
    input: String,
    atlas: Option<String>,
    animation: Option<String>,
    time: Option<f32>,
    transforms: Vec<BonePoseTransformSpec>,
    state: &Mutex<GuiSession>,
) -> Result<ScrubFrame, String> {
    if transforms.is_empty() {
        return Err("Chưa có bone nào để preview Transform.".to_owned());
    }
    for t in &transforms {
        if ![t.x, t.y, t.rotation, t.scale_x, t.scale_y]
            .into_iter()
            .all(f32::is_finite)
        {
            return Err("Bone transform phải chứa các giá trị hữu hạn.".to_owned());
        }
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data loaded.".to_owned())?;
    asset.skel.set_to_setup_pose();
    if !session.active_skins.is_empty() {
        let skin_refs: Vec<&str> = session.active_skins.iter().map(|s| s.as_str()).collect();
        let _ = asset.skel.set_skins(&skin_refs);
    }
    if let (Some(anim_name), Some(t)) = (animation.as_deref(), time) {
        if !anim_name.is_empty() && t.is_finite() {
            asset
                .anim
                .set_time(&asset.skel, anim_name, t.max(0.0))
                .map_err(|e| e.to_string())?;
        }
    }
    for item in &transforms {
        asset
            .skel
            .set_bone_pose_transform(
                &item.bone,
                item.x,
                item.y,
                item.rotation,
                item.scale_x,
                item.scale_y,
            )
            .map_err(|error| error.to_string())?;
    }
    asset.skel.update_world_transform();
    let batches = crate::preview::sample_frame(asset);
    let bones = collect_bones(asset, &session.bone_colors);
    session.last_batches = batches.clone();
    Ok(ScrubFrame { batches, bones })
}

pub fn edit_bone_structure(
    input: String,
    atlas: Option<String>,
    operation: String,
    name: String,
    parent: Option<String>,
    x: f32,
    y: f32,
    rotation: f32,
    length: f32,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if ![x, y, rotation, length].into_iter().all(f32::is_finite) {
        return Err("Giá trị bone phải là số hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match operation.as_str() {
        "create" => create_json_bone(doc, &name, parent.as_deref(), x, y, rotation, length),
        "delete" => match ver {
            SpineVersion::V38 => crate::pipeline::v38::delete_bone(doc, &name),
            SpineVersion::V41 => crate::pipeline::v41::delete_bone(doc, &name),
            SpineVersion::V43 => crate::pipeline::v43::delete_bone(doc, &name),
        },
        _ => Err(format!("Thao tác bone không hỗ trợ: {operation}")),
    })?;
    Ok(session_summary(&session, input))
}

pub fn edit_constraint_structure(
    input: String,
    atlas: Option<String>,
    operation: String,
    kind: String,
    name: String,
    bone: String,
    target: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match operation.as_str() {
        "create" => match ver {
            SpineVersion::V38 => create_json_constraint(doc, &kind, &name, &bone, &target),
            SpineVersion::V41 => {
                crate::pipeline::v41::create_constraint(doc, &kind, &name, &bone, &target)
            }
            SpineVersion::V43 => {
                crate::pipeline::v43::create_constraint(doc, &kind, &name, &bone, &target)
            }
        },
        "delete" => match ver {
            SpineVersion::V38 => delete_json_constraint(doc, &kind, &name),
            SpineVersion::V41 => crate::pipeline::v41::delete_constraint(doc, &kind, &name),
            SpineVersion::V43 => crate::pipeline::v43::delete_constraint(doc, &kind, &name),
        },
        _ => Err(format!("Thao tác constraint không hỗ trợ: {operation}")),
    })?;
    Ok(session_summary(&session, input))
}

pub fn apply_slot_edit(
    input: String,
    atlas: Option<String>,
    slot: String,
    color: [f32; 4],
    attachment: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    require_json_source(&session)?;
    let asset = session.asset.as_ref().expect("session was loaded");
    if !session.active_skins.is_empty() {
        let skin_refs: Vec<&str> = session.active_skins.iter().map(|s| s.as_str()).collect();
        let _ = asset.skel.set_skins(&skin_refs);
    }
    editor::set_slot_color(asset, &slot, color[0], color[1], color[2], color[3])
        .map_err(|error| error.to_string())?;
    editor::set_slot_attachment(asset, &slot, attachment.as_deref())
        .map_err(|error| error.to_string())?;

    push_undo(&mut session);
    match session.source_version {
        SpineVersion::V41 => {
            if let Some(v41_doc) = session.source_v41_json.as_mut() {
                set_json_slot(v41_doc, &slot, color, attachment.as_deref())?;
                session.source_edited = true;
            }
        }
        SpineVersion::V43 => {
            if let Some(v43_doc) = session.source_v43_json.as_mut() {
                set_json_slot(v43_doc, &slot, color, attachment.as_deref())?;
            }
            if let Some(source_json) = session.source_json.as_mut() {
                set_json_slot(source_json, &slot, color, attachment.as_deref())?;
                session.source_edited = true;
            }
        }
        SpineVersion::V38 => {
            if let Some(source_json) = session.source_json.as_mut() {
                set_json_slot(source_json, &slot, color, attachment.as_deref())?;
                session.source_edited = true;
            }
        }
    }
    Ok(session_summary(&session, input))
}

pub fn reorder_draw_order(
    input: String,
    atlas: Option<String>,
    ordered_slots: Vec<String>,
    animation: Option<String>,
    time: Option<f32>,
    keyframe_mode: Option<bool>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let is_keyframe = keyframe_mode.unwrap_or(false);
    update_versioned_json(&mut session, &input, |_ver, doc| {
        set_json_draw_order(
            doc,
            &ordered_slots,
            animation.as_deref(),
            time,
            is_keyframe,
        )
    })?;
    Ok(session_summary(&session, input))
}

pub fn upsert_slot_attachment_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    slot: String,
    time: f32,
    attachment: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !time.is_finite() || time < 0.0 {
        return Err("Keyframe time must be >= 0 and finite.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |_ver, doc| {
        set_json_slot_attachment_keyframe(doc, &animation, &slot, time, attachment.as_deref())
    })?;
    Ok(session_summary(&session, input))
}

pub fn apply_constraint_edit(
    input: String,
    atlas: Option<String>,
    kind: String,
    name: String,
    property: String,
    value: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => set_json_constraint(doc, &kind, &name, &property, &value),
        SpineVersion::V41 => {
            let parsed = parse_edit_value(&value)?;
            crate::pipeline::v41::set_constraint(doc, &kind, &name, &property, parsed)
        }
        SpineVersion::V43 => {
            let parsed = parse_edit_value(&value)?;
            crate::pipeline::v43::set_constraint(doc, &kind, &name, &property, parsed)
        }
    })?;
    Ok(session_summary(&session, input))
}

pub fn apply_mesh_vertex_edit(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    component_index: usize,
    value: f64,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !value.is_finite() {
        return Err("Giá trị vertex phải là số hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        set_json_mesh_vertex(json, &skin, &slot, &attachment, component_index, value)
    })?;
    Ok(session_summary(&session, input))
}

pub fn apply_mesh_vertex_transform(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    vertex_index: usize,
    x: f64,
    y: f64,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !x.is_finite() || !y.is_finite() {
        return Err("Mesh vertex phải chứa các giá trị hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        set_json_mesh_vertex_pair(json, &skin, &slot, &attachment, vertex_index, x, y)
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn apply_attachment_transform(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    dx: f64,
    dy: f64,
    d_rot: f64,
    scale_fx: f64,
    scale_fy: f64,
    pivot_x: Option<f64>,
    pivot_y: Option<f64>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if ![dx, dy, d_rot, scale_fx, scale_fy]
        .into_iter()
        .all(f64::is_finite)
        || pivot_x.is_some_and(|v| !v.is_finite())
        || pivot_y.is_some_and(|v| !v.is_finite())
    {
        return Err("Attachment transform phải chứa các giá trị hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_source_json(&mut session, &input, |json| {
        transform_json_attachment(
            json,
            &skin,
            &slot,
            &attachment,
            dx,
            dy,
            d_rot,
            scale_fx,
            scale_fy,
            pivot_x.zip(pivot_y),
        )
    })?;
    Ok(session_summary(&session, input))
}

pub fn apply_keyframe_edit(
    input: String,
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    frame_index: usize,
    property: String,
    value: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => {
            set_json_keyframe(doc, &animation, &path, frame_index, &property, &value)
        }
        SpineVersion::V41 => {
            let parsed = parse_edit_value(&value)?;
            crate::pipeline::v41::set_keyframe(
                doc,
                &animation,
                &path,
                frame_index,
                &property,
                parsed,
            )
        }
        SpineVersion::V43 => {
            let parsed = parse_edit_value(&value)?;
            crate::pipeline::v43::set_keyframe(
                doc,
                &animation,
                &path,
                frame_index,
                &property,
                parsed,
            )
        }
    })?;
    Ok(session_summary(&session, input))
}

pub fn apply_keyframes_curve(
    input: String,
    atlas: Option<String>,
    animation: String,
    items: Vec<KeyframeCurveSpec>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if items.is_empty() {
        return Err("Chưa có keyframe nào để cập nhật curve.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => set_json_keyframes_curve(doc, &animation, &items),
        SpineVersion::V41 => crate::pipeline::v41::set_keyframes_curve(doc, &animation, &items),
        SpineVersion::V43 => crate::pipeline::v43::set_keyframes_curve(doc, &animation, &items),
    })?;
    Ok(session_summary(&session, input))
}

pub fn preview_keyframes_curve(
    input: String,
    atlas: Option<String>,
    animation: String,
    time: f32,
    items: Vec<KeyframeCurveSpec>,
    state: &Mutex<GuiSession>,
) -> Result<ScrubFrame, String> {
    if !time.is_finite() {
        return Err("Thời gian frame phải là số hữu hạn.".to_owned());
    }
    if items.is_empty() {
        return Err("Chưa có keyframe nào để preview curve.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let atlas_path = session
        .atlas
        .as_deref()
        .ok_or_else(|| "Please select a .atlas file.".to_owned())?;
    let mut temp_doc = session
        .active_native_doc()
        .cloned()
        .ok_or_else(|| "File .skel đang ở chế độ chỉ xem; chỉnh sửa cần file .json.".to_owned())?;
    let asset = match session.source_version {
        SpineVersion::V38 => {
            set_json_keyframes_curve(&mut temp_doc, &animation, &items)?;
            load_asset_from_json_value(atlas_path, &temp_doc, &session.active_skins)?
        }
        SpineVersion::V41 => {
            crate::pipeline::v41::set_keyframes_curve(&mut temp_doc, &animation, &items)?;
            load_asset_v41_from_internal_json(
                atlas_path,
                &temp_doc,
                &session.active_skins,
                session.source_version_label.clone(),
            )?
        }
        SpineVersion::V43 => {
            crate::pipeline::v43::set_keyframes_curve(&mut temp_doc, &animation, &items)?;
            let preview_38 = codec_v43::convert_43_to_38(&temp_doc);
            load_asset_from_json_value(atlas_path, &preview_38, &session.active_skins)?
        }
    };
    asset
        .anim
        .set_time(&asset.skel, &animation, time.max(0.0))
        .map_err(|e| e.to_string())?;
    let batches = crate::preview::sample_frame(&asset);
    let bones = collect_bones(&asset, &session.bone_colors);
    session.last_batches = batches.clone();
    Ok(ScrubFrame { batches, bones })
}

pub fn upsert_bone_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    bone: String,
    property: String,
    time: f32,
    angle: Option<f32>,
    x: Option<f32>,
    y: Option<f32>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !time.is_finite() || time < 0.0 {
        return Err("Keyframe time must be >= 0 and finite.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => {
            upsert_json_bone_keyframe(doc, &animation, &bone, &property, time, angle, x, y)
        }
        SpineVersion::V41 => crate::pipeline::v41::upsert_bone_keyframe_with_curve(
            doc, &animation, &bone, &property, time, angle, x, y, None,
        ),
        SpineVersion::V43 => crate::pipeline::v43::upsert_bone_keyframe_with_curve(
            doc, &animation, &bone, &property, time, angle, x, y, None,
        ),
    })?;
    Ok(session_summary(&session, input))
}

pub fn upsert_bone_keyframes(
    input: String,
    atlas: Option<String>,
    animation: String,
    items: Vec<BoneKeyframeUpsertSpec>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if items.is_empty() {
        return Err("Chưa có keyframe nào để lưu.".to_owned());
    }
    for item in &items {
        if !item.time.is_finite() || item.time < 0.0 {
            return Err("Keyframe time must be >= 0 and finite.".to_owned());
        }
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| {
        for item in &items {
            match ver {
                SpineVersion::V38 => upsert_json_bone_keyframe_with_curve(
                    doc,
                    &animation,
                    &item.bone,
                    &item.property,
                    item.time,
                    item.angle,
                    item.x,
                    item.y,
                    item.default_curve.as_ref(),
                )?,
                SpineVersion::V41 => crate::pipeline::v41::upsert_bone_keyframe_with_curve(
                    doc,
                    &animation,
                    &item.bone,
                    &item.property,
                    item.time,
                    item.angle,
                    item.x,
                    item.y,
                    item.default_curve.as_ref(),
                )?,
                SpineVersion::V43 => crate::pipeline::v43::upsert_bone_keyframe_with_curve(
                    doc,
                    &animation,
                    &item.bone,
                    &item.property,
                    item.time,
                    item.angle,
                    item.x,
                    item.y,
                    item.default_curve.as_ref(),
                )?,
            }
        }
        Ok(())
    })?;
    Ok(session_summary(&session, input))
}

pub fn delete_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    frame_index: usize,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => delete_json_keyframe(doc, &animation, &path, frame_index),
        SpineVersion::V41 => crate::pipeline::v41::delete_keyframes(
            doc,
            &animation,
            &[KeyframeDeleteSpec { path, frame_index }],
        ),
        SpineVersion::V43 => crate::pipeline::v43::delete_keyframes(
            doc,
            &animation,
            &[KeyframeDeleteSpec { path, frame_index }],
        ),
    })?;
    Ok(session_summary(&session, input))
}

pub fn move_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    frame_index: usize,
    new_time: f32,
    state: &Mutex<GuiSession>,
) -> Result<MoveKeyframeResponse, String> {
    if !new_time.is_finite() || new_time < 0.0 {
        return Err("Keyframe time must be >= 0 and finite.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let mut new_index = frame_index;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => {
            new_index = move_json_keyframe(doc, &animation, &path, frame_index, new_time)?;
            Ok(())
        }
        SpineVersion::V41 => {
            let moved = crate::pipeline::v41::move_keyframes(
                doc,
                &animation,
                &[KeyframeMoveSpec {
                    path,
                    frame_index,
                    new_time,
                }],
            )?;
            if let Some(m) = moved.first() {
                new_index = m.frame_index;
            }
            Ok(())
        }
        SpineVersion::V43 => {
            let moved = crate::pipeline::v43::move_keyframes(
                doc,
                &animation,
                &[KeyframeMoveSpec {
                    path,
                    frame_index,
                    new_time,
                }],
            )?;
            if let Some(m) = moved.first() {
                new_index = m.frame_index;
            }
            Ok(())
        }
    })?;
    Ok(MoveKeyframeResponse {
        summary: session_summary(&session, input),
        frame_index: new_index,
    })
}

pub fn start_preview(
    input: String,
    atlas: Option<String>,
    animation: String,
    looping: bool,
    start_time: Option<f32>,
    state: &Mutex<GuiSession>,
) -> Result<PreviewFrame, String> {
    start_preview_opts(input, atlas, animation, looping, start_time, true, state)
}

pub fn start_preview_opts(
    input: String,
    atlas: Option<String>,
    animation: String,
    looping: bool,
    start_time: Option<f32>,
    include_textures: bool,
    state: &Mutex<GuiSession>,
) -> Result<PreviewFrame, String> {
    let t = start_time.unwrap_or(0.0);
    if !t.is_finite() {
        return Err("Thời gian bắt đầu phát không hợp lệ.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let (batches, bones, page_paths) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "No Spine data loaded.".to_owned())?;
        asset.skel.set_to_setup_pose();
        if !session.active_skins.is_empty() {
            let skin_refs: Vec<&str> = session.active_skins.iter().map(|s| s.as_str()).collect();
            let _ = asset.skel.set_skins(&skin_refs);
        }
        asset
            .anim
            .set_animation_at(&asset.skel, &animation, looping, t.max(0.0))
            .map_err(|error| error.to_string())?;
        let page_paths = if include_textures {
            asset.data.atlas_page_paths()
        } else {
            Vec::new()
        };
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
            page_paths,
        )
    };
    let textures = if include_textures {
        load_preview_textures_cached(&mut session, &page_paths)?
    } else {
        Vec::new()
    };
    session.last_batches = batches.clone();
    Ok(PreviewFrame {
        batches,
        textures,
        bones,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn auto_mesh_attachment(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    detail: Option<i32>,
    concavity: Option<i32>,
    refinement: Option<i32>,
    alpha_thresh: Option<i32>,
    padding: Option<i32>,
    include_optional_fields: Option<bool>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let params = crate::auto_mesh::AutoMeshParams {
        detail: detail.unwrap_or(100),
        concavity: concavity.unwrap_or(20),
        refinement: refinement.unwrap_or(50),
        alpha_thresh: alpha_thresh.unwrap_or(8),
        padding: padding.unwrap_or(1),
        include_optional_fields: include_optional_fields.unwrap_or(false),
    };
    let (region, page_path, old_att) = {
        let json = session.active_native_doc().ok_or_else(|| {
            "File .skel đang ở chế độ chỉ xem; chỉnh sửa cần file .json.".to_owned()
        })?;
        let att_val = get_json_attachment(json, &skin, &slot, &attachment)?;
        let att_obj = att_val
            .as_object()
            .ok_or_else(|| "Attachment không hợp lệ.".to_owned())?;
        let region_key = crate::pipeline::validate_auto_mesh_target(att_obj, &attachment)?;
        let asset = session.asset.as_ref().expect("session was loaded");
        let region = asset.data.find_region(&region_key).ok_or_else(|| {
            format!(
                "Không tìm thấy region `{region_key}` trong atlas cho attachment `{attachment}`."
            )
        })?;
        let page_paths = asset.data.atlas_page_paths();
        let page_path = page_paths
            .get(region.page_index)
            .cloned()
            .ok_or_else(|| format!("Không tìm thấy trang PNG atlas #{}.", region.page_index))?;
        (region, page_path, att_val.clone())
    };

    let (w, h, alpha) = crate::auto_mesh::extract_region_alpha_from_page(&page_path, &region)?;
    let mesh_val = crate::auto_mesh::generate_mesh_from_alpha(w, h, &alpha, Some(&old_att), params);
    update_versioned_json(&mut session, &input, |ver, doc| {
        set_json_attachment_auto_mesh_for_version(
            ver,
            doc,
            &skin,
            &slot,
            &attachment,
            mesh_val,
            &old_att,
        )
    })?;
    Ok(session_summary(&session, input))
}

pub fn remove_attachment_mesh(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let (img_w, img_h) = {
        let json = session.active_native_doc().ok_or_else(|| {
            "File .skel đang ở chế độ chỉ xem; chỉnh sửa cần file .json.".to_owned()
        })?;
        let att_val = get_json_attachment(json, &skin, &slot, &attachment)?;
        let att_obj = att_val
            .as_object()
            .ok_or_else(|| "Attachment không phải object hợp lệ.".to_owned())?;
        let dependents =
            crate::pipeline::find_dependent_linked_meshes(json, &skin, &slot, &attachment);
        if !dependents.is_empty() {
            let names: Vec<String> = dependents
                .into_iter()
                .map(|(sk, sl, ak)| format!("{sk}/{sl}/{ak}"))
                .collect();
            return Err(format!(
                "Không thể Xóa Mesh `{attachment}` vì đang được linkedmesh tham chiếu: {}.",
                names.join(", ")
            ));
        }
        let region_key = crate::pipeline::effective_region_name(&attachment, att_obj);
        let asset = session.asset.as_ref().expect("session was loaded");
        asset
            .data
            .find_region(&region_key)
            .map(|r| {
                (
                    r.original_width.max(r.width).max(1) as u32,
                    r.original_height.max(r.height).max(1) as u32,
                )
            })
            .unwrap_or((100, 100))
    };
    update_versioned_json(&mut session, &input, |ver, doc| {
        remove_json_attachment_mesh_for_version(ver, doc, &skin, &slot, &attachment, img_w, img_h)
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn edit_mesh_topology(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    operation: String,
    params: MeshTopologyParams,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let op = operation.trim().to_ascii_lowercase();
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;

    let (img_w, img_h) = {
        let json = session.active_native_doc().ok_or_else(|| {
            "This file is read-only; editing mesh topology requires editable JSON data.".to_owned()
        })?;
        let att_val = get_json_attachment(json, &skin, &slot, &attachment)?;
        let att_obj = att_val
            .as_object()
            .ok_or_else(|| "Attachment is not a valid JSON object.".to_owned())?;
        let region_key = crate::pipeline::effective_region_name(&attachment, att_obj);
        let asset = session.asset.as_ref().expect("session was loaded");
        asset
            .data
            .find_region(&region_key)
            .map(|r| {
                (
                    r.original_width.max(r.width).max(1) as u32,
                    r.original_height.max(r.height).max(1) as u32,
                )
            })
            .unwrap_or((100, 100))
    };

    update_versioned_json(&mut session, &input, |ver, doc| match op.as_str() {
        "create_vertex" => {
            let x = params.x.ok_or_else(|| "Missing vertex x coordinate.".to_owned())?;
            let y = params.y.ok_or_else(|| "Missing vertex y coordinate.".to_owned())?;
            if !x.is_finite() || !y.is_finite() {
                return Err("Vertex coordinates must be finite.".to_owned());
            }
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_create_vertex(
                att,
                x,
                y,
                params.hull_edge_index,
                params.connect_from,
            )?;
            prune_deform_timelines_for_version(ver, doc, &skin, &slot, &attachment);
            Ok(())
        }
        "create_edge" => {
            let v0 = params.v0.ok_or_else(|| "Missing edge start vertex v0.".to_owned())?;
            let v1 = params.v1.ok_or_else(|| "Missing edge end vertex v1.".to_owned())?;
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_create_edge(att, v0, v1)
        }
        "delete_edge" => {
            let v0 = params.v0.ok_or_else(|| "Missing edge start vertex v0.".to_owned())?;
            let v1 = params.v1.ok_or_else(|| "Missing edge end vertex v1.".to_owned())?;
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_delete_edge(att, v0, v1)
        }
        "delete_vertices" => {
            if params.indices.is_empty() {
                return Err("No vertex indices provided for deletion.".to_owned());
            }
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_delete_vertices(att, &params.indices)?;
            prune_deform_timelines_for_version(ver, doc, &skin, &slot, &attachment);
            Ok(())
        }
        "modify_vertices" => {
            if params.moves.is_empty() {
                return Err("No vertex moves provided.".to_owned());
            }
            let mut moves = Vec::with_capacity(params.moves.len());
            for m in &params.moves {
                if !m.x.is_finite() || !m.y.is_finite() {
                    return Err("Vertex coordinates must be finite.".to_owned());
                }
                moves.push((m.index, m.x, m.y));
            }
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_modify_vertices(att, &moves, params.deformed)
        }
        "generate_grid" => {
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            crate::auto_mesh::mesh_generate_grid(att, params.density.unwrap_or(50))?;
            prune_deform_timelines_for_version(ver, doc, &skin, &slot, &attachment);
            Ok(())
        }
        "reset_quad" => {
            let old_att = get_json_attachment(doc, &skin, &slot, &attachment)?.clone();
            let quad = crate::auto_mesh::reset_mesh_to_quad(&old_att, img_w, img_h);
            let att = get_json_attachment_mut(doc, &skin, &slot, &attachment)?;
            *att = quad;
            prune_deform_timelines_for_version(ver, doc, &skin, &slot, &attachment);
            Ok(())
        }
        "create_linked_mesh" => {
            let new_name = params
                .new_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Please enter a name for the new Linked Mesh.".to_owned())?
                .to_owned();
            let target_skin = params
                .target_skin
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&skin)
                .to_owned();
            let inherit_deform = params.inherit_deform.unwrap_or(true);
            // Validate parent is a mesh (or resolve its parent if it is already linked)
            let parent_att = get_json_attachment(doc, &skin, &slot, &attachment)?;
            let parent_obj = parent_att
                .as_object()
                .ok_or_else(|| "Parent attachment is not a valid object.".to_owned())?;
            let parent_type = parent_obj.get("type").and_then(serde_json::Value::as_str);
            let (root_parent_name, root_parent_skin) = if parent_type == Some("linkedmesh") {
                let p_name = parent_obj
                    .get("parent")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(&attachment)
                    .to_owned();
                let p_skin = parent_obj
                    .get("skin")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or(&skin)
                    .to_owned();
                (p_name, p_skin)
            } else if parent_type == Some("mesh")
                || (parent_obj.contains_key("vertices") && parent_obj.contains_key("triangles"))
            {
                (attachment.clone(), skin.clone())
            } else {
                return Err("Linked meshes can only be created from a mesh attachment.".to_owned());
            };
            let effective_path = params
                .path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| {
                    let parent_region = crate::pipeline::effective_region_name(&attachment, parent_obj);
                    if parent_region != new_name {
                        Some(parent_region)
                    } else {
                        None
                    }
                });
            let linked_val = crate::auto_mesh::build_linked_mesh_json(
                &root_parent_name,
                &root_parent_skin,
                &target_skin,
                inherit_deform,
                effective_path.as_deref(),
            );
            let target_att_map = find_skin_attachments_mut(doc, &target_skin)?
                .as_object_mut()
                .ok_or_else(|| format!("Skin `{target_skin}` attachment map is invalid."))?;
            let slot_entry = target_att_map
                .entry(slot.clone())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
            let slot_obj = slot_entry
                .as_object_mut()
                .ok_or_else(|| format!("Slot `{slot}` in skin `{target_skin}` is invalid."))?;
            if slot_obj.contains_key(&new_name) {
                return Err(format!(
                    "Attachment `{new_name}` already exists in slot `{slot}` (skin `{target_skin}`)."
                ));
            }
            slot_obj.insert(new_name, linked_val);
            Ok(())
        }
        other => Err(format!("Unknown mesh topology operation `{other}`.")),
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
pub fn upsert_deform_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    skin: String,
    slot: String,
    attachment: String,
    time: f32,
    vertices: Vec<[f64; 2]>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if !time.is_finite() || time < 0.0 {
        return Err("Deform keyframe time must be >= 0 and finite.".to_owned());
    }
    if vertices.is_empty() {
        return Err("Deform vertices cannot be empty.".to_owned());
    }
    for v in &vertices {
        if !v[0].is_finite() || !v[1].is_finite() {
            return Err("Deform vertex coordinates must be finite.".to_owned());
        }
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| {
        upsert_json_deform_keyframe(ver, doc, &animation, &skin, &slot, &attachment, time, &vertices)
    })?;
    Ok(session_summary(&session, input))
}

#[allow(clippy::too_many_arguments)]
fn upsert_json_deform_keyframe(
    ver: SpineVersion,
    json: &mut serde_json::Value,
    animation: &str,
    skin: &str,
    slot: &str,
    attachment: &str,
    time: f32,
    deformed_verts: &[[f64; 2]],
) -> Result<(), String> {
    // Resolve setup vertices (follow parent if linkedmesh)
    let setup_verts: Vec<f64> = {
        let att = get_json_attachment(json, skin, slot, attachment)?;
        let obj = att
            .as_object()
            .ok_or_else(|| "Attachment is not a valid object.".to_owned())?;
        let target_att = if obj.get("type").and_then(serde_json::Value::as_str) == Some("linkedmesh")
        {
            let p_name = obj
                .get("parent")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| "Linked mesh missing parent.".to_owned())?;
            let p_skin = obj
                .get("skin")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(skin);
            get_json_attachment(json, p_skin, slot, p_name)?
        } else {
            att
        };
        let t_obj = target_att
            .as_object()
            .ok_or_else(|| "Target mesh is not a valid object.".to_owned())?;
        if crate::auto_mesh::is_weighted_mesh_obj(t_obj) {
            return Err("Deform keyframing on weighted meshes is not yet supported.".to_owned());
        }
        t_obj
            .get("vertices")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "Mesh has no vertices.".to_owned())?
            .iter()
            .map(|v| v.as_f64().unwrap_or(0.0))
            .collect()
    };

    if setup_verts.len() != deformed_verts.len() * 2 {
        return Err(format!(
            "Deform vertex count mismatch: expected {} vertices, got {}.",
            setup_verts.len() / 2,
            deformed_verts.len()
        ));
    }

    let mut deltas = Vec::with_capacity(setup_verts.len());
    for (i, v) in deformed_verts.iter().enumerate() {
        let dx = ((v[0] - setup_verts[i * 2]) * 100.0).round() / 100.0;
        let dy = ((v[1] - setup_verts[i * 2 + 1]) * 100.0).round() / 100.0;
        deltas.push(if dx.abs() < 1e-4 { 0.0 } else { dx });
        deltas.push(if dy.abs() < 1e-4 { 0.0 } else { dy });
    }

    let first_nz = deltas.iter().position(|d| d.abs() >= 1e-4);
    let last_nz = deltas.iter().rposition(|d| d.abs() >= 1e-4);

    let target_time = round_key_time(time);
    let mut kf = serde_json::Map::new();
    kf.insert("time".to_owned(), serde_json::Value::from(target_time));
    if let (Some(start), Some(end)) = (first_nz, last_nz) {
        if start > 0 {
            kf.insert("offset".to_owned(), serde_json::Value::from(start));
        }
        kf.insert(
            "vertices".to_owned(),
            serde_json::Value::Array(
                deltas[start..=end]
                    .iter()
                    .map(|&d| serde_json::Value::from(d))
                    .collect(),
            ),
        );
    }

    let anims = json
        .as_object_mut()
        .ok_or_else(|| "Skeleton JSON root is not an object.".to_owned())?
        .entry("animations".to_owned())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
        .as_object_mut()
        .ok_or_else(|| "`animations` is not an object.".to_owned())?;
    let anim = anims
        .entry(animation.to_owned())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
        .as_object_mut()
        .ok_or_else(|| format!("Animation `{animation}` is not an object."))?;

    let frames = match ver {
        SpineVersion::V38 => {
            let deform_root = anim
                .entry("deform".to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "`deform` is not an object.".to_owned())?;
            let skin_map = deform_root
                .entry(skin.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "Deform skin map is not an object.".to_owned())?;
            let slot_map = skin_map
                .entry(slot.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "Deform slot map is not an object.".to_owned())?;
            slot_map
                .entry(attachment.to_owned())
                .or_insert_with(|| serde_json::Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or_else(|| "Deform timeline is not an array.".to_owned())?
        }
        SpineVersion::V41 | SpineVersion::V43 => {
            let att_root = anim
                .entry("attachments".to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "`attachments` is not an object.".to_owned())?;
            let skin_map = att_root
                .entry(skin.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "Attachments skin map is not an object.".to_owned())?;
            let slot_map = skin_map
                .entry(slot.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "Attachments slot map is not an object.".to_owned())?;
            let att_map = slot_map
                .entry(attachment.to_owned())
                .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
                .as_object_mut()
                .ok_or_else(|| "Attachment deform map is not an object.".to_owned())?;
            att_map
                .entry("deform".to_owned())
                .or_insert_with(|| serde_json::Value::Array(Vec::new()))
                .as_array_mut()
                .ok_or_else(|| "Deform timeline is not an array.".to_owned())?
        }
    };

    // Preserve existing curve if replacing a keyframe at the same time
    if let Some(existing) = frames
        .iter()
        .find(|f| (frame_time_of(f) - target_time).abs() <= 0.0005)
    {
        for key in ["curve", "c2", "c3", "c4"] {
            if let Some(v) = existing.get(key) {
                kf.insert(key.to_owned(), v.clone());
            }
        }
    }
    frames.retain(|f| (frame_time_of(f) - target_time).abs() > 0.0005);
    let pos = frames
        .iter()
        .position(|f| frame_time_of(f) > target_time)
        .unwrap_or(frames.len());
    frames.insert(pos, serde_json::Value::Object(kf));
    Ok(())
}

pub fn workspace_frame(
    input: String,
    atlas: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<PreviewFrame, String> {
    workspace_frame_opts(input, atlas, true, state)
}

pub fn workspace_frame_opts(
    input: String,
    atlas: Option<String>,
    include_textures: bool,
    state: &Mutex<GuiSession>,
) -> Result<PreviewFrame, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let (batches, bones, page_paths) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "No Spine data loaded.".to_owned())?;
        asset.skel.set_to_setup_pose();
        if !session.active_skins.is_empty() {
            let skin_refs: Vec<&str> = session.active_skins.iter().map(|s| s.as_str()).collect();
            let _ = asset.skel.set_skins(&skin_refs);
        }
        asset.skel.update_world_transform();
        let page_paths = if include_textures {
            asset.data.atlas_page_paths()
        } else {
            Vec::new()
        };
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
            page_paths,
        )
    };
    let textures = if include_textures {
        load_preview_textures_cached(&mut session, &page_paths)?
    } else {
        Vec::new()
    };
    session.last_batches = batches.clone();
    Ok(PreviewFrame {
        batches,
        textures,
        bones,
    })
}

#[derive(Serialize)]
pub struct ScrubFrame {
    batches: Vec<RenderBatch>,
    bones: Vec<BoneInfo>,
}

pub fn next_preview_frame(delta: f32, state: &Mutex<GuiSession>) -> Result<ScrubFrame, String> {
    if !delta.is_finite() {
        return Err("Frame duration must be finite.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    let (batches, bones) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "Please load a skeleton and select an animation first.".to_owned())?;
        editor::step(asset, delta.clamp(0.0, 0.1));
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
        )
    };
    session.last_batches = batches.clone();
    Ok(ScrubFrame { batches, bones })
}

pub fn seek_animation(
    animation: String,
    time: f32,
    state: &Mutex<GuiSession>,
) -> Result<ScrubFrame, String> {
    if !time.is_finite() {
        return Err("Thời gian frame phải là số hữu hạn.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    let (batches, bones) = {
        let asset = session
            .asset
            .as_ref()
            .ok_or_else(|| "Please load a skeleton and select an animation first.".to_owned())?;
        if !session.active_skins.is_empty() {
            let skin_refs: Vec<&str> = session.active_skins.iter().map(|s| s.as_str()).collect();
            let _ = asset.skel.set_skins(&skin_refs);
        }
        asset
            .anim
            .set_time(&asset.skel, &animation, time.max(0.0))
            .map_err(|e| e.to_string())?;
        (
            crate::preview::sample_frame(asset),
            collect_bones(asset, &session.bone_colors),
        )
    };
    session.last_batches = batches.clone();
    Ok(ScrubFrame { batches, bones })
}

pub fn set_active_skins(
    input: String,
    atlas: Option<String>,
    skin_names: Vec<String>,
    reapply_animation: Option<bool>,
    state: &Mutex<GuiSession>,
) -> Result<PreviewFrame, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    session.active_skins = skin_names.clone();
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "Please load a skeleton and select a skin first.".to_owned())?;
    let frame = {
        let skin_refs: Vec<&str> = skin_names.iter().map(|s| s.as_str()).collect();
        asset
            .skel
            .set_skins(&skin_refs)
            .map_err(|e| e.to_string())?;
        if reapply_animation.unwrap_or(false) {
            asset.anim.apply(&asset.skel);
            asset.skel.update_world_transform();
        }
        preview_frame(asset, false, &session.bone_colors)?
    };
    session.last_batches = frame.batches.clone();
    Ok(frame)
}

pub fn undo_spine(
    input: String,
    atlas: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let prev_doc = session
        .undo_stack
        .pop()
        .ok_or_else(|| "Nothing to undo.".to_owned())?;
    let current = match session.source_version {
        SpineVersion::V43 => session.source_v43_json.take(),
        SpineVersion::V41 => session.source_v41_json.take(),
        SpineVersion::V38 => session.source_json.take(),
    };
    if let Some(cur) = current {
        session.redo_stack.push(cur);
    }
    apply_raw_json(&mut session, &input, prev_doc)?;
    Ok(session_summary(&session, input))
}

pub fn redo_spine(
    input: String,
    atlas: Option<String>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let next_doc = session
        .redo_stack
        .pop()
        .ok_or_else(|| "Nothing to redo.".to_owned())?;
    let current = match session.source_version {
        SpineVersion::V43 => session.source_v43_json.take(),
        SpineVersion::V41 => session.source_v41_json.take(),
        SpineVersion::V38 => session.source_json.take(),
    };
    if let Some(cur) = current {
        session.undo_stack.push(cur);
    }
    apply_raw_json(&mut session, &input, next_doc)?;
    Ok(session_summary(&session, input))
}

pub fn delete_keyframes(
    input: String,
    atlas: Option<String>,
    animation: String,
    items: Vec<KeyframeDeleteSpec>,
    state: &Mutex<GuiSession>,
) -> Result<SpineSummary, String> {
    if items.is_empty() {
        return Err("No keyframes selected to delete.".to_owned());
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    update_versioned_json(&mut session, &input, |ver, doc| match ver {
        SpineVersion::V38 => delete_json_keyframes(doc, &animation, &items),
        SpineVersion::V41 => crate::pipeline::v41::delete_keyframes(doc, &animation, &items),
        SpineVersion::V43 => crate::pipeline::v43::delete_keyframes(doc, &animation, &items),
    })?;
    Ok(session_summary(&session, input))
}

pub fn move_keyframes(
    input: String,
    atlas: Option<String>,
    animation: String,
    moves: Vec<KeyframeMoveSpec>,
    state: &Mutex<GuiSession>,
) -> Result<MoveKeyframesResponse, String> {
    if moves.is_empty() {
        return Err("No keyframes to move.".to_owned());
    }
    for m in &moves {
        if !m.new_time.is_finite() || m.new_time < 0.0 {
            return Err("Keyframe time must be >= 0 and finite.".to_owned());
        }
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let mut moved = Vec::new();
    update_versioned_json(&mut session, &input, |ver, doc| {
        moved = match ver {
            SpineVersion::V38 => move_json_keyframes(doc, &animation, &moves)?,
            SpineVersion::V41 => crate::pipeline::v41::move_keyframes(doc, &animation, &moves)?,
            SpineVersion::V43 => crate::pipeline::v43::move_keyframes(doc, &animation, &moves)?,
        };
        Ok(())
    })?;
    Ok(MoveKeyframesResponse {
        summary: session_summary(&session, input),
        moved,
    })
}

pub fn edit_graph_keyframes(
    input: String,
    atlas: Option<String>,
    animation: String,
    edits: Vec<GraphKeyframeEditSpec>,
    state: &Mutex<GuiSession>,
) -> Result<MoveKeyframesResponse, String> {
    if edits.is_empty() {
        return Err("No keyframes specified to edit.".to_owned());
    }
    for e in &edits {
        if let Some(t) = e.new_time {
            if !t.is_finite() || t < 0.0 {
                return Err("Keyframe time must be >= 0 and finite.".to_owned());
            }
        }
        if let Some(v) = e.new_value {
            if !v.is_finite() {
                return Err("Keyframe value must be finite.".to_owned());
            }
        }
    }
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    ensure_session(&mut session, &input, atlas.as_deref())?;
    let mut moved = Vec::new();
    update_versioned_json(&mut session, &input, |ver, doc| {
        moved = edit_json_graph_keyframes(ver, doc, &animation, &edits)?;
        Ok(())
    })?;
    Ok(MoveKeyframesResponse {
        summary: session_summary(&session, input),
        moved,
    })
}

fn edit_json_graph_keyframes(
    ver: SpineVersion,
    json: &mut serde_json::Value,
    animation: &str,
    edits: &[GraphKeyframeEditSpec],
) -> Result<Vec<MovedKeyframeRef>, String> {
    let anim = json
        .get_mut("animations")
        .and_then(|animations| animations.get_mut(animation))
        .ok_or_else(|| format!("Animation `{animation}` not found."))?;

    #[allow(clippy::type_complexity)]
    let mut by_path: std::collections::BTreeMap<
        Vec<String>,
        std::collections::BTreeMap<usize, (Option<f64>, Vec<(String, f64)>)>,
    > = std::collections::BTreeMap::new();

    for e in edits {
        if e.path.is_empty() {
            return Err("Invalid timeline path.".to_owned());
        }
        let entry = by_path
            .entry(e.path.clone())
            .or_default()
            .entry(e.frame_index)
            .or_insert_with(|| (None, Vec::new()));
        if let Some(t) = e.new_time {
            entry.0 = Some(round_key_time(t));
        }
        if let (Some(field), Some(val)) = (e.field.as_deref(), e.new_value) {
            let prop = e.path.last().map(String::as_str).unwrap_or("");
            let resolved_field = match (ver, prop, field) {
                (SpineVersion::V38, "rotate", "value") => "angle",
                (SpineVersion::V41 | SpineVersion::V43, "rotate", "angle") => "value",
                _ => field,
            };
            entry.1.push((resolved_field.to_owned(), (val * 10000.0).round() / 10000.0));
        }
    }

    let mut result = Vec::new();
    for (path, idx_map) in by_path {
        let mut node = &mut *anim;
        for segment in &path {
            node = node
                .get_mut(segment)
                .ok_or_else(|| format!("Timeline path `{}` not found.", path.join(" / ")))?;
        }
        let frames = node
            .as_array_mut()
            .ok_or_else(|| "Timeline is not a valid keyframe array.".to_owned())?;

        for &idx in idx_map.keys() {
            if idx >= frames.len() {
                return Err(format!("Keyframe index {idx} out of bounds."));
            }
        }

        let mut extracted: Vec<(f64, serde_json::Value)> = Vec::with_capacity(idx_map.len());
        for (&idx, (new_time_opt, field_updates)) in idx_map.iter().rev() {
            let mut obj_val = frames.remove(idx);
            let target_time = new_time_opt.unwrap_or_else(|| frame_time_of(&obj_val));
            let obj = obj_val
                .as_object_mut()
                .ok_or_else(|| "Keyframe is not a valid object.".to_owned())?;
            if new_time_opt.is_some() {
                obj.insert("time".to_owned(), serde_json::Value::from(target_time));
            }
            for (k, v) in field_updates {
                obj.insert(k.clone(), serde_json::Value::from(*v));
            }
            extracted.push((target_time, obj_val));
        }
        extracted.reverse();

        let mut target_times: Vec<f64> = Vec::new();
        for (target_time, moved_val) in extracted {
            frames.retain(|frame| (frame_time_of(frame) - target_time).abs() > 0.0005);
            let insert_pos = frames
                .iter()
                .position(|frame| frame_time_of(frame) > target_time)
                .unwrap_or(frames.len());
            frames.insert(insert_pos, moved_val);
            if !target_times
                .iter()
                .any(|t: &f64| (*t - target_time).abs() <= 0.0005)
            {
                target_times.push(target_time);
            }
        }
        for target_time in target_times {
            if let Some(final_idx) = frames
                .iter()
                .position(|frame| (frame_time_of(frame) - target_time).abs() <= 0.0005)
            {
                result.push(MovedKeyframeRef {
                    path: path.clone(),
                    time: target_time as f32,
                    frame_index: final_idx,
                });
            }
        }
    }
    Ok(result)
}

fn parse_skel_bone_colors(bytes: &[u8]) -> Option<std::collections::HashMap<String, String>> {
    let mut colors = std::collections::HashMap::new();
    let mut offset = 0;

    let read_byte = |off: &mut usize| -> Option<u8> {
        if *off < bytes.len() {
            let b = bytes[*off];
            *off += 1;
            Some(b)
        } else {
            None
        }
    };

    let read_varint = |off: &mut usize, optimize_positive: bool| -> Option<i32> {
        let mut b = read_byte(off)? as i32;
        let mut result = b & 0x7F;
        if (b & 0x80) != 0 {
            b = read_byte(off)? as i32;
            result |= (b & 0x7F) << 7;
            if (b & 0x80) != 0 {
                b = read_byte(off)? as i32;
                result |= (b & 0x7F) << 14;
                if (b & 0x80) != 0 {
                    b = read_byte(off)? as i32;
                    result |= (b & 0x7F) << 21;
                    if (b & 0x80) != 0 {
                        b = read_byte(off)? as i32;
                        result |= (b & 0x7F) << 28;
                    }
                }
            }
        }
        if !optimize_positive {
            result = (result >> 1) ^ -(result & 1);
        }
        Some(result)
    };

    let read_string = |off: &mut usize| -> Option<String> {
        let len = read_varint(off, true)?;
        if len == 0 {
            return None;
        }
        let len = (len - 1) as usize;
        if *off + len <= bytes.len() {
            let s = String::from_utf8_lossy(&bytes[*off..*off + len]).into_owned();
            *off += len;
            Some(s)
        } else {
            None
        }
    };

    let read_float = |off: &mut usize| -> Option<f32> {
        if *off + 4 <= bytes.len() {
            let b = [
                bytes[*off],
                bytes[*off + 1],
                bytes[*off + 2],
                bytes[*off + 3],
            ];
            *off += 4;
            Some(f32::from_be_bytes(b))
        } else {
            None
        }
    };

    let read_int = |off: &mut usize| -> Option<u32> {
        if *off + 4 <= bytes.len() {
            let b = [
                bytes[*off],
                bytes[*off + 1],
                bytes[*off + 2],
                bytes[*off + 3],
            ];
            *off += 4;
            Some(u32::from_be_bytes(b))
        } else {
            None
        }
    };

    let read_bool = |off: &mut usize| -> Option<bool> { Some(read_byte(off)? != 0) };

    // Header: hash, version, x, y, width, height
    let _hash = read_string(&mut offset);
    let _version = read_string(&mut offset);
    let _ = read_float(&mut offset)?;
    let _ = read_float(&mut offset)?;
    let _ = read_float(&mut offset)?;
    let _ = read_float(&mut offset)?;

    let nonessential = read_bool(&mut offset)?;
    if nonessential {
        let _ = read_float(&mut offset)?;
        let _ = read_string(&mut offset);
        let _ = read_string(&mut offset);
    }

    let num_strings = read_varint(&mut offset, true)?;
    for _ in 0..num_strings {
        let _ = read_string(&mut offset);
    }

    let num_bones = read_varint(&mut offset, true)?;
    for i in 0..num_bones {
        let name = read_string(&mut offset)?;
        if i > 0 {
            let _ = read_varint(&mut offset, true)?;
        }
        let _ = read_float(&mut offset)?;
        let _ = read_float(&mut offset)?;
        let _ = read_float(&mut offset)?;
        let _ = read_float(&mut offset)?;
        let _ = read_float(&mut offset)?;
        let _ = read_float(&mut offset)?;
        let _ = read_float(&mut offset)?;
        let _ = read_float(&mut offset)?;
        let _ = read_varint(&mut offset, true)?;
        let _ = read_bool(&mut offset)?;
        if nonessential {
            if let Some(color_val) = read_int(&mut offset) {
                if color_val != 0 {
                    colors.insert(name, format!("{:08x}", color_val));
                }
            }
        }
    }

    Some(colors)
}

fn extract_bone_colors(
    source_json: Option<&serde_json::Value>,
    input_path: &Path,
) -> std::collections::HashMap<String, String> {
    let mut colors = std::collections::HashMap::new();
    if let Some(json) = source_json {
        if let Some(json_bones) = json.get("bones").and_then(|v| v.as_array()) {
            for jb in json_bones {
                if let (Some(name), Some(color_str)) = (
                    jb.get("name").and_then(serde_json::Value::as_str),
                    jb.get("color").and_then(serde_json::Value::as_str),
                ) {
                    colors.insert(name.to_owned(), color_str.to_owned());
                }
            }
        }
    } else if let Ok(bytes) = fs::read(input_path) {
        if let Some(skel_colors) = parse_skel_bone_colors(&bytes) {
            colors = skel_colors;
        }
    }
    colors
}

fn apply_bone_colors(
    bones: &mut [BoneInfo],
    bone_colors: &std::collections::HashMap<String, String>,
) {
    for b in bones {
        if let Some(c) = bone_colors.get(&b.name) {
            b.color = Some(c.clone());
        }
    }
}

fn collect_bones(
    asset: &SpineAsset,
    bone_colors: &std::collections::HashMap<String, String>,
) -> Vec<BoneInfo> {
    let mut bones = asset.skel.bones();
    apply_bone_colors(&mut bones, bone_colors);
    let ik_flags = asset.data.ik_bone_flags(bones.len());
    for (bone, is_ik) in bones.iter_mut().zip(ik_flags.into_iter()) {
        bone.ik = is_ik;
    }
    bones
}

fn collect_setup_bones(
    asset: &SpineAsset,
    bone_colors: &std::collections::HashMap<String, String>,
) -> Vec<BoneInfo> {
    if let Ok(skel) = crate::model::Skeleton::create(&asset.data) {
        skel.set_to_setup_pose();
        skel.update_world_transform();
        let mut bones = skel.bones();
        apply_bone_colors(&mut bones, bone_colors);
        let ik_flags = asset.data.ik_bone_flags(bones.len());
        for (bone, is_ik) in bones.iter_mut().zip(ik_flags.into_iter()) {
            bone.ik = is_ik;
        }
        return bones;
    }
    collect_bones(asset, bone_colors)
}

fn read_runtime_skin_slots(
    skin_attachments: &[crate::model::SkinAttachmentEntry],
    skin_name: &str,
) -> Vec<SkinSlotInfo> {
    let mut slot_names: Vec<String> = Vec::new();
    let mut map: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
    for entry in skin_attachments {
        if entry.skin_name != skin_name {
            continue;
        }
        let items = map.entry(entry.slot_name.clone()).or_insert_with(|| {
            slot_names.push(entry.slot_name.clone());
            Vec::new()
        });
        items.push(entry.attachment_name.clone());
    }
    slot_names
        .into_iter()
        .map(|name| SkinSlotInfo {
            attachments: map.remove(&name).unwrap_or_default(),
            name,
        })
        .collect()
}

fn read_attachment_details(
    source_json: Option<&serde_json::Value>,
    runtime_entries: &[crate::model::SkinAttachmentEntry],
) -> Vec<AttachmentInspectorInfo> {
    if let Some(json) = source_json {
        let mut out = Vec::new();
        let collect_skin = |skin_name: &str,
                            attachments: &serde_json::Value,
                            out: &mut Vec<AttachmentInspectorInfo>| {
            let Some(slots) = attachments.as_object() else {
                return;
            };
            for (slot_name, slot_atts) in slots {
                let Some(slot_atts) = slot_atts.as_object() else {
                    continue;
                };
                for (att_name, att) in slot_atts {
                    let kind = att
                        .get("type")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("region")
                        .to_owned();
                    let actual_name = att
                        .get("name")
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned);
                    let path = att
                        .get("path")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned);
                    let resolved_path = att
                        .as_object()
                        .map(|o| crate::pipeline::effective_region_name(att_name, o))
                        .unwrap_or_else(|| att_name.clone());
                    let weighted = att
                        .as_object()
                        .is_some_and(crate::pipeline::is_weighted_vertices_for_obj);
                    let color = att
                        .get("color")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned);
                    let export = att
                        .get("export")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(true);
                    let x = att
                        .get("x")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(0.0);
                    let y = att
                        .get("y")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(0.0);
                    let rotation = att
                        .get("rotation")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(0.0);
                    let scale_x = att
                        .get("scaleX")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(1.0);
                    let scale_y = att
                        .get("scaleY")
                        .and_then(serde_json::Value::as_f64)
                        .unwrap_or(1.0);
                    out.push(AttachmentInspectorInfo {
                        skin: skin_name.to_owned(),
                        slot: slot_name.clone(),
                        name: att_name.clone(),
                        actual_name,
                        resolved_path,
                        weighted,
                        kind,
                        path,
                        color,
                        export,
                        x,
                        y,
                        rotation,
                        scale_x,
                        scale_y,
                    });
                }
            }
        };
        if let Some(skins) = json.get("skins").and_then(serde_json::Value::as_array) {
            for skin in skins {
                let skin_name = skin
                    .get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("default");
                if let Some(atts) = skin.get("attachments") {
                    collect_skin(skin_name, atts, &mut out);
                }
            }
        } else if let Some(skins) = json.get("skins").and_then(serde_json::Value::as_object) {
            for (skin_name, skin) in skins {
                collect_skin(skin_name, skin, &mut out);
            }
        }
        return out;
    }

    runtime_entries
        .iter()
        .map(|entry| AttachmentInspectorInfo {
            skin: entry.skin_name.clone(),
            slot: entry.slot_name.clone(),
            name: entry.attachment_name.clone(),
            actual_name: None,
            resolved_path: entry.attachment_name.clone(),
            weighted: false,
            kind: entry.attachment_type.clone(),
            path: None,
            color: None,
            export: true,
            x: 0.0,
            y: 0.0,
            rotation: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn summary_with_native(
    asset: &SpineAsset,
    source_json: Option<&serde_json::Value>,
    native_json: Option<&serde_json::Value>,
    source_version: SpineVersion,
    bone_colors: &std::collections::HashMap<String, String>,
    source: String,
    spine_version: String,
    atlas_version: String,
    export_version: String,
    can_undo: bool,
    can_redo: bool,
) -> SpineSummary {
    let bones = collect_bones(asset, bone_colors);
    let setup_bones = collect_setup_bones(asset, bone_colors);
    let bone_transforms = native_json
        .map(|doc| crate::pipeline::read_bone_transforms_for_version(source_version, doc))
        .unwrap_or_default();
    let skin_attachments = asset.data.skin_attachments();
    let attachment_details =
        read_attachment_details(native_json.or(source_json), &skin_attachments);
    let structural_doc = native_json.or(source_json);
    let skeleton_name = Path::new(&source)
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("skeleton")
        .to_owned();
    let events = structural_doc.map(read_events).unwrap_or_default();
    let images_path = structural_doc
        .and_then(|doc| doc.get("skeleton"))
        .and_then(|skel| skel.get("images"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);

    let slots = structural_doc
        .and_then(read_setup_slots_from_json)
        .unwrap_or_else(|| asset.skel.slots());

    SpineSummary {
        source,
        skeleton_name,
        spine_version,
        atlas_version,
        export_version,
        editable: structural_doc.is_some(),
        bone_count: asset.skel.bone_count(),
        slot_count: asset.skel.slot_count(),
        skin_count: asset.data.skin_count(),
        animation_count: asset.data.anim_count(),
        bones,
        setup_bones,
        bone_transforms,
        slots,
        skins: asset
            .data
            .skins()
            .into_iter()
            .map(|skin| {
                let slots = structural_doc
                    .map(|json| read_skin_slots(json, &skin.name))
                    .unwrap_or_else(|| read_runtime_skin_slots(&skin_attachments, &skin.name));
                let attachment_count = slots.iter().map(|slot| slot.attachments.len()).sum();
                let attachments_available = structural_doc.is_some() || attachment_count > 0;
                SkinInfo {
                    name: skin.name,
                    slots,
                    attachment_count,
                    attachments_available,
                }
            })
            .collect(),
        skin_attachments,
        attachment_details,
        animations: asset.data.animations(),
        constraints: structural_doc.map(read_constraints).unwrap_or_default(),
        events,
        images_path,
        meshes: structural_doc.map(read_meshes).unwrap_or_default(),
        timelines: structural_doc.map(read_timelines).unwrap_or_default(),
        textures: asset.data.atlas_page_paths(),
        can_undo,
        can_redo,
    }
}

fn session_summary(session: &GuiSession, input: String) -> SpineSummary {
    let can_undo = !session.undo_stack.is_empty();
    let can_redo = !session.redo_stack.is_empty();
    let export_version = session.source_version.export_str().to_owned();
    let spine_version = session
        .source_version_label
        .clone()
        .unwrap_or_else(|| export_version.clone());
    let atlas_version = session
        .atlas_version_label
        .clone()
        .unwrap_or_else(|| spine_version_family(session.source_version).to_owned());
    summary_with_native(
        session.asset.as_ref().expect("session was loaded"),
        session.source_json.as_ref(),
        session.active_native_doc(),
        session.source_version,
        &session.bone_colors,
        input,
        spine_version,
        atlas_version,
        export_version,
        can_undo,
        can_redo,
    )
}

fn parse_setup_slot_color(hex: Option<&str>) -> crate::model::Color {
    let default = crate::model::Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    };
    let Some(raw) = hex.map(str::trim).filter(|s| s.len() == 6 || s.len() == 8) else {
        return default;
    };
    let byte = |range: std::ops::Range<usize>| -> Option<f32> {
        u8::from_str_radix(&raw[range], 16)
            .ok()
            .map(|v| f32::from(v) / 255.0)
    };
    let (Some(r), Some(g), Some(b)) = (byte(0..2), byte(2..4), byte(4..6)) else {
        return default;
    };
    let a = if raw.len() == 8 {
        byte(6..8).unwrap_or(1.0)
    } else {
        1.0
    };
    crate::model::Color { r, g, b, a }
}

fn read_setup_slots_from_json(json: &serde_json::Value) -> Option<Vec<crate::model::SlotInfo>> {
    let items = json.get("slots")?.as_array()?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let name = item.get("name")?.as_str()?.to_owned();
        let bone_name = item
            .get("bone")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .to_owned();
        let attachment_name = item
            .get("attachment")
            .and_then(serde_json::Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let color = parse_setup_slot_color(item.get("color").and_then(serde_json::Value::as_str));
        out.push(crate::model::SlotInfo {
            name,
            bone_name,
            attachment_name,
            color,
        });
    }
    Some(out)
}

fn read_skin_slots(json: &serde_json::Value, skin_name: &str) -> Vec<SkinSlotInfo> {
    let Some(skins) = json.get("skins") else {
        return Vec::new();
    };
    let skin = if let Some(skins) = skins.as_array() {
        skins
            .iter()
            .find(|skin| skin.get("name").and_then(serde_json::Value::as_str) == Some(skin_name))
    } else {
        skins.as_object().and_then(|skins| skins.get(skin_name))
    };
    let Some(skin) = skin else {
        return Vec::new();
    };
    let attachments = skin.get("attachments").unwrap_or(skin);
    attachments
        .as_object()
        .into_iter()
        .flat_map(|slots| slots.iter())
        .filter_map(|(name, attachments)| {
            Some(SkinSlotInfo {
                name: name.clone(),
                attachments: attachments.as_object()?.keys().cloned().collect(),
            })
        })
        .collect()
}

fn build_constraint_info(
    kind: &str,
    item: &serde_json::Value,
    allowed_fields: &[&str],
) -> Option<ConstraintInfo> {
    let name = item.get("name").and_then(serde_json::Value::as_str)?;
    let fields = allowed_fields
        .iter()
        .filter_map(|field| {
            item.get(*field).map(|value| ConstraintField {
                name: (*field).to_owned(),
                value: value.clone(),
            })
        })
        .collect();
    let target = match kind {
        "transform" => item.get("source").or_else(|| item.get("target")),
        "path" => item.get("slot").or_else(|| item.get("target")),
        _ => item.get("target"),
    }
    .and_then(serde_json::Value::as_str)
    .map(str::to_owned);
    let mut bones: Vec<String> = item
        .get("bones")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    if bones.is_empty() && kind == "physics" {
        if let Some(bone) = item.get("bone").and_then(serde_json::Value::as_str) {
            bones.push(bone.to_owned());
        }
    }
    Some(ConstraintInfo {
        id: format!("{kind}:{name}"),
        kind: kind.to_owned(),
        name: name.to_owned(),
        target,
        bones,
        fields,
    })
}

fn read_constraints(json: &serde_json::Value) -> Vec<ConstraintInfo> {
    let mut constraints = Vec::new();
    if let Some(v43_list) = json
        .get("constraints")
        .and_then(serde_json::Value::as_array)
    {
        const IK_43: &[&str] = &[
            "target",
            "mix",
            "softness",
            "bendPositive",
            "compress",
            "stretch",
            "uniform",
        ];
        const TR_43: &[&str] = &[
            "source",
            "target",
            "mixRotate",
            "mixX",
            "mixY",
            "mixScaleX",
            "mixScaleY",
            "mixShearY",
            "rotation",
            "x",
            "y",
            "scaleX",
            "scaleY",
            "shearY",
            "additive",
            "localSource",
            "localTarget",
            "clamp",
        ];
        const PATH_43: &[&str] = &[
            "slot",
            "target",
            "position",
            "spacing",
            "mixRotate",
            "mixX",
            "mixY",
            "positionMode",
            "spacingMode",
            "rotateMode",
            "rotation",
        ];
        const PHYS_43: &[&str] = &[
            "bone",
            "x",
            "y",
            "rotate",
            "scaleX",
            "shearX",
            "limit",
            "step",
            "inertia",
            "strength",
            "damping",
            "massInverse",
            "wind",
            "gravity",
            "mix",
            "inertiaGlobal",
            "strengthGlobal",
            "dampingGlobal",
            "massGlobal",
            "windGlobal",
            "gravityGlobal",
            "mixGlobal",
        ];
        for item in v43_list {
            let Some(kind) = item.get("type").and_then(serde_json::Value::as_str) else {
                continue;
            };
            let allowed = match kind {
                "ik" => IK_43,
                "transform" => TR_43,
                "path" => PATH_43,
                "physics" => PHYS_43,
                _ => continue,
            };
            if let Some(info) = build_constraint_info(kind, item, allowed) {
                constraints.push(info);
            }
        }
        return constraints;
    }

    for (kind, allowed_fields) in [
        (
            "ik",
            &[
                "target",
                "mix",
                "softness",
                "bendPositive",
                "compress",
                "stretch",
                "uniform",
            ][..],
        ),
        (
            "transform",
            &[
                "target",
                "mixRotate",
                "mixX",
                "mixY",
                "mixScaleX",
                "mixScaleY",
                "mixShearY",
                "rotation",
                "x",
                "y",
                "scaleX",
                "scaleY",
                "shearY",
                "rotateMix",
                "translateMix",
                "scaleMix",
                "shearMix",
                "offsetRotation",
                "offsetX",
                "offsetY",
                "offsetScaleX",
                "offsetScaleY",
                "offsetShearY",
                "relative",
                "local",
            ][..],
        ),
        (
            "path",
            &[
                "target",
                "position",
                "spacing",
                "mixRotate",
                "mixX",
                "mixY",
                "rotateMix",
                "translateMix",
                "positionMode",
                "spacingMode",
                "rotateMode",
                "rotation",
                "offsetRotation",
            ][..],
        ),
    ] {
        let Some(items) = json.get(kind).and_then(serde_json::Value::as_array) else {
            continue;
        };
        for item in items {
            if let Some(info) = build_constraint_info(kind, item, allowed_fields) {
                constraints.push(info);
            }
        }
    }
    constraints
}

fn read_events(json: &serde_json::Value) -> Vec<EventInfo> {
    let Some(events_obj) = json.get("events").and_then(serde_json::Value::as_object) else {
        return Vec::new();
    };
    let mut out: Vec<EventInfo> = events_obj
        .iter()
        .map(|(name, val)| EventInfo {
            name: name.clone(),
            int_val: val.get("int").and_then(serde_json::Value::as_i64),
            float_val: val.get("float").and_then(serde_json::Value::as_f64),
            string_val: val
                .get("string")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn read_meshes(json: &serde_json::Value) -> Vec<MeshInfo> {
    let mut meshes = Vec::new();
    if let Some(skins) = json.get("skins").and_then(serde_json::Value::as_array) {
        for skin in skins {
            let skin_name = skin
                .get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("default");
            if let Some(attachments) = skin.get("attachments") {
                collect_skin_meshes(skin_name, attachments, &mut meshes);
            }
        }
    } else if let Some(skins) = json.get("skins").and_then(serde_json::Value::as_object) {
        for (skin_name, skin) in skins {
            collect_skin_meshes(skin_name, skin, &mut meshes);
        }
    }
    meshes
}

fn collect_skin_meshes(
    skin_name: &str,
    attachments: &serde_json::Value,
    meshes: &mut Vec<MeshInfo>,
) {
    let Some(slots) = attachments.as_object() else {
        return;
    };
    for (slot_name, slot_attachments) in slots {
        let Some(slot_attachments) = slot_attachments.as_object() else {
            continue;
        };
        for (attachment_name, attachment) in slot_attachments {
            let att_type = attachment.get("type").and_then(serde_json::Value::as_str);
            let is_linked = att_type == Some("linkedmesh");
            let is_mesh = att_type == Some("mesh")
                || is_linked
                || (attachment.get("vertices").is_some() && attachment.get("triangles").is_some());
            if !is_mesh {
                continue;
            }
            let vertex_len = attachment
                .get("vertices")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            let uv_len = attachment
                .get("uvs")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            let is_weighted = !is_linked
                && (attachment.get("bones").is_some()
                    || (uv_len > 0 && vertex_len != uv_len)
                    || vertex_len % 2 != 0);
            let editable = !is_linked && !is_weighted && vertex_len > 0;
            let vertices: Vec<[f64; 2]> = if editable {
                attachment
                    .get("vertices")
                    .and_then(serde_json::Value::as_array)
                    .map(|vertices| {
                        vertices
                            .chunks_exact(2)
                            .filter_map(|pair| Some([pair[0].as_f64()?, pair[1].as_f64()?]))
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let uvs: Vec<[f64; 2]> = attachment
                .get("uvs")
                .and_then(serde_json::Value::as_array)
                .map(|arr| {
                    arr.chunks_exact(2)
                        .filter_map(|pair| Some([pair[0].as_f64()?, pair[1].as_f64()?]))
                        .collect()
                })
                .unwrap_or_default();
            let triangles: Vec<usize> = attachment
                .get("triangles")
                .and_then(serde_json::Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_u64().map(|x| x as usize))
                        .collect()
                })
                .unwrap_or_default();
            let v_count = if uv_len > 0 {
                uv_len / 2
            } else {
                vertex_len / 2
            };
            let hull = attachment
                .get("hull")
                .and_then(serde_json::Value::as_u64)
                .map(|v| (v as usize).min(v_count))
                .unwrap_or(v_count);
            let mut edges = Vec::new();
            if let Some(edges_arr) = attachment.get("edges").and_then(serde_json::Value::as_array) {
                let mut seen = std::collections::HashSet::new();
                for pair in edges_arr.chunks_exact(2) {
                    let a = (pair[0].as_u64().unwrap_or(0) / 2) as usize;
                    let b = (pair[1].as_u64().unwrap_or(0) / 2) as usize;
                    if a < v_count
                        && b < v_count
                        && a != b
                        && !crate::auto_mesh::is_hull_edge(a, b, hull)
                    {
                        let key = if a < b { (a, b) } else { (b, a) };
                        if seen.insert(key) {
                            edges.push([key.0, key.1]);
                        }
                    }
                }
            }
            let parent_mesh = if is_linked {
                attachment
                    .get("parent")
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
            } else {
                None
            };
            meshes.push(MeshInfo {
                id: format!("mesh-{}", meshes.len()),
                skin: skin_name.to_owned(),
                slot: slot_name.to_owned(),
                name: attachment_name.to_owned(),
                vertex_count: v_count,
                editable,
                vertices,
                uvs,
                triangles,
                hull,
                edges,
                width: attachment
                    .get("width")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                height: attachment
                    .get("height")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                is_linked,
                parent_mesh,
                weighted: is_weighted,
                x: attachment
                    .get("x")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                y: attachment
                    .get("y")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                rotation: attachment
                    .get("rotation")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                scale_x: attachment
                    .get("scaleX")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0),
                scale_y: attachment
                    .get("scaleY")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0),
            });
        }
    }
}

fn read_timelines(json: &serde_json::Value) -> Vec<TimelineInfo> {
    let mut timelines = Vec::new();
    let Some(animations) = json
        .get("animations")
        .and_then(serde_json::Value::as_object)
    else {
        return timelines;
    };
    for (animation_name, animation) in animations {
        collect_timelines(animation, animation_name, &mut Vec::new(), &mut timelines);
    }
    timelines
}

fn collect_timelines(
    value: &serde_json::Value,
    animation: &str,
    path: &mut Vec<String>,
    timelines: &mut Vec<TimelineInfo>,
) {
    if let Some(frames) = value.as_array() {
        if !frames.is_empty() && frames.iter().all(serde_json::Value::is_object) {
            let label = path.join(" / ");
            timelines.push(TimelineInfo {
                id: format!("timeline-{}", timelines.len()),
                animation: animation.to_owned(),
                path: path.clone(),
                label,
                keyframe_count: frames.len(),
                frames: frames.to_vec(),
            });
        }
        return;
    }
    if let Some(object) = value.as_object() {
        for (key, child) in object {
            path.push(key.clone());
            collect_timelines(child, animation, path, timelines);
            path.pop();
        }
    }
}

fn ensure_session(
    session: &mut GuiSession,
    input: &str,
    atlas: Option<&str>,
) -> Result<(), String> {
    let input_path = PathBuf::from(input);
    if !input_path.is_file() {
        return Err(format!("Không tìm thấy file Spine: {input}"));
    }
    let atlas_path = atlas
        .filter(|path| !path.trim().is_empty())
        .ok_or_else(|| "Please select a .atlas file.".to_owned())?;
    let atlas_path = PathBuf::from(atlas_path);
    if !atlas_path.is_file()
        || !atlas_path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("atlas"))
    {
        return Err(format!(
            "File .atlas không hợp lệ hoặc không tồn tại: {}",
            atlas_path.display()
        ));
    }
    let atlas_key = Some(atlas_path.to_string_lossy().into_owned());
    if session.input.as_ref() == Some(&input_path)
        && session.atlas == atlas_key
        && session.asset.is_some()
    {
        return Ok(());
    }

    let (detected_version, raw_version) =
        codec_v43::detect_skeleton_version(&input_path).map_err(|e| e.to_string())?;
    let atlas_text = fs::read_to_string(&atlas_path).map_err(|error| {
        format!(
            "Không thể đọc file .atlas {}: {error}",
            atlas_path.display()
        )
    })?;
    let atlas_ver = crate::atlas_io::detect_atlas_version(&atlas_text);
    let skel_file_name = input_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("skeleton");
    let atlas_file_name = atlas_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("atlas");
    check_version_pair_match(
        skel_file_name,
        detected_version,
        raw_version.as_deref(),
        atlas_file_name,
        atlas_ver,
    )?;
    let is_json = input_path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"));
    let (asset, source_json, source_v41_json, source_v41_nonessential, source_v43_json, bone_colors) =
        match detected_version {
            SpineVersion::V41 => {
                let asset = load_asset(&input_path, atlas_key.as_deref())?;
                let raw_v41 = asset.data.to_internal_json_v41().map_err(|error| {
                    format!(
                        "Không thể phục hồi cấu trúc Spine 4.1 {}: {error:#}",
                        if is_json { ".json" } else { ".skel" }
                    )
                })?;
                let noness = asset.data.is_nonessential_v41();
                let colors = crate::pipeline::extract_json_bone_colors(&raw_v41);
                (asset, None, Some(raw_v41), noness, None, colors)
            }
            SpineVersion::V43 => {
                let raw_v43: serde_json::Value = if is_json {
                    let content =
                        fs::read_to_string(&input_path).map_err(|error| error.to_string())?;
                    serde_json::from_str(&content).map_err(|error| {
                        format!(
                            "JSON nguồn 4.3 không hợp lệ {}: {error}",
                            input_path.display()
                        )
                    })?
                } else {
                    let bytes = fs::read(&input_path).map_err(|error| error.to_string())?;
                    codec_v43::read_skel_43_to_json(&bytes).map_err(|error| {
                        format!(
                            "File .skel 4.3 không hợp lệ {}: {error}",
                            input_path.display()
                        )
                    })?
                };
                let v38_preview = codec_v43::convert_43_to_38(&raw_v43);
                let atlas_str = atlas_key
                    .as_deref()
                    .ok_or_else(|| "Please select a .atlas file.".to_owned())?;
                let asset = load_asset_from_json_value(atlas_str, &v38_preview, &[])?;
                let colors = crate::pipeline::extract_json_bone_colors(&raw_v43);
                (asset, Some(v38_preview), None, false, Some(raw_v43), colors)
            }
            SpineVersion::V38 => {
                let asset = load_asset(&input_path, atlas_key.as_deref())?;
                let src = if is_json {
                    let content =
                        fs::read_to_string(&input_path).map_err(|error| error.to_string())?;
                    Some(serde_json::from_str(&content).map_err(|error| {
                        format!("JSON nguồn không hợp lệ {}: {error}", input_path.display())
                    })?)
                } else {
                    export_runtime_asset_v38_json(&asset).ok()
                };
                let colors = extract_bone_colors(src.as_ref(), &input_path);
                (asset, src, None, false, None, colors)
            }
        };
    let resolved_raw_version = raw_version.or_else(|| asset.raw_spine_version.clone());
    session.bone_colors = bone_colors;
    session.input = Some(input_path);
    session.atlas = atlas_key;
    session.asset = Some(asset);
    session.source_json = source_json;
    session.source_version = detected_version;
    session.source_version_label = resolved_raw_version;
    session.atlas_version_label = Some(if detected_version == SpineVersion::V41 {
        "4.x".to_owned()
    } else {
        atlas_ver.label().to_owned()
    });
    session.source_v43_json = source_v43_json;
    session.source_v41_json = source_v41_json;
    session.source_v41_nonessential = source_v41_nonessential;
    session.source_edited = false;
    session.active_skins.clear();
    session.undo_stack.clear();
    session.redo_stack.clear();
    session.last_batches.clear();
    Ok(())
}

fn push_undo(session: &mut GuiSession) {
    if let Some(current) = session.active_native_doc().cloned() {
        session.undo_stack.push(current);
        let limit = max_undo_entries_for_limit(active_memory_limit_mb());
        while session.undo_stack.len() > limit {
            session.undo_stack.remove(0);
        }
        session.redo_stack.clear();
    }
}

fn apply_raw_json(
    session: &mut GuiSession,
    input: &str,
    target_doc: serde_json::Value,
) -> Result<(), String> {
    let atlas = session
        .atlas
        .as_deref()
        .ok_or_else(|| "Please select a .atlas file.".to_owned())?;
    let (asset, runtime_38, next_v41, next_v43, bone_colors) = match session.source_version {
        SpineVersion::V41 => {
            let colors = crate::pipeline::extract_json_bone_colors(&target_doc);
            let asset = load_asset_v41_from_internal_json(
                atlas,
                &target_doc,
                &session.active_skins,
                session.source_version_label.clone(),
            )?;
            (asset, None, Some(target_doc), None, colors)
        }
        SpineVersion::V43 => {
            let preview_38 = codec_v43::convert_43_to_38(&target_doc);
            let colors = crate::pipeline::extract_json_bone_colors(&target_doc);
            let asset = load_asset_from_json_value(atlas, &preview_38, &session.active_skins)?;
            (asset, Some(preview_38), None, Some(target_doc), colors)
        }
        SpineVersion::V38 => {
            let colors = crate::pipeline::extract_json_bone_colors(&target_doc);
            let asset = load_asset_from_json_value(atlas, &target_doc, &session.active_skins)?;
            (asset, Some(target_doc), None, None, colors)
        }
    };
    session.bone_colors = bone_colors;
    session.input = Some(PathBuf::from(input));
    session.asset = Some(asset);
    session.source_json = runtime_38;
    session.source_v41_json = next_v41;
    session.source_v43_json = next_v43;
    session.source_edited = true;
    Ok(())
}

fn encode_texture_file_to_data_url(path: &str) -> Result<PreviewTexture, String> {
    let raw = fs::read(path).map_err(|error| format!("Không thể mở texture {path}: {error}"))?;
    // Fast path: pass through browser-native formats (PNG/JPEG/WebP) directly without
    // full CPU image decode + zlib PNG re-compression.
    let mime = if raw.len() >= 8 && raw[0..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A] {
        Some("image/png")
    } else if raw.len() >= 3 && raw[0..3] == [0xFF, 0xD8, 0xFF] {
        Some("image/jpeg")
    } else if raw.len() >= 12 && &raw[0..4] == b"RIFF" && &raw[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    };

    if let Some(mime) = mime {
        return Ok(PreviewTexture {
            data_url: format!(
                "data:{mime};base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&raw)
            ),
        });
    }

    let image = image::load_from_memory(&raw)
        .map_err(|error| format!("Không thể giải mã texture {path}: {error}"))?;
    let mut encoded = Cursor::new(Vec::new());
    image
        .write_to(&mut encoded, image::ImageFormat::Png)
        .map_err(|error| error.to_string())?;
    Ok(PreviewTexture {
        data_url: format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(encoded.into_inner())
        ),
    })
}

fn load_preview_textures_cached(
    session: &mut GuiSession,
    page_paths: &[String],
) -> Result<Vec<PreviewTexture>, String> {
    if session.cached_texture_paths == page_paths
        && session.cached_textures.len() == page_paths.len()
    {
        return Ok(session.cached_textures.clone());
    }
    let textures = page_paths
        .iter()
        .map(|path| encode_texture_file_to_data_url(path))
        .collect::<Result<Vec<_>, String>>()?;
    session.cached_texture_paths = page_paths.to_vec();
    session.cached_textures = textures.clone();
    Ok(textures)
}

fn preview_frame(
    asset: &SpineAsset,
    include_textures: bool,
    bone_colors: &std::collections::HashMap<String, String>,
) -> Result<PreviewFrame, String> {
    let textures = if include_textures {
        asset
            .data
            .atlas_page_paths()
            .into_iter()
            .map(|path| encode_texture_file_to_data_url(&path))
            .collect::<Result<Vec<_>, String>>()?
    } else {
        Vec::new()
    };
    Ok(PreviewFrame {
        batches: crate::preview::sample_frame(asset),
        textures,
        bones: collect_bones(asset, bone_colors),
    })
}

fn load_asset_from_json_value(
    atlas: &str,
    json: &serde_json::Value,
    active_skins: &[String],
) -> Result<SpineAsset, String> {
    let edit_file = std::env::temp_dir().join(format!(
        "spine-toolkit-edit-{}-{}.json",
        std::process::id(),
        EDIT_FILE_ID.fetch_add(1, Ordering::Relaxed)
    ));
    let bytes = serde_json::to_vec(json).map_err(|error| error.to_string())?;
    fs::write(&edit_file, bytes).map_err(|error| {
        format!(
            "Không thể tạo JSON tạm để kiểm tra chỉnh sửa {}: {error}",
            edit_file.display()
        )
    })?;
    let asset_result = load_asset(&edit_file, Some(atlas));
    let cleanup_result = fs::remove_file(&edit_file);
    let asset = match (asset_result, cleanup_result) {
        (Ok(asset), Ok(())) => asset,
        (Err(error), Ok(())) => return Err(error),
        (Ok(_), Err(error)) => {
            return Err(format!(
                "Không thể dọn file JSON tạm {}: {error}",
                edit_file.display()
            ))
        }
        (Err(load_error), Err(cleanup_error)) => {
            return Err(format!(
                "{load_error}; đồng thời không thể dọn file tạm {}: {cleanup_error}",
                edit_file.display()
            ))
        }
    };
    if !active_skins.is_empty() {
        let skin_refs: Vec<&str> = active_skins.iter().map(|s| s.as_str()).collect();
        let _ = asset.skel.set_skins(&skin_refs);
    }
    Ok(asset)
}

fn load_asset_v41_from_internal_json(
    atlas: &str,
    v41_json: &serde_json::Value,
    active_skins: &[String],
    raw_spine_version: Option<String>,
) -> Result<SpineAsset, String> {
    let asset = SpineAsset::load_internal_json_v41(atlas, v41_json, raw_spine_version)
        .map_err(|error| format!("Không thể nạp lại dữ liệu Spine 4.1 sau chỉnh sửa: {error:#}"))?;
    if !active_skins.is_empty() {
        let skin_refs: Vec<&str> = active_skins.iter().map(|s| s.as_str()).collect();
        let _ = asset.skel.set_skins(&skin_refs);
    }
    Ok(asset)
}

fn update_versioned_json(
    session: &mut GuiSession,
    input: &str,
    edit: impl FnOnce(SpineVersion, &mut serde_json::Value) -> Result<(), String>,
) -> Result<(), String> {
    let atlas = session
        .atlas
        .as_deref()
        .ok_or_else(|| "Please select a .atlas file.".to_owned())?;
    let ver = session.source_version;
    let mut next_doc = session
        .active_native_doc()
        .cloned()
        .ok_or_else(|| "File .skel đang ở chế độ chỉ xem; chỉnh sửa cần file .json.".to_owned())?;
    edit(ver, &mut next_doc)?;
    let (asset, runtime_38, next_v41, next_v43, colors) = match ver {
        SpineVersion::V41 => {
            let cols = crate::pipeline::extract_json_bone_colors(&next_doc);
            let asset = load_asset_v41_from_internal_json(
                atlas,
                &next_doc,
                &session.active_skins,
                session.source_version_label.clone(),
            )?;
            (asset, None, Some(next_doc), None, cols)
        }
        SpineVersion::V43 => {
            let preview_38 = codec_v43::convert_43_to_38(&next_doc);
            let cols = crate::pipeline::extract_json_bone_colors(&next_doc);
            let asset = load_asset_from_json_value(atlas, &preview_38, &session.active_skins)?;
            (asset, Some(preview_38), None, Some(next_doc), cols)
        }
        SpineVersion::V38 => {
            let cols = crate::pipeline::extract_json_bone_colors(&next_doc);
            let asset = load_asset_from_json_value(atlas, &next_doc, &session.active_skins)?;
            (asset, Some(next_doc), None, None, cols)
        }
    };

    push_undo(session);

    session.bone_colors = colors;
    session.input = Some(PathBuf::from(input));
    session.asset = Some(asset);
    session.source_json = runtime_38;
    session.source_v41_json = next_v41;
    session.source_v43_json = next_v43;
    session.source_edited = true;
    Ok(())
}

fn update_source_json(
    session: &mut GuiSession,
    input: &str,
    edit: impl FnOnce(&mut serde_json::Value) -> Result<(), String>,
) -> Result<(), String> {
    update_versioned_json(session, input, |_ver, doc| edit(doc))
}

fn require_json_source(session: &GuiSession) -> Result<(), String> {
    if session.active_native_doc().is_some() {
        Ok(())
    } else {
        Err("File .skel đang ở chế độ chỉ xem; chỉnh sửa cần file .json.".to_owned())
    }
}

fn set_json_constraint(
    json: &mut serde_json::Value,
    kind: &str,
    name: &str,
    property: &str,
    value: &str,
) -> Result<(), String> {
    let allowed = match kind {
        "ik" => &[
            "target",
            "mix",
            "softness",
            "bendPositive",
            "compress",
            "stretch",
            "uniform",
        ][..],
        "transform" => &[
            "target",
            "rotateMix",
            "translateMix",
            "scaleMix",
            "shearMix",
            "offsetRotation",
            "offsetX",
            "offsetY",
            "offsetScaleX",
            "offsetScaleY",
            "offsetShearY",
            "relative",
            "local",
        ][..],
        "path" => &[
            "target",
            "position",
            "spacing",
            "rotateMix",
            "translateMix",
            "positionMode",
            "spacingMode",
            "rotateMode",
            "offsetRotation",
        ][..],
        _ => return Err(format!("Loại constraint không hỗ trợ: {kind}")),
    };
    if !allowed.contains(&property) {
        return Err(format!(
            "Thuộc tính `{property}` không hợp lệ cho constraint {kind}."
        ));
    }
    let parsed = parse_edit_value(value)?;
    let items = json
        .get_mut(kind)
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| format!("JSON không có danh sách constraint `{kind}`."))?;
    let item = items
        .iter_mut()
        .find(|item| item.get("name").and_then(serde_json::Value::as_str) == Some(name))
        .ok_or_else(|| format!("Không tìm thấy constraint `{name}`."))?;
    item.as_object_mut()
        .ok_or_else(|| format!("Constraint `{name}` không hợp lệ."))?
        .insert(property.to_owned(), parsed);
    Ok(())
}

fn find_skin_attachments_mut<'a>(
    json: &'a mut serde_json::Value,
    skin_name: &str,
) -> Result<&'a mut serde_json::Value, String> {
    let skins = json
        .get_mut("skins")
        .ok_or_else(|| "JSON không có danh sách skins.".to_owned())?;
    let skin = if skins.is_array() {
        skins
            .as_array_mut()
            .expect("checked skins is array")
            .iter_mut()
            .find(|skin| skin.get("name").and_then(serde_json::Value::as_str) == Some(skin_name))
            .ok_or_else(|| format!("Không tìm thấy skin `{skin_name}`."))?
    } else {
        skins
            .as_object_mut()
            .and_then(|skins| skins.get_mut(skin_name))
            .ok_or_else(|| format!("Không tìm thấy skin `{skin_name}`."))?
    };
    if skin.get("attachments").is_some() {
        Ok(skin
            .get_mut("attachments")
            .expect("attachments key was just checked"))
    } else {
        Ok(skin)
    }
}

fn find_skin_attachments<'a>(
    json: &'a serde_json::Value,
    skin_name: &str,
) -> Result<&'a serde_json::Value, String> {
    let skins = json
        .get("skins")
        .ok_or_else(|| "JSON không có danh sách skins.".to_owned())?;
    let skin = if let Some(skins) = skins.as_array() {
        skins
            .iter()
            .find(|skin| skin.get("name").and_then(serde_json::Value::as_str) == Some(skin_name))
            .ok_or_else(|| format!("Không tìm thấy skin `{skin_name}`."))?
    } else {
        skins
            .as_object()
            .and_then(|skins| skins.get(skin_name))
            .ok_or_else(|| format!("Không tìm thấy skin `{skin_name}`."))?
    };
    Ok(skin.get("attachments").unwrap_or(skin))
}

fn get_json_attachment<'a>(
    json: &'a serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
) -> Result<&'a serde_json::Value, String> {
    let attachment_map = find_skin_attachments(json, skin_name)?;
    let slot = attachment_map
        .get(slot_name)
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| format!("Không tìm thấy slot `{slot_name}` trong skin `{skin_name}`."))?;
    slot.get(attachment_name)
        .ok_or_else(|| format!("Không tìm thấy attachment `{attachment_name}`."))
}

fn get_json_attachment_mut<'a>(
    json: &'a mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
) -> Result<&'a mut serde_json::Value, String> {
    let attachment_map = find_skin_attachments_mut(json, skin_name)?;
    let slot = attachment_map
        .get_mut(slot_name)
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| format!("Không tìm thấy slot `{slot_name}` trong skin `{skin_name}`."))?;
    slot.get_mut(attachment_name)
        .ok_or_else(|| format!("Không tìm thấy attachment `{attachment_name}`."))
}

fn prune_deform_timelines_for_version(
    ver: SpineVersion,
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
) {
    match ver {
        SpineVersion::V38 => crate::pipeline::v38::prune_deform_timelines_for_attachment(
            json,
            skin_name,
            slot_name,
            attachment_name,
        ),
        SpineVersion::V41 => crate::pipeline::v41::prune_deform_timelines_for_attachment(
            json,
            skin_name,
            slot_name,
            attachment_name,
        ),
        SpineVersion::V43 => crate::pipeline::v43::prune_deform_timelines_for_attachment(
            json,
            skin_name,
            slot_name,
            attachment_name,
        ),
    }
}

fn set_json_attachment_auto_mesh_for_version(
    ver: SpineVersion,
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    mut mesh_val: serde_json::Value,
    old_att: &serde_json::Value,
) -> Result<(), String> {
    if let (Some(mesh_obj), Some(old_obj)) = (mesh_val.as_object_mut(), old_att.as_object()) {
        if let Some(name) = old_obj.get("name").and_then(serde_json::Value::as_str) {
            if name != attachment_name {
                mesh_obj.insert(
                    "name".to_owned(),
                    serde_json::Value::String(name.to_owned()),
                );
            }
        }
        if let Some(path) = old_obj.get("path").and_then(serde_json::Value::as_str) {
            mesh_obj.insert(
                "path".to_owned(),
                serde_json::Value::String(path.to_owned()),
            );
        }
        if let Some(color) = old_obj.get("color").and_then(serde_json::Value::as_str) {
            mesh_obj.insert(
                "color".to_owned(),
                serde_json::Value::String(color.to_owned()),
            );
        }
        if let Some(export_val) = old_obj.get("export") {
            mesh_obj.insert("export".to_owned(), export_val.clone());
        }
    }
    let old_vertex_len = old_att
        .get("vertices")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
    let new_vertex_len = mesh_val
        .get("vertices")
        .and_then(serde_json::Value::as_array)
        .map_or(0, Vec::len);
    let slot_att = get_json_attachment_mut(json, skin_name, slot_name, attachment_name)?;
    *slot_att = mesh_val;
    if old_vertex_len != new_vertex_len {
        prune_deform_timelines_for_version(ver, json, skin_name, slot_name, attachment_name);
    }
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
fn set_json_attachment_auto_mesh(
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    mesh_val: serde_json::Value,
    old_att: &serde_json::Value,
) -> Result<(), String> {
    set_json_attachment_auto_mesh_for_version(
        SpineVersion::V38,
        json,
        skin_name,
        slot_name,
        attachment_name,
        mesh_val,
        old_att,
    )
}

fn remove_json_attachment_mesh_for_version(
    ver: SpineVersion,
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    img_w: u32,
    img_h: u32,
) -> Result<(), String> {
    let old_att = get_json_attachment(json, skin_name, slot_name, attachment_name)?.clone();
    let att_type = old_att
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("region");
    let has_mesh_data = att_type == "mesh"
        || att_type == "linkedmesh"
        || (old_att.get("uvs").is_some() && old_att.get("triangles").is_some());
    if !has_mesh_data {
        return Err("Attachment này hiện đã là region (chưa có mesh).".to_owned());
    }
    let dependents =
        crate::pipeline::find_dependent_linked_meshes(json, skin_name, slot_name, attachment_name);
    if !dependents.is_empty() {
        let names: Vec<String> = dependents
            .into_iter()
            .map(|(sk, sl, ak)| format!("{sk}/{sl}/{ak}"))
            .collect();
        return Err(format!(
            "Không thể Xóa Mesh `{attachment_name}` vì đang được linkedmesh tham chiếu: {}.",
            names.join(", ")
        ));
    }
    let region_val =
        crate::auto_mesh::mesh_to_region_attachment(&old_att, attachment_name, img_w, img_h)?;
    let slot_att = get_json_attachment_mut(json, skin_name, slot_name, attachment_name)?;
    *slot_att = region_val;
    prune_deform_timelines_for_version(ver, json, skin_name, slot_name, attachment_name);
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
fn remove_json_attachment_mesh(
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    img_w: u32,
    img_h: u32,
) -> Result<(), String> {
    remove_json_attachment_mesh_for_version(
        SpineVersion::V38,
        json,
        skin_name,
        slot_name,
        attachment_name,
        img_w,
        img_h,
    )
}

fn set_json_mesh_vertex(
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    component_index: usize,
    value: f64,
) -> Result<(), String> {
    let attachment = get_json_attachment_mut(json, skin_name, slot_name, attachment_name)?;
    if attachment
        .as_object()
        .is_some_and(crate::auto_mesh::is_weighted_mesh_obj)
    {
        return Err(
            "Weighted mesh hiện ở chế độ chỉ xem; chỉ unweighted mesh hỗ trợ chỉnh vertex."
                .to_owned(),
        );
    }
    let vertices = attachment
        .get_mut("vertices")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| "Mesh không có mảng vertices hợp lệ.".to_owned())?;
    let last_index = vertices.len().saturating_sub(1);
    let vertex = vertices
        .get_mut(component_index)
        .ok_or_else(|| format!("Vertex component index vượt phạm vi (0–{last_index})."))?;
    *vertex = serde_json::Value::from(value);
    Ok(())
}

fn set_json_mesh_vertex_pair(
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    vertex_index: usize,
    x: f64,
    y: f64,
) -> Result<(), String> {
    let attachment = get_json_attachment_mut(json, skin_name, slot_name, attachment_name)?;
    if attachment
        .as_object()
        .is_some_and(crate::auto_mesh::is_weighted_mesh_obj)
    {
        return Err(
            "Weighted mesh hiện ở chế độ chỉ xem; chỉ unweighted mesh hỗ trợ chỉnh vertex."
                .to_owned(),
        );
    }
    let vertices = attachment
        .get_mut("vertices")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| "Mesh không có mảng vertices hợp lệ.".to_owned())?;
    let component_index = vertex_index
        .checked_mul(2)
        .ok_or_else(|| "Vertex index quá lớn.".to_owned())?;
    let x_component = vertices
        .get_mut(component_index)
        .ok_or_else(|| format!("Vertex index {vertex_index} nằm ngoài phạm vi mesh."))?;
    *x_component = serde_json::Value::from(x);
    let y_component = vertices
        .get_mut(component_index + 1)
        .ok_or_else(|| format!("Vertex index {vertex_index} không có cặp X/Y hợp lệ."))?;
    *y_component = serde_json::Value::from(y);
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn transform_json_attachment(
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    dx: f64,
    dy: f64,
    d_rot: f64,
    scale_fx: f64,
    scale_fy: f64,
    pivot: Option<(f64, f64)>,
) -> Result<(), String> {
    let round4 = |v: f64| (v * 10000.0).round() / 10000.0;
    let attachment = get_json_attachment_mut(json, skin_name, slot_name, attachment_name)?;
    let obj = attachment
        .as_object_mut()
        .ok_or_else(|| "Attachment không phải object hợp lệ.".to_owned())?;
    let att_type = obj
        .get("type")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("region")
        .to_owned();

    if att_type == "region" {
        let old_x = obj
            .get("x")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        let old_y = obj
            .get("y")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        let old_rot = obj
            .get("rotation")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        let old_sx = obj
            .get("scaleX")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0);
        let old_sy = obj
            .get("scaleY")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0);

        let nx = round4(old_x + dx);
        let ny = round4(old_y + dy);
        let nrot = round4(old_rot + d_rot);
        let nsx = round4(old_sx * scale_fx);
        let nsy = round4(old_sy * scale_fy);

        let set_opt = |map: &mut serde_json::Map<String, serde_json::Value>,
                       key: &str,
                       val: f64,
                       def: f64| {
            if (val - def).abs() < 1e-4 {
                map.remove(key);
            } else {
                map.insert(key.to_owned(), serde_json::Value::from(val));
            }
        };
        set_opt(obj, "x", nx, 0.0);
        set_opt(obj, "y", ny, 0.0);
        set_opt(obj, "rotation", nrot, 0.0);
        set_opt(obj, "scaleX", nsx, 1.0);
        set_opt(obj, "scaleY", nsy, 1.0);
        return Ok(());
    }

    if att_type == "mesh" || att_type == "boundingbox" {
        if obj.contains_key("bones") {
            return Err("Weighted mesh hiện không hỗ trợ Transform trực tiếp.".to_owned());
        }
        let uvs_len = obj
            .get("uvs")
            .and_then(serde_json::Value::as_array)
            .map_or(0, Vec::len);
        let verts = obj
            .get("vertices")
            .and_then(serde_json::Value::as_array)
            .ok_or_else(|| "Attachment mesh không có mảng vertices hợp lệ.".to_owned())?;
        if (att_type == "mesh" && uvs_len > 0 && verts.len() != uvs_len) || verts.len() % 2 != 0 {
            return Err("Weighted mesh hiện không hỗ trợ Transform trực tiếp.".to_owned());
        }
        let pairs: Vec<(f64, f64)> = verts
            .chunks_exact(2)
            .filter_map(|p| Some((p[0].as_f64()?, p[1].as_f64()?)))
            .collect();
        if pairs.len() * 2 != verts.len() || pairs.is_empty() {
            return Err("Attachment mesh không có dữ liệu tọa độ hợp lệ.".to_owned());
        }
        let (cx, cy) = pivot.unwrap_or_else(|| {
            let mut min_x = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_y = f64::NEG_INFINITY;
            for &(vx, vy) in &pairs {
                min_x = min_x.min(vx);
                max_x = max_x.max(vx);
                min_y = min_y.min(vy);
                max_y = max_y.max(vy);
            }
            ((min_x + max_x) * 0.5, (min_y + max_y) * 0.5)
        });
        let att_rot = obj
            .get("rotation")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0);
        let a0 = (-att_rot).to_radians();
        let a1 = (att_rot + d_rot).to_radians();
        let (cos0, sin0) = (a0.cos(), a0.sin());
        let (cos1, sin1) = (a1.cos(), a1.sin());
        let mut next_verts = Vec::with_capacity(pairs.len() * 2);
        for &(vx, vy) in &pairs {
            let ux = vx - cx;
            let uy = vy - cy;
            let lx = (ux * cos0 - uy * sin0) * scale_fx;
            let ly = (ux * sin0 + uy * cos0) * scale_fy;
            let rx = lx * cos1 - ly * sin1;
            let ry = lx * sin1 + ly * cos1;
            next_verts.push(serde_json::Value::from(round4(cx + dx + rx)));
            next_verts.push(serde_json::Value::from(round4(cy + dy + ry)));
        }
        obj.insert("vertices".to_owned(), serde_json::Value::Array(next_verts));
        return Ok(());
    }

    Err(format!(
        "Attachment loại \"{att_type}\" hiện không hỗ trợ Transform trực tiếp."
    ))
}

fn create_json_bone(
    json: &mut serde_json::Value,
    name: &str,
    parent: Option<&str>,
    x: f32,
    y: f32,
    rotation: f32,
    length: f32,
) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Tên bone mới không được để trống.".to_owned());
    }
    if length <= 0.0 {
        return Err("Length của bone mới phải lớn hơn 0.".to_owned());
    }
    let bones = json
        .get_mut("bones")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| "JSON không có danh sách bones.".to_owned())?;
    if bones
        .iter()
        .any(|bone| bone.get("name").and_then(serde_json::Value::as_str) == Some(name))
    {
        return Err(format!("Bone `{name}` đã tồn tại."));
    }
    let mut bone = serde_json::Map::new();
    bone.insert(
        "name".to_owned(),
        serde_json::Value::String(name.to_owned()),
    );
    if let Some(parent) = parent.filter(|parent| !parent.is_empty()) {
        if !bones
            .iter()
            .any(|bone| bone.get("name").and_then(serde_json::Value::as_str) == Some(parent))
        {
            return Err(format!("Không tìm thấy parent bone `{parent}`."));
        }
        bone.insert(
            "parent".to_owned(),
            serde_json::Value::String(parent.to_owned()),
        );
    }
    bone.insert("x".to_owned(), serde_json::Value::from(x));
    bone.insert("y".to_owned(), serde_json::Value::from(y));
    bone.insert("rotation".to_owned(), serde_json::Value::from(rotation));
    bone.insert("length".to_owned(), serde_json::Value::from(length));
    bones.push(serde_json::Value::Object(bone));
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
fn delete_json_bone(json: &mut serde_json::Value, name: &str) -> Result<(), String> {
    crate::pipeline::v43::delete_bone(json, name)
}

fn create_json_constraint(
    json: &mut serde_json::Value,
    kind: &str,
    name: &str,
    bone: &str,
    target: &str,
) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Tên constraint không được để trống.".to_owned());
    }
    let bones = json
        .get("bones")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "JSON không có danh sách bones.".to_owned())?;
    if !bones
        .iter()
        .any(|item| item.get("name").and_then(serde_json::Value::as_str) == Some(bone))
    {
        return Err(format!("Không tìm thấy bone `{bone}`."));
    }
    if kind == "path" {
        if !json
            .get("slots")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|slots| {
                slots.iter().any(|slot| {
                    slot.get("name").and_then(serde_json::Value::as_str) == Some(target)
                })
            })
            || !has_path_attachment(json, target)
        {
            return Err(format!(
                "Path constraint cần target là slot có path attachment: `{target}`."
            ));
        }
    } else if !bones
        .iter()
        .any(|item| item.get("name").and_then(serde_json::Value::as_str) == Some(target))
    {
        return Err(format!("Không tìm thấy target bone `{target}`."));
    }
    if kind != "path" && bone == target {
        return Err("Bone bị ràng buộc và target phải khác nhau.".to_owned());
    }
    let entries = json
        .as_object_mut()
        .ok_or_else(|| "JSON root phải là object.".to_owned())?
        .entry(kind)
        .or_insert_with(|| serde_json::Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| format!("Danh sách constraint `{kind}` không hợp lệ."))?;
    if !matches!(kind, "ik" | "transform" | "path") {
        return Err(format!("Loại constraint không hỗ trợ: {kind}"));
    }
    if entries
        .iter()
        .any(|item| item.get("name").and_then(serde_json::Value::as_str) == Some(name))
    {
        return Err(format!("Constraint `{name}` đã tồn tại."));
    }
    let order = entries.len() as u64;
    let constraint = match kind {
        "ik" => serde_json::json!({
            "name": name,
            "order": order,
            "bones": [bone],
            "target": target,
            "mix": 1.0,
            "bendPositive": true,
            "compress": false,
            "stretch": false,
            "uniform": false
        }),
        "transform" => serde_json::json!({
            "name": name,
            "order": order,
            "bones": [bone],
            "target": target,
            "local": false,
            "relative": false,
            "rotation": 0.0,
            "x": 0.0,
            "y": 0.0,
            "scaleX": 0.0,
            "scaleY": 0.0,
            "shearY": 0.0,
            "rotateMix": 1.0,
            "translateMix": 1.0,
            "scaleMix": 1.0,
            "shearMix": 1.0
        }),
        "path" => serde_json::json!({
            "name": name,
            "order": order,
            "bones": [bone],
            "target": target,
            "positionMode": "percent",
            "spacingMode": "length",
            "rotateMode": "tangent",
            "rotation": 0.0,
            "position": 0.0,
            "spacing": 0.0,
            "rotateMix": 1.0,
            "translateMix": 1.0
        }),
        _ => return Err(format!("Loại constraint không hỗ trợ: {kind}")),
    };
    entries.push(constraint);
    Ok(())
}

fn delete_json_constraint(
    json: &mut serde_json::Value,
    kind: &str,
    name: &str,
) -> Result<(), String> {
    let entries = json
        .get_mut(kind)
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| format!("JSON không có danh sách constraint `{kind}`."))?;
    let index = entries
        .iter()
        .position(|item| item.get("name").and_then(serde_json::Value::as_str) == Some(name))
        .ok_or_else(|| format!("Không tìm thấy constraint `{name}`."))?;
    entries.remove(index);
    Ok(())
}

fn has_path_attachment(json: &serde_json::Value, slot_name: &str) -> bool {
    let Some(skins) = json.get("skins") else {
        return false;
    };
    let skin_values = match skins {
        serde_json::Value::Array(skins) => skins.iter().collect::<Vec<_>>(),
        serde_json::Value::Object(skins) => skins.values().collect::<Vec<_>>(),
        _ => Vec::new(),
    };
    skin_values.into_iter().any(|skin| {
        let attachments = skin.get("attachments").unwrap_or(skin);
        attachments
            .get(slot_name)
            .and_then(serde_json::Value::as_object)
            .is_some_and(|items| {
                items.values().any(|attachment| {
                    attachment.get("type").and_then(serde_json::Value::as_str) == Some("path")
                })
            })
    })
}

fn set_json_keyframe(
    json: &mut serde_json::Value,
    animation: &str,
    path: &[String],
    frame_index: usize,
    property: &str,
    value: &str,
) -> Result<(), String> {
    if property.is_empty() || path.is_empty() {
        return Err("Hãy chọn timeline và thuộc tính keyframe.".to_owned());
    }
    let mut node = json
        .get_mut("animations")
        .and_then(|animations| animations.get_mut(animation))
        .ok_or_else(|| format!("Không tìm thấy animation `{animation}`."))?;
    for segment in path {
        node = node
            .get_mut(segment)
            .ok_or_else(|| format!("Không tìm thấy timeline path `{}`.", path.join(" / ")))?;
    }
    let frame = node
        .as_array_mut()
        .and_then(|frames| frames.get_mut(frame_index))
        .ok_or_else(|| format!("Keyframe index {frame_index} không tồn tại."))?;
    let object = frame
        .as_object_mut()
        .ok_or_else(|| "Keyframe không phải object hợp lệ.".to_owned())?;
    if !object.contains_key(property) {
        return Err(format!(
            "Keyframe không có thuộc tính `{property}`; chỉ sửa trường hiện có để bảo toàn cấu trúc timeline."
        ));
    }
    object.insert(property.to_owned(), parse_edit_value(value)?);
    Ok(())
}

fn round_curve_coord(value: f64) -> f64 {
    (value * 10000.0).round() / 10000.0
}

fn write_38_curve_to_frame(
    object: &mut serde_json::Map<String, serde_json::Value>,
    curve_type: &str,
    c1: Option<f64>,
    c2: Option<f64>,
    c3: Option<f64>,
    c4: Option<f64>,
) -> Result<(), String> {
    object.remove("curve");
    object.remove("c2");
    object.remove("c3");
    object.remove("c4");
    match curve_type.trim().to_ascii_lowercase().as_str() {
        "linear" | "" => Ok(()),
        "stepped" => {
            object.insert("curve".to_owned(), serde_json::Value::from("stepped"));
            Ok(())
        }
        "bezier" => {
            let x1 = c1.unwrap_or(0.25);
            let y1 = c2.unwrap_or(0.0);
            let x2 = c3.unwrap_or(0.75);
            let y2 = c4.unwrap_or(1.0);
            if ![x1, y1, x2, y2].into_iter().all(f64::is_finite) {
                return Err("Thông số Bezier phải là số hữu hạn.".to_owned());
            }
            let x1 = round_curve_coord(x1.clamp(0.0, 1.0));
            let y1 = round_curve_coord(y1.clamp(-10.0, 10.0));
            let x2 = round_curve_coord(x2.clamp(0.0, 1.0));
            let y2 = round_curve_coord(y2.clamp(-10.0, 10.0));
            object.insert("curve".to_owned(), serde_json::Value::from(x1));
            object.insert("c2".to_owned(), serde_json::Value::from(y1));
            object.insert("c3".to_owned(), serde_json::Value::from(x2));
            object.insert("c4".to_owned(), serde_json::Value::from(y2));
            Ok(())
        }
        other => Err(format!("Loại curve không hợp lệ: `{other}`.")),
    }
}

fn set_json_keyframes_curve(
    json: &mut serde_json::Value,
    animation: &str,
    items: &[KeyframeCurveSpec],
) -> Result<(), String> {
    for item in items {
        if item.path.is_empty() {
            return Err("Thiếu đường dẫn timeline để cập nhật curve.".to_owned());
        }
        let mut node = json
            .get_mut("animations")
            .and_then(|animations| animations.get_mut(animation))
            .ok_or_else(|| format!("Không tìm thấy animation `{animation}`."))?;
        for segment in &item.path {
            node = node
                .get_mut(segment)
                .ok_or_else(|| format!("Không tìm thấy timeline `{}`.", item.path.join(" / ")))?;
        }
        let frames = node.as_array_mut().ok_or_else(|| {
            format!(
                "Timeline `{}` không phải mảng keyframe.",
                item.path.join(" / ")
            )
        })?;
        let frame_count = frames.len();
        let frame = frames
            .get_mut(item.frame_index)
            .ok_or_else(|| format!("Keyframe index {} không tồn tại.", item.frame_index))?;
        let object = frame
            .as_object_mut()
            .ok_or_else(|| "Keyframe không phải object hợp lệ.".to_owned())?;
        // Keyframe cuối cùng không có đoạn chuyển tiếp phía sau; bỏ qua nếu nằm trong chọn nhiều key
        if item.frame_index + 1 >= frame_count {
            if items.len() == 1 {
                return Err(
                    "Keyframe cuối cùng không có đoạn chuyển tiếp phía sau để chỉnh curve."
                        .to_owned(),
                );
            }
            continue;
        }
        write_38_curve_to_frame(object, &item.curve_type, item.c1, item.c2, item.c3, item.c4)?;
    }
    Ok(())
}

fn round_key_time(time: f32) -> f64 {
    ((time as f64) * 10000.0).round() / 10000.0
}

fn round_key_val(value: f32) -> f64 {
    ((value as f64) * 10000.0).round() / 10000.0
}

fn frame_time_of(frame: &serde_json::Value) -> f64 {
    frame
        .get("time")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(0.0)
}

fn upsert_json_bone_keyframe(
    json: &mut serde_json::Value,
    animation: &str,
    bone: &str,
    property: &str,
    time: f32,
    angle: Option<f32>,
    x: Option<f32>,
    y: Option<f32>,
) -> Result<(), String> {
    upsert_json_bone_keyframe_with_curve(json, animation, bone, property, time, angle, x, y, None)
}

#[allow(clippy::too_many_arguments)]
fn upsert_json_bone_keyframe_with_curve(
    json: &mut serde_json::Value,
    animation: &str,
    bone: &str,
    property: &str,
    time: f32,
    angle: Option<f32>,
    x: Option<f32>,
    y: Option<f32>,
    default_curve: Option<&DefaultKeyframeCurveSpec>,
) -> Result<(), String> {
    if !matches!(property, "rotate" | "translate" | "scale" | "shear") {
        return Err(format!("Thuộc tính timeline bone không hỗ trợ: {property}"));
    }
    if !time.is_finite() || time < 0.0 {
        return Err("Thời gian keyframe không hợp lệ.".to_owned());
    }
    let anim = json
        .get_mut("animations")
        .and_then(|animations| animations.get_mut(animation))
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| format!("Không tìm thấy animation `{animation}`."))?;
    let bones_entry = anim
        .entry("bones".to_owned())
        .or_insert_with(|| serde_json::json!({}));
    let bones_map = bones_entry
        .as_object_mut()
        .ok_or_else(|| "Mục `bones` trong animation không phải object.".to_owned())?;
    let bone_entry = bones_map
        .entry(bone.to_owned())
        .or_insert_with(|| serde_json::json!({}));
    let bone_map = bone_entry
        .as_object_mut()
        .ok_or_else(|| format!("Timeline của bone `{bone}` không phải object."))?;
    let track_entry = bone_map
        .entry(property.to_owned())
        .or_insert_with(|| serde_json::json!([]));
    let frames = track_entry
        .as_array_mut()
        .ok_or_else(|| format!("Timeline `{property}` của bone `{bone}` không phải array."))?;

    let target_time = round_key_time(time);
    let mut fields: Vec<(&'static str, f64)> = Vec::new();
    match property {
        "rotate" => {
            let val = angle.ok_or_else(|| "Thiếu giá trị góc xoay.".to_owned())?;
            if !val.is_finite() {
                return Err("Góc xoay phải là số hữu hạn.".to_owned());
            }
            fields.push(("angle", round_key_val(val)));
        }
        "translate" | "scale" | "shear" => {
            let xv = x.ok_or_else(|| "Thiếu giá trị X.".to_owned())?;
            let yv = y.ok_or_else(|| "Thiếu giá trị Y.".to_owned())?;
            if !xv.is_finite() || !yv.is_finite() {
                return Err("Giá trị X/Y phải là số hữu hạn.".to_owned());
            }
            fields.push(("x", round_key_val(xv)));
            fields.push(("y", round_key_val(yv)));
        }
        _ => {}
    }

    if let Some(existing) = frames
        .iter_mut()
        .find(|frame| (frame_time_of(frame) - target_time).abs() <= 0.0005)
    {
        let obj = existing
            .as_object_mut()
            .ok_or_else(|| "Keyframe không phải object hợp lệ.".to_owned())?;
        obj.insert("time".to_owned(), serde_json::Value::from(target_time));
        for (k, v) in fields {
            obj.insert(k.to_owned(), serde_json::Value::from(v));
        }
    } else {
        let mut obj = serde_json::Map::new();
        obj.insert("time".to_owned(), serde_json::Value::from(target_time));
        for (k, v) in fields {
            obj.insert(k.to_owned(), serde_json::Value::from(v));
        }
        if let Some(dc) = default_curve {
            write_38_curve_to_frame(&mut obj, &dc.curve_type, dc.c1, dc.c2, dc.c3, dc.c4)?;
        }
        frames.push(serde_json::Value::Object(obj));
        frames.sort_by(|a, b| {
            frame_time_of(a)
                .partial_cmp(&frame_time_of(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }
    Ok(())
}

fn cleanup_empty_timeline_containers(anim_node: &mut serde_json::Value, path: &[String]) {
    if path.len() < 2 {
        return;
    }
    let mut depth = path.len();
    while depth >= 2 {
        let parent_path = &path[..depth - 1];
        let child_key = &path[depth - 1];
        let mut parent = Some(&mut *anim_node);
        for seg in parent_path {
            parent = parent.and_then(|v| v.get_mut(seg));
        }
        let should_prune =
            parent
                .as_ref()
                .and_then(|p| p.get(child_key))
                .is_some_and(|v| match v {
                    serde_json::Value::Array(arr) => arr.is_empty(),
                    serde_json::Value::Object(map) => map.is_empty(),
                    _ => false,
                });
        if !should_prune {
            break;
        }
        if let Some(serde_json::Value::Object(map)) = parent {
            map.remove(child_key);
        }
        depth -= 1;
    }
}

fn delete_json_keyframes(
    json: &mut serde_json::Value,
    animation: &str,
    items: &[KeyframeDeleteSpec],
) -> Result<(), String> {
    if items.is_empty() {
        return Err("No keyframes selected to delete.".to_owned());
    }
    let anim = json
        .get_mut("animations")
        .and_then(|animations| animations.get_mut(animation))
        .ok_or_else(|| format!("Không tìm thấy animation `{animation}`."))?;

    let mut by_path: std::collections::BTreeMap<Vec<String>, Vec<usize>> =
        std::collections::BTreeMap::new();
    for item in items {
        if item.path.is_empty() {
            return Err("Đường dẫn timeline không hợp lệ.".to_owned());
        }
        by_path
            .entry(item.path.clone())
            .or_default()
            .push(item.frame_index);
    }

    for (path, mut indices) in by_path {
        indices.sort_unstable_by(|a, b| b.cmp(a));
        indices.dedup();
        {
            let mut node = &mut *anim;
            for segment in &path {
                node = node.get_mut(segment).ok_or_else(|| {
                    format!("Không tìm thấy timeline path `{}`.", path.join(" / "))
                })?;
            }
            let frames = node
                .as_array_mut()
                .ok_or_else(|| "Timeline không phải danh sách keyframe hợp lệ.".to_owned())?;
            for &frame_index in &indices {
                if frame_index >= frames.len() {
                    return Err(format!("Keyframe index {frame_index} không tồn tại."));
                }
            }
            for frame_index in indices {
                frames.remove(frame_index);
            }
        }
        cleanup_empty_timeline_containers(anim, &path);
    }
    Ok(())
}

fn delete_json_keyframe(
    json: &mut serde_json::Value,
    animation: &str,
    path: &[String],
    frame_index: usize,
) -> Result<(), String> {
    delete_json_keyframes(
        json,
        animation,
        &[KeyframeDeleteSpec {
            path: path.to_vec(),
            frame_index,
        }],
    )
}

fn move_json_keyframes(
    json: &mut serde_json::Value,
    animation: &str,
    moves: &[KeyframeMoveSpec],
) -> Result<Vec<MovedKeyframeRef>, String> {
    if moves.is_empty() {
        return Err("No keyframes to move.".to_owned());
    }
    let anim = json
        .get_mut("animations")
        .and_then(|animations| animations.get_mut(animation))
        .ok_or_else(|| format!("Không tìm thấy animation `{animation}`."))?;

    let mut by_path: std::collections::BTreeMap<
        Vec<String>,
        std::collections::BTreeMap<usize, f64>,
    > = std::collections::BTreeMap::new();
    for m in moves {
        if m.path.is_empty() {
            return Err("Đường dẫn timeline không hợp lệ.".to_owned());
        }
        if !m.new_time.is_finite() || m.new_time < 0.0 {
            return Err("Keyframe time must be >= 0 and finite.".to_owned());
        }
        by_path
            .entry(m.path.clone())
            .or_default()
            .insert(m.frame_index, round_key_time(m.new_time));
    }

    let mut result = Vec::new();
    for (path, index_map) in by_path {
        let mut node = &mut *anim;
        for segment in &path {
            node = node
                .get_mut(segment)
                .ok_or_else(|| format!("Không tìm thấy timeline path `{}`.", path.join(" / ")))?;
        }
        let frames = node
            .as_array_mut()
            .ok_or_else(|| "Timeline không phải danh sách keyframe hợp lệ.".to_owned())?;

        for &idx in index_map.keys() {
            if idx >= frames.len() {
                return Err(format!("Keyframe index {idx} không tồn tại."));
            }
        }

        let mut extracted: Vec<(usize, f64, serde_json::Value)> =
            Vec::with_capacity(index_map.len());
        for (&idx, &target_time) in index_map.iter().rev() {
            let mut obj_val = frames.remove(idx);
            let obj = obj_val
                .as_object_mut()
                .ok_or_else(|| "Keyframe không phải object hợp lệ.".to_owned())?;
            obj.insert("time".to_owned(), serde_json::Value::from(target_time));
            extracted.push((idx, target_time, obj_val));
        }
        extracted.reverse();

        let mut target_times: Vec<f64> = Vec::new();
        for (_, target_time, moved_val) in extracted {
            frames.retain(|frame| (frame_time_of(frame) - target_time).abs() > 0.0005);
            let insert_pos = frames
                .iter()
                .position(|frame| frame_time_of(frame) > target_time)
                .unwrap_or(frames.len());
            frames.insert(insert_pos, moved_val);
            if !target_times
                .iter()
                .any(|t: &f64| (*t - target_time).abs() <= 0.0005)
            {
                target_times.push(target_time);
            }
        }

        for target_time in target_times {
            if let Some(final_idx) = frames
                .iter()
                .position(|frame| (frame_time_of(frame) - target_time).abs() <= 0.0005)
            {
                result.push(MovedKeyframeRef {
                    path: path.clone(),
                    time: target_time as f32,
                    frame_index: final_idx,
                });
            }
        }
    }
    Ok(result)
}

fn move_json_keyframe(
    json: &mut serde_json::Value,
    animation: &str,
    path: &[String],
    frame_index: usize,
    new_time: f32,
) -> Result<usize, String> {
    let moved = move_json_keyframes(
        json,
        animation,
        &[KeyframeMoveSpec {
            path: path.to_vec(),
            frame_index,
            new_time,
        }],
    )?;
    moved
        .first()
        .map(|item| item.frame_index)
        .ok_or_else(|| "Không thể xác định keyframe sau khi di chuyển.".to_owned())
}

fn parse_edit_value(value: &str) -> Result<serde_json::Value, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("Giá trị chỉnh sửa không được để trống.".to_owned());
    }
    if value == "true" || value == "false" {
        return Ok(serde_json::Value::Bool(value == "true"));
    }
    if value.starts_with('[') || value.starts_with('{') {
        let parsed: serde_json::Value = serde_json::from_str(value)
            .map_err(|error| format!("JSON value không hợp lệ: {error}"))?;
        if !parsed.is_array() && !parsed.is_object() {
            return Err("Giá trị JSON phải là array hoặc object.".to_owned());
        }
        return Ok(parsed);
    }
    if let Ok(number) = value.parse::<f64>() {
        if !number.is_finite() {
            return Err("Giá trị phải là số hữu hạn.".to_owned());
        }
        return Ok(serde_json::Value::from(number));
    }
    Ok(serde_json::Value::String(value.to_owned()))
}

fn set_json_number(
    json: &mut serde_json::Value,
    section: &str,
    name: &str,
    property: &str,
    value: f32,
) -> Result<(), String> {
    let json_property = match property {
        "scale_x" => "scaleX",
        "scale_y" => "scaleY",
        "shear_x" => "shearX",
        "shear_y" => "shearY",
        _ => property,
    };
    let items = json
        .get_mut(section)
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| format!("JSON không có danh sách {section}."))?;
    let item = items
        .iter_mut()
        .find(|item| item.get("name").and_then(serde_json::Value::as_str) == Some(name))
        .ok_or_else(|| format!("Không tìm thấy {section} `{name}` trong JSON nguồn."))?;
    let object = item
        .as_object_mut()
        .ok_or_else(|| format!("Dữ liệu {section} `{name}` không hợp lệ."))?;
    object.insert(json_property.to_owned(), serde_json::Value::from(value));
    Ok(())
}

fn set_json_slot(
    json: &mut serde_json::Value,
    name: &str,
    color: [f32; 4],
    attachment: Option<&str>,
) -> Result<(), String> {
    let items = json
        .get_mut("slots")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| "JSON không có danh sách slots.".to_owned())?;
    let item = items
        .iter_mut()
        .find(|item| item.get("name").and_then(serde_json::Value::as_str) == Some(name))
        .ok_or_else(|| format!("Không tìm thấy slot `{name}` trong JSON nguồn."))?;
    let object = item
        .as_object_mut()
        .ok_or_else(|| format!("Dữ liệu slot `{name}` không hợp lệ."))?;
    let color = color.map(|component| (component.clamp(0.0, 1.0) * 255.0).round() as u8);
    object.insert(
        "color".to_owned(),
        serde_json::Value::String(format!(
            "{:02x}{:02x}{:02x}{:02x}",
            color[0], color[1], color[2], color[3]
        )),
    );
    match attachment.filter(|value| !value.is_empty()) {
        Some(attachment) => {
            object.insert(
                "attachment".to_owned(),
                serde_json::Value::String(attachment.to_owned()),
            );
        }
        None => {
            object.remove("attachment");
        }
    }
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::too_many_arguments)]
fn set_json_bone_properties(
    json: &mut serde_json::Value,
    bone_name: &str,
    transform_mode: Option<&str>,
    color: Option<&str>,
    clear_color: bool,
    parent: Option<&str>,
    clear_parent: bool,
    new_name: Option<&str>,
) -> Result<(), String> {
    crate::pipeline::set_bone_properties_shared(
        json,
        bone_name,
        transform_mode,
        "transform",
        color,
        clear_color,
        parent,
        clear_parent,
        new_name,
        crate::pipeline::v43::rename_bone_in_constraints,
    )
}

#[cfg_attr(not(test), allow(dead_code))]
#[allow(clippy::too_many_arguments)]
fn set_json_attachment_properties(
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    path: Option<&str>,
    clear_path: bool,
    color: Option<&str>,
    clear_color: bool,
    export: Option<bool>,
    new_name: Option<&str>,
) -> Result<(), String> {
    crate::pipeline::set_attachment_properties_shared(
        json,
        skin_name,
        slot_name,
        attachment_name,
        path,
        clear_path,
        color,
        clear_color,
        export,
        new_name,
        crate::pipeline::v43::rename_deform_timelines,
    )
}

fn reset_json_attachment_for_version(
    ver: SpineVersion,
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    img_w: u32,
    img_h: u32,
) -> Result<(), String> {
    let old_att = get_json_attachment(json, skin_name, slot_name, attachment_name)?.clone();
    if let Some(old_obj) = old_att.as_object() {
        if crate::pipeline::is_linked_mesh_obj(old_obj) {
            return Err(format!(
                "Không thể Reset linkedmesh `{attachment_name}`; hãy chỉnh sửa mesh gốc."
            ));
        }
        let att_type = old_obj
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("region");
        if att_type == "mesh" && crate::auto_mesh::is_weighted_mesh_obj(old_obj) {
            return Err(format!(
                "Không thể Reset weighted mesh `{attachment_name}` vì mesh đang gắn trọng số bone."
            ));
        }
        if att_type == "mesh" {
            let quad = crate::auto_mesh::reset_mesh_to_quad(&old_att, img_w, img_h);
            set_json_attachment_auto_mesh_for_version(
                ver,
                json,
                skin_name,
                slot_name,
                attachment_name,
                quad,
                &old_att,
            )?;
        }
    }
    let slot_att = get_json_attachment_mut(json, skin_name, slot_name, attachment_name)?;
    if let Some(obj) = slot_att.as_object_mut() {
        obj.remove("color");
    }
    Ok(())
}

#[cfg_attr(not(test), allow(dead_code))]
fn reset_json_attachment(
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
    img_w: u32,
    img_h: u32,
) -> Result<(), String> {
    reset_json_attachment_for_version(
        SpineVersion::V38,
        json,
        skin_name,
        slot_name,
        attachment_name,
        img_w,
        img_h,
    )
}

#[cfg_attr(not(test), allow(dead_code))]
fn delete_json_attachment(
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
) -> Result<(), String> {
    crate::pipeline::delete_attachment_shared(
        json,
        skin_name,
        slot_name,
        attachment_name,
        crate::pipeline::v43::prune_deform_timelines_for_attachment,
    )
}

#[cfg_attr(not(test), allow(dead_code))]
fn duplicate_json_attachment(
    json: &mut serde_json::Value,
    skin_name: &str,
    slot_name: &str,
    attachment_name: &str,
) -> Result<String, String> {
    crate::pipeline::duplicate_attachment_shared(json, skin_name, slot_name, attachment_name)
}

fn set_json_slot_bone(
    json: &mut serde_json::Value,
    slot_name: &str,
    bone_name: &str,
) -> Result<(), String> {
    let bone_exists = json
        .get("bones")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|bones| {
            bones
                .iter()
                .any(|b| b.get("name").and_then(serde_json::Value::as_str) == Some(bone_name))
        });
    if !bone_exists {
        return Err(format!("Không tìm thấy bone `{bone_name}`."));
    }
    let slots = json
        .get_mut("slots")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| "JSON không có danh sách slots.".to_owned())?;
    let slot = slots
        .iter_mut()
        .find(|s| s.get("name").and_then(serde_json::Value::as_str) == Some(slot_name))
        .ok_or_else(|| format!("Không tìm thấy slot `{slot_name}`."))?;
    slot.as_object_mut()
        .ok_or_else(|| format!("Invalid slot data for `{slot_name}`."))?
        .insert(
            "bone".to_owned(),
            serde_json::Value::String(bone_name.to_owned()),
        );
    Ok(())
}

/// Apply Spine DrawOrder offsets to a setup slot list, yielding the resulting
/// bottom-to-top slot index order.
fn apply_draw_order_offsets(setup_names: &[String], offsets: &[(String, i32)]) -> Vec<usize> {
    let n = setup_names.len();
    if n == 0 || offsets.is_empty() {
        return (0..n).collect();
    }
    let idx_by_name: std::collections::HashMap<&str, usize> = setup_names
        .iter()
        .enumerate()
        .map(|(i, s)| (s.as_str(), i))
        .collect();
    let mut draw_order: Vec<Option<usize>> = vec![None; n];
    let mut unchanged: Vec<usize> = Vec::with_capacity(n);
    let mut original_index = 0usize;
    let mut sorted_offsets: Vec<(usize, i32)> = offsets
        .iter()
        .filter_map(|(name, off)| idx_by_name.get(name.as_str()).map(|&si| (si, *off)))
        .collect();
    sorted_offsets.sort_by_key(|(si, _)| *si);
    sorted_offsets.dedup_by_key(|(si, _)| *si);
    for (slot_index, offset) in sorted_offsets {
        while original_index < slot_index {
            unchanged.push(original_index);
            original_index += 1;
        }
        let target = (slot_index as isize + offset as isize).clamp(0, (n - 1) as isize) as usize;
        draw_order[target] = Some(slot_index);
        original_index += 1;
    }
    while original_index < n {
        unchanged.push(original_index);
        original_index += 1;
    }
    for i in (0..n).rev() {
        if draw_order[i].is_none() {
            if let Some(u) = unchanged.pop() {
                draw_order[i] = Some(u);
            }
        }
    }
    let mut result: Vec<usize> = draw_order.into_iter().flatten().collect();
    if result.len() != n {
        let seen: std::collections::HashSet<usize> = result.iter().copied().collect();
        for i in 0..n {
            if !seen.contains(&i) {
                result.push(i);
            }
        }
    }
    result
}

/// Compute minimal Spine DrawOrder offsets `(setup_slot_index, offset)` from
/// a target bottom-to-top slot index order, using Longest Increasing Subsequence.
fn compute_draw_order_offsets(slot_count: usize, target_order: &[usize]) -> Vec<(usize, i32)> {
    let mut offsets = Vec::new();
    if target_order.len() != slot_count || slot_count == 0 {
        return offsets;
    }
    let mut pos = vec![0usize; slot_count];
    for (p, &s) in target_order.iter().enumerate() {
        if s < slot_count {
            pos[s] = p;
        }
    }
    let mut lis_len = vec![1usize; slot_count];
    let mut lis_prev = vec![None::<usize>; slot_count];
    let mut best_len = 0usize;
    let mut best_end = None::<usize>;
    for p in 0..slot_count {
        for q in 0..p {
            if target_order[q] < target_order[p] && lis_len[q] + 1 > lis_len[p] {
                lis_len[p] = lis_len[q] + 1;
                lis_prev[p] = Some(q);
            }
        }
        if lis_len[p] > best_len {
            best_len = lis_len[p];
            best_end = Some(p);
        }
    }
    let mut unchanged = vec![false; slot_count];
    let mut cur = best_end;
    while let Some(c) = cur {
        let s = target_order[c];
        if s < slot_count {
            unchanged[s] = true;
        }
        cur = lis_prev[c];
    }
    for s in 0..slot_count {
        if !unchanged[s] {
            offsets.push((s, pos[s] as i32 - s as i32));
        }
    }
    offsets
}

fn parse_draw_order_frame_offsets(frame: &serde_json::Value) -> Vec<(String, i32)> {
    frame
        .get("offsets")
        .and_then(serde_json::Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|entry| {
                    let slot = entry.get("slot").and_then(serde_json::Value::as_str)?;
                    let offset = entry
                        .get("offset")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(0) as i32;
                    Some((slot.to_owned(), offset))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn set_json_draw_order(
    json: &mut serde_json::Value,
    ordered_slots: &[String],
    animation: Option<&str>,
    time: Option<f32>,
    keyframe_mode: bool,
) -> Result<(), String> {
    let setup_slots = json
        .get("slots")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| "Skeleton JSON has no `slots` array.".to_owned())?;
    let setup_names: Vec<String> = setup_slots
        .iter()
        .map(|s| {
            s.get("name")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned()
        })
        .collect();
    if ordered_slots.len() != setup_names.len() {
        return Err(format!(
            "Draw Order requires all {} slots (received {}).",
            setup_names.len(),
            ordered_slots.len()
        ));
    }
    let setup_index: std::collections::HashMap<&str, usize> = setup_names
        .iter()
        .enumerate()
        .map(|(i, name)| (name.as_str(), i))
        .collect();
    let mut seen = std::collections::HashSet::with_capacity(ordered_slots.len());
    let mut target_indices = Vec::with_capacity(ordered_slots.len());
    for name in ordered_slots {
        let Some(&idx) = setup_index.get(name.as_str()) else {
            return Err(format!("Unknown slot `{name}` in Draw Order."));
        };
        if !seen.insert(idx) {
            return Err(format!("Duplicate slot `{name}` in Draw Order."));
        }
        target_indices.push(idx);
    }

    if !keyframe_mode {
        // Setup Pose: reorder `slots` array directly (bottom-to-top) and remap
        // existing animation `drawOrder` offsets so animations keep their exact visual order.
        let new_slots_val: Vec<serde_json::Value> = target_indices
            .iter()
            .map(|&old_idx| setup_slots[old_idx].clone())
            .collect();
        let new_index: std::collections::HashMap<&str, usize> = ordered_slots
            .iter()
            .enumerate()
            .map(|(i, name)| (name.as_str(), i))
            .collect();
        if let Some(anims) = json
            .get_mut("animations")
            .and_then(serde_json::Value::as_object_mut)
        {
            for anim_val in anims.values_mut() {
                let Some(anim_obj) = anim_val.as_object_mut() else {
                    continue;
                };
                let key_name = if anim_obj.contains_key("drawOrder") {
                    Some("drawOrder")
                } else if anim_obj.contains_key("draworder") {
                    Some("draworder")
                } else {
                    None
                };
                let Some(key_name) = key_name else {
                    continue;
                };
                let Some(frames) = anim_obj
                    .get_mut(key_name)
                    .and_then(serde_json::Value::as_array_mut)
                else {
                    continue;
                };
                for frame in frames.iter_mut() {
                    let old_offsets = parse_draw_order_frame_offsets(frame);
                    if old_offsets.is_empty() {
                        continue; // Keep reset-to-setup frames as reset frames.
                    }
                    let abs_old_indices = apply_draw_order_offsets(&setup_names, &old_offsets);
                    let abs_in_new: Vec<usize> = abs_old_indices
                        .iter()
                        .filter_map(|&oi| new_index.get(setup_names[oi].as_str()).copied())
                        .collect();
                    let next_offsets = compute_draw_order_offsets(ordered_slots.len(), &abs_in_new);
                    if let Some(fobj) = frame.as_object_mut() {
                        if next_offsets.is_empty() {
                            fobj.remove("offsets");
                        } else {
                            let arr = next_offsets
                                .into_iter()
                                .map(|(si, off)| {
                                    serde_json::json!({
                                        "slot": ordered_slots[si],
                                        "offset": off,
                                    })
                                })
                                .collect();
                            fobj.insert("offsets".to_owned(), serde_json::Value::Array(arr));
                        }
                    }
                }
            }
        }
        if let Some(root_obj) = json.as_object_mut() {
            root_obj.insert("slots".to_owned(), serde_json::Value::Array(new_slots_val));
        }
        return Ok(());
    }

    // Animate / Keyframe mode: upsert `animations[animation].drawOrder` keyframe at `time`.
    let anim_name = animation
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Select an animation to key Draw Order.".to_owned())?;
    let t = time.unwrap_or(0.0);
    if !t.is_finite() || t < 0.0 {
        return Err("Keyframe time must be >= 0 and finite.".to_owned());
    }
    let rounded_t = round_key_time(t);
    let offsets = compute_draw_order_offsets(setup_names.len(), &target_indices);
    let mut key_obj = serde_json::Map::new();
    key_obj.insert("time".to_owned(), serde_json::Value::from(rounded_t));
    if !offsets.is_empty() {
        let arr = offsets
            .into_iter()
            .map(|(si, off)| {
                serde_json::json!({
                    "slot": setup_names[si],
                    "offset": off,
                })
            })
            .collect();
        key_obj.insert("offsets".to_owned(), serde_json::Value::Array(arr));
    }

    let anim_obj = json
        .get_mut("animations")
        .and_then(|a| a.get_mut(anim_name))
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| format!("Animation `{anim_name}` not found."))?;
    // Normalize legacy `draworder` key into `drawOrder`.
    if !anim_obj.contains_key("drawOrder") {
        if let Some(legacy) = anim_obj.remove("draworder") {
            anim_obj.insert("drawOrder".to_owned(), legacy);
        }
    }
    let frames = anim_obj
        .entry("drawOrder".to_owned())
        .or_insert_with(|| serde_json::Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| "Invalid `drawOrder` timeline.".to_owned())?;
    frames.retain(|f| (frame_time_of(f) - rounded_t).abs() > 0.0005);
    let insert_pos = frames
        .iter()
        .position(|f| frame_time_of(f) > rounded_t)
        .unwrap_or(frames.len());
    frames.insert(insert_pos, serde_json::Value::Object(key_obj));
    Ok(())
}

fn set_json_slot_attachment_keyframe(
    json: &mut serde_json::Value,
    animation: &str,
    slot_name: &str,
    time: f32,
    attachment: Option<&str>,
) -> Result<(), String> {
    let slot_exists = json
        .get("slots")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|slots| {
            slots
                .iter()
                .any(|s| s.get("name").and_then(serde_json::Value::as_str) == Some(slot_name))
        });
    if !slot_exists {
        return Err(format!("Slot `{slot_name}` not found."));
    }
    let rounded_t = round_key_time(time);
    let anim_obj = json
        .get_mut("animations")
        .and_then(|a| a.get_mut(animation))
        .and_then(serde_json::Value::as_object_mut)
        .ok_or_else(|| format!("Animation `{animation}` not found."))?;
    let slots_map = anim_obj
        .entry("slots".to_owned())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
        .as_object_mut()
        .ok_or_else(|| "Invalid `slots` animation map.".to_owned())?;
    let slot_tracks = slots_map
        .entry(slot_name.to_owned())
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()))
        .as_object_mut()
        .ok_or_else(|| format!("Invalid timeline map for slot `{slot_name}`."))?;
    let frames = slot_tracks
        .entry("attachment".to_owned())
        .or_insert_with(|| serde_json::Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| format!("Invalid attachment timeline for slot `{slot_name}`."))?;

    let mut key_obj = serde_json::Map::new();
    key_obj.insert("time".to_owned(), serde_json::Value::from(rounded_t));
    if let Some(att) = attachment.filter(|s| !s.is_empty()) {
        key_obj.insert(
            "name".to_owned(),
            serde_json::Value::String(att.to_owned()),
        );
    } else {
        key_obj.insert("name".to_owned(), serde_json::Value::Null);
    }
    frames.retain(|f| (frame_time_of(f) - rounded_t).abs() > 0.0005);
    let insert_pos = frames
        .iter()
        .position(|f| frame_time_of(f) > rounded_t)
        .unwrap_or(frames.len());
    frames.insert(insert_pos, serde_json::Value::Object(key_obj));
    Ok(())
}

#[cfg(test)]
fn scale_json_bones(json: &mut serde_json::Value, factor: f32) -> Result<(), String> {
    let bones = json
        .get_mut("bones")
        .and_then(serde_json::Value::as_array_mut)
        .ok_or_else(|| "JSON không có danh sách bones.".to_owned())?;
    for bone in bones {
        let object = bone
            .as_object_mut()
            .ok_or_else(|| "Dữ liệu bone trong JSON không hợp lệ.".to_owned())?;
        if let Some(length) = object.get("length").and_then(serde_json::Value::as_f64) {
            object.insert(
                "length".to_owned(),
                serde_json::Value::from(length * f64::from(factor)),
            );
        }
    }
    Ok(())
}

fn load_asset(input: &Path, atlas: Option<&str>) -> Result<SpineAsset, String> {
    SpineAsset::load(input, atlas)
        .map_err(|error| format!("Không thể tải {}: {error:#}", input.display()))
}

fn resolve_atlas(input: &Path, atlas: Option<&str>) -> Option<PathBuf> {
    atlas.map(PathBuf::from).or_else(|| {
        let inferred = input.with_extension("atlas");
        inferred.exists().then_some(inferred)
    })
}

fn looks_like_spine_json(path: &Path) -> bool {
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let Ok(val) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return false;
    };
    let Some(obj) = val.as_object() else {
        return false;
    };
    obj.contains_key("bones")
        || obj.contains_key("skeleton")
        || obj.contains_key("slots")
        || obj.contains_key("skins")
        || obj.contains_key("animations")
}

fn collect_import_candidates(
    dir: &Path,
    depth: usize,
    skeletons: &mut Vec<(usize, bool, PathBuf)>,
    atlases: &mut Vec<(usize, PathBuf)>,
    png_count: &mut usize,
) -> Result<(), String> {
    if depth > 4 {
        return Ok(());
    }
    let entries =
        fs::read_dir(dir).map_err(|e| format!("Không thể đọc thư mục {}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if !name.starts_with('.') && name != "target" && name != "node_modules" {
                collect_import_candidates(&path, depth + 1, skeletons, atlases, png_count)?;
            }
            continue;
        }
        if name.starts_with(".spine-toolkit-tmp-") {
            continue;
        }
        let Some(ext) = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
        else {
            continue;
        };
        match ext.as_str() {
            "skel" => skeletons.push((depth, false, path)),
            "json" => {
                if looks_like_spine_json(&path) {
                    skeletons.push((depth, true, path));
                }
            }
            "atlas" => atlases.push((depth, path)),
            "png" => *png_count += 1,
            _ => {}
        }
    }
    Ok(())
}

fn spine_version_family(ver: SpineVersion) -> &'static str {
    match ver {
        SpineVersion::V38 => "3.8",
        SpineVersion::V41 => "4.1",
        SpineVersion::V43 => "4.3",
    }
}

fn check_version_pair_match(
    skel_name: &str,
    skel_ver: SpineVersion,
    skel_raw: Option<&str>,
    atlas_name: &str,
    atlas_ver: AtlasVersion,
) -> Result<(), String> {
    let skel_family = spine_version_family(skel_ver);
    let atlas_family = atlas_ver.label();
    if (skel_ver == SpineVersion::V38) == (atlas_ver == AtlasVersion::V38) {
        Ok(())
    } else {
        let skel_desc = match skel_raw {
            Some(raw) if !raw.is_empty() && raw != skel_family => {
                format!("{raw} ({skel_family} series)")
            }
            _ => skel_family.to_owned(),
        };
        Err(format!(
            "Spine version mismatch: {skel_name} (Spine {skel_desc}) and {atlas_name} (Spine {atlas_family}). Please use matching .skel/.json and .atlas versions."
        ))
    }
}

fn relative_display_name(folder: &Path, path: &Path) -> String {
    let rel = path
        .strip_prefix(folder)
        .ok()
        .map(|p| p.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            path.file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.to_string_lossy().into_owned())
        });
    rel.replace('\\', "/")
}

fn inspect_folder_path(folder: &Path) -> FolderInspectResult {
    let folder_str = folder.to_string_lossy().into_owned();
    let empty_err = |msg: String| FolderInspectResult {
        folder: folder_str.clone(),
        can_import: false,
        version_match: false,
        error: Some(msg),
        png_count: 0,
        selected_skeleton: None,
        selected_atlas: None,
        skeletons: Vec::new(),
        atlases: Vec::new(),
    };
    if folder.as_os_str().is_empty() || !folder.exists() || !folder.is_dir() {
        return empty_err(format!(
            "Folder does not exist or is invalid: {}",
            folder.display()
        ));
    }

    let mut skeletons_raw: Vec<(usize, bool, PathBuf)> = Vec::new();
    let mut atlases_raw: Vec<(usize, PathBuf)> = Vec::new();
    let mut png_count = 0usize;
    if let Err(err) = collect_import_candidates(
        folder,
        0,
        &mut skeletons_raw,
        &mut atlases_raw,
        &mut png_count,
    ) {
        return empty_err(err);
    }

    let mut best: Option<((bool, usize, bool, bool, String), PathBuf, PathBuf)> = None;
    for (s_depth, is_json, s_path) in &skeletons_raw {
        let s_stem = s_path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
        for (a_depth, a_path) in &atlases_raw {
            let a_stem = a_path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let stem_match = s_stem.eq_ignore_ascii_case(a_stem);
            let same_dir = s_path.parent() == a_path.parent();
            let is_41_json = *is_json
                && codec_v43::detect_skeleton_version(s_path)
                    .is_ok_and(|(version, _)| version == SpineVersion::V41);
            let score = (
                !(stem_match && same_dir),
                s_depth + a_depth,
                is_41_json,
                !*is_json,
                s_path.to_string_lossy().into_owned(),
            );
            let take = match &best {
                Some((best_score, _, _)) => score < *best_score,
                None => true,
            };
            if take {
                best = Some((score, s_path.clone(), a_path.clone()));
            }
        }
    }

    let chosen_skel_path = best
        .as_ref()
        .map(|(_, s, _)| s.clone())
        .or_else(|| skeletons_raw.first().map(|(_, _, p)| p.clone()));
    let chosen_atlas_path = best
        .as_ref()
        .map(|(_, _, a)| a.clone())
        .or_else(|| atlases_raw.first().map(|(_, p)| p.clone()));

    let mut detected_skel_pair: Option<(String, SpineVersion, Option<String>, bool)> = None;
    let mut skel_infos = Vec::with_capacity(skeletons_raw.len());
    for (_, is_json, s_path) in &skeletons_raw {
        let name = relative_display_name(folder, s_path);
        let is_selected = chosen_skel_path.as_ref() == Some(s_path);
        let (version, version_family, detected_opt) =
            match codec_v43::detect_skeleton_version(s_path) {
                Ok((ver, raw)) => {
                    let family = spine_version_family(ver).to_owned();
                    let ver_text = raw
                        .clone()
                        .unwrap_or_else(|| format!("{family} (default)"));
                    (ver_text, family, Some((ver, raw)))
                }
                Err(_) => ("unreadable".to_owned(), "unknown".to_owned(), None),
            };
        if is_selected {
            if let Some((ver, raw)) = detected_opt {
                detected_skel_pair = Some((name.clone(), ver, raw, *is_json));
            }
        }
        skel_infos.push(ImportFileVersionInfo {
            name,
            path: s_path.to_string_lossy().into_owned(),
            kind: if *is_json { "json" } else { "skel" }.to_owned(),
            version,
            version_family,
            is_selected,
        });
    }

    let mut detected_atlas_pair: Option<(String, AtlasVersion)> = None;
    let mut atlas_infos = Vec::with_capacity(atlases_raw.len());
    for (_, a_path) in &atlases_raw {
        let name = relative_display_name(folder, a_path);
        let is_selected = chosen_atlas_path.as_ref() == Some(a_path);
        let (version, version_family, detected_opt) = match fs::read_to_string(a_path) {
            Ok(txt) => {
                let ver = crate::atlas_io::detect_atlas_version(&txt);
                let label = if ver != AtlasVersion::V38
                    && detected_skel_pair
                        .as_ref()
                        .is_some_and(|(_, version, _, _)| *version == SpineVersion::V41)
                {
                    "4.x".to_owned()
                } else {
                    ver.label().to_owned()
                };
                (label.clone(), label, Some(ver))
            }
            Err(_) => ("unreadable".to_owned(), "unknown".to_owned(), None),
        };
        if is_selected {
            if let Some(ver) = detected_opt {
                detected_atlas_pair = Some((name.clone(), ver));
            }
        }
        atlas_infos.push(ImportFileVersionInfo {
            name,
            path: a_path.to_string_lossy().into_owned(),
            kind: "atlas".to_owned(),
            version,
            version_family,
            is_selected,
        });
    }

    skel_infos.sort_by(|a, b| b.is_selected.cmp(&a.is_selected).then(a.name.cmp(&b.name)));
    atlas_infos.sort_by(|a, b| b.is_selected.cmp(&a.is_selected).then(a.name.cmp(&b.name)));

    let selected_skeleton = skel_infos.iter().find(|item| item.is_selected).cloned();
    let selected_atlas = atlas_infos.iter().find(|item| item.is_selected).cloned();

    let mut missing = Vec::new();
    if skeletons_raw.is_empty() {
        missing.push(".skel/.json");
    }
    if atlases_raw.is_empty() {
        missing.push(".atlas");
    }
    if png_count == 0 {
        missing.push(".png");
    }

    let (can_import, version_match, error) = if !missing.is_empty() {
        (
            false,
            false,
            Some(format!(
                "Folder must contain .skel/.json, .atlas, and .png files. Missing: {}.",
                missing.join(", ")
            )),
        )
    } else if let (
        Some((skel_name, skel_ver, skel_raw, _skel_is_json)),
        Some((atlas_name, atlas_ver)),
    ) = (detected_skel_pair, detected_atlas_pair)
    {
        match check_version_pair_match(
            &skel_name,
            skel_ver,
            skel_raw.as_deref(),
            &atlas_name,
            atlas_ver,
        ) {
            Ok(()) => (true, true, None),
            Err(msg) => (false, false, Some(msg)),
        }
    } else {
        (
            false,
            false,
            Some(
                "Could not detect the Spine version of .skel/.json or .atlas in this folder."
                    .to_owned(),
            ),
        )
    };

    FolderInspectResult {
        folder: folder_str,
        can_import,
        version_match,
        error,
        png_count,
        selected_skeleton,
        selected_atlas,
        skeletons: skel_infos,
        atlases: atlas_infos,
    }
}

pub fn inspect_import_folder(folder: String) -> FolderInspectResult {
    inspect_folder_path(Path::new(folder.trim()))
}

fn scan_import_folder(folder: &Path) -> Result<(PathBuf, PathBuf, usize), String> {
    let inspect = inspect_folder_path(folder);
    if !inspect.can_import {
        return Err(inspect.error.unwrap_or_else(|| {
            "Không tìm thấy cặp skeleton và atlas hợp lệ trong thư mục.".to_owned()
        }));
    }
    let chosen_skel = inspect
        .selected_skeleton
        .ok_or_else(|| "Không tìm thấy file .skel/.json hợp lệ trong thư mục.".to_owned())?;
    let chosen_atlas = inspect
        .selected_atlas
        .ok_or_else(|| "Không tìm thấy file .atlas hợp lệ trong thư mục.".to_owned())?;
    Ok((
        PathBuf::from(chosen_skel.path),
        PathBuf::from(chosen_atlas.path),
        inspect.png_count,
    ))
}

fn create_json_animation(json: &mut serde_json::Value, name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Tên animation không được để trống.".to_owned());
    }
    let root = json
        .as_object_mut()
        .ok_or_else(|| "Dữ liệu skeleton JSON không hợp lệ.".to_owned())?;
    let anims_val = root
        .entry("animations".to_owned())
        .or_insert_with(|| serde_json::json!({}));
    if anims_val.is_null() {
        *anims_val = serde_json::json!({});
    }
    let anims = anims_val
        .as_object_mut()
        .ok_or_else(|| "Trường `animations` trong JSON không hợp lệ.".to_owned())?;
    if anims.contains_key(trimmed) {
        return Err(format!("Animation `{trimmed}` đã tồn tại."));
    }
    anims.insert(trimmed.to_owned(), serde_json::json!({}));
    Ok(())
}

fn normalize_export_extension(
    extension: Option<&str>,
    default_ext: &str,
) -> Result<String, String> {
    let raw = extension.map(str::trim).unwrap_or("");
    if raw.is_empty() {
        return Ok(default_ext.to_owned());
    }
    if raw.contains('/') || raw.contains('\\') || raw.contains("..") {
        return Err(format!("Extension không hợp lệ: `{raw}`."));
    }
    Ok(if raw.starts_with('.') {
        raw.to_owned()
    } else {
        format!(".{raw}")
    })
}

fn strip_slot_map_nonessential(
    slot_map: &mut serde_json::Map<String, serde_json::Value>,
    nonessential: bool,
    excluded_count: &mut usize,
) {
    let keys_to_remove: Vec<String> = slot_map
        .iter()
        .filter_map(|(name, val)| {
            (val.get("export").and_then(serde_json::Value::as_bool) == Some(false))
                .then(|| name.clone())
        })
        .collect();
    *excluded_count += keys_to_remove.len();
    for k in keys_to_remove {
        slot_map.remove(&k);
    }
    for att in slot_map.values_mut() {
        if let Some(obj) = att.as_object_mut() {
            obj.remove("export");
            if !nonessential {
                let is_mesh = matches!(
                    obj.get("type").and_then(serde_json::Value::as_str),
                    Some("mesh") | Some("linkedmesh")
                );
                if is_mesh {
                    obj.remove("edges");
                    obj.remove("width");
                    obj.remove("height");
                }
            }
        }
    }
}

fn is_setup_default_track(prop: &str, frames: &[serde_json::Value]) -> bool {
    if frames.is_empty() {
        return true;
    }
    frames.iter().all(|f| match prop {
        "rotate" => {
            f.get("value")
                .or_else(|| f.get("angle"))
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
                .abs()
                < 1e-4
        }
        "translate" | "shear" => {
            f.get("x")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(0.0)
                .abs()
                < 1e-4
                && f.get("y")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0)
                    .abs()
                    < 1e-4
        }
        "scale" => {
            (f.get("x")
                .and_then(serde_json::Value::as_f64)
                .unwrap_or(1.0)
                - 1.0)
                .abs()
                < 1e-4
                && (f
                    .get("y")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0)
                    - 1.0)
                    .abs()
                    < 1e-4
        }
        _ => false,
    })
}

fn prepare_export_json(
    raw: &serde_json::Value,
    nonessential: bool,
    animation_cleanup: bool,
    warnings: &mut Vec<String>,
) -> serde_json::Value {
    let mut doc = raw.clone();
    let mut excluded_count = 0usize;

    if let Some(skins) = doc.get_mut("skins") {
        if let Some(arr) = skins.as_array_mut() {
            for skin in arr {
                if !nonessential {
                    if let Some(skin_obj) = skin.as_object_mut() {
                        skin_obj.remove("color");
                    }
                }
                if let Some(atts) = skin
                    .get_mut("attachments")
                    .and_then(serde_json::Value::as_object_mut)
                {
                    for slot_val in atts.values_mut() {
                        if let Some(slot_map) = slot_val.as_object_mut() {
                            strip_slot_map_nonessential(
                                slot_map,
                                nonessential,
                                &mut excluded_count,
                            );
                        }
                    }
                }
            }
        } else if let Some(obj) = skins.as_object_mut() {
            for skin_val in obj.values_mut() {
                if let Some(atts) = skin_val.as_object_mut() {
                    for slot_val in atts.values_mut() {
                        if let Some(slot_map) = slot_val.as_object_mut() {
                            strip_slot_map_nonessential(
                                slot_map,
                                nonessential,
                                &mut excluded_count,
                            );
                        }
                    }
                }
            }
        }
    }
    if excluded_count > 0 {
        warnings.push(format!(
            "Skipped {excluded_count} attachment(s) with Export = false."
        ));
    }

    if !nonessential {
        if let Some(skel) = doc
            .get_mut("skeleton")
            .and_then(serde_json::Value::as_object_mut)
        {
            skel.remove("images");
            skel.remove("audio");
            skel.remove("fps");
        }
        if let Some(bones) = doc
            .get_mut("bones")
            .and_then(serde_json::Value::as_array_mut)
        {
            for bone in bones {
                if let Some(obj) = bone.as_object_mut() {
                    obj.remove("color");
                    obj.remove("icon");
                    obj.remove("visible");
                }
            }
        }
        if let Some(slots) = doc
            .get_mut("slots")
            .and_then(serde_json::Value::as_array_mut)
        {
            for slot in slots {
                if let Some(obj) = slot.as_object_mut() {
                    obj.remove("visible");
                }
            }
        }
    }

    if animation_cleanup {
        let mut cleaned_tracks = 0usize;
        if let Some(anims) = doc
            .get_mut("animations")
            .and_then(serde_json::Value::as_object_mut)
        {
            for anim_val in anims.values_mut() {
                let Some(anim_obj) = anim_val.as_object_mut() else {
                    continue;
                };
                if let Some(bones_map) = anim_obj
                    .get_mut("bones")
                    .and_then(serde_json::Value::as_object_mut)
                {
                    let bone_keys: Vec<String> = bones_map.keys().cloned().collect();
                    for b_key in bone_keys {
                        let Some(tracks_map) = bones_map
                            .get_mut(&b_key)
                            .and_then(serde_json::Value::as_object_mut)
                        else {
                            continue;
                        };
                        let prop_keys: Vec<String> = tracks_map.keys().cloned().collect();
                        for p_key in prop_keys {
                            let is_redundant = tracks_map
                                .get(&p_key)
                                .and_then(serde_json::Value::as_array)
                                .is_some_and(|frames| is_setup_default_track(&p_key, frames));
                            if is_redundant {
                                tracks_map.remove(&p_key);
                                cleaned_tracks += 1;
                            }
                        }
                        if tracks_map.is_empty() {
                            bones_map.remove(&b_key);
                        }
                    }
                    if bones_map.is_empty() {
                        anim_obj.remove("bones");
                    }
                }
            }
        }
        if cleaned_tracks > 0 {
            warnings.push(format!(
                "Animation clean up: removed {cleaned_tracks} default track(s) matching setup pose."
            ));
        }
    }

    doc
}

fn is_js_identifier(s: &str) -> bool {
    const KEYWORDS: &[&str] = &[
        "await",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "debugger",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "false",
        "finally",
        "for",
        "function",
        "if",
        "import",
        "in",
        "instanceof",
        "let",
        "new",
        "null",
        "return",
        "super",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "typeof",
        "var",
        "void",
        "while",
        "with",
        "yield",
    ];
    let mut chars = s.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_' || first == '$') {
        return false;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$') {
        return false;
    }
    !KEYWORDS.contains(&s)
}

fn is_minimal_unquoted(s: &str) -> bool {
    if s.is_empty() || matches!(s, "true" | "false" | "null") {
        return false;
    }
    if let Some(first) = s.chars().next() {
        if first.is_ascii_digit() || matches!(first, '-' | '+' | '.') {
            return false;
        }
    }
    if s.contains("//") || s.contains("/*") {
        return false;
    }
    !s.chars().any(|c| {
        c.is_whitespace()
            || matches!(c, ':' | '{' | '}' | '[' | ']' | ',' | '"' | '\\')
            || (c as u32) < 0x20
    })
}

fn push_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn write_spine_json_value(
    out: &mut String,
    val: &serde_json::Value,
    format: &str,
    pretty: bool,
    depth: usize,
) -> Result<(), String> {
    match val {
        serde_json::Value::Null => out.push_str("null"),
        serde_json::Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        serde_json::Value::Number(n) => out.push_str(&n.to_string()),
        serde_json::Value::String(s) => {
            if format == "minimal" && is_minimal_unquoted(s) {
                out.push_str(s);
            } else {
                let quoted = serde_json::to_string(s).map_err(|e| e.to_string())?;
                out.push_str(&quoted);
            }
        }
        serde_json::Value::Array(arr) => {
            if arr.is_empty() {
                out.push_str("[]");
                return Ok(());
            }
            let all_primitives = arr.iter().all(|v| {
                !matches!(
                    v,
                    serde_json::Value::Object(_) | serde_json::Value::Array(_)
                )
            });
            out.push('[');
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                if pretty && !all_primitives {
                    out.push('\n');
                    push_indent(out, depth + 1);
                } else if pretty && idx > 0 {
                    out.push(' ');
                }
                write_spine_json_value(out, item, format, pretty, depth + 1)?;
            }
            if pretty && !all_primitives {
                out.push('\n');
                push_indent(out, depth);
            }
            out.push(']');
        }
        serde_json::Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return Ok(());
            }
            out.push('{');
            for (idx, (k, v)) in map.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                if pretty {
                    out.push('\n');
                    push_indent(out, depth + 1);
                }
                let unquoted = match format {
                    "javascript" => is_js_identifier(k),
                    "minimal" => is_minimal_unquoted(k),
                    _ => false,
                };
                if unquoted {
                    out.push_str(k);
                } else {
                    let quoted = serde_json::to_string(k).map_err(|e| e.to_string())?;
                    out.push_str(&quoted);
                }
                out.push_str(if pretty { ": " } else { ":" });
                write_spine_json_value(out, v, format, pretty, depth + 1)?;
            }
            if pretty {
                out.push('\n');
                push_indent(out, depth);
            }
            out.push('}');
        }
    }
    Ok(())
}

fn format_export_json_bytes(
    doc: &serde_json::Value,
    format: &str,
    pretty: bool,
) -> Result<Vec<u8>, String> {
    let fmt = format.trim().to_ascii_lowercase();
    match fmt.as_str() {
        "" | "json" => {
            if pretty {
                serde_json::to_vec_pretty(doc).map_err(|e| e.to_string())
            } else {
                serde_json::to_vec(doc).map_err(|e| e.to_string())
            }
        }
        "javascript" | "minimal" => {
            let mut out = String::new();
            write_spine_json_value(&mut out, doc, &fmt, pretty, 0)?;
            Ok(out.into_bytes())
        }
        other => Err(format!("Định dạng JSON không hợp lệ: `{other}`.")),
    }
}

pub(crate) fn open_folder_in_explorer(dir: &Path) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("explorer").arg(dir).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(dir).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

fn parse_args<T: serde::de::DeserializeOwned>(args: serde_json::Value) -> Result<T, String> {
    let val = if args.is_null() {
        serde_json::json!({})
    } else {
        args
    };
    serde_json::from_value(val).map_err(|e| format!("Tham số API không hợp lệ: {e}"))
}

fn to_json<T: Serialize>(res: Result<T, String>) -> Result<serde_json::Value, String> {
    let val = res?;
    serde_json::to_value(val).map_err(|e| e.to_string())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenSettingsFileArgs {
    kind: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetMemoryLimitArgs {
    enabled: bool,
    #[serde(default, alias = "limit_mb")]
    limit_mb: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AppendAppLogArgs {
    level: String,
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportFolderArgs {
    folder: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InputAtlasArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CreateAnimationArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SavePresetArgs {
    path: String,
    content: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoadPresetArgs {
    path: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ExportGifDispatchArgs {
    Wrapped {
        options: crate::gif_export::GifExportOptions,
    },
    Flat(crate::gif_export::GifExportOptions),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GifPreviewFrameArgs {
    #[serde(alias = "frame_index")]
    frame_index: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GifJobIdArgs {
    #[serde(alias = "job_id")]
    job_id: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportSpineArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    #[serde(alias = "output_dir")]
    output_dir: String,
    format: String,
    #[serde(alias = "copy_textures")]
    copy_textures: bool,
    #[serde(default)]
    extension: Option<String>,
    #[serde(default, alias = "json_format")]
    json_format: Option<String>,
    #[serde(default, alias = "pretty_print")]
    pretty_print: Option<bool>,
    #[serde(default)]
    nonessential: Option<bool>,
    #[serde(default, alias = "animation_cleanup")]
    animation_cleanup: Option<bool>,
    #[serde(default)]
    warnings: Option<bool>,
    #[serde(default, alias = "open_after_export")]
    open_after_export: Option<bool>,
    #[serde(default, alias = "spine_version")]
    spine_version: Option<String>,
    #[serde(default, alias = "pack_mode")]
    pack_mode: Option<String>,
    #[serde(default, alias = "pack_settings")]
    pack_settings: Option<crate::texture_packer::TexturePackSettings>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PackTextureAtlasArgs {
    #[serde(alias = "input_dir")]
    input_dir: String,
    #[serde(alias = "output_dir")]
    output_dir: String,
    #[serde(default, alias = "atlas_name")]
    atlas_name: String,
    #[serde(default)]
    settings: Option<crate::texture_packer::TexturePackSettings>,
    #[serde(default, alias = "spine_version")]
    spine_version: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UnpackTextureAtlasArgs {
    #[serde(alias = "atlas_path")]
    atlas_path: String,
    #[serde(alias = "output_dir")]
    output_dir: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplyBoneEditArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    bone: String,
    property: String,
    value: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplyBoneTransformArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    bone: String,
    x: f32,
    y: f32,
    rotation: f32,
    #[serde(alias = "scale_x")]
    scale_x: f32,
    #[serde(alias = "scale_y")]
    scale_y: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplyBoneTransformsArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    transforms: Vec<BonePoseTransformSpec>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplyBonePropertiesArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    bone: String,
    #[serde(default, alias = "transform_mode")]
    transform_mode: Option<String>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default, alias = "clear_color")]
    clear_color: Option<bool>,
    #[serde(default)]
    parent: Option<String>,
    #[serde(default, alias = "clear_parent")]
    clear_parent: Option<bool>,
    #[serde(default, alias = "new_name")]
    new_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewPoseBoneTransformArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    #[serde(default)]
    animation: Option<String>,
    #[serde(default)]
    time: Option<f32>,
    bone: String,
    x: f32,
    y: f32,
    rotation: f32,
    #[serde(alias = "scale_x")]
    scale_x: f32,
    #[serde(alias = "scale_y")]
    scale_y: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewPoseBoneTransformsArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    #[serde(default)]
    animation: Option<String>,
    #[serde(default)]
    time: Option<f32>,
    transforms: Vec<BonePoseTransformSpec>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EditBoneStructureArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    operation: String,
    name: String,
    #[serde(default)]
    parent: Option<String>,
    x: f32,
    y: f32,
    rotation: f32,
    length: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EditConstraintStructureArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    operation: String,
    kind: String,
    name: String,
    bone: String,
    target: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplySlotEditArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    slot: String,
    color: [f32; 4],
    #[serde(default)]
    attachment: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetSlotBoneArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    slot: String,
    bone: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplyConstraintEditArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    kind: String,
    name: String,
    property: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplyMeshVertexEditArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    #[serde(alias = "component_index")]
    component_index: usize,
    value: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplyMeshVertexTransformArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    #[serde(alias = "vertex_index")]
    vertex_index: usize,
    x: f64,
    y: f64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplyAttachmentTransformArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    dx: f64,
    dy: f64,
    #[serde(alias = "d_rot")]
    d_rot: f64,
    #[serde(alias = "scale_fx")]
    scale_fx: f64,
    #[serde(alias = "scale_fy")]
    scale_fy: f64,
    #[serde(default, alias = "pivot_x")]
    pivot_x: Option<f64>,
    #[serde(default, alias = "pivot_y")]
    pivot_y: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AutoMeshAttachmentArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    #[serde(default)]
    detail: Option<i32>,
    #[serde(default)]
    concavity: Option<i32>,
    #[serde(default)]
    refinement: Option<i32>,
    #[serde(default, alias = "alpha_thresh")]
    alpha_thresh: Option<i32>,
    #[serde(default)]
    padding: Option<i32>,
    #[serde(default, alias = "include_optional_fields")]
    include_optional_fields: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttachmentKeyArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateAttachmentPropertiesArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default, alias = "clear_path")]
    clear_path: Option<bool>,
    #[serde(default)]
    color: Option<String>,
    #[serde(default, alias = "clear_color")]
    clear_color: Option<bool>,
    #[serde(default)]
    export: Option<bool>,
    #[serde(default, alias = "new_name")]
    new_name: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplyKeyframeEditArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    #[serde(alias = "frame_index")]
    frame_index: usize,
    property: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpsertBoneKeyframeArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    bone: String,
    property: String,
    time: f32,
    #[serde(default)]
    angle: Option<f32>,
    #[serde(default)]
    x: Option<f32>,
    #[serde(default)]
    y: Option<f32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpsertBoneKeyframesArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    items: Vec<BoneKeyframeUpsertSpec>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApplyKeyframesCurveArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    items: Vec<KeyframeCurveSpec>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PreviewKeyframesCurveArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    time: f32,
    items: Vec<KeyframeCurveSpec>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteKeyframeArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    #[serde(alias = "frame_index")]
    frame_index: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeleteKeyframesArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    items: Vec<KeyframeDeleteSpec>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MoveKeyframeArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    #[serde(alias = "frame_index")]
    frame_index: usize,
    #[serde(alias = "new_time")]
    new_time: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MoveKeyframesArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    moves: Vec<KeyframeMoveSpec>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EditGraphKeyframesArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    edits: Vec<GraphKeyframeEditSpec>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EditMeshTopologyArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    operation: String,
    #[serde(default)]
    params: MeshTopologyParams,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpsertDeformKeyframeArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    skin: String,
    slot: String,
    attachment: String,
    time: f32,
    vertices: Vec<[f64; 2]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartPreviewArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    looping: bool,
    #[serde(default, alias = "start_time")]
    start_time: Option<f32>,
    #[serde(default, alias = "include_textures")]
    include_textures: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkspaceFrameArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    #[serde(default, alias = "include_textures")]
    include_textures: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NextPreviewFrameArgs {
    delta: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SeekAnimationArgs {
    animation: String,
    time: f32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SetActiveSkinsArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    #[serde(alias = "skin_names")]
    skin_names: Vec<String>,
    #[serde(default, alias = "reapply_animation")]
    reapply_animation: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReorderDrawOrderArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    #[serde(alias = "ordered_slots")]
    ordered_slots: Vec<String>,
    #[serde(default)]
    animation: Option<String>,
    #[serde(default)]
    time: Option<f32>,
    #[serde(default, alias = "keyframe_mode")]
    keyframe_mode: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpsertSlotAttachmentKeyframeArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    slot: String,
    time: f32,
    #[serde(default)]
    attachment: Option<String>,
}

/// Dispatch any GUI/Web backend command by name using JSON arguments.
pub fn dispatch_command(
    state: &Mutex<GuiSession>,
    cmd: &str,
    args: serde_json::Value,
) -> Result<serde_json::Value, String> {
    match cmd {
        "default_export_dir" => Ok(serde_json::Value::String(default_export_dir())),
        "get_settings_paths" => to_json(Ok(get_settings_paths())),
        "load_hotkeys" => to_json(load_hotkeys()),
        "open_settings_file" => {
            let a: OpenSettingsFileArgs = parse_args(args)?;
            to_json(open_settings_file(a.kind))
        }
        "create_project_backup" => to_json(create_project_backup(state)),
        "set_memory_limit" => {
            let a: SetMemoryLimitArgs = parse_args(args)?;
            to_json(set_memory_limit(a.enabled, a.limit_mb, state))
        }
        "append_app_log_entry" => {
            let a: AppendAppLogArgs = parse_args(args)?;
            append_app_log(&a.level, &a.message);
            Ok(serde_json::Value::Bool(true))
        }
        "inspect_import_folder" => {
            let a: ImportFolderArgs = parse_args(args)?;
            to_json(Ok(inspect_import_folder(a.folder)))
        }
        "import_folder_assets" => {
            let a: ImportFolderArgs = parse_args(args)?;
            to_json(import_folder_assets(a.folder, state))
        }
        "inspect_spine" => {
            let a: InputAtlasArgs = parse_args(args)?;
            to_json(inspect_spine(a.input, a.atlas, state))
        }
        "reload_spine" => {
            let a: InputAtlasArgs = parse_args(args)?;
            to_json(reload_spine(a.input, a.atlas, state))
        }
        "create_animation" => {
            let a: CreateAnimationArgs = parse_args(args)?;
            to_json(create_animation(a.input, a.atlas, a.name, state))
        }
        "save_export_preset" => {
            let a: SavePresetArgs = parse_args(args)?;
            to_json(save_export_preset(a.path, a.content))
        }
        "load_export_preset" => {
            let a: LoadPresetArgs = parse_args(args)?;
            to_json(load_export_preset(a.path))
        }
        "export_gif" => {
            let a: ExportGifDispatchArgs = parse_args(args)?;
            let opts = match a {
                ExportGifDispatchArgs::Wrapped { options } => options,
                ExportGifDispatchArgs::Flat(options) => options,
            };
            to_json(export_gif(opts, state))
        }
        "gif_preview_init" => {
            let a: ExportGifDispatchArgs = parse_args(args)?;
            let opts = match a {
                ExportGifDispatchArgs::Wrapped { options } => options,
                ExportGifDispatchArgs::Flat(options) => options,
            };
            to_json(gif_preview_init(opts, state))
        }
        "gif_preview_frame" => {
            let a: GifPreviewFrameArgs = parse_args(args)?;
            to_json(gif_preview_frame(a.frame_index))
        }
        "start_gif_export" => {
            let a: ExportGifDispatchArgs = parse_args(args)?;
            let opts = match a {
                ExportGifDispatchArgs::Wrapped { options } => options,
                ExportGifDispatchArgs::Flat(options) => options,
            };
            to_json(start_gif_export(opts, state))
        }
        "get_gif_export_progress" => {
            let a: GifJobIdArgs = parse_args(args)?;
            to_json(get_gif_export_progress(a.job_id))
        }
        "cancel_gif_export" => {
            let a: GifJobIdArgs = parse_args(args)?;
            to_json(cancel_gif_export(a.job_id))
        }
        "export_spine" => {
            let a: ExportSpineArgs = parse_args(args)?;
            to_json(export_spine_with_pack(
                a.input,
                a.atlas,
                a.output_dir,
                a.format,
                a.copy_textures,
                a.extension,
                a.json_format,
                a.pretty_print,
                a.nonessential,
                a.animation_cleanup,
                a.warnings,
                a.open_after_export,
                a.spine_version,
                a.pack_mode,
                a.pack_settings,
                state,
            ))
        }
        "pack_texture_atlas" => {
            let a: PackTextureAtlasArgs = parse_args(args)?;
            to_json(pack_texture_atlas(
                a.input_dir,
                a.output_dir,
                a.atlas_name,
                a.settings,
                a.spine_version,
            ))
        }
        "unpack_texture_atlas" => {
            let a: UnpackTextureAtlasArgs = parse_args(args)?;
            to_json(unpack_texture_atlas(a.atlas_path, a.output_dir))
        }
        "apply_bone_edit" => {
            let a: ApplyBoneEditArgs = parse_args(args)?;
            to_json(apply_bone_edit(
                a.input, a.atlas, a.bone, a.property, a.value, state,
            ))
        }
        "apply_bone_transform" => {
            let a: ApplyBoneTransformArgs = parse_args(args)?;
            to_json(apply_bone_transform(
                a.input, a.atlas, a.bone, a.x, a.y, a.rotation, a.scale_x, a.scale_y, state,
            ))
        }
        "apply_bone_transforms" => {
            let a: ApplyBoneTransformsArgs = parse_args(args)?;
            to_json(apply_bone_transforms(a.input, a.atlas, a.transforms, state))
        }
        "apply_bone_properties" => {
            let a: ApplyBonePropertiesArgs = parse_args(args)?;
            to_json(apply_bone_properties(
                a.input,
                a.atlas,
                a.bone,
                a.transform_mode,
                a.color,
                a.clear_color,
                a.parent,
                a.clear_parent,
                a.new_name,
                state,
            ))
        }
        "preview_bone_transform" => {
            let a: ApplyBoneTransformArgs = parse_args(args)?;
            to_json(preview_bone_transform(
                a.input, a.atlas, a.bone, a.x, a.y, a.rotation, a.scale_x, a.scale_y, state,
            ))
        }
        "preview_pose_bone_transform" => {
            let a: PreviewPoseBoneTransformArgs = parse_args(args)?;
            to_json(preview_pose_bone_transform(
                a.input,
                a.atlas,
                a.animation,
                a.time,
                a.bone,
                a.x,
                a.y,
                a.rotation,
                a.scale_x,
                a.scale_y,
                state,
            ))
        }
        "preview_pose_bone_transforms" => {
            let a: PreviewPoseBoneTransformsArgs = parse_args(args)?;
            to_json(preview_pose_bone_transforms(
                a.input,
                a.atlas,
                a.animation,
                a.time,
                a.transforms,
                state,
            ))
        }
        "edit_bone_structure" => {
            let a: EditBoneStructureArgs = parse_args(args)?;
            to_json(edit_bone_structure(
                a.input,
                a.atlas,
                a.operation,
                a.name,
                a.parent,
                a.x,
                a.y,
                a.rotation,
                a.length,
                state,
            ))
        }
        "edit_constraint_structure" => {
            let a: EditConstraintStructureArgs = parse_args(args)?;
            to_json(edit_constraint_structure(
                a.input,
                a.atlas,
                a.operation,
                a.kind,
                a.name,
                a.bone,
                a.target,
                state,
            ))
        }
        "apply_slot_edit" => {
            let a: ApplySlotEditArgs = parse_args(args)?;
            to_json(apply_slot_edit(
                a.input,
                a.atlas,
                a.slot,
                a.color,
                a.attachment,
                state,
            ))
        }
        "set_slot_bone" => {
            let a: SetSlotBoneArgs = parse_args(args)?;
            to_json(set_slot_bone(a.input, a.atlas, a.slot, a.bone, state))
        }
        "apply_constraint_edit" => {
            let a: ApplyConstraintEditArgs = parse_args(args)?;
            to_json(apply_constraint_edit(
                a.input, a.atlas, a.kind, a.name, a.property, a.value, state,
            ))
        }
        "apply_mesh_vertex_edit" => {
            let a: ApplyMeshVertexEditArgs = parse_args(args)?;
            to_json(apply_mesh_vertex_edit(
                a.input,
                a.atlas,
                a.skin,
                a.slot,
                a.attachment,
                a.component_index,
                a.value,
                state,
            ))
        }
        "apply_mesh_vertex_transform" => {
            let a: ApplyMeshVertexTransformArgs = parse_args(args)?;
            to_json(apply_mesh_vertex_transform(
                a.input,
                a.atlas,
                a.skin,
                a.slot,
                a.attachment,
                a.vertex_index,
                a.x,
                a.y,
                state,
            ))
        }
        "apply_attachment_transform" => {
            let a: ApplyAttachmentTransformArgs = parse_args(args)?;
            to_json(apply_attachment_transform(
                a.input,
                a.atlas,
                a.skin,
                a.slot,
                a.attachment,
                a.dx,
                a.dy,
                a.d_rot,
                a.scale_fx,
                a.scale_fy,
                a.pivot_x,
                a.pivot_y,
                state,
            ))
        }
        "auto_mesh_attachment" => {
            let a: AutoMeshAttachmentArgs = parse_args(args)?;
            to_json(auto_mesh_attachment(
                a.input,
                a.atlas,
                a.skin,
                a.slot,
                a.attachment,
                a.detail,
                a.concavity,
                a.refinement,
                a.alpha_thresh,
                a.padding,
                a.include_optional_fields,
                state,
            ))
        }
        "remove_attachment_mesh" => {
            let a: AttachmentKeyArgs = parse_args(args)?;
            to_json(remove_attachment_mesh(
                a.input,
                a.atlas,
                a.skin,
                a.slot,
                a.attachment,
                state,
            ))
        }
        "update_attachment_properties" => {
            let a: UpdateAttachmentPropertiesArgs = parse_args(args)?;
            to_json(update_attachment_properties(
                a.input,
                a.atlas,
                a.skin,
                a.slot,
                a.attachment,
                a.path,
                a.clear_path,
                a.color,
                a.clear_color,
                a.export,
                a.new_name,
                state,
            ))
        }
        "reset_attachment_mesh" => {
            let a: AttachmentKeyArgs = parse_args(args)?;
            to_json(reset_attachment_mesh(
                a.input,
                a.atlas,
                a.skin,
                a.slot,
                a.attachment,
                state,
            ))
        }
        "delete_attachment" => {
            let a: AttachmentKeyArgs = parse_args(args)?;
            to_json(delete_attachment(
                a.input,
                a.atlas,
                a.skin,
                a.slot,
                a.attachment,
                state,
            ))
        }
        "duplicate_attachment" => {
            let a: AttachmentKeyArgs = parse_args(args)?;
            to_json(duplicate_attachment(
                a.input,
                a.atlas,
                a.skin,
                a.slot,
                a.attachment,
                state,
            ))
        }
        "apply_keyframe_edit" => {
            let a: ApplyKeyframeEditArgs = parse_args(args)?;
            to_json(apply_keyframe_edit(
                a.input,
                a.atlas,
                a.animation,
                a.path,
                a.frame_index,
                a.property,
                a.value,
                state,
            ))
        }
        "apply_keyframes_curve" => {
            let a: ApplyKeyframesCurveArgs = parse_args(args)?;
            to_json(apply_keyframes_curve(
                a.input,
                a.atlas,
                a.animation,
                a.items,
                state,
            ))
        }
        "preview_keyframes_curve" => {
            let a: PreviewKeyframesCurveArgs = parse_args(args)?;
            to_json(preview_keyframes_curve(
                a.input,
                a.atlas,
                a.animation,
                a.time,
                a.items,
                state,
            ))
        }
        "upsert_bone_keyframe" => {
            let a: UpsertBoneKeyframeArgs = parse_args(args)?;
            to_json(upsert_bone_keyframe(
                a.input,
                a.atlas,
                a.animation,
                a.bone,
                a.property,
                a.time,
                a.angle,
                a.x,
                a.y,
                state,
            ))
        }
        "upsert_bone_keyframes" => {
            let a: UpsertBoneKeyframesArgs = parse_args(args)?;
            to_json(upsert_bone_keyframes(
                a.input,
                a.atlas,
                a.animation,
                a.items,
                state,
            ))
        }
        "delete_keyframe" => {
            let a: DeleteKeyframeArgs = parse_args(args)?;
            to_json(delete_keyframe(
                a.input,
                a.atlas,
                a.animation,
                a.path,
                a.frame_index,
                state,
            ))
        }
        "delete_keyframes" => {
            let a: DeleteKeyframesArgs = parse_args(args)?;
            to_json(delete_keyframes(
                a.input,
                a.atlas,
                a.animation,
                a.items,
                state,
            ))
        }
        "move_keyframe" => {
            let a: MoveKeyframeArgs = parse_args(args)?;
            to_json(move_keyframe(
                a.input,
                a.atlas,
                a.animation,
                a.path,
                a.frame_index,
                a.new_time,
                state,
            ))
        }
        "move_keyframes" => {
            let a: MoveKeyframesArgs = parse_args(args)?;
            to_json(move_keyframes(
                a.input,
                a.atlas,
                a.animation,
                a.moves,
                state,
            ))
        }
        "edit_graph_keyframes" => {
            let a: EditGraphKeyframesArgs = parse_args(args)?;
            to_json(edit_graph_keyframes(
                a.input,
                a.atlas,
                a.animation,
                a.edits,
                state,
            ))
        }
        "edit_mesh_topology" => {
            let a: EditMeshTopologyArgs = parse_args(args)?;
            to_json(edit_mesh_topology(
                a.input,
                a.atlas,
                a.skin,
                a.slot,
                a.attachment,
                a.operation,
                a.params,
                state,
            ))
        }
        "upsert_deform_keyframe" => {
            let a: UpsertDeformKeyframeArgs = parse_args(args)?;
            to_json(upsert_deform_keyframe(
                a.input,
                a.atlas,
                a.animation,
                a.skin,
                a.slot,
                a.attachment,
                a.time,
                a.vertices,
                state,
            ))
        }
        "start_preview" => {
            let a: StartPreviewArgs = parse_args(args)?;
            to_json(start_preview_opts(
                a.input,
                a.atlas,
                a.animation,
                a.looping,
                a.start_time,
                a.include_textures.unwrap_or(true),
                state,
            ))
        }
        "workspace_frame" => {
            let a: WorkspaceFrameArgs = parse_args(args)?;
            to_json(workspace_frame_opts(
                a.input,
                a.atlas,
                a.include_textures.unwrap_or(true),
                state,
            ))
        }
        "next_preview_frame" => {
            let a: NextPreviewFrameArgs = parse_args(args)?;
            to_json(next_preview_frame(a.delta, state))
        }
        "seek_animation" => {
            let a: SeekAnimationArgs = parse_args(args)?;
            to_json(seek_animation(a.animation, a.time, state))
        }
        "set_active_skins" => {
            let a: SetActiveSkinsArgs = parse_args(args)?;
            to_json(set_active_skins(
                a.input,
                a.atlas,
                a.skin_names,
                a.reapply_animation,
                state,
            ))
        }
        "reorder_draw_order" => {
            let a: ReorderDrawOrderArgs = parse_args(args)?;
            to_json(reorder_draw_order(
                a.input,
                a.atlas,
                a.ordered_slots,
                a.animation,
                a.time,
                a.keyframe_mode,
                state,
            ))
        }
        "upsert_slot_attachment_keyframe" => {
            let a: UpsertSlotAttachmentKeyframeArgs = parse_args(args)?;
            to_json(upsert_slot_attachment_keyframe(
                a.input,
                a.atlas,
                a.animation,
                a.slot,
                a.time,
                a.attachment,
                state,
            ))
        }
        "undo_spine" => {
            let a: InputAtlasArgs = parse_args(args)?;
            to_json(undo_spine(a.input, a.atlas, state))
        }
        "redo_spine" => {
            let a: InputAtlasArgs = parse_args(args)?;
            to_json(redo_spine(a.input, a.atlas, state))
        }
        other => Err(format!("Unknown backend command: `{other}`.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exporter::ExportOptions;
    use serde_json::json;

    #[test]
    fn bone_edit_updates_setup_pose_and_preserves_animation_data() {
        let mut source = json!({
            "bones": [{"name": "arm", "x": 1.0, "scaleX": 1.0}],
            "animations": {"walk": {"bones": {"arm": {"rotate": [{"angle": 30}]}}}}
        });

        set_json_number(&mut source, "bones", "arm", "scale_x", 2.0).unwrap();

        assert_eq!(source["bones"][0]["scaleX"], 2.0);
        assert_eq!(
            source["animations"]["walk"]["bones"]["arm"]["rotate"][0]["angle"],
            30
        );
    }

    #[test]
    fn skin_browser_reads_attachment_slots_from_current_and_legacy_json() {
        let current = json!({
            "skins": [{
                "name": "hero",
                "attachments": {
                    "hand": {"sword": {}, "shield": {}}
                }
            }]
        });
        let legacy = json!({
            "skins": {
                "hero": {
                    "body": {"armor": {}}
                }
            }
        });

        let current_slots = read_skin_slots(&current, "hero");
        let legacy_slots = read_skin_slots(&legacy, "hero");

        assert_eq!(current_slots.len(), 1);
        assert_eq!(current_slots[0].name, "hand");
        assert_eq!(
            current_slots[0].attachments,
            vec!["shield".to_owned(), "sword".to_owned()]
        );
        assert_eq!(legacy_slots.len(), 1);
        assert_eq!(legacy_slots[0].name, "body");
        assert_eq!(legacy_slots[0].attachments, vec!["armor".to_owned()]);
    }

    #[test]
    fn viewport_bone_create_and_delete_preserve_dependent_data() {
        let mut source = json!({
            "bones": [
                {"name": "root"},
                {"name": "hand", "parent": "root", "x": 4.0, "length": 8.0}
            ],
            "slots": [{"name": "hand-slot", "bone": "hand"}],
            "ik": [{"name": "reach", "bones": ["root"], "target": "hand"}],
            "animations": {"walk": {"bones": {"hand": {"rotate": [{"angle": 25}]}}}}
        });

        delete_json_bone(&mut source, "hand").unwrap();

        assert_eq!(source["bones"].as_array().unwrap().len(), 1);
        assert_eq!(source["slots"][0]["bone"], "root");
        assert!(source["ik"].as_array().unwrap().is_empty());
        assert!(source["animations"]["walk"]["bones"].get("hand").is_none());
    }

    #[test]
    fn viewport_bone_creation_requires_existing_parent_and_unique_name() {
        let mut source = json!({"bones": [{"name": "root"}]});

        create_json_bone(&mut source, "hand", Some("root"), 2.0, 3.0, 45.0, 12.0).unwrap();
        let missing_parent =
            create_json_bone(&mut source, "finger", Some("missing"), 0.0, 0.0, 0.0, 1.0)
                .unwrap_err();
        let duplicate =
            create_json_bone(&mut source, "hand", Some("root"), 0.0, 0.0, 0.0, 1.0).unwrap_err();

        assert_eq!(source["bones"][1]["parent"], "root");
        assert_eq!(source["bones"][1]["length"], 12.0);
        assert!(missing_parent.contains("parent bone"));
        assert!(duplicate.contains("already") || duplicate.contains("đã tồn tại"));
    }

    #[test]
    fn deleting_bone_with_children_or_weighted_mesh_is_rejected() {
        let mut children = json!({
            "bones": [{"name": "root"}, {"name": "child", "parent": "root"}]
        });
        let child_error = delete_json_bone(&mut children, "root").unwrap_err();
        let mut weighted = json!({
            "bones": [{"name": "root"}, {"name": "hand", "parent": "root"}],
            "skins": [{"name": "default", "attachments": {"body": {
                "mesh": {"type": "mesh", "bones": [1], "vertices": [1, 0.0, 0.0]}
            }}}]
        });
        let weighted_error = delete_json_bone(&mut weighted, "hand").unwrap_err();

        assert!(child_error.contains("bone con"));
        assert!(weighted_error.contains("weighted mesh"));
    }

    #[test]
    fn slot_edit_writes_color_and_attachment() {
        let mut source = json!({
            "slots": [{"name": "hand", "attachment": "old"}]
        });

        set_json_slot(&mut source, "hand", [1.0, 0.5, 0.0, 1.0], Some("new")).unwrap();

        assert_eq!(source["slots"][0]["color"], "ff8000ff");
        assert_eq!(source["slots"][0]["attachment"], "new");
        set_json_slot(&mut source, "hand", [1.0; 4], None).unwrap();
        assert!(source["slots"][0].get("attachment").is_none());
    }

    #[test]
    fn batch_scale_changes_lengths_without_dropping_other_json() {
        let mut source = json!({
            "bones": [{"name": "arm", "length": 12.0}],
            "constraints": [{"name": "aim"}]
        });

        scale_json_bones(&mut source, 1.5).unwrap();

        assert_eq!(source["bones"][0]["length"], 18.0);
        assert_eq!(source["constraints"][0]["name"], "aim");
    }

    #[test]
    fn constraint_edit_changes_selected_property() {
        let mut source = json!({
            "ik": [{"name": "aim", "target": "hand", "mix": 0.5}]
        });

        set_json_constraint(&mut source, "ik", "aim", "mix", "0.75").unwrap();

        assert_eq!(source["ik"][0]["mix"], 0.75);
        assert_eq!(source["ik"][0]["target"], "hand");
    }

    #[test]
    fn viewport_constraint_create_and_delete_validate_targets() {
        let mut source = json!({
            "bones": [{"name": "root"}, {"name": "hand", "parent": "root"}],
            "slots": [{"name": "path-slot", "bone": "root"}],
            "skins": [{"name": "default", "attachments": {
                "path-slot": {"path": {"type": "path"}}
            }}]
        });

        create_json_constraint(&mut source, "ik", "reach", "hand", "root").unwrap();
        create_json_constraint(&mut source, "path", "follow", "hand", "path-slot").unwrap();
        delete_json_constraint(&mut source, "ik", "reach").unwrap();
        let invalid_path =
            create_json_constraint(&mut source, "path", "invalid", "hand", "hand").unwrap_err();

        assert!(source["ik"].as_array().unwrap().is_empty());
        assert_eq!(source["path"][0]["target"], "path-slot");
        assert!(invalid_path.contains("path attachment"));
    }

    #[test]
    fn mesh_vertex_edit_updates_only_unweighted_mesh_component() {
        let mut source = json!({
            "skins": [{
                "name": "default",
                "attachments": {
                    "body": {
                        "shirt": {"type": "mesh", "vertices": [0.0, 0.0, 1.0, 1.0], "triangles": [0, 1, 0]},
                        "weighted": {"type": "mesh", "bones": [1], "vertices": [1, 0.0, 0.0], "triangles": []}
                    }
                }
            }]
        });

        set_json_mesh_vertex(&mut source, "default", "body", "shirt", 2, 4.5).unwrap();
        let error =
            set_json_mesh_vertex(&mut source, "default", "body", "weighted", 1, 1.0).unwrap_err();

        assert_eq!(
            source["skins"][0]["attachments"]["body"]["shirt"]["vertices"][2],
            4.5
        );
        assert!(error.contains("Weighted mesh"));
    }

    #[test]
    fn viewport_mesh_vertex_edit_updates_xy_pair_together() {
        let mut source = json!({
            "skins": [{
                "name": "default",
                "attachments": {"body": {
                    "shirt": {"type": "mesh", "vertices": [0.0, 0.0, 1.0, 1.0]}
                }}
            }]
        });

        set_json_mesh_vertex_pair(&mut source, "default", "body", "shirt", 1, 4.5, -2.0).unwrap();

        assert_eq!(
            source["skins"][0]["attachments"]["body"]["shirt"]["vertices"][2],
            4.5
        );
        assert_eq!(
            source["skins"][0]["attachments"]["body"]["shirt"]["vertices"][3],
            -2.0
        );
    }

    #[test]
    fn attachment_transform_updates_region_unweighted_mesh_and_rejects_weighted() {
        let mut source = json!({
            "skins": [{
                "name": "default",
                "attachments": {
                    "body": {
                        "badge": {"x": 10.0, "y": -4.0, "rotation": 15.0, "scaleX": 1.0, "scaleY": 2.0, "width": 32, "height": 32},
                        "shirt": {"type": "mesh", "uvs": [0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0], "vertices": [-10.0, -10.0, 10.0, -10.0, 10.0, 10.0, -10.0, 10.0], "triangles": [0, 1, 2]},
                        "weighted": {"type": "mesh", "bones": [1], "uvs": [0.0, 0.0, 1.0, 0.0, 1.0, 1.0], "vertices": [1, 0, 0.0, 0.0, 1.0], "triangles": [0, 1, 2]}
                    }
                }
            }]
        });

        transform_json_attachment(
            &mut source,
            "default",
            "body",
            "badge",
            5.0,
            6.0,
            -15.0,
            1.5,
            0.5,
            None,
        )
        .unwrap();
        let badge = &source["skins"][0]["attachments"]["body"]["badge"];
        assert_eq!(badge["x"], 15.0);
        assert_eq!(badge["y"], 2.0);
        assert!(badge.get("rotation").is_none());
        assert_eq!(badge["scaleX"], 1.5);
        assert!(badge.get("scaleY").is_none());

        transform_json_attachment(
            &mut source,
            "default",
            "body",
            "shirt",
            2.0,
            -3.0,
            0.0,
            2.0,
            0.5,
            Some((0.0, 0.0)),
        )
        .unwrap();
        assert_eq!(
            source["skins"][0]["attachments"]["body"]["shirt"]["vertices"],
            json!([-18.0, -8.0, 22.0, -8.0, 22.0, 2.0, -18.0, 2.0])
        );

        let err = transform_json_attachment(
            &mut source,
            "default",
            "body",
            "weighted",
            1.0,
            0.0,
            0.0,
            1.0,
            1.0,
            None,
        )
        .unwrap_err();
        assert!(err.contains("Weighted mesh"));
    }

    #[test]
    fn keyframe_edit_changes_value_without_replacing_curve_or_other_frames() {
        let mut source = json!({
            "animations": {
                "walk": {
                    "bones": {
                        "arm": {
                            "rotate": [
                                {"time": 0.0, "angle": 10.0, "curve": "stepped"},
                                {"time": 1.0, "angle": 30.0}
                            ]
                        }
                    }
                }
            }
        });
        let path = vec!["bones".to_owned(), "arm".to_owned(), "rotate".to_owned()];

        set_json_keyframe(&mut source, "walk", &path, 0, "angle", "22.5").unwrap();

        assert_eq!(
            source["animations"]["walk"]["bones"]["arm"]["rotate"][0]["angle"],
            22.5
        );
        assert_eq!(
            source["animations"]["walk"]["bones"]["arm"]["rotate"][0]["curve"],
            "stepped"
        );
        assert_eq!(
            source["animations"]["walk"]["bones"]["arm"]["rotate"][1]["angle"],
            30.0
        );
    }

    #[test]
    fn upsert_delete_move_bone_keyframe_roundtrip_json() {
        let mut source = json!({
            "animations": {
                "walk": {
                    "bones": {}
                }
            }
        });

        upsert_json_bone_keyframe(
            &mut source,
            "walk",
            "arm",
            "rotate",
            0.5,
            Some(25.0),
            None,
            None,
        )
        .unwrap();
        upsert_json_bone_keyframe(
            &mut source,
            "walk",
            "arm",
            "rotate",
            0.0,
            Some(5.0),
            None,
            None,
        )
        .unwrap();
        let rotate = &source["animations"]["walk"]["bones"]["arm"]["rotate"];
        assert_eq!(rotate.as_array().unwrap().len(), 2);
        assert_eq!(rotate[0]["time"], 0.0);
        assert_eq!(rotate[0]["angle"], 5.0);
        assert_eq!(rotate[1]["time"], 0.5);
        assert_eq!(rotate[1]["angle"], 25.0);

        source["animations"]["walk"]["bones"]["arm"]["rotate"][0]["curve"] = json!("stepped");
        upsert_json_bone_keyframe(
            &mut source,
            "walk",
            "arm",
            "rotate",
            0.0,
            Some(12.0),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            source["animations"]["walk"]["bones"]["arm"]["rotate"][0]["angle"],
            12.0
        );
        assert_eq!(
            source["animations"]["walk"]["bones"]["arm"]["rotate"][0]["curve"],
            "stepped"
        );

        let path = vec!["bones".to_owned(), "arm".to_owned(), "rotate".to_owned()];
        let moved_idx = move_json_keyframe(&mut source, "walk", &path, 0, 1.0).unwrap();
        assert_eq!(moved_idx, 1);
        assert_eq!(
            source["animations"]["walk"]["bones"]["arm"]["rotate"][0]["time"],
            0.5
        );
        assert_eq!(
            source["animations"]["walk"]["bones"]["arm"]["rotate"][1]["time"],
            1.0
        );
        assert_eq!(
            source["animations"]["walk"]["bones"]["arm"]["rotate"][1]["angle"],
            12.0
        );

        delete_json_keyframe(&mut source, "walk", &path, 1).unwrap();
        delete_json_keyframe(&mut source, "walk", &path, 0).unwrap();
        assert!(source["animations"]["walk"]["bones"]
            .as_object()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn binary_skel_export_round_trips_skeleton_skins_meshes_and_animations() {
        let dir = std::env::temp_dir().join(format!(
            "spine_toolkit_skel_roundtrip_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let png_path = dir.join("hero.png");
        let atlas_path = dir.join("hero.atlas");
        let json_path = dir.join("hero.json");
        let out_dir = dir.join("out");

        // Tiny valid 2x2 RGBA PNG via image crate
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 255]));
        img.save(&png_path).unwrap();

        let atlas_txt = "\nhero.png\nsize: 4, 4\nformat: RGBA8888\nfilter: Linear,Linear\nrepeat: none\nbody\n  rotate: false\n  xy: 0, 0\n  size: 4, 4\n  orig: 4, 4\n  offset: 0, 0\n  index: -1\n";
        fs::write(&atlas_path, atlas_txt).unwrap();

        let skel_json = json!({
            "skeleton": { "spine": "3.8.99", "x": -10.0, "y": -5.0, "width": 20.0, "height": 20.0, "fps": 30 },
            "bones": [
                { "name": "root" },
                { "name": "hip", "parent": "root", "length": 40.0, "x": 1.0, "y": 2.0, "rotation": 15.0 }
            ],
            "slots": [
                { "name": "body_slot", "bone": "hip", "attachment": "body_mesh", "color": "ff8844ff" }
            ],
            "ik": [
                { "name": "leg_ik", "order": 0, "bones": ["hip"], "target": "root", "mix": 0.75, "bendPositive": false }
            ],
            "skins": [
                {
                    "name": "default",
                    "attachments": {
                        "body_slot": {
                            "body": { "x": 0.0, "y": 0.0, "width": 4.0, "height": 4.0 },
                            "body_mesh": {
                                "type": "mesh",
                                "path": "body",
                                "uvs": [0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0],
                                "triangles": [0, 1, 2, 2, 3, 0],
                                "vertices": [-2.0, -2.0, 2.0, -2.0, 2.0, 2.0, -2.0, 2.0],
                                "hull": 4
                            }
                        }
                    }
                },
                {
                    "name": "alt/blue",
                    "attachments": {
                        "body_slot": {
                            "body_mesh": {
                                "type": "linkedmesh",
                                "path": "body",
                                "parent": "body_mesh",
                                "deform": true
                            }
                        }
                    }
                }
            ],
            "events": { "step": { "int": 3, "float": 0.5, "string": "hi" } },
            "animations": {
                "idle": {
                    "slots": {
                        "body_slot": {
                            "attachment": [{ "time": 0.0, "name": "body" }, { "time": 0.5, "name": "body_mesh" }]
                        }
                    },
                    "bones": {
                        "hip": {
                            "rotate": [
                                { "time": 0.0, "angle": 0.0, "curve": 0.25, "c3": 0.75 },
                                { "time": 0.5, "angle": 45.0 }
                            ],
                            "translate": [{ "time": 0.0, "x": 0.0, "y": 0.0 }, { "time": 0.5, "x": 5.0, "y": -3.0 }]
                        }
                    },
                    "ik": {
                        "leg_ik": [{ "time": 0.0, "mix": 0.5 }, { "time": 0.5, "mix": 1.0 }]
                    },
                    "events": [{ "time": 0.25, "name": "step", "int": 7 }]
                }
            }
        });
        fs::write(&json_path, serde_json::to_vec_pretty(&skel_json).unwrap()).unwrap();

        let atlas_str = atlas_path.to_string_lossy().into_owned();
        let src_asset = SpineAsset::load(&json_path, Some(&atlas_str)).unwrap();
        let written = exporter::export(
            &src_asset,
            &json_path,
            ExportOptions {
                out_dir: &out_dir,
                format: ExportFormat::Binary,
                copy_textures: true,
                atlas_path: Some(&atlas_path),
            },
        )
        .unwrap();
        let out_skel = written
            .iter()
            .find(|p| p.extension().and_then(|e| e.to_str()) == Some("skel"))
            .unwrap();
        assert!(out_skel.is_file());

        let reloaded = SpineAsset::load(out_skel, Some(&atlas_str)).unwrap();
        assert_eq!(reloaded.skel.bone_count(), 2);
        assert_eq!(reloaded.skel.slot_count(), 1);
        assert_eq!(reloaded.data.skin_count(), 2);
        assert_eq!(reloaded.data.anim_count(), 1);
        let atts = reloaded.data.skin_attachments();
        assert!(atts
            .iter()
            .any(|a| a.attachment_name == "body_mesh" && a.attachment_type == "mesh"));
        assert!(atts
            .iter()
            .any(|a| a.skin_name == "alt/blue" && a.attachment_type == "linkedmesh"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn binary_skel_preserves_bone_colors_hull_non_null_header_and_json_roundtrip() {
        let dir =
            std::env::temp_dir().join(format!("spine_toolkit_skel_compat_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let png_path = dir.join("hero.png");
        let atlas_path = dir.join("hero.atlas");
        let json_path = dir.join("hero.json");
        let out_dir = dir.join("out");

        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 255]));
        img.save(&png_path).unwrap();

        let atlas_txt = "\nhero.png\nsize: 4, 4\nformat: RGBA8888\nfilter: Linear,Linear\nrepeat: none\nbody\n  rotate: false\n  xy: 0, 0\n  size: 4, 4\n  orig: 4, 4\n  offset: 0, 0\n  index: -1\n";
        fs::write(&atlas_path, atlas_txt).unwrap();

        let skel_json = json!({
            "skeleton": { "spine": "3.8.75", "x": -10.0, "y": -5.0, "width": 20.0, "height": 20.0, "fps": 30 },
            "bones": [
                { "name": "root", "color": "abe323ff" },
                { "name": "hip", "parent": "root", "length": 40.0, "color": "fffafaff" },
                { "name": "tip", "parent": "hip", "length": 12.0 }
            ],
            "slots": [
                { "name": "body_slot", "bone": "hip", "attachment": "body_mesh" },
                { "name": "alt_slot", "bone": "tip", "attachment": "body" }
            ],
            "skins": [
                {
                    "name": "alt/blue",
                    "attachments": {
                        "body_slot": {
                            "body_mesh": {
                                "type": "mesh",
                                "path": "body",
                                "uvs": [0.0, 0.0, 0.5, 0.0, 1.0, 0.0, 1.0, 1.0, 0.5, 1.0, 0.0, 1.0],
                                "triangles": [0, 1, 5, 1, 2, 3, 1, 3, 4, 1, 4, 5],
                                "vertices": [-2.0, -2.0, 0.0, -2.0, 2.0, -2.0, 2.0, 2.0, 0.0, 2.0, -2.0, 2.0],
                                "hull": 5,
                                "edges": [0, 2, 2, 4, 4, 6, 6, 8, 8, 10, 10, 0],
                                "width": 4.0,
                                "height": 4.0
                            }
                        }
                    }
                },
                {
                    "name": "default",
                    "attachments": {
                        "alt_slot": {
                            "body": { "x": 0.0, "y": 0.0, "width": 4.0, "height": 4.0 }
                        }
                    }
                }
            ],
            "animations": {
                "idle": {
                    "deform": {
                        "alt/blue": {
                            "body_slot": {
                                "body_mesh": [
                                    { "time": 0.0 },
                                    { "time": 0.25, "offset": 2, "vertices": [1.5, -0.5] }
                                ]
                            }
                        }
                    },
                    "drawOrder": [
                        { "time": 0.0, "offsets": [{ "slot": "alt_slot", "offset": -1 }] }
                    ]
                }
            }
        });
        fs::write(&json_path, serde_json::to_vec_pretty(&skel_json).unwrap()).unwrap();

        let atlas_str = atlas_path.to_string_lossy().into_owned();
        let src_asset = SpineAsset::load(&json_path, Some(&atlas_str)).unwrap();
        let written = exporter::export(
            &src_asset,
            &json_path,
            ExportOptions {
                out_dir: &out_dir,
                format: ExportFormat::Binary,
                copy_textures: true,
                atlas_path: Some(&atlas_path),
            },
        )
        .unwrap();
        let out_skel = written
            .iter()
            .find(|p| p.extension().and_then(|e| e.to_str()) == Some("skel"))
            .unwrap();
        let raw_bytes = fs::read(out_skel).unwrap();

        // Read header strings manually to verify non-null nonessential strings match Spine Editor
        fn read_varint(bytes: &[u8], off: &mut usize) -> i32 {
            let mut res = 0i32;
            let mut shift = 0;
            loop {
                let b = bytes[*off];
                *off += 1;
                res |= ((b & 0x7F) as i32) << shift;
                if (b & 0x80) == 0 {
                    return res;
                }
                shift += 7;
            }
        }
        fn read_hdr_str(bytes: &[u8], off: &mut usize) -> Option<String> {
            let len = read_varint(bytes, off);
            if len == 0 {
                return None;
            }
            let n = (len - 1) as usize;
            let s = String::from_utf8_lossy(&bytes[*off..*off + n]).into_owned();
            *off += n;
            Some(s)
        }
        let mut off = 0usize;
        let hash = read_hdr_str(&raw_bytes, &mut off);
        let ver = read_hdr_str(&raw_bytes, &mut off);
        off += 16; // x, y, width, height
        let nonessential = raw_bytes[off] != 0;
        off += 1 + 4; // nonessential + fps
        let images_path = read_hdr_str(&raw_bytes, &mut off);
        let audio_path = read_hdr_str(&raw_bytes, &mut off);

        assert!(
            hash.as_deref().is_some_and(|h| !h.is_empty()),
            "hash must be non-null/non-empty"
        );
        assert_eq!(ver.as_deref(), Some("3.8.75"));
        assert!(nonessential);
        assert_eq!(
            images_path.as_deref(),
            Some(""),
            "imagesPath must be empty string (0x01), not NULL"
        );
        assert_eq!(
            audio_path.as_deref(),
            Some(""),
            "audioPath must be empty string (0x01), not NULL"
        );

        let reloaded = SpineAsset::load(out_skel, Some(&atlas_str)).unwrap();
        let bones = reloaded.skel.bones();
        assert_eq!(bones[0].color.as_deref(), Some("abe323ff"));
        assert_eq!(bones[1].color.as_deref(), Some("fffafaff"));
        assert_eq!(bones[2].color.as_deref(), Some("9b9b9bff"));

        let roundtrip_json_path = dir.join("roundtrip.json");
        reloaded
            .data
            .export_json(roundtrip_json_path.to_str().unwrap())
            .unwrap();
        let rt_val: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&roundtrip_json_path).unwrap()).unwrap();
        assert_eq!(rt_val["bones"][0]["color"], "abe323ff");
        assert_eq!(rt_val["bones"][1]["color"], "fffafaff");
        assert!(rt_val["bones"][2].get("color").is_none());

        let alt_skin = rt_val["skins"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == "alt/blue")
            .unwrap();
        assert_eq!(alt_skin["attachments"]["body_slot"]["body_mesh"]["hull"], 5);
        assert!(
            rt_val["animations"]["idle"]["deform"]["alt/blue"]["body_slot"]["body_mesh"]
                .as_array()
                .is_some()
        );
        assert!(rt_val["animations"]["idle"]["drawOrder"]
            .as_array()
            .is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spearton_skel_roundtrip_if_present() {
        let spearton_skel =
            Path::new(r"C:\Users\Minhbip\Documents\Stick-man\Spearton\output\spearton.skel");
        let spearton_atlas =
            Path::new(r"C:\Users\Minhbip\Documents\Stick-man\Spearton\output\spearton.atlas");
        if !spearton_skel.exists() || !spearton_atlas.exists() {
            return;
        }
        let dir =
            std::env::temp_dir().join(format!("spine_toolkit_spearton_rt_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let atlas_str = spearton_atlas.to_string_lossy().into_owned();
        let orig = SpineAsset::load(spearton_skel, Some(&atlas_str)).unwrap();
        let out_bin = dir.join("out_bin");
        let out_json = dir.join("spearton.json");
        exporter::export(
            &orig,
            spearton_skel,
            ExportOptions {
                out_dir: &out_bin,
                format: ExportFormat::Binary,
                copy_textures: true,
                atlas_path: Some(spearton_atlas),
            },
        )
        .unwrap();
        orig.data.export_json(out_json.to_str().unwrap()).unwrap();

        let reloaded_bin =
            SpineAsset::load(out_bin.join("spearton.skel"), Some(&atlas_str)).unwrap();
        let reloaded_json = SpineAsset::load(&out_json, Some(&atlas_str)).unwrap();

        let orig_bones = orig.skel.bones();
        let bin_bones = reloaded_bin.skel.bones();
        let json_bones = reloaded_json.skel.bones();
        assert_eq!(orig_bones.len(), bin_bones.len());
        assert_eq!(orig_bones.len(), json_bones.len());
        for i in 0..orig_bones.len() {
            assert_eq!(orig_bones[i].name, bin_bones[i].name);
            assert_eq!(orig_bones[i].color, bin_bones[i].color);
            assert_eq!(orig_bones[i].color, json_bones[i].color);
        }
        assert_eq!(orig.data.skin_count(), reloaded_bin.data.skin_count());
        assert_eq!(orig.data.skin_count(), reloaded_json.data.skin_count());
        assert_eq!(orig.data.anim_count(), reloaded_bin.data.anim_count());
        assert_eq!(orig.data.anim_count(), reloaded_json.data.anim_count());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn move_and_delete_multiple_keyframes_across_bone_tracks() {
        let mut root = serde_json::json!({
            "skeleton": { "spine": "4.2.0" },
            "bones": [
                { "name": "root" },
                { "name": "arm", "parent": "root" },
                { "name": "leg", "parent": "root" }
            ],
            "animations": {
                "walk": {
                    "bones": {
                        "arm": {
                            "rotate": [
                                { "time": 0.0, "value": 0.0 },
                                { "time": 0.25, "value": 15.0 },
                                { "time": 0.5, "value": 30.0 }
                            ],
                            "translate": [
                                { "time": 0.25, "x": 10.0, "y": 0.0 },
                                { "time": 0.75, "x": 20.0, "y": 5.0 }
                            ]
                        },
                        "leg": {
                            "rotate": [
                                { "time": 0.0, "value": 0.0 },
                                { "time": 0.4, "value": -20.0 }
                            ]
                        }
                    }
                }
            }
        });

        let arm_rotate_path = vec!["bones".into(), "arm".into(), "rotate".into()];
        let arm_translate_path = vec!["bones".into(), "arm".into(), "translate".into()];
        let leg_rotate_path = vec!["bones".into(), "leg".into(), "rotate".into()];

        let moved = move_json_keyframes(
            &mut root,
            "walk",
            &[
                KeyframeMoveSpec {
                    path: arm_rotate_path.clone(),
                    frame_index: 0,
                    new_time: 0.1,
                },
                KeyframeMoveSpec {
                    path: arm_rotate_path.clone(),
                    frame_index: 1,
                    new_time: 0.35,
                },
                KeyframeMoveSpec {
                    path: arm_translate_path.clone(),
                    frame_index: 0,
                    new_time: 0.75,
                },
                KeyframeMoveSpec {
                    path: leg_rotate_path.clone(),
                    frame_index: 1,
                    new_time: 0.9,
                },
            ],
        )
        .expect("move_json_keyframes should succeed");

        assert_eq!(moved.len(), 4);
        let arm_rotate = root["animations"]["walk"]["bones"]["arm"]["rotate"]
            .as_array()
            .unwrap();
        assert_eq!(arm_rotate.len(), 3);
        assert!((arm_rotate[0]["time"].as_f64().unwrap() - 0.1).abs() < 1e-4);
        assert!((arm_rotate[1]["time"].as_f64().unwrap() - 0.35).abs() < 1e-4);
        assert!((arm_rotate[2]["time"].as_f64().unwrap() - 0.5).abs() < 1e-4);

        let arm_translate = root["animations"]["walk"]["bones"]["arm"]["translate"]
            .as_array()
            .unwrap();
        assert_eq!(arm_translate.len(), 1);
        assert!((arm_translate[0]["time"].as_f64().unwrap() - 0.75).abs() < 1e-4);
        assert!((arm_translate[0]["x"].as_f64().unwrap() - 10.0).abs() < 1e-4);

        delete_json_keyframes(
            &mut root,
            "walk",
            &[
                KeyframeDeleteSpec {
                    path: arm_rotate_path.clone(),
                    frame_index: 0,
                },
                KeyframeDeleteSpec {
                    path: arm_rotate_path,
                    frame_index: 2,
                },
                KeyframeDeleteSpec {
                    path: leg_rotate_path.clone(),
                    frame_index: 0,
                },
                KeyframeDeleteSpec {
                    path: leg_rotate_path,
                    frame_index: 1,
                },
            ],
        )
        .expect("delete_json_keyframes should succeed");

        assert_eq!(
            root["animations"]["walk"]["bones"]["arm"]["rotate"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(root["animations"]["walk"]["bones"].get("leg").is_none());
    }

    #[test]
    fn auto_mesh_and_remove_mesh_preserve_transform_and_prune_deform() {
        let w = 32_u32;
        let h = 32_u32;
        let mut alpha = vec![0_u8; (w * h) as usize];
        for y in 4..28_u32 {
            for x in 6..26_u32 {
                alpha[(y * w + x) as usize] = 255;
            }
        }

        let mut root = json!({
            "skeleton": { "spine": "3.8.75" },
            "bones": [{ "name": "root" }],
            "slots": [{ "name": "body", "bone": "root", "attachment": "body" }],
            "skins": [{
                "name": "default",
                "attachments": {
                    "body": {
                        "body": {
                            "path": "hero_body",
                            "x": 12.5,
                            "y": -4.0,
                            "rotation": 30.0,
                            "scaleX": 1.2,
                            "scaleY": 0.8,
                            "width": 32,
                            "height": 32
                        }
                    }
                }
            }],
            "animations": {
                "idle": {
                    "deform": {
                        "default": {
                            "body": {
                                "body": [
                                    { "time": 0.0, "vertices": [1.0, 2.0] }
                                ]
                            }
                        }
                    }
                }
            }
        });

        let old_att = get_json_attachment(&root, "default", "body", "body")
            .unwrap()
            .clone();
        let params = crate::auto_mesh::AutoMeshParams::default();
        let mesh_val =
            crate::auto_mesh::generate_mesh_from_alpha(w, h, &alpha, Some(&old_att), params);
        set_json_attachment_auto_mesh(&mut root, "default", "body", "body", mesh_val, &old_att)
            .unwrap();

        let meshed = get_json_attachment(&root, "default", "body", "body").unwrap();
        assert_eq!(meshed["type"], "mesh");
        assert_eq!(meshed["path"], "hero_body");
        assert!(meshed["hull"].as_u64().unwrap() >= 3);
        assert!(!meshed["triangles"].as_array().unwrap().is_empty());
        assert_eq!(
            meshed["uvs"].as_array().unwrap().len(),
            meshed["vertices"].as_array().unwrap().len()
        );

        remove_json_attachment_mesh(&mut root, "default", "body", "body", w, h).unwrap();
        let restored = get_json_attachment(&root, "default", "body", "body").unwrap();
        assert!(restored.get("type").is_none());
        assert!(restored.get("triangles").is_none());
        assert!(restored.get("vertices").is_none());
        assert_eq!(restored["path"], "hero_body");
        assert!((restored["x"].as_f64().unwrap() - 12.5).abs() < 0.05);
        assert!((restored["y"].as_f64().unwrap() + 4.0).abs() < 0.05);
        assert!((restored["rotation"].as_f64().unwrap() - 30.0).abs() < 0.1);
        assert!((restored["scaleX"].as_f64().unwrap() - 1.2).abs() < 0.01);
        assert!((restored["scaleY"].as_f64().unwrap() - 0.8).abs() < 0.01);
        assert!(root["animations"]["idle"].get("deform").is_none());
    }

    #[test]
    fn seek_at_frame_zero_and_start_at_midtime_apply_keyframe_pose() {
        let dir =
            std::env::temp_dir().join(format!("spine_toolkit_seek0_rt_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let png_path = dir.join("hero.png");
        let img = image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 255, 255, 255]));
        img.save(&png_path).unwrap();

        let atlas_path = dir.join("hero.atlas");
        fs::write(
            &atlas_path,
            "\nhero.png\nsize: 16, 16\nformat: RGBA8888\nfilter: Linear,Linear\nrepeat: none\npart\n  rotate: false\n  xy: 0, 0\n  size: 16, 16\n  orig: 16, 16\n  offset: 0, 0\n  index: -1\n",
        )
        .unwrap();

        let json_path = dir.join("hero.json");
        let doc = json!({
            "skeleton": { "spine": "3.8.75", "width": 16, "height": 16 },
            "bones": [
                { "name": "root" },
                { "name": "arm", "parent": "root", "length": 20, "rotation": 0 }
            ],
            "slots": [{ "name": "arm", "bone": "arm", "attachment": "part" }],
            "skins": [{
                "name": "default",
                "attachments": {
                    "arm": {
                        "part": { "width": 16, "height": 16 }
                    }
                }
            }],
            "animations": {
                "pose0": {
                    "bones": {
                        "arm": {
                            "rotate": [{ "time": 0.0, "angle": 45.0 }]
                        }
                    }
                },
                "swing": {
                    "bones": {
                        "arm": {
                            "rotate": [
                                { "time": 0.0, "angle": 0.0 },
                                { "time": 0.5, "angle": 90.0 }
                            ]
                        }
                    }
                }
            }
        });
        fs::write(&json_path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();

        let atlas_str = atlas_path.to_string_lossy().into_owned();
        let asset = SpineAsset::load(&json_path, Some(&atlas_str)).unwrap();

        // Simulate playing pose0 (single-frame duration 0.0 anim) then stopping/seeking back to frame 0
        asset.anim.set_animation("pose0", false).unwrap();
        editor::step(&asset, 0.25);
        asset.anim.set_time(&asset.skel, "pose0", 0.0).unwrap();
        let arm_bone = asset
            .skel
            .bones()
            .into_iter()
            .find(|b| b.name == "arm")
            .unwrap();
        assert!(
            (arm_bone.rotation - 45.0).abs() < 0.01,
            "stopping/seeking to frame 0 must apply frame-0 keyframe (45.0), got {}",
            arm_bone.rotation
        );

        // Also test extracting region alpha via SpineAtlasRegionInfo
        let region = asset
            .data
            .find_region("part")
            .expect("part region should exist");
        assert_eq!(region.original_width, 16);
        assert_eq!(region.original_height, 16);

        // Simulate starting playback from playhead at t = 0.25s (halfway between 0 and 90 deg)
        asset
            .anim
            .set_animation_at(&asset.skel, "swing", false, 0.25)
            .unwrap();
        let arm_mid = asset
            .skel
            .bones()
            .into_iter()
            .find(|b| b.name == "arm")
            .unwrap();
        assert!(
            (arm_mid.rotation - 45.0).abs() < 0.5,
            "starting playback at 0.25s should begin at ~45 deg, got {}",
            arm_mid.rotation
        );
        editor::step(&asset, 0.125);
        let arm_three_quarters = asset
            .skel
            .bones()
            .into_iter()
            .find(|b| b.name == "arm")
            .unwrap();
        assert!(
            (arm_three_quarters.rotation - 67.5).abs() < 0.5,
            "stepping 0.125s from 0.25s should reach ~67.5 deg, got {}",
            arm_three_quarters.rotation
        );
        editor::step(&asset, 0.125);
        let arm_end = asset
            .skel
            .bones()
            .into_iter()
            .find(|b| b.name == "arm")
            .unwrap();
        assert!(
            (arm_end.rotation - 90.0).abs() < 0.5,
            "continuing playback to end (0.50s) non-looping should reach ~90 deg, got {}",
            arm_end.rotation
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn inspector_json_mutations_update_bones_attachments_and_slots() {
        let mut doc = serde_json::json!({
            "skeleton": { "spine": "4.2.0" },
            "bones": [
                { "name": "root" },
                { "name": "arm", "parent": "root", "length": 40.0 },
                { "name": "hand", "parent": "arm", "length": 15.0 }
            ],
            "slots": [
                { "name": "weapon_slot", "bone": "hand", "attachment": "blade" }
            ],
            "skins": [
                {
                    "name": "default",
                    "attachments": {
                        "weapon_slot": {
                            "blade": {
                                "type": "mesh",
                                "uvs": [0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.5, 0.5],
                                "triangles": [0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4],
                                "vertices": [-10.0, 10.0, 10.0, 10.0, 10.0, -10.0, -10.0, -10.0, 0.0, 0.0],
                                "hull": 4,
                                "edges": [0, 2, 2, 4, 4, 6, 6, 0],
                                "width": 20,
                                "height": 20
                            }
                        }
                    }
                }
            ],
            "animations": {
                "swing": {
                    "bones": {
                        "hand": { "rotate": [{ "time": 0.0, "value": 15.0 }] }
                    },
                    "deform": {
                        "default": {
                            "weapon_slot": {
                                "blade": [{ "time": 0.0, "vertices": [1.0, 0.0] }]
                            }
                        }
                    }
                }
            }
        });

        // Inherit mode, RGBA color, cycle guard, and bone rename
        assert!(set_json_bone_properties(
            &mut doc,
            "arm",
            None,
            None,
            false,
            Some("hand"),
            false,
            None,
        )
        .is_err());
        set_json_bone_properties(
            &mut doc,
            "hand",
            Some("noScale"),
            Some("#12345680"),
            false,
            Some("root"),
            false,
            Some("hand_renamed"),
        )
        .unwrap();
        let bones = doc["bones"].as_array().unwrap();
        let hand = bones.iter().find(|b| b["name"] == "hand_renamed").unwrap();
        assert_eq!(hand["transform"], "noScale");
        assert_eq!(hand["color"], "12345680");
        assert_eq!(hand["parent"], "root");
        assert_eq!(doc["slots"][0]["bone"], "hand_renamed");
        assert!(doc["animations"]["swing"]["bones"]["hand_renamed"].is_object());

        set_json_bone_properties(
            &mut doc,
            "hand_renamed",
            Some("normal"),
            None,
            true,
            None,
            true,
            None,
        )
        .unwrap();
        let hand_cleared = doc["bones"]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["name"] == "hand_renamed")
            .unwrap();
        assert!(hand_cleared.get("transform").is_none());
        assert!(hand_cleared.get("color").is_none());
        assert!(hand_cleared.get("parent").is_none());

        // Slot reparent
        assert!(set_json_slot_bone(&mut doc, "weapon_slot", "missing").is_err());
        set_json_slot_bone(&mut doc, "weapon_slot", "arm").unwrap();
        assert_eq!(doc["slots"][0]["bone"], "arm");

        // Attachment duplicate, property edit + rename, mesh reset, and delete
        let dup_name =
            duplicate_json_attachment(&mut doc, "default", "weapon_slot", "blade").unwrap();
        assert_eq!(dup_name, "blade_copy");
        assert_eq!(
            doc["skins"][0]["attachments"]["weapon_slot"]["blade_copy"]["path"],
            "blade"
        );

        set_json_attachment_properties(
            &mut doc,
            "default",
            "weapon_slot",
            "blade",
            Some("weapons/spear"),
            false,
            Some("#abcdef99"),
            false,
            Some(false),
            Some("spear"),
        )
        .unwrap();
        let spear = &doc["skins"][0]["attachments"]["weapon_slot"]["spear"];
        assert_eq!(spear["path"], "weapons/spear");
        assert_eq!(spear["color"], "abcdef99");
        assert_eq!(spear["export"], false);
        assert_eq!(doc["slots"][0]["attachment"], "spear");

        reset_json_attachment(&mut doc, "default", "weapon_slot", "spear", 32, 16).unwrap();
        let spear_reset = &doc["skins"][0]["attachments"]["weapon_slot"]["spear"];
        assert_eq!(spear_reset["vertices"].as_array().unwrap().len(), 8);
        assert!(spear_reset.get("color").is_none());

        delete_json_attachment(&mut doc, "default", "weapon_slot", "spear").unwrap();
        assert!(doc["skins"][0]["attachments"]["weapon_slot"]
            .get("spear")
            .is_none());
        assert!(doc["slots"][0].get("attachment").is_none());
    }

    #[test]
    fn import_folder_animation_create_and_export_formats_work() {
        let dir = std::env::temp_dir().join(format!(
            "spine-toolkit-folder-import-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Empty folder fails
        assert!(scan_import_folder(&dir).is_err());

        // Missing png & atlas fails
        let json_path = dir.join("hero.json");
        fs::write(&json_path, r#"{"bones":[{"name":"root"}]}"#).unwrap();
        assert!(scan_import_folder(&dir).is_err());

        // Add atlas without png -> still fails
        let atlas_path = dir.join("hero.atlas");
        fs::write(&atlas_path, "hero.png\nsize:16,16\n").unwrap();
        assert!(scan_import_folder(&dir).is_err());

        // Add skel + png in subfolder -> succeeds and prefers matching stem json
        let skel_path = dir.join("hero.skel");
        fs::write(&skel_path, [0u8; 4]).unwrap();
        let img_dir = dir.join("images");
        fs::create_dir_all(&img_dir).unwrap();
        fs::write(img_dir.join("hero.png"), [0u8; 4]).unwrap();
        let (found_skel, found_atlas, png_count) = scan_import_folder(&dir).unwrap();
        assert_eq!(found_skel, json_path);
        assert_eq!(found_atlas, atlas_path);
        assert_eq!(png_count, 1);

        // create_json_animation
        let mut doc = json!({
            "skeleton": { "images": "./images/", "fps": 30 },
            "bones": [{ "name": "root", "color": "ff0000ff" }],
            "skins": [{
                "name": "default",
                "attachments": {
                    "s": {
                        "kept": { "type": "mesh", "edges": [0, 2], "width": 10, "height": 10 },
                        "hidden": { "export": false }
                    }
                }
            }],
            "animations": {
                "idle": {
                    "bones": {
                        "root": {
                            "rotate": [{ "time": 0.0, "angle": 0.0 }],
                            "translate": [{ "time": 0.0, "x": 12.0, "y": 0.0 }]
                        }
                    }
                }
            }
        });
        create_json_animation(&mut doc, "attack").unwrap();
        assert!(doc["animations"]["attack"].is_object());
        assert!(create_json_animation(&mut doc, "attack").is_err());

        let mut warnings = Vec::new();
        let prepared = prepare_export_json(&doc, false, true, &mut warnings);
        assert_eq!(warnings.len(), 2);
        assert!(prepared["skeleton"].get("images").is_none());
        assert!(prepared["bones"][0].get("color").is_none());
        let slot_atts = &prepared["skins"][0]["attachments"]["s"];
        assert!(slot_atts.get("hidden").is_none());
        assert!(slot_atts["kept"].get("edges").is_none());
        assert!(prepared["animations"]["idle"]["bones"]["root"]
            .get("rotate")
            .is_none());
        assert!(prepared["animations"]["idle"]["bones"]["root"]
            .get("translate")
            .is_some());

        let js_text = String::from_utf8(
            format_export_json_bytes(&json!({"bones":[{"name":"root"}]}), "javascript", false)
                .unwrap(),
        )
        .unwrap();
        assert!(js_text.contains("bones:[{name:\"root\"}]"));

        let min_text = String::from_utf8(
            format_export_json_bytes(&json!({"bones":[{"name":"root"}]}), "minimal", false)
                .unwrap(),
        )
        .unwrap();
        assert!(min_text.contains("bones:[{name:root}]"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spearton_test_things_skin_anim_weighted_mesh_and_multi_bone_work() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-things");
        if !dir.is_dir() {
            return;
        }
        let (skel_path, atlas_path, png_count) = scan_import_folder(&dir).unwrap();
        assert_eq!(png_count, 1);

        let mut session = GuiSession::default();
        let input_str = skel_path.to_string_lossy().into_owned();
        ensure_session(
            &mut session,
            &input_str,
            Some(atlas_path.to_string_lossy().as_ref()),
        )
        .unwrap();

        let sum = session_summary(&session, input_str.clone());
        assert_eq!(sum.animations.len(), 6);

        // Weighted meshes (e.g. femoral-left / body) must NOT be treated as unweighted
        let femoral = sum
            .meshes
            .iter()
            .find(|m| m.skin == "default" && m.slot == "femoral-left" && m.name == "leg_arm")
            .expect("femoral-left weighted mesh");
        assert!(!femoral.editable);
        assert_eq!(femoral.vertex_count, 48);
        assert!(femoral.vertices.is_empty());

        // Unweighted mesh (e.g. head/British Helmet) stays editable with exact vertex count
        let helmet = sum
            .meshes
            .iter()
            .find(|m| m.skin == "head/British Helmet" && m.slot == "head" && m.name == "head")
            .expect("British Helmet unweighted mesh");
        assert!(helmet.editable);
        assert_eq!(helmet.vertex_count, 80);
        assert_eq!(helmet.vertices.len(), 80);

        // Applying a skin while an animation is playing must keep tracks alive and advance pose
        {
            let asset = session.asset.as_ref().unwrap();
            crate::editor::play_animation(asset, "run", true).unwrap();
            crate::editor::step(asset, 0.12);
            let before = asset.skel.bones();
            let skins = ["default", "head/British Helmet", "weapon/Gladius"];
            asset.skel.set_skins(&skins).unwrap();
            asset.anim.apply(&asset.skel);
            asset.skel.update_world_transform();
            crate::editor::step(asset, 0.20);
            let after = asset.skel.bones();
            let max_diff = before
                .iter()
                .zip(after.iter())
                .map(|(a, b)| {
                    (a.rotation - b.rotation).abs() + (a.x - b.x).abs() + (a.y - b.y).abs()
                })
                .fold(0.0f32, f32::max);
            assert!(
                max_diff > 0.05,
                "Expected animation to continue advancing after applying skin, max_diff={max_diff}"
            );
        }

        // Batch multi-bone keyframe upsert and batch bone transform work in a single source edit
        update_source_json(&mut session, &input_str, |json| {
            upsert_json_bone_keyframe(json, "idle", "head", "rotate", 0.1, Some(15.0), None, None)?;
            upsert_json_bone_keyframe(
                json,
                "idle",
                "weapon",
                "rotate",
                0.1,
                Some(-20.0),
                None,
                None,
            )?;
            set_json_number(json, "bones", "head", "rotation", 12.0)?;
            set_json_number(json, "bones", "weapon", "rotation", -18.0)?;
            Ok(())
        })
        .unwrap();
        let updated = session_summary(&session, input_str);
        assert!(updated
            .timelines
            .iter()
            .any(|t| t.animation == "idle" && t.path == vec!["bones", "head", "rotate"]));
        assert!(updated
            .timelines
            .iter()
            .any(|t| t.animation == "idle" && t.path == vec!["bones", "weapon", "rotate"]));
    }

    #[test]
    fn auto_detects_43_and_exports_compatible_3875_and_4326_assets() {
        use crate::atlas_io::{detect_atlas_version, AtlasDoc, AtlasVersion};

        let temp_root = std::env::temp_dir().join(format!(
            "spine_toolkit_v43_gui_compat_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&temp_root);

        // 1) Test 3.8 -> 4.3.26 and 3.8 -> 3.8.75 using in-repo `test-things`
        let test_things_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("test-things");
        if test_things_dir.is_dir() {
            let (in_skel, in_atlas, _) = scan_import_folder(&test_things_dir).unwrap();
            let in_str = in_skel.to_string_lossy().into_owned();
            let atlas_str = in_atlas.to_string_lossy().into_owned();
            let mut session = GuiSession::default();
            ensure_session(&mut session, &in_str, Some(&atlas_str)).unwrap();
            let sum = session_summary(&session, in_str.clone());
            assert_eq!(sum.export_version, "3.8.75");

            // Export 3.8 -> 4.3.26 (.skel + .json + .atlas + .png)
            let out_43 = temp_root.join("t38_to_43");
            let res_bin = export_spine_with_session(
                &mut session,
                &in_str,
                Some(&atlas_str),
                out_43.to_string_lossy().as_ref(),
                "binary",
                true,
                Some(".skel"),
                None,
                Some(true),
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("4.3.26"),
            )
            .unwrap();
            assert!(!res_bin.files.is_empty());

            let res_json = export_spine_with_session(
                &mut session,
                &in_str,
                Some(&atlas_str),
                out_43.to_string_lossy().as_ref(),
                "json",
                false,
                Some(".json"),
                Some("json"),
                Some(true),
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("4.3.26"),
            )
            .unwrap();
            assert_eq!(res_json.files.len(), 1);

            let out_skel = out_43.join(format!(
                "{}.skel",
                in_skel.file_stem().unwrap().to_string_lossy()
            ));
            let out_json = out_43.join(format!(
                "{}.json",
                in_skel.file_stem().unwrap().to_string_lossy()
            ));
            let out_atlas = out_43.join(in_atlas.file_name().unwrap());
            assert_eq!(
                codec_v43::detect_skeleton_version(&out_skel).unwrap(),
                (SpineVersion::V43, Some("4.3.26".to_owned()))
            );
            assert_eq!(
                codec_v43::detect_skeleton_version(&out_json).unwrap(),
                (SpineVersion::V43, Some("4.3.26".to_owned()))
            );
            let atlas_txt = fs::read_to_string(&out_atlas).unwrap();
            assert_eq!(detect_atlas_version(&atlas_txt), AtlasVersion::V43);
            assert!(!AtlasDoc::parse(&atlas_txt).unwrap().pages.is_empty());

            // Re-import exported 4.3.26 binary + 4.3 atlas back through GUI session
            let mut re_sess = GuiSession::default();
            ensure_session(
                &mut re_sess,
                out_skel.to_string_lossy().as_ref(),
                Some(out_atlas.to_string_lossy().as_ref()),
            )
            .unwrap();
            let re_sum = session_summary(&re_sess, out_skel.to_string_lossy().into_owned());
            assert_eq!(re_sum.export_version, "4.3.26");
            assert_eq!(re_sum.bone_count, sum.bone_count);
            assert_eq!(re_sum.animation_count, sum.animation_count);
        }

        // 2) Test real Spine 4.3.26 `spearton.skel` & `spearton.json` & `spearton.atlas`
        let spearton_dir = PathBuf::from(r"c:\Users\Minhbip\Downloads\Spearton\SkelTest");
        if spearton_dir.is_dir() && spearton_dir.join("spearton.skel").is_file() {
            let skel_in = spearton_dir.join("spearton.skel");
            let json_ref = spearton_dir.join("spearton.json");
            let atlas_in = spearton_dir.join("spearton.atlas");
            let skel_str = skel_in.to_string_lossy().into_owned();
            let atlas_str = atlas_in.to_string_lossy().into_owned();

            let mut session = GuiSession::default();
            ensure_session(&mut session, &skel_str, Some(&atlas_str)).unwrap();
            let sum = session_summary(&session, skel_str.clone());
            assert_eq!(sum.spine_version, "4.3.26");
            assert_eq!(sum.export_version, "4.3.26");
            assert!(sum.editable);

            // Export 4.3.26 -> 4.3.26 (.skel + .json + .atlas + .png)
            let out_43 = temp_root.join("spearton_4326");
            export_spine_with_session(
                &mut session,
                &skel_str,
                Some(&atlas_str),
                out_43.to_string_lossy().as_ref(),
                "binary",
                true,
                Some(".skel"),
                None,
                Some(true),
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("4.3.26"),
            )
            .unwrap();
            export_spine_with_session(
                &mut session,
                &skel_str,
                Some(&atlas_str),
                out_43.to_string_lossy().as_ref(),
                "json",
                false,
                Some(".json"),
                Some("json"),
                Some(true),
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("4.3.26"),
            )
            .unwrap();

            let exp_skel = out_43.join("spearton.skel");
            let exp_json = out_43.join("spearton.json");
            let exp_atlas = out_43.join("spearton.atlas");
            let ref_json: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(&json_ref).unwrap()).unwrap();
            let got_json: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(&exp_json).unwrap()).unwrap();
            let decoded_skel =
                codec_v43::read_skel_43_to_json(&fs::read(&exp_skel).unwrap()).unwrap();

            assert_eq!(got_json["skeleton"]["spine"].as_str(), Some("4.3.26"));
            assert_eq!(decoded_skel["skeleton"]["spine"].as_str(), Some("4.3.26"));
            assert_eq!(
                got_json["bones"].as_array().unwrap().len(),
                ref_json["bones"].as_array().unwrap().len()
            );
            assert_eq!(
                decoded_skel["bones"].as_array().unwrap().len(),
                ref_json["bones"].as_array().unwrap().len()
            );
            assert_eq!(
                got_json["slots"].as_array().unwrap().len(),
                ref_json["slots"].as_array().unwrap().len()
            );
            assert_eq!(
                got_json["constraints"].as_array().unwrap().len(),
                ref_json["constraints"].as_array().unwrap().len()
            );
            assert_eq!(
                decoded_skel["constraints"].as_array().unwrap().len(),
                ref_json["constraints"].as_array().unwrap().len()
            );
            assert_eq!(
                got_json["animations"].as_object().unwrap().len(),
                ref_json["animations"].as_object().unwrap().len()
            );
            assert_eq!(
                detect_atlas_version(&fs::read_to_string(&exp_atlas).unwrap()),
                AtlasVersion::V43
            );

            // Export 4.3.26 -> 3.8.75 (.skel + .json + .atlas + .png)
            let out_38 = temp_root.join("spearton_3875");
            export_spine_with_session(
                &mut session,
                &skel_str,
                Some(&atlas_str),
                out_38.to_string_lossy().as_ref(),
                "binary",
                true,
                Some(".skel"),
                None,
                Some(true),
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("3.8.75"),
            )
            .unwrap();
            export_spine_with_session(
                &mut session,
                &skel_str,
                Some(&atlas_str),
                out_38.to_string_lossy().as_ref(),
                "json",
                false,
                Some(".json"),
                Some("json"),
                Some(true),
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("3.8.75"),
            )
            .unwrap();

            let exp38_skel = out_38.join("spearton.skel");
            let exp38_json = out_38.join("spearton.json");
            let exp38_atlas = out_38.join("spearton.atlas");
            let got38_json: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(&exp38_json).unwrap()).unwrap();
            assert_eq!(got38_json["skeleton"]["spine"].as_str(), Some("3.8.75"));
            assert_eq!(
                codec_v43::detect_skeleton_version(&exp38_skel).unwrap().0,
                SpineVersion::V38
            );
            assert_eq!(
                detect_atlas_version(&fs::read_to_string(&exp38_atlas).unwrap()),
                AtlasVersion::V38
            );
            let mut re38 = GuiSession::default();
            ensure_session(
                &mut re38,
                exp38_skel.to_string_lossy().as_ref(),
                Some(exp38_atlas.to_string_lossy().as_ref()),
            )
            .unwrap();
            let re38_sum = session_summary(&re38, exp38_skel.to_string_lossy().into_owned());
            assert_eq!(re38_sum.export_version, "3.8.75");
            assert_eq!(re38_sum.atlas_version, "3.8");
            assert_eq!(re38_sum.bone_count, sum.bone_count);
            assert_eq!(re38_sum.animation_count, sum.animation_count);
        }

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn import_version_mismatch_is_blocked_and_inspect_reports_versions() {
        let dir = std::env::temp_dir().join(format!(
            "spine_toolkit_version_mismatch_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 255]));
        img.save(dir.join("hero.png")).unwrap();

        // Case 1: Spine 4.3.26 JSON + Spine 3.8 .atlas -> blocked
        let json43 = dir.join("hero.json");
        fs::write(
            &json43,
            r#"{"skeleton":{"spine":"4.3.26"},"bones":[{"name":"root"}]}"#,
        )
        .unwrap();
        let atlas38 = dir.join("hero.atlas");
        fs::write(
            &atlas38,
            "\nhero.png\nsize: 4, 4\nformat: RGBA8888\nfilter: Linear,Linear\nrepeat: none\nbody\n  rotate: false\n  xy: 0, 0\n  size: 4, 4\n  orig: 4, 4\n  offset: 0, 0\n  index: -1\n",
        )
        .unwrap();

        let inspect_bad = inspect_import_folder(dir.to_string_lossy().into_owned());
        assert!(!inspect_bad.can_import);
        assert!(!inspect_bad.version_match);
        assert!(inspect_bad
            .error
            .as_deref()
            .is_some_and(|m| m.contains("mismatch")));
        assert_eq!(inspect_bad.skeletons.len(), 1);
        assert_eq!(inspect_bad.skeletons[0].version, "4.3.26");
        assert_eq!(inspect_bad.atlases.len(), 1);
        assert_eq!(inspect_bad.atlases[0].version, "3.8");

        let state = Mutex::new(GuiSession::default());
        let import_err = import_folder_assets(dir.to_string_lossy().into_owned(), &state);
        assert!(import_err.is_err());

        // Case 2: Matching Spine 4.3 .atlas -> allowed and populates atlas_version
        fs::write(
            &atlas38,
            "\nhero.png\nsize:4,4\nfilter:Linear,Linear\npma:true\nbody\nbounds:0,0,4,4\n",
        )
        .unwrap();
        let inspect_ok = inspect_import_folder(dir.to_string_lossy().into_owned());
        assert!(inspect_ok.can_import);
        assert!(inspect_ok.version_match);
        assert!(inspect_ok.error.is_none());
        assert_eq!(inspect_ok.skeletons[0].version, "4.3.26");
        assert_eq!(inspect_ok.atlases[0].version, "4.3");

        let res = import_folder_assets(dir.to_string_lossy().into_owned(), &state).unwrap();
        assert_eq!(res.summary.spine_version, "4.3.26");
        assert_eq!(res.summary.atlas_version, "4.3");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn graph_curve_batch_edit_preview_and_43_export_work() {
        let dir =
            std::env::temp_dir().join(format!("spine_toolkit_graph_curve_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let png_path = dir.join("hero.png");
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 255, 255, 255]));
        img.save(&png_path).unwrap();
        let atlas_path = dir.join("hero.atlas");
        fs::write(
            &atlas_path,
            "\nhero.png\nsize: 8, 8\nformat: RGBA8888\nfilter: Linear,Linear\nrepeat: none\narm\n  rotate: false\n  xy: 0, 0\n  size: 8, 8\n  orig: 8, 8\n  offset: 0, 0\n  index: -1\n",
        )
        .unwrap();
        let json_path = dir.join("hero.json");
        let doc = json!({
            "skeleton": { "spine": "3.8.75", "width": 8, "height": 8 },
            "bones": [
                { "name": "root" },
                { "name": "arm", "parent": "root", "length": 20 }
            ],
            "slots": [{ "name": "arm", "bone": "arm", "attachment": "arm" }],
            "skins": [{ "name": "default", "attachments": { "arm": { "arm": { "width": 8, "height": 8 } } } }],
            "animations": {
                "swing": {
                    "bones": {
                        "arm": {
                            "rotate": [
                                { "time": 0.0, "angle": 0.0 },
                                { "time": 1.0, "angle": 90.0 }
                            ]
                        }
                    }
                }
            }
        });
        fs::write(&json_path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();

        let state = Mutex::new(GuiSession::default());
        let input_str = json_path.to_string_lossy().into_owned();
        let atlas_str = atlas_path.to_string_lossy().into_owned();
        inspect_spine(input_str.clone(), Some(atlas_str.clone()), &state).unwrap();

        // Preview overshoot curve without mutating session source_json or undo stack
        let preview_frame = preview_keyframes_curve(
            input_str.clone(),
            Some(atlas_str.clone()),
            "swing".to_owned(),
            0.5,
            vec![KeyframeCurveSpec {
                path: vec!["bones".to_owned(), "arm".to_owned(), "rotate".to_owned()],
                frame_index: 0,
                curve_type: "bezier".to_owned(),
                c1: Some(0.25),
                c2: Some(-0.4),
                c3: Some(0.6),
                c4: Some(1.45),
            }],
            &state,
        )
        .unwrap();
        assert!(!preview_frame.bones.is_empty());
        {
            let sess = state.lock().unwrap();
            assert!(sess.undo_stack.is_empty());
            assert!(
                sess.source_json.as_ref().unwrap()["animations"]["swing"]["bones"]["arm"]["rotate"]
                    [0]
                .get("curve")
                .is_none()
            );
        }

        // Apply stepped -> verify runtime seek at mid-time stays at angle 0
        let sum_stepped = apply_keyframes_curve(
            input_str.clone(),
            Some(atlas_str.clone()),
            "swing".to_owned(),
            vec![KeyframeCurveSpec {
                path: vec!["bones".to_owned(), "arm".to_owned(), "rotate".to_owned()],
                frame_index: 0,
                curve_type: "stepped".to_owned(),
                c1: None,
                c2: None,
                c3: None,
                c4: None,
            }],
            &state,
        )
        .unwrap();
        assert!(sum_stepped.can_undo);
        let mid_step = seek_animation("swing".to_owned(), 0.5, &state).unwrap();
        let arm_step = mid_step.bones.iter().find(|b| b.name == "arm").unwrap();
        assert!((arm_step.rotation - 0.0).abs() < 0.01);

        // Apply bezier with overshoot and verify 4.3 conversion carries world curve
        let sum_bezier = apply_keyframes_curve(
            input_str.clone(),
            Some(atlas_str.clone()),
            "swing".to_owned(),
            vec![KeyframeCurveSpec {
                path: vec!["bones".to_owned(), "arm".to_owned(), "rotate".to_owned()],
                frame_index: 0,
                curve_type: "bezier".to_owned(),
                c1: Some(0.2),
                c2: Some(0.0),
                c3: Some(0.65),
                c4: Some(1.4),
            }],
            &state,
        )
        .unwrap();
        let f0 = &sum_bezier.timelines[0].frames[0];
        assert_eq!(f0["curve"].as_f64(), Some(0.2));
        assert_eq!(f0["c3"].as_f64(), Some(0.65));
        assert_eq!(f0["c4"].as_f64(), Some(1.4));

        // 4.3 conversion must convert scalar curve + c2/c3/c4 to 4.3 world curve
        {
            let sess = state.lock().unwrap();
            let v43 = crate::codec_v43::convert_38_to_43(
                sess.source_json.as_ref().unwrap(),
                None,
                "4.3.26",
            );
            let wc = v43["animations"]["swing"]["bones"]["arm"]["rotate"][0]["curve"]
                .as_array()
                .expect("4.3 world curve array");
            assert_eq!(wc.len(), 4);
            assert!((wc[0].as_f64().unwrap() - 0.2).abs() < 1e-4);
            assert!((wc[2].as_f64().unwrap() - 0.65).abs() < 1e-4);
            assert!((wc[3].as_f64().unwrap() - (90.0 * 1.4)).abs() < 1e-3);
        }

        // Apply linear -> clears curve fields
        let sum_linear = apply_keyframes_curve(
            input_str.clone(),
            Some(atlas_str),
            "swing".to_owned(),
            vec![KeyframeCurveSpec {
                path: vec!["bones".to_owned(), "arm".to_owned(), "rotate".to_owned()],
                frame_index: 0,
                curve_type: "linear".to_owned(),
                c1: None,
                c2: None,
                c3: None,
                c4: None,
            }],
            &state,
        )
        .unwrap();
        assert!(sum_linear.timelines[0].frames[0].get("curve").is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_render_inputs_caches_batches_and_channels_keep_distinct_curves() {
        let dir = std::env::temp_dir().join(format!(
            "spine_toolkit_perf_graph_channels_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let png_path = dir.join("hero.png");
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 255, 255, 255]));
        img.save(&png_path).unwrap();
        let atlas_path = dir.join("hero.atlas");
        fs::write(
            &atlas_path,
            "\nhero.png\nsize: 8, 8\nformat: RGBA8888\nfilter: Linear,Linear\nrepeat: none\narm\n  rotate: false\n  xy: 0, 0\n  size: 8, 8\n  orig: 8, 8\n  offset: 0, 0\n  index: -1\n",
        )
        .unwrap();
        let json_path = dir.join("hero.json");
        let doc = json!({
            "skeleton": { "spine": "3.8.75", "width": 8, "height": 8 },
            "bones": [
                { "name": "root" },
                { "name": "arm", "parent": "root", "length": 20 }
            ],
            "slots": [{ "name": "arm", "bone": "arm", "attachment": "arm" }],
            "skins": [{ "name": "default", "attachments": { "arm": { "arm": { "width": 8, "height": 8 } } } }],
            "animations": {
                "move": {
                    "bones": {
                        "arm": {
                            "rotate": [
                                { "time": 0.0, "angle": 0.0 },
                                { "time": 1.0, "angle": 90.0 }
                            ],
                            "translate": [
                                { "time": 0.0, "x": 0.0, "y": 0.0 },
                                { "time": 1.0, "x": 50.0, "y": 10.0 }
                            ],
                            "scale": [
                                { "time": 0.0, "x": 1.0, "y": 1.0 },
                                { "time": 1.0, "x": 1.5, "y": 1.5 }
                            ]
                        }
                    }
                }
            }
        });
        fs::write(&json_path, serde_json::to_string_pretty(&doc).unwrap()).unwrap();

        let state = Mutex::new(GuiSession::default());
        let input_str = json_path.to_string_lossy().into_owned();
        let atlas_str = atlas_path.to_string_lossy().into_owned();
        let wf = workspace_frame(input_str.clone(), Some(atlas_str.clone()), &state).unwrap();
        let (pages, cached) = session_render_inputs(&state, None).unwrap();
        assert_eq!(pages.len(), 1);
        assert_eq!(cached.len(), wf.batches.len());

        // Set different curves independently on rotate, translate, scale of the exact same bone & frame
        apply_keyframes_curve(
            input_str.clone(),
            Some(atlas_str.clone()),
            "move".to_owned(),
            vec![KeyframeCurveSpec {
                path: vec!["bones".to_owned(), "arm".to_owned(), "rotate".to_owned()],
                frame_index: 0,
                curve_type: "bezier".to_owned(),
                c1: Some(0.15),
                c2: Some(0.0),
                c3: Some(0.85),
                c4: Some(1.0),
            }],
            &state,
        )
        .unwrap();
        let summary_after = apply_keyframes_curve(
            input_str.clone(),
            Some(atlas_str.clone()),
            "move".to_owned(),
            vec![KeyframeCurveSpec {
                path: vec!["bones".to_owned(), "arm".to_owned(), "translate".to_owned()],
                frame_index: 0,
                curve_type: "stepped".to_owned(),
                c1: None,
                c2: None,
                c3: None,
                c4: None,
            }],
            &state,
        )
        .unwrap();

        let rot_tl = summary_after
            .timelines
            .iter()
            .find(|t| t.path == ["bones", "arm", "rotate"])
            .unwrap();
        let tr_tl = summary_after
            .timelines
            .iter()
            .find(|t| t.path == ["bones", "arm", "translate"])
            .unwrap();
        let sc_tl = summary_after
            .timelines
            .iter()
            .find(|t| t.path == ["bones", "arm", "scale"])
            .unwrap();
        assert_eq!(rot_tl.frames[0]["curve"].as_f64(), Some(0.15));
        assert_eq!(tr_tl.frames[0]["curve"].as_str(), Some("stepped"));
        assert!(sc_tl.frames[0].get("curve").is_none());

        let seeked = seek_animation("move".to_owned(), 0.5, &state).unwrap();
        let (_, cached_seek) = session_render_inputs(&state, None).unwrap();
        assert_eq!(cached_seek.len(), seeked.batches.len());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spearton_43_edit_export_reload_parity() {
        let dir = PathBuf::from(r"c:\Users\Minhbip\Downloads\Spearton\SkelTest");
        if !dir.is_dir() {
            return;
        }
        let json_p = dir.join("spearton.json");
        let skel_p = dir.join("spearton.skel");
        let atlas_p = dir.join("spearton.atlas");
        let json_str = json_p.to_string_lossy().into_owned();
        let skel_str = skel_p.to_string_lossy().into_owned();
        let atlas_str = atlas_p.to_string_lossy().into_owned();

        let st_j = Mutex::new(GuiSession::default());
        let st_s = Mutex::new(GuiSession::default());
        let wf_j = workspace_frame(json_str.clone(), Some(atlas_str.clone()), &st_j).unwrap();
        let wf_s = workspace_frame(skel_str.clone(), Some(atlas_str.clone()), &st_s).unwrap();
        assert_eq!(wf_j.bones.len(), 26);
        assert_eq!(wf_s.bones.len(), 26);
        assert_eq!(wf_j.batches.len(), wf_s.batches.len());
        for (bj, bs) in wf_j.bones.iter().zip(wf_s.bones.iter()) {
            let d = (bj.world_x - bs.world_x).abs() + (bj.world_y - bs.world_y).abs();
            assert!(d < 0.05, "setup bone {} mismatch: {d}", bj.name);
        }
        for anim in ["attack_1", "death", "gyro", "idle", "meme", "run"] {
            for t in [0.0f32, 0.25, 0.5, 1.0] {
                let sj = seek_animation(anim.to_owned(), t, &st_j).unwrap();
                let ss = seek_animation(anim.to_owned(), t, &st_s).unwrap();
                assert_eq!(sj.batches.len(), ss.batches.len());
                for (bj, bs) in sj.bones.iter().zip(ss.bones.iter()) {
                    let d = (bj.world_x - bs.world_x).abs() + (bj.world_y - bs.world_y).abs();
                    assert!(d < 0.1, "anim {anim} t={t} bone {} mismatch: {d}", bj.name);
                }
            }
        }

        // Apply edits so `source_edited == true`, then export 4.3.26 & 3.8.75 and reload.
        apply_constraint_edit(
            json_str.clone(),
            Some(atlas_str.clone()),
            "transform".to_owned(),
            "root-weapon".to_owned(),
            "rotateMix".to_owned(),
            "0".to_owned(),
            &st_j,
        )
        .unwrap();
        apply_keyframes_curve(
            json_str.clone(),
            Some(atlas_str.clone()),
            "death".to_owned(),
            vec![KeyframeCurveSpec {
                path: vec![
                    "bones".to_owned(),
                    "hips".to_owned(),
                    "translate".to_owned(),
                ],
                frame_index: 0,
                curve_type: "bezier".to_owned(),
                c1: Some(0.2),
                c2: Some(0.0),
                c3: Some(0.8),
                c4: Some(1.0),
            }],
            &st_j,
        )
        .unwrap();
        apply_bone_edit(
            json_str.clone(),
            Some(atlas_str.clone()),
            "hips".to_owned(),
            "x".to_owned(),
            1.358448,
            &st_j,
        )
        .unwrap();

        let out_dir =
            std::env::temp_dir().join(format!("spearton_43_parity_{}", std::process::id()));
        let _ = fs::remove_dir_all(&out_dir);
        for (label, fmt, noness, cleanup, jfmt, ver) in [
            ("43_bin_full", "binary", true, false, "json", "4.3.26"),
            ("43_bin_min", "binary", false, true, "json", "4.3.26"),
            ("43_json_full", "json", true, false, "json", "4.3.26"),
            ("38_bin", "binary", true, false, "json", "3.8.75"),
            ("38_json", "json", true, false, "json", "3.8.75"),
        ] {
            let od = out_dir.join(label);
            let res = {
                let mut s = st_j.lock().unwrap();
                export_spine_with_session(
                    &mut s,
                    &json_str,
                    Some(&atlas_str),
                    od.to_string_lossy().as_ref(),
                    fmt,
                    true,
                    None,
                    Some(jfmt),
                    Some(true),
                    Some(noness),
                    Some(cleanup),
                    Some(true),
                    Some(false),
                    Some(ver),
                )
                .unwrap()
            };
            let sk_file = res.files[0].clone();
            let at_file = res.files.iter().find(|f| f.ends_with(".atlas")).cloned();
            let st_re = Mutex::new(GuiSession::default());
            let rwf = workspace_frame(sk_file.clone(), at_file, &st_re).unwrap();
            assert_eq!(rwf.bones.len(), 26, "{label} bone count");
            assert_eq!(rwf.batches.len(), 12, "{label} batch count");
            if ver == "4.3.26" {
                let doc43: serde_json::Value = if fmt == "binary" {
                    codec_v43::read_skel_43_to_json(&fs::read(&sk_file).unwrap()).unwrap()
                } else {
                    serde_json::from_str(&fs::read_to_string(&sk_file).unwrap()).unwrap()
                };
                let cons = doc43["constraints"].as_array().unwrap();
                let names: Vec<&str> = cons
                    .iter()
                    .filter_map(|c| c.get("name").and_then(serde_json::Value::as_str))
                    .collect();
                assert_eq!(
                    names,
                    vec![
                        "heel-left",
                        "heel-right",
                        "misc",
                        "root-weapon",
                        "weapon",
                        "root-misc",
                        "root-head",
                    ],
                    "Constraint evaluation order must be preserved in {label}"
                );
            }
        }
        let _ = fs::remove_dir_all(&out_dir);
    }

    #[test]
    fn spearton_43_bones_attachments_and_pipeline_isolation() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("4.3.26 export data test");
        if !dir.is_dir() {
            return;
        }
        let json_p = dir.join("spearton.json");
        let skel_p = dir.join("spearton.skel");
        let atlas_p = dir.join("spearton.atlas");
        let json_str = json_p.to_string_lossy().into_owned();
        let skel_str = skel_p.to_string_lossy().into_owned();
        let atlas_str = atlas_p.to_string_lossy().into_owned();

        // 1. Inspect both .json and .skel via native V43 pipeline and verify render placeholder matching
        for path_str in [&json_str, &skel_str] {
            let state = Mutex::new(GuiSession::default());
            let sum = inspect_spine(path_str.clone(), Some(atlas_str.clone()), &state).unwrap();
            assert_eq!(sum.spine_version, "4.3.26");
            assert!(sum.editable);
            assert_eq!(sum.bone_count, 26);

            let weapon_det = sum
                .attachment_details
                .iter()
                .find(|a| {
                    a.skin == "weapon/British Spear" && a.slot == "weapon" && a.name == "weapon"
                })
                .expect("weapon detail in weapon/British Spear");
            assert_eq!(
                weapon_det.actual_name.as_deref(),
                Some("weapon/British Spear")
            );
            assert_eq!(weapon_det.resolved_path, "weapon/British Spear");
            assert!(!weapon_det.weighted);

            let helm_det = sum
                .attachment_details
                .iter()
                .find(|a| a.skin == "head/British Helmet" && a.slot == "head" && a.name == "head")
                .expect("head detail in head/British Helmet");
            assert_eq!(helm_det.actual_name.as_deref(), Some("head/British Helmet"));
            assert_eq!(helm_det.resolved_path, "head/British Helmet");
            assert!(!helm_det.weighted);

            let body_det = sum
                .attachment_details
                .iter()
                .find(|a| a.skin == "default" && a.slot == "body" && a.name == "body")
                .expect("weighted body detail in default skin");
            assert!(body_det.weighted);

            // Set active skins and confirm runtime batches resolve skin placeholder keys (not just path names)
            let frame = set_active_skins(
                path_str.clone(),
                Some(atlas_str.clone()),
                vec![
                    "weapon/British Spear".to_owned(),
                    "head/British Helmet".to_owned(),
                ],
                Some(false),
                &state,
            )
            .unwrap();
            assert!(frame.batches.iter().all(|b| b.page_index == 0));
            assert!(
                frame
                    .batches
                    .iter()
                    .any(|b| b.slot_name == "weapon" && b.attachment_name == "weapon"),
                "Render batch for weapon must report placeholder key `weapon`"
            );
            assert!(
                frame
                    .batches
                    .iter()
                    .any(|b| b.slot_name == "head" && b.attachment_name == "head"),
                "Render batch for head must report placeholder key `head`"
            );
        }

        // 2. Bone mutations: V43 native `inherit`, create/rename/delete unused helper despite weighted meshes, reparent remap
        let state = Mutex::new(GuiSession::default());
        ensure_session_for_test(&state, &json_str, &atlas_str);

        // Weighted bone referenced by weighted mesh must still be rejected cleanly
        let err_del_hips = edit_bone_structure(
            json_str.clone(),
            Some(atlas_str.clone()),
            "delete".to_owned(),
            "hips".to_owned(),
            None,
            0.0,
            0.0,
            0.0,
            0.0,
            &state,
        )
        .err()
        .expect("expected error deleting hips");
        assert!(!err_del_hips.is_empty());

        // Create helper bone, edit native 4.3 `inherit`, rename, and delete it (must SUCCEED!)
        edit_bone_structure(
            json_str.clone(),
            Some(atlas_str.clone()),
            "create".to_owned(),
            "helper_tip".to_owned(),
            Some("hips".to_owned()),
            10.0,
            5.0,
            15.0,
            25.0,
            &state,
        )
        .unwrap();
        let sum_inh = apply_bone_properties(
            json_str.clone(),
            Some(atlas_str.clone()),
            "helper_tip".to_owned(),
            Some("onlyTranslation".to_owned()),
            Some("#112233ff".to_owned()),
            Some(false),
            Some("root".to_owned()),
            Some(false),
            Some("helper_moved".to_owned()),
            &state,
        )
        .unwrap();
        assert_eq!(
            sum_inh
                .bone_transforms
                .get("helper_moved")
                .map(String::as_str),
            Some("onlyTranslation")
        );
        {
            let sess = state.lock().unwrap();
            let native = sess.source_v43_json.as_ref().unwrap();
            let b = native["bones"]
                .as_array()
                .unwrap()
                .iter()
                .find(|x| x["name"] == "helper_moved")
                .unwrap();
            assert_eq!(b["inherit"], "onlyTranslation");
            assert!(b.get("transform").is_none());
        }
        let sum_after_del = edit_bone_structure(
            json_str.clone(),
            Some(atlas_str.clone()),
            "delete".to_owned(),
            "helper_moved".to_owned(),
            None,
            0.0,
            0.0,
            0.0,
            0.0,
            &state,
        )
        .unwrap();
        assert_eq!(sum_after_del.bone_count, 26);

        // 3. Weighted mesh protection on `default/body/body` (no `"bones"` key in 4.3)
        for op_err in [
            reset_attachment_mesh(
                json_str.clone(),
                Some(atlas_str.clone()),
                "default".to_owned(),
                "body".to_owned(),
                "body".to_owned(),
                &state,
            )
            .err()
            .expect("expected reset weighted error"),
            remove_attachment_mesh(
                json_str.clone(),
                Some(atlas_str.clone()),
                "default".to_owned(),
                "body".to_owned(),
                "body".to_owned(),
                &state,
            )
            .err()
            .expect("expected remove-mesh weighted error"),
            auto_mesh_attachment(
                json_str.clone(),
                Some(atlas_str.clone()),
                "default".to_owned(),
                "body".to_owned(),
                "body".to_owned(),
                None,
                None,
                None,
                None,
                None,
                None,
                &state,
            )
            .err()
            .expect("expected auto-mesh weighted error"),
            apply_attachment_transform(
                json_str.clone(),
                Some(atlas_str.clone()),
                "default".to_owned(),
                "body".to_owned(),
                "body".to_owned(),
                5.0,
                5.0,
                0.0,
                1.0,
                1.0,
                None,
                None,
                &state,
            )
            .err()
            .expect("expected transform weighted error"),
            apply_mesh_vertex_transform(
                json_str.clone(),
                Some(atlas_str.clone()),
                "default".to_owned(),
                "body".to_owned(),
                "body".to_owned(),
                0,
                1.0,
                1.0,
                &state,
            )
            .err()
            .expect("expected vertex transform weighted error"),
        ] {
            assert!(!op_err.is_empty());
        }

        // 4. Region Auto Mesh -> Edit Vertex -> Reset -> Remove Mesh -> Duplicate -> Path on `weapon/British Spear`
        let sum_dup = duplicate_attachment(
            json_str.clone(),
            Some(atlas_str.clone()),
            "weapon/British Spear".to_owned(),
            "weapon".to_owned(),
            "weapon".to_owned(),
            &state,
        )
        .unwrap();
        let copy_det = sum_dup
            .attachment_details
            .iter()
            .find(|a| {
                a.skin == "weapon/British Spear" && a.slot == "weapon" && a.name == "weapon_copy"
            })
            .expect("weapon_copy detail");
        assert_eq!(copy_det.path.as_deref(), Some("weapon/British Spear"));

        // Invalid atlas region path must fail cleanly; valid region path must update cleanly
        assert!(update_attachment_properties(
            json_str.clone(),
            Some(atlas_str.clone()),
            "weapon/British Spear".to_owned(),
            "weapon".to_owned(),
            "weapon".to_owned(),
            Some("weapon".to_owned()),
            Some(false),
            None,
            None,
            Some(false),
            None,
            &state,
        )
        .is_err());

        // Unit verification: explicit path equal to placeholder `"weapon"` must NOT be discarded when `name` is `"weapon/British Spear"`
        {
            let mut probe = serde_json::json!({
                "skins": [{
                    "name": "weapon/British Spear",
                    "attachments": {
                        "weapon": {
                            "weapon": { "name": "weapon/British Spear", "width": 100, "height": 50 }
                        }
                    }
                }]
            });
            crate::pipeline::set_attachment_properties_shared(
                &mut probe,
                "weapon/British Spear",
                "weapon",
                "weapon",
                Some("weapon"),
                false,
                None,
                false,
                None,
                None,
                |_, _, _, _, _| {},
            )
            .unwrap();
            assert_eq!(
                probe["skins"][0]["attachments"]["weapon"]["weapon"]["path"].as_str(),
                Some("weapon")
            );
            crate::pipeline::set_attachment_properties_shared(
                &mut probe,
                "weapon/British Spear",
                "weapon",
                "weapon",
                Some("weapon/British Spear"),
                false,
                None,
                false,
                None,
                None,
                |_, _, _, _, _| {},
            )
            .unwrap();
            assert!(probe["skins"][0]["attachments"]["weapon"]["weapon"]
                .get("path")
                .is_none());
        }

        let sum_path = update_attachment_properties(
            json_str.clone(),
            Some(atlas_str.clone()),
            "weapon/British Spear".to_owned(),
            "weapon".to_owned(),
            "weapon".to_owned(),
            Some("weapon/Normal".to_owned()),
            Some(false),
            None,
            None,
            Some(false),
            None,
            &state,
        )
        .unwrap();
        let upd_w = sum_path
            .attachment_details
            .iter()
            .find(|a| a.skin == "weapon/British Spear" && a.slot == "weapon" && a.name == "weapon")
            .unwrap();
        assert_eq!(upd_w.path.as_deref(), Some("weapon/Normal"));
        assert_eq!(upd_w.resolved_path, "weapon/Normal");
        assert!(!upd_w.export);

        // Undo setting custom path back to clean `"weapon/British Spear"` then AutoMesh -> Reset -> RemoveMesh preserving `name`
        undo_spine(json_str.clone(), Some(atlas_str.clone()), &state).unwrap();
        let sum_am = auto_mesh_attachment(
            json_str.clone(),
            Some(atlas_str.clone()),
            "weapon/British Spear".to_owned(),
            "weapon".to_owned(),
            "weapon".to_owned(),
            Some(50),
            Some(20),
            Some(20),
            Some(8),
            Some(1),
            Some(true),
            &state,
        )
        .unwrap();
        let am_det = sum_am
            .attachment_details
            .iter()
            .find(|a| a.skin == "weapon/British Spear" && a.slot == "weapon" && a.name == "weapon")
            .unwrap();
        assert_eq!(am_det.kind, "mesh");
        assert_eq!(am_det.resolved_path, "weapon/British Spear");

        reset_attachment_mesh(
            json_str.clone(),
            Some(atlas_str.clone()),
            "weapon/British Spear".to_owned(),
            "weapon".to_owned(),
            "weapon".to_owned(),
            &state,
        )
        .unwrap();
        let sum_rm = remove_attachment_mesh(
            json_str.clone(),
            Some(atlas_str.clone()),
            "weapon/British Spear".to_owned(),
            "weapon".to_owned(),
            "weapon".to_owned(),
            &state,
        )
        .unwrap();
        let rm_det = sum_rm
            .attachment_details
            .iter()
            .find(|a| a.skin == "weapon/British Spear" && a.slot == "weapon" && a.name == "weapon")
            .unwrap();
        assert_eq!(rm_det.kind, "region");
        assert_eq!(rm_det.resolved_path, "weapon/British Spear");

        // 5. Undo / Redo + Lossless 4.3 Export & Binary Reload
        let out_dir =
            std::env::temp_dir().join(format!("spearton_43_native_{}", std::process::id()));
        let _ = fs::remove_dir_all(&out_dir);
        let exp = {
            let mut sess = state.lock().unwrap();
            export_spine_with_session(
                &mut sess,
                &json_str,
                Some(&atlas_str),
                out_dir.to_string_lossy().as_ref(),
                "binary",
                true,
                None,
                Some("json"),
                Some(true),
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("4.3.26"),
            )
            .unwrap()
        };
        let sk_re = &exp.files[0];
        let at_re = exp.files.iter().find(|f| f.ends_with(".atlas")).cloned();
        let st_re = Mutex::new(GuiSession::default());
        let sum_re = inspect_spine(sk_re.clone(), at_re, &st_re).unwrap();
        assert_eq!(sum_re.spine_version, "4.3.26");
        assert_eq!(sum_re.bone_count, 26);
        let _ = fs::remove_dir_all(&out_dir);
    }

    fn ensure_session_for_test(state: &Mutex<GuiSession>, input: &str, atlas: &str) {
        let mut sess = state.lock().unwrap();
        ensure_session(&mut sess, input, Some(atlas)).unwrap();
    }

    #[test]
    fn spearton_38_pipeline_and_cross_export_parity() {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("3.8.75 export data test");
        if !dir.is_dir() {
            return;
        }
        let skel_p = dir.join("spearton.skel");
        let atlas_p = dir.join("spearton.atlas");
        let skel_str = skel_p.to_string_lossy().into_owned();
        let atlas_str = atlas_p.to_string_lossy().into_owned();

        let state = Mutex::new(GuiSession::default());
        let sum = inspect_spine(skel_str.clone(), Some(atlas_str.clone()), &state).unwrap();
        assert!(sum.spine_version.starts_with("3.8"));
        {
            let sess = state.lock().unwrap();
            assert_eq!(sess.source_version, SpineVersion::V38);
            assert!(
                sess.source_v43_json.is_none(),
                "V38 pipeline must not allocate V43 doc"
            );
        }

        // Cross-export V38 -> V43.26 & native V38 -> V38.75
        let out_dir = std::env::temp_dir().join(format!("spearton_38_pipe_{}", std::process::id()));
        let _ = fs::remove_dir_all(&out_dir);
        for (sub, ver, fmt) in [
            ("v38_json", "3.8.75", "json"),
            ("v43_bin", "4.3.26", "binary"),
        ] {
            let od = out_dir.join(sub);
            let res = {
                let mut sess = state.lock().unwrap();
                export_spine_with_session(
                    &mut sess,
                    &skel_str,
                    Some(&atlas_str),
                    od.to_string_lossy().as_ref(),
                    fmt,
                    true,
                    None,
                    Some("json"),
                    Some(true),
                    Some(true),
                    Some(false),
                    Some(true),
                    Some(false),
                    Some(ver),
                )
                .unwrap()
            };
            let st_re = Mutex::new(GuiSession::default());
            let rsum = inspect_spine(
                res.files[0].clone(),
                res.files.iter().find(|f| f.ends_with(".atlas")).cloned(),
                &st_re,
            )
            .unwrap();
            assert_eq!(rsum.bone_count, sum.bone_count);
        }
        let _ = fs::remove_dir_all(&out_dir);
    }

    #[test]
    fn linkedmesh_and_reparent_remap_in_38_and_43() {
        let mut doc43 = json!({
            "skeleton": { "spine": "4.3.26" },
            "bones": [
                { "name": "root" },
                { "name": "hips", "parent": "root" },
                { "name": "unused", "parent": "root" },
                { "name": "upper", "parent": "hips" },
                { "name": "target_bone", "parent": "root" }
            ],
            "slots": [
                { "name": "body", "bone": "upper", "attachment": "armor" }
            ],
            "constraints": [
                { "type": "ik", "name": "c1", "bones": ["upper"], "target": "target_bone" }
            ],
            "skins": [
                {
                    "name": "default",
                    "attachments": {
                        "body": {
                            "armor": {
                                "type": "mesh",
                                "uvs": [0.0, 0.0, 1.0, 0.0, 1.0, 1.0],
                                "triangles": [0, 1, 2],
                                "vertices": [1, 3, 1.0, 2.0, 1.0, 1, 3, 3.0, 4.0, 1.0, 1, 3, 5.0, 6.0, 1.0]
                            }
                        }
                    }
                },
                {
                    "name": "alt",
                    "attachments": {
                        "body": {
                            "armor_link": {
                                "type": "linkedmesh",
                                "skin": "default",
                                "source": "armor",
                                "name": "alt/armor"
                            }
                        }
                    }
                }
            ]
        });

        // 1. Delete `unused` at index 2 -> bone index 3 (`upper`) in weighted mesh MUST remap to 2
        crate::pipeline::v43::delete_bone(&mut doc43, "unused").unwrap();
        let upper_idx_after_del = doc43["bones"]
            .as_array()
            .unwrap()
            .iter()
            .position(|b| b["name"] == "upper")
            .unwrap();
        assert_eq!(upper_idx_after_del, 2);
        assert_eq!(
            doc43["skins"][0]["attachments"]["body"]["armor"]["vertices"][1].as_u64(),
            Some(2)
        );

        // 2. Reparent `hips` (idx 1) under `target_bone` (currently at idx 3!) -> bones MUST be sorted parent-before-child
        //    AND weighted vertex bone index for `upper` MUST be remapped to match new `upper` index!
        crate::pipeline::v43::set_bone_properties(
            &mut doc43,
            "hips",
            Some("noScale"),
            None,
            false,
            Some("target_bone"),
            false,
            None,
        )
        .unwrap();
        let bones = doc43["bones"].as_array().unwrap();
        let pos = |name: &str| bones.iter().position(|b| b["name"] == name).unwrap();
        assert!(
            pos("target_bone") < pos("hips"),
            "Parent must precede child"
        );
        assert!(pos("hips") < pos("upper"), "Parent must precede child");
        assert_eq!(
            doc43["skins"][0]["attachments"]["body"]["armor"]["vertices"][1].as_u64(),
            Some(pos("upper") as u64)
        );

        // 3. `linkedmesh` guards on delete/remove-mesh + rename propagation on `source`
        let del_parent_err = crate::pipeline::delete_attachment_shared(
            &mut doc43,
            "default",
            "body",
            "armor",
            crate::pipeline::v43::prune_deform_timelines_for_attachment,
        )
        .unwrap_err();
        assert!(del_parent_err.contains("linkedmesh"));

        crate::pipeline::rename_attachment_shared(
            &mut doc43,
            "default",
            "body",
            "armor",
            "armor_v2",
            crate::pipeline::v43::rename_deform_timelines,
        )
        .unwrap();
        assert_eq!(
            doc43["skins"][1]["attachments"]["body"]["armor_link"]["source"].as_str(),
            Some("armor_v2")
        );
    }

    #[test]
    fn v43_ik_solving_native_split_timelines_and_constraint_bones() {
        // 1. Live Spearton 4.3.26 fixture check (if present in workspace test dir)
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("4.3.26 export data test");
        let atlas_p = dir.join("spearton.atlas");
        for file in ["spearton.json", "spearton.skel"] {
            let skel_p = dir.join(file);
            if !skel_p.exists() || !atlas_p.exists() {
                continue;
            }
            let st = Mutex::new(GuiSession::default());
            let sum = inspect_spine(
                skel_p.to_string_lossy().into_owned(),
                Some(atlas_p.to_string_lossy().into_owned()),
                &st,
            )
            .unwrap();
            let weapon_con = sum.constraints.iter().find(|c| c.name == "weapon").unwrap();
            assert_eq!(weapon_con.kind, "ik");
            assert_eq!(weapon_con.target.as_deref(), Some("weapon"));
            assert_eq!(weapon_con.bones, vec!["arm-right", "hand-right"]);
            assert!(sum
                .timelines
                .iter()
                .any(|t| t.animation == "death" && t.path == vec!["ik", "weapon"]));

            let pose = seek_animation("attack_1".to_owned(), 0.4333, &st).unwrap();
            let find_bone = |n: &str| pose.bones.iter().find(|b| b.name == n).unwrap();
            let hr = find_bone("hand-right");
            let wp = find_bone("weapon");
            let hr_tip_x = hr.world_x + hr.a * hr.length;
            let hr_tip_y = hr.world_y + hr.c * hr.length;
            let dist_r = ((hr_tip_x - wp.world_x).powi(2) + (hr_tip_y - wp.world_y).powi(2)).sqrt();
            assert!(
                dist_r < 2.5,
                "{file}: expected hand-right tip to reach weapon target, dist={dist_r}"
            );
            let hl = find_bone("hand-left");
            let ms = find_bone("misc");
            let hl_tip_x = hl.world_x + hl.a * hl.length;
            let hl_tip_y = hl.world_y + hl.c * hl.length;
            let dist_l = ((hl_tip_x - ms.world_x).powi(2) + (hl_tip_y - ms.world_y).powi(2)).sqrt();
            assert!(
                dist_l < 2.5,
                "{file}: expected hand-left tip to reach misc target, dist={dist_l}"
            );
            // Compare IK bones directly with 3.8.75 reference export when present
            let dir38 = Path::new(env!("CARGO_MANIFEST_DIR")).join("3.8.75 export data test");
            let skel38 = dir38.join("spearton.skel");
            let atlas38 = dir38.join("spearton.atlas");
            if skel38.exists() && atlas38.exists() {
                let st38 = Mutex::new(GuiSession::default());
                inspect_spine(
                    skel38.to_string_lossy().into_owned(),
                    Some(atlas38.to_string_lossy().into_owned()),
                    &st38,
                )
                .unwrap();
                let pose38 = seek_animation("attack_1".to_owned(), 0.4333, &st38).unwrap();
                for bname in ["hand-right", "hand-left", "leg-left", "leg-right"] {
                    let b43 = find_bone(bname);
                    let b38 = pose38.bones.iter().find(|b| b.name == bname).unwrap();
                    let err = ((b43.world_x - b38.world_x).powi(2)
                        + (b43.world_y - b38.world_y).powi(2))
                    .sqrt();
                    assert!(
                        err < 1.5,
                        "{file}: {bname} 4.3 vs 3.8 IK parity drift={err}"
                    );
                }
            }
        }

        // 2. Native separated-axis timelines + editing + physics constraint bones in 4.3 summary
        let mut doc43 = json!({
            "skeleton": { "spine": "4.3.26" },
            "bones": [
                { "name": "root" },
                { "name": "arm", "parent": "root", "length": 12.0 }
            ],
            "slots": [
                { "name": "s", "bone": "arm", "attachment": "p" }
            ],
            "constraints": [
                { "type": "physics", "name": "phys_arm", "bone": "arm" }
            ],
            "skins": [
                { "name": "default", "attachments": { "s": { "p": { "width": 8, "height": 8 } } } }
            ],
            "animations": {
                "idle": {
                    "bones": {
                        "arm": {
                            "translatex": [
                                { "time": 0.0, "value": 0.0, "curve": [0.1, 2.0, 0.2, 8.0] },
                                { "time": 0.5, "value": 10.0 }
                            ],
                            "scaley": [
                                { "time": 0.0, "value": 1.25 }
                            ]
                        }
                    }
                }
            }
        });
        let cons = read_constraints(&doc43);
        assert_eq!(cons.len(), 1);
        assert_eq!(cons[0].bones, vec!["arm"]);
        let tls = read_timelines(&doc43);
        assert!(tls
            .iter()
            .any(|t| t.path == vec!["bones", "arm", "translatex"]));
        assert!(tls.iter().any(|t| t.path == vec!["bones", "arm", "scaley"]));

        crate::pipeline::v43::upsert_bone_keyframe_with_curve(
            &mut doc43,
            "idle",
            "arm",
            "translatex",
            0.25,
            None,
            Some(6.5),
            None,
            None,
        )
        .unwrap();
        let tx = doc43["animations"]["idle"]["bones"]["arm"]["translatex"]
            .as_array()
            .unwrap();
        assert_eq!(tx.len(), 3);
        assert!((tx[1]["value"].as_f64().unwrap() - 6.5).abs() < 1e-4);
    }

    #[test]
    fn spine41_import_recover_render_edit_and_export_binary_while_rejecting_json() {
        let fixture_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("4.1.x export data test")
            .join("Hell_Fist");
        let input = fixture_dir.join("hell-fist.skel");
        let atlas = fixture_dir.join("hell-fist.atlas");
        let input_str = input.to_string_lossy().into_owned();
        let atlas_str = atlas.to_string_lossy().into_owned();
        let state = Mutex::new(GuiSession::default());

        let summary = inspect_spine(input_str.clone(), Some(atlas_str.clone()), &state).unwrap();
        assert_eq!(summary.spine_version, "4.1.19");
        assert_eq!(summary.export_version, "4.1.24");
        assert!(summary.bone_count > 0);
        assert!(summary.editable);
        assert!(!summary.timelines.is_empty());

        let frame = workspace_frame(input_str.clone(), Some(atlas_str.clone()), &state).unwrap();
        assert!(!frame.batches.is_empty());
        assert!(!frame.textures.is_empty());

        let folder = inspect_import_folder(fixture_dir.to_string_lossy().into_owned());
        assert!(folder.can_import, "{:?}", folder.error);
        assert_eq!(
            folder
                .selected_skeleton
                .as_ref()
                .map(|item| item.version.as_str()),
            Some("4.1.19")
        );
        assert_eq!(
            folder
                .selected_atlas
                .as_ref()
                .map(|item| item.version_family.as_str()),
            Some("4.x")
        );

        let output_dir =
            std::env::temp_dir().join(format!("spine41_lossless_export_{}", std::process::id()));
        let _ = fs::remove_dir_all(&output_dir);
        fs::create_dir_all(&output_dir).unwrap();
        let exported = export_spine(
            input_str.clone(),
            Some(atlas_str.clone()),
            output_dir.to_string_lossy().into_owned(),
            "binary".to_owned(),
            true,
            None,
            Some("json".to_owned()),
            Some(true),
            Some(false),
            Some(false),
            Some(true),
            Some(false),
            None,
            &state,
        )
        .unwrap();
        let orig_hdr = crate::codec_v41::parse_skel_41_header(&fs::read(&input).unwrap()).unwrap();
        let exp_hdr =
            crate::codec_v41::parse_skel_41_header(&fs::read(&exported.files[0]).unwrap()).unwrap();
        assert_eq!(exp_hdr.version, "4.1.24");
        assert_eq!(exp_hdr.hash, orig_hdr.hash);
        assert!(!exp_hdr.nonessential);

        let atlas_export = exported
            .files
            .iter()
            .find(|path| path.ends_with(".atlas"))
            .unwrap();
        assert_eq!(fs::read(atlas_export).unwrap(), fs::read(&atlas).unwrap());

        let reload_state = Mutex::new(GuiSession::default());
        let reloaded = inspect_spine(
            exported.files[0].clone(),
            Some(atlas_export.clone()),
            &reload_state,
        )
        .unwrap();
        assert_eq!(reloaded.spine_version, "4.1.24");
        assert_eq!(reloaded.bone_count, summary.bone_count);
        assert_eq!(reloaded.slot_count, summary.slot_count);
        assert_eq!(reloaded.skin_count, summary.skin_count);
        assert_eq!(reloaded.animation_count, summary.animation_count);

        let reloaded_frame =
            workspace_frame(exported.files[0].clone(), Some(atlas_export.clone()), &reload_state)
                .unwrap();
        assert_eq!(reloaded_frame.batches.len(), frame.batches.len());

        let json_error = export_spine(
            input_str,
            Some(atlas_str),
            output_dir.to_string_lossy().into_owned(),
            "json".to_owned(),
            false,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            None,
            &state,
        )
        .err()
        .expect("Spine 4.1 JSON export should be rejected");
        assert!(json_error.contains("JSON export is not supported"));
        let _ = fs::remove_dir_all(output_dir);
    }

    #[test]
    fn spine41_full_edit_undo_redo_skins_constraints_curves_export_and_mismatch() {
        let fixture_root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("4.1.x export data test");
        let hf_dir = fixture_root.join("Hell_Fist");
        let input = hf_dir.join("hell-fist.skel");
        let atlas = hf_dir.join("hell-fist.atlas");
        let input_str = input.to_string_lossy().into_owned();
        let atlas_str = atlas.to_string_lossy().into_owned();
        let state = Mutex::new(GuiSession::default());

        let summary0 = inspect_spine(input_str.clone(), Some(atlas_str.clone()), &state).unwrap();
        let bone_name = summary0.bones[0].name.clone();
        let child_bone = summary0
            .bones
            .iter()
            .find(|b| b.parent_index.is_some())
            .expect("fixture should have child bone")
            .name
            .clone();
        let anim_name = summary0.animations[0].name.clone();

        // 1. Bone edit + bone properties (color + transform mode) + undo/redo
        let s1 = apply_bone_edit(
            input_str.clone(),
            Some(atlas_str.clone()),
            child_bone.clone(),
            "rotation".to_owned(),
            23.5,
            &state,
        )
        .unwrap();
        assert!(s1.can_undo);
        let edited_rot = s1
            .setup_bones
            .iter()
            .find(|b| b.name == child_bone)
            .unwrap()
            .rotation;
        assert!((edited_rot - 23.5).abs() < 1e-3);

        let s2 = apply_bone_properties(
            input_str.clone(),
            Some(atlas_str.clone()),
            child_bone.clone(),
            Some("noScale".to_owned()),
            Some("#112233ff".to_owned()),
            Some(false),
            None,
            Some(false),
            None,
            &state,
        )
        .unwrap();
        assert_eq!(
            s2.bone_transforms.get(&child_bone).map(String::as_str),
            Some("noScale")
        );

        let s_undo = undo_spine(input_str.clone(), Some(atlas_str.clone()), &state).unwrap();
        assert!(s_undo.can_redo);
        assert_ne!(
            s_undo.bone_transforms.get(&child_bone).map(String::as_str),
            Some("noScale")
        );
        let s_redo = redo_spine(input_str.clone(), Some(atlas_str.clone()), &state).unwrap();
        assert_eq!(
            s_redo.bone_transforms.get(&child_bone).map(String::as_str),
            Some("noScale")
        );

        // 2. Create & edit a Spine 4.1 transform constraint
        let s_con = edit_constraint_structure(
            input_str.clone(),
            Some(atlas_str.clone()),
            "create".to_owned(),
            "transform".to_owned(),
            "test_tf_41".to_owned(),
            child_bone.clone(),
            bone_name.clone(),
            &state,
        )
        .unwrap();
        assert!(s_con
            .constraints
            .iter()
            .any(|c| c.kind == "transform" && c.name == "test_tf_41"));
        let s_con2 = apply_constraint_edit(
            input_str.clone(),
            Some(atlas_str.clone()),
            "transform".to_owned(),
            "test_tf_41".to_owned(),
            "mixRotate".to_owned(),
            "0.4".to_owned(),
            &state,
        )
        .unwrap();
        let tf_info = s_con2
            .constraints
            .iter()
            .find(|c| c.name == "test_tf_41")
            .unwrap();
        assert!(tf_info
            .fields
            .iter()
            .any(|f| f.name == "mixRotate" && (f.value.as_f64().unwrap() - 0.4).abs() < 1e-4));

        // 3. Upsert bone keyframes + apply bezier curve + preview curve
        upsert_bone_keyframe(
            input_str.clone(),
            Some(atlas_str.clone()),
            anim_name.clone(),
            child_bone.clone(),
            "rotate".to_owned(),
            0.0,
            Some(5.0),
            None,
            None,
            &state,
        )
        .unwrap();
        upsert_bone_keyframe(
            input_str.clone(),
            Some(atlas_str.clone()),
            anim_name.clone(),
            child_bone.clone(),
            "rotate".to_owned(),
            0.5,
            Some(35.0),
            None,
            None,
            &state,
        )
        .unwrap();
        let mk_curve_spec = || {
            vec![KeyframeCurveSpec {
                path: vec!["bones".to_owned(), child_bone.clone(), "rotate".to_owned()],
                frame_index: 0,
                curve_type: "bezier".to_owned(),
                c1: Some(0.25),
                c2: Some(0.1),
                c3: Some(0.75),
                c4: Some(0.9),
            }]
        };
        let preview_sc = preview_keyframes_curve(
            input_str.clone(),
            Some(atlas_str.clone()),
            anim_name.clone(),
            0.25,
            mk_curve_spec(),
            &state,
        )
        .unwrap();
        assert!(!preview_sc.bones.is_empty());
        apply_keyframes_curve(
            input_str.clone(),
            Some(atlas_str.clone()),
            anim_name.clone(),
            mk_curve_spec(),
            &state,
        )
        .unwrap();

        // 4. Export edited 4.1 .skel (nonessential=true) and reload to verify edits persisted!
        let temp = tempfile::tempdir().unwrap();
        let out_dir = temp.path().join("edited_41_out");
        let exported = export_spine(
            input_str.clone(),
            Some(atlas_str.clone()),
            out_dir.to_string_lossy().into_owned(),
            "binary".to_owned(),
            true,
            None,
            None,
            None,
            Some(true),
            Some(false),
            Some(true),
            Some(false),
            Some("4.1.24".to_owned()),
            &state,
        )
        .unwrap();
        let exp_skel = exported
            .files
            .iter()
            .find(|p| p.ends_with(".skel"))
            .unwrap()
            .clone();
        let exp_atlas = exported
            .files
            .iter()
            .find(|p| p.ends_with(".atlas"))
            .unwrap()
            .clone();
        let reload_state = Mutex::new(GuiSession::default());
        let reloaded = inspect_spine(exp_skel.clone(), Some(exp_atlas.clone()), &reload_state)
            .unwrap();
        assert_eq!(reloaded.spine_version, "4.1.24");
        assert_eq!(
            reloaded.bone_transforms.get(&child_bone).map(String::as_str),
            Some("noScale")
        );
        let reloaded_rot = reloaded
            .setup_bones
            .iter()
            .find(|b| b.name == child_bone)
            .unwrap()
            .rotation;
        assert!((reloaded_rot - 23.5).abs() < 1e-3);
        assert!(reloaded
            .constraints
            .iter()
            .any(|c| c.kind == "transform" && c.name == "test_tf_41"));
        let scrub = seek_animation(anim_name.clone(), 0.25, &reload_state).unwrap();
        assert!(!scrub.batches.is_empty());

        // 5. Multi-skin switching on Collection (9-page 4.1.24 fixture)
        let col_dir = fixture_root.join("Collection");
        let col_skel = col_dir.join("skeleton.skel");
        let col_atlas = col_dir.join("skeleton.atlas");
        if col_skel.is_file() && col_atlas.is_file() {
            let col_state = Mutex::new(GuiSession::default());
            let col_sum = inspect_spine(
                col_skel.to_string_lossy().into_owned(),
                Some(col_atlas.to_string_lossy().into_owned()),
                &col_state,
            )
            .unwrap();
            assert_eq!(col_sum.spine_version, "4.1.24");
            if let Some(non_default_skin) = col_sum.skins.iter().find(|s| s.name != "default") {
                let skin_frame = set_active_skins(
                    col_skel.to_string_lossy().into_owned(),
                    Some(col_atlas.to_string_lossy().into_owned()),
                    vec![non_default_skin.name.clone()],
                    Some(false),
                    &col_state,
                )
                .unwrap();
                assert!(!skin_frame.bones.is_empty());
            }
        }

        // 6. Atlas mismatch detection: 4.1 .skel + 3.8 .atlas MUST fail and report atlas as "3.8" (not "4.x")!
        let mismatch_dir = temp.path().join("mismatch_41_38");
        fs::create_dir_all(&mismatch_dir).unwrap();
        fs::copy(&input, mismatch_dir.join("hell-fist.skel")).unwrap();
        let v4_atlas_doc = crate::atlas_io::AtlasDoc::parse(&fs::read_to_string(&atlas).unwrap()).unwrap();
        fs::write(
            mismatch_dir.join("hell-fist.atlas"),
            v4_atlas_doc.render(AtlasVersion::V38),
        )
        .unwrap();
        for page in &v4_atlas_doc.pages {
            let src_png = hf_dir.join(&page.image);
            if src_png.is_file() {
                fs::copy(&src_png, mismatch_dir.join(&page.image)).unwrap();
            }
        }
        let mm_inspect = inspect_import_folder(mismatch_dir.to_string_lossy().into_owned());
        assert!(!mm_inspect.can_import);
        assert!(!mm_inspect.version_match);
        assert_eq!(
            mm_inspect
                .selected_atlas
                .as_ref()
                .map(|a| a.version.as_str()),
            Some("3.8")
        );
        let mm_state = Mutex::new(GuiSession::default());
        assert!(inspect_spine(
            mismatch_dir.join("hell-fist.skel").to_string_lossy().into_owned(),
            Some(mismatch_dir.join("hell-fist.atlas").to_string_lossy().into_owned()),
            &mm_state
        )
        .is_err());

        // 7. Folder with 4.1 .json & .atlas (Crawler 4.1.17): detects exact tag & imports cleanly!
        let crawler_dir = fixture_root.join("Crawler");
        if crawler_dir.is_dir() {
            let cr = inspect_import_folder(crawler_dir.to_string_lossy().into_owned());
            assert!(cr.can_import, "Crawler 4.1.17 JSON+Atlas must be importable: {:?}", cr.error);
            assert!(cr.version_match);
            assert_eq!(
                cr.selected_skeleton.as_ref().map(|s| s.version.as_str()),
                Some("4.1.17")
            );
            assert_eq!(
                cr.selected_atlas.as_ref().map(|a| a.version.as_str()),
                Some("4.x")
            );
            let cr_state = Mutex::new(GuiSession::default());
            let imp = import_folder_assets(crawler_dir.to_string_lossy().into_owned(), &cr_state)
                .expect("import Crawler 4.1.17 folder");
            assert_eq!(imp.summary.spine_version, "4.1.17");
            assert!(imp.summary.bone_count >= 30);
            assert!(!imp.summary.animations.is_empty());
            let wf = workspace_frame(
                imp.input.clone(),
                Some(imp.atlas.clone()),
                &cr_state,
            )
            .expect("sample Crawler frame");
            assert!(!wf.batches.is_empty(), "Crawler should render visible meshes/regions");
        }
    }

    #[test]
    fn preview_texture_cache_skip_flag_and_dispatch_export_gif_work() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let folder = [
            "4.3.26 export data test",
            "3.8.75 export data test",
            "test-things",
        ]
        .into_iter()
        .map(|name| root.join(name))
        .find(|p| p.is_dir())
        .expect("fixture folder");

        let state = Mutex::new(GuiSession::default());
        let imp = import_folder_assets(folder.to_string_lossy().into_owned(), &state)
            .expect("import fixture");

        // 1. First workspace_frame loads raw PNG passthrough and caches inside GuiSession.
        let wf1 = workspace_frame_opts(imp.input.clone(), Some(imp.atlas.clone()), true, &state)
            .expect("workspace_frame with textures");
        assert!(!wf1.textures.is_empty());
        assert!(wf1.textures[0]
            .data_url
            .starts_with("data:image/png;base64,"));

        // 2. Second workspace_frame with include_textures = false skips payload cleanly.
        let wf2 = workspace_frame_opts(imp.input.clone(), Some(imp.atlas.clone()), false, &state)
            .expect("workspace_frame without textures");
        assert!(wf2.textures.is_empty());
        assert_eq!(wf2.batches.len(), wf1.batches.len());

        // 3. dispatch_command("export_gif") with wrapped { options: ... } produces valid GIF89a.
        let temp = tempfile::tempdir().unwrap();
        let gif_path = temp.path().join("dispatch_test.gif");
        let resp = dispatch_command(
            &state,
            "export_gif",
            json!({
                "options": {
                    "input": imp.input,
                    "atlas": imp.atlas,
                    "animationsMode": "current",
                    "currentAnimation": imp.summary.animations.first().map(|a| a.name.clone()),
                    "skinsMode": "current",
                    "outputType": "single_file",
                    "outputPath": gif_path.to_string_lossy(),
                    "renderImages": true,
                    "renderBones": false,
                    "renderOthers": false,
                    "linearFiltering": true,
                    "multisampleAa": 1,
                    "cropEnabled": false,
                    "sizeMode": "fit",
                    "sizeValue": 96,
                    "rangeEnabled": true,
                    "rangeStart": 0,
                    "rangeEnd": 2,
                    "colors": 128,
                    "colorDither": 50,
                    "alphaThreshold": 8,
                    "alphaDither": 40,
                    "transparentBg": false,
                    "backgroundColor": "#19e09b",
                    "quality": 7,
                    "fps": 50,
                    "forever": true,
                    "includeLastFrame": false,
                    "openAfterExport": false
                }
            }),
        )
        .expect("dispatch export_gif");
        assert_eq!(resp["files"].as_array().map(|a| a.len()), Some(1));
        let bytes = fs::read(&gif_path).expect("read exported gif");
        assert_eq!(&bytes[0..6], b"GIF89a");
        assert_eq!(*bytes.last().unwrap(), 0x3B);
    }

    #[test]
    fn cross_version_export_between_38_41_and_43_works_and_reloads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let temp = tempfile::tempdir().unwrap();

        // 1. Spine 4.1.x -> Export 3.8.75 (JSON + Binary) & Export 4.3.26 (JSON + Binary)
        let dir41 = root.join("4.1.x export data test").join("Hell_Fist");
        let skel41 = dir41.join("hell-fist.skel");
        let atlas41 = dir41.join("hell-fist.atlas");
        if skel41.is_file() && atlas41.is_file() {
            let st41 = Mutex::new(GuiSession::default());
            let sum41 = inspect_spine(
                skel41.to_string_lossy().into_owned(),
                Some(atlas41.to_string_lossy().into_owned()),
                &st41,
            )
            .expect("inspect 4.1");

            // 4.1 -> 3.8.75 Binary + 3.8 atlas
            let out_41_to_38 = temp.path().join("41_to_38");
            let exp38 = export_spine(
                skel41.to_string_lossy().into_owned(),
                Some(atlas41.to_string_lossy().into_owned()),
                out_41_to_38.to_string_lossy().into_owned(),
                "binary".to_owned(),
                true,
                None,
                None,
                None,
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("3.8.75".to_owned()),
                &st41,
            )
            .expect("export 4.1 -> 3.8.75 binary");
            let skel_38 = exp38.files.iter().find(|f| f.ends_with(".skel")).unwrap().clone();
            let atlas_38 = exp38.files.iter().find(|f| f.ends_with(".atlas")).unwrap().clone();
            let rel38_state = Mutex::new(GuiSession::default());
            let rel38 = inspect_spine(skel_38, Some(atlas_38), &rel38_state)
                .expect("reload 4.1->3.8.75");
            assert!(rel38.spine_version.starts_with("3.8"));
            assert_eq!(rel38.bone_count, sum41.bone_count);

            // 4.1 -> 4.3.26 Binary + JSON + 4.3 atlas
            let out_41_to_43 = temp.path().join("41_to_43");
            let exp43 = export_spine(
                skel41.to_string_lossy().into_owned(),
                Some(atlas41.to_string_lossy().into_owned()),
                out_41_to_43.to_string_lossy().into_owned(),
                "binary".to_owned(),
                true,
                None,
                None,
                None,
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("4.3.26".to_owned()),
                &st41,
            )
            .expect("export 4.1 -> 4.3.26 binary");
            let skel_43 = exp43.files.iter().find(|f| f.ends_with(".skel")).unwrap().clone();
            let atlas_43 = exp43.files.iter().find(|f| f.ends_with(".atlas")).unwrap().clone();
            let rel43_state = Mutex::new(GuiSession::default());
            let rel43 = inspect_spine(skel_43, Some(atlas_43), &rel43_state)
                .expect("reload 4.1->4.3.26");
            assert_eq!(rel43.spine_version, "4.3.26");
            assert_eq!(rel43.bone_count, sum41.bone_count);

            // 4.1 -> 4.3.26 JSON also succeeds (no longer locked!)
            let exp43_json = export_spine(
                skel41.to_string_lossy().into_owned(),
                Some(atlas41.to_string_lossy().into_owned()),
                out_41_to_43.to_string_lossy().into_owned(),
                "json".to_owned(),
                false,
                None,
                Some("json".to_owned()),
                Some(true),
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("4.3.26".to_owned()),
                &st41,
            )
            .expect("export 4.1 -> 4.3.26 json");
            assert!(exp43_json.files.iter().any(|f| f.ends_with(".json")));
        }

        // 2. Spine 3.8.75 -> Export 4.1.24 Binary + 4.x atlas (and reload via spine-4.1-godot!)
        let dir38 = root.join("3.8.75 export data test");
        if dir38.is_dir() {
            let st38 = Mutex::new(GuiSession::default());
            let imp38 = import_folder_assets(dir38.to_string_lossy().into_owned(), &st38)
                .expect("import 3.8 fixture");
            let out_38_to_41 = temp.path().join("38_to_41");
            let exp41 = export_spine(
                imp38.input.clone(),
                Some(imp38.atlas.clone()),
                out_38_to_41.to_string_lossy().into_owned(),
                "binary".to_owned(),
                true,
                None,
                None,
                None,
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("4.1.24".to_owned()),
                &st38,
            )
            .expect("export 3.8 -> 4.1.24 binary");
            let skel_41 = exp41.files.iter().find(|f| f.ends_with(".skel")).unwrap().clone();
            let atlas_41 = exp41.files.iter().find(|f| f.ends_with(".atlas")).unwrap().clone();
            let rel41_state = Mutex::new(GuiSession::default());
            let rel41 = inspect_spine(skel_41, Some(atlas_41), &rel41_state)
                .expect("reload 3.8->4.1.24");
            assert_eq!(rel41.spine_version, "4.1.24");
            assert_eq!(rel41.bone_count, imp38.summary.bone_count);
        }

        // 3. Spine 4.3.26 -> Export 4.1.24 Binary + 4.x atlas (and reload via spine-4.1-godot!)
        let dir43 = root.join("4.3.26 export data test");
        if dir43.is_dir() {
            let st43 = Mutex::new(GuiSession::default());
            let imp43 = import_folder_assets(dir43.to_string_lossy().into_owned(), &st43)
                .expect("import 4.3 fixture");
            let out_43_to_41 = temp.path().join("43_to_41");
            let exp41 = export_spine(
                imp43.input.clone(),
                Some(imp43.atlas.clone()),
                out_43_to_41.to_string_lossy().into_owned(),
                "binary".to_owned(),
                true,
                None,
                None,
                None,
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("4.1.24".to_owned()),
                &st43,
            )
            .expect("export 4.3 -> 4.1.24 binary");
            let skel_41 = exp41.files.iter().find(|f| f.ends_with(".skel")).unwrap().clone();
            let atlas_41 = exp41.files.iter().find(|f| f.ends_with(".atlas")).unwrap().clone();
            let rel41_state = Mutex::new(GuiSession::default());
            let rel41 = inspect_spine(skel_41, Some(atlas_41), &rel41_state)
                .expect("reload 4.3->4.1.24");
            assert_eq!(rel41.spine_version, "4.1.24");
            assert_eq!(rel41.bone_count, imp43.summary.bone_count);
        }
    }

    #[test]
    fn settings_paths_and_hotkeys_jsonl_work() {
        let paths = get_settings_paths();
        assert!(paths.log_file.ends_with("This_is.log"));
        assert!(paths.hotkeys_file.ends_with("hotkeys.jsonl"));
        assert!(paths.backups_dir.ends_with("backups"));

        let temp = tempfile::tempdir().unwrap();
        let hk_file = temp.path().join("hotkeys.jsonl");
        ensure_hotkeys_file_at(&hk_file).expect("create default hotkeys.jsonl");
        let raw = fs::read_to_string(&hk_file).expect("read hotkeys.jsonl");
        let entries = parse_hotkeys_jsonl(&raw);
        assert!(entries
            .iter()
            .any(|e| e.action == "settings" && e.keys == "F12"));

        // Memory limit enforcement & clamping (500 MB .. 2048 MB)
        let state = Mutex::new(GuiSession::default());
        let st_low = set_memory_limit(true, 100, &state).expect("clamp low");
        assert!(st_low.enabled);
        assert_eq!(st_low.limit_mb, MIN_MEMORY_LIMIT_MB);
        assert_eq!(st_low.max_undo_entries, 10);

        let st_high = set_memory_limit(true, 9999, &state).expect("clamp high");
        assert!(st_high.enabled);
        assert_eq!(st_high.limit_mb, MAX_MEMORY_LIMIT_MB);

        let st_off = set_memory_limit(false, 500, &state).expect("disable");
        assert!(!st_off.enabled);
        assert_eq!(active_memory_limit_mb(), None);
    }

    #[test]
    fn gif_preview_does_not_freeze_active_workspace_animation() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let folder = root.join("4.1.x export data test").join("Crawler");
        if !folder.is_dir() {
            return;
        }
        let state = Mutex::new(GuiSession::default());
        let imp = import_folder_assets(folder.to_string_lossy().into_owned(), &state)
            .expect("import Crawler");
        let anim_name = imp
            .summary
            .animations
            .iter()
            .find(|a| a.duration > 0.2)
            .map(|a| a.name.clone())
            .expect("non-empty animation");

        // 1. Start playing animation in main workspace
        let f0 = start_preview_opts(
            imp.input.clone(),
            Some(imp.atlas.clone()),
            anim_name.clone(),
            true,
            Some(0.0),
            false,
            &state,
        )
        .expect("start_preview");

        // 2. Step playback slightly forward
        let f1 = next_preview_frame(0.12, &state).expect("next_preview_frame before gif preview");
        let moved_before = f0
            .bones
            .iter()
            .zip(f1.bones.iter())
            .any(|(a, b)| (a.world_x - b.world_x).abs() > 1e-3 || (a.world_y - b.world_y).abs() > 1e-3 || (a.rotation - b.rotation).abs() > 1e-3);
        assert!(moved_before, "Animation should advance before opening GIF preview");

        // 3. Open Export GIF -> Preview (samples frames + fetches preview frame) -> Cancel
        let prev = gif_preview_init(
            crate::gif_export::GifExportOptions {
                input: imp.input.clone(),
                atlas: Some(imp.atlas.clone()),
                animations_mode: "current".to_owned(),
                animation_name: None,
                current_animation: Some(anim_name.clone()),
                skins_mode: "current".to_owned(),
                skin_name: None,
                current_skins: Vec::new(),
                output_type: "single_file".to_owned(),
                output_path: String::new(),
                animation_repeat: 1,
                pause_after: 0.0,
                render_bones: false,
                render_images: true,
                render_others: false,
                linear_filtering: true,
                multisample_aa: 1,
                crop_enabled: false,
                crop_x: 0.0,
                crop_y: 0.0,
                crop_width: 0.0,
                crop_height: 0.0,
                size_mode: "scale".to_owned(),
                size_value: 100.0,
                range_enabled: false,
                range_start: 0,
                range_end: 0,
                colors: 256,
                color_dither: 50,
                alpha_threshold: 8,
                alpha_dither: 40,
                transparent_bg: false,
                background_color: "#19e09b".to_owned(),
                quality: 10,
                fps: 50,
                forever: true,
                include_last_frame: false,
                open_after_export: false,
                ..Default::default()
            },
            &state,
        )
        .expect("gif_preview_init");
        assert!(prev.total_frames > 1);
        let _ = gif_preview_frame(1).expect("gif_preview_frame");

        // 4. After closing Export GIF (Cancel), main workspace playback MUST keep advancing!
        let f2 = next_preview_frame(0.15, &state).expect("next_preview_frame after gif preview");
        let f3 = next_preview_frame(0.15, &state).expect("next_preview_frame second step after gif preview");
        let still_moving = f2
            .bones
            .iter()
            .zip(f3.bones.iter())
            .any(|(a, b)| (a.world_x - b.world_x).abs() > 1e-3 || (a.world_y - b.world_y).abs() > 1e-3 || (a.rotation - b.rotation).abs() > 1e-3);
        assert!(
            still_moving,
            "Workspace animation froze after GIF preview -> cancel!"
        );
    }

    #[test]
    fn downgrade_export_all_fixtures_never_crashes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let temp = tempfile::tempdir().unwrap();

        // 1) Test Collection (4.1.x -> 3.8.75 binary & json) + verify exported 3.8.75 reloads cleanly!
        let col_dir = root.join("4.1.x export data test").join("Collection");
        if col_dir.is_dir() {
            let st = Mutex::new(GuiSession::default());
            let imp = import_folder_assets(col_dir.to_string_lossy().into_owned(), &st)
                .expect("import Collection");
            let out_json = temp.path().join("col_38_json");
            let r_json = export_spine(
                imp.input.clone(),
                Some(imp.atlas.clone()),
                out_json.to_string_lossy().into_owned(),
                "json".to_owned(),
                true,
                None,
                Some("json".to_owned()),
                Some(true),
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("3.8.75".to_owned()),
                &st,
            )
            .expect("Collection -> 3.8.75 json");
            assert!(!r_json.files.is_empty());

            let out_bin = temp.path().join("col_38_bin");
            let r_bin = export_spine(
                imp.input.clone(),
                Some(imp.atlas.clone()),
                out_bin.to_string_lossy().into_owned(),
                "binary".to_owned(),
                true,
                None,
                None,
                Some(true),
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("3.8.75".to_owned()),
                &st,
            )
            .expect("Collection -> 3.8.75 binary");
            assert!(!r_bin.files.is_empty());
            let reload_st = Mutex::new(GuiSession::default());
            let reloaded = import_folder_assets(out_bin.to_string_lossy().into_owned(), &reload_st)
                .expect("reload downgraded Collection 3.8.75 binary");
            assert_eq!(reloaded.summary.spine_version, "3.8.75");
        }

        // 2) Test ALL 4.1.x fixtures -> 3.8.75 binary
        let dir41 = root.join("4.1.x export data test");
        fn visit(dir: &Path, out: &mut Vec<PathBuf>) {
            if let Ok(rd) = fs::read_dir(dir) {
                for ent in rd.flatten() {
                    let p = ent.path();
                    if p.is_dir() {
                        visit(&p, out);
                    } else if p.extension().is_some_and(|e| e == "skel" || e == "json") {
                        out.push(p);
                    }
                }
            }
        }
        let mut files41 = Vec::new();
        visit(&dir41, &mut files41);
        for (idx, skel) in files41.iter().enumerate() {
            let folder = skel.parent().unwrap();
            let atlas = fs::read_dir(folder).ok().and_then(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .find(|p| {
                        p.extension().is_some_and(|e| e == "atlas")
                            && !p
                                .file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n.starts_with(".spine-toolkit-tmp-"))
                    })
            });
            let Some(atlas) = atlas else { continue };
            let st = Mutex::new(GuiSession::default());
            inspect_spine(
                skel.to_string_lossy().into_owned(),
                Some(atlas.to_string_lossy().into_owned()),
                &st,
            )
            .expect("inspect 4.1");
            let out_dir = temp.path().join(format!("f41_38_{idx}"));
            export_spine(
                skel.to_string_lossy().into_owned(),
                Some(atlas.to_string_lossy().into_owned()),
                out_dir.to_string_lossy().into_owned(),
                "binary".to_owned(),
                true,
                None,
                None,
                Some(true),
                Some(true),
                Some(false),
                Some(true),
                Some(false),
                Some("3.8.75".to_owned()),
                &st,
            )
            .unwrap_or_else(|e| panic!("4.1->3.8 binary failed for {}: {e}", skel.display()));
        }

        // 3) Test 4.3.26 -> 4.1.24 binary & 3.8.75 binary + reload verification
        let dir43 = root.join("4.3.26 export data test");
        if dir43.is_dir() {
            let st = Mutex::new(GuiSession::default());
            let imp = import_folder_assets(dir43.to_string_lossy().into_owned(), &st)
                .expect("import 4.3");
            for ver in ["4.1.24", "3.8.75"] {
                let out_dir = temp.path().join(format!("f43_{ver}"));
                export_spine(
                    imp.input.clone(),
                    Some(imp.atlas.clone()),
                    out_dir.to_string_lossy().into_owned(),
                    "binary".to_owned(),
                    true,
                    None,
                    None,
                    Some(true),
                    Some(true),
                    Some(false),
                    Some(true),
                    Some(false),
                    Some(ver.to_owned()),
                    &st,
                )
                .unwrap_or_else(|e| panic!("4.3->{ver} binary failed: {e}"));
                let reload_st = Mutex::new(GuiSession::default());
                let reloaded =
                    import_folder_assets(out_dir.to_string_lossy().into_owned(), &reload_st)
                        .unwrap_or_else(|e| panic!("reload 4.3->{ver} failed: {e}"));
                assert_eq!(reloaded.summary.spine_version, ver);
            }
        }
    }

    #[test]
    fn draw_order_offsets_roundtrip_all_permutations() {
        let names: Vec<String> = ["a", "b", "c", "d", "e", "f"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let cases: &[&[usize]] = &[
            &[0, 1, 2, 3, 4, 5], // identity
            &[5, 4, 3, 2, 1, 0], // full reverse
            &[1, 2, 3, 4, 5, 0], // bottom moved to top
            &[5, 0, 1, 2, 3, 4], // top moved to bottom
            &[0, 4, 1, 5, 2, 3], // interleaved
            &[2, 0, 4, 1, 5, 3], // arbitrary permutation
        ];
        for target in cases {
            let offsets = compute_draw_order_offsets(names.len(), target);
            let named: Vec<(String, i32)> = offsets
                .iter()
                .map(|&(si, off)| (names[si].clone(), off))
                .collect();
            let rebuilt = apply_draw_order_offsets(&names, &named);
            assert_eq!(rebuilt, *target, "failed roundtrip for {target:?} via {named:?}");
        }
    }

    #[test]
    fn reorder_draw_order_updates_setup_anim_render_order_and_summary_frame_move() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir41 = root.join("4.1.x export data test").join("Crawler");
        if !dir41.is_dir() {
            return;
        }
        let state = Mutex::new(GuiSession::default());
        let imported =
            import_folder_assets(dir41.to_string_lossy().into_owned(), &state).expect("import Crawler");
        let input = imported.input.clone();
        let atlas = Some(imported.atlas.clone());
        let orig_slots: Vec<String> = imported.summary.slots.iter().map(|s| s.name.clone()).collect();
        assert!(orig_slots.len() >= 2, "Crawler should have at least 2 slots");
        assert_eq!(imported.summary.skeleton_name.to_ascii_lowercase(), "crawler");

        // 1) Setup Draw Order: move the backmost rendered slot to the frontmost position (highest index = drawn on top)
        let frame_before = workspace_frame_opts(input.clone(), atlas.clone(), false, &state).expect("frame before");
        let rendered_slots_before: Vec<String> = frame_before
            .batches
            .iter()
            .map(|b| b.slot_name.clone())
            .collect();
        assert!(rendered_slots_before.len() >= 2);
        let back_slot = rendered_slots_before.first().unwrap().clone();
        let front_slot = rendered_slots_before.last().unwrap().clone();
        assert_ne!(back_slot, front_slot);

        let mut reordered = orig_slots.clone();
        reordered.retain(|s| s != &back_slot);
        reordered.push(back_slot.clone()); // highest index in bottom-to-top -> draws ON TOP!

        let updated = reorder_draw_order(
            input.clone(),
            atlas.clone(),
            reordered.clone(),
            None,
            None,
            Some(false),
            &state,
        )
        .expect("setup reorder_draw_order");
        let updated_slots: Vec<String> = updated.slots.iter().map(|s| s.name.clone()).collect();
        assert_eq!(updated_slots, reordered);

        let frame_after = workspace_frame_opts(input.clone(), atlas.clone(), false, &state).expect("frame after");
        let pos_back_after = frame_after
            .batches
            .iter()
            .position(|b| b.slot_name == back_slot)
            .expect("back_slot rendered");
        let pos_front_after = frame_after
            .batches
            .iter()
            .position(|b| b.slot_name == front_slot)
            .expect("front_slot rendered");
        assert!(
            pos_back_after > pos_front_after,
            "higher slot in Draw Order list must draw later (on top): back_slot={pos_back_after} vs front_slot={pos_front_after}"
        );

        // Undo restores original setup slot order
        let undone = undo_spine(input.clone(), atlas.clone(), &state).expect("undo setup draw order");
        let undone_slots: Vec<String> = undone.slots.iter().map(|s| s.name.clone()).collect();
        assert_eq!(undone_slots, orig_slots);

        // 2) Animate Draw Order keyframe + multi-track frame move (simulating Animation Summary bar drag)
        let anim_name = undone.animations[0].name.clone();
        let keyed = reorder_draw_order(
            input.clone(),
            atlas.clone(),
            reordered.clone(),
            Some(anim_name.clone()),
            Some(0.2),
            Some(true),
            &state,
        )
        .expect("keyframe reorder_draw_order");
        let draw_tl = keyed
            .timelines
            .iter()
            .find(|tl| tl.animation == anim_name && tl.path == vec!["drawOrder".to_owned()])
            .expect("drawOrder timeline created");
        assert!(draw_tl
            .frames
            .iter()
            .any(|f| (f.get("time").and_then(|t| t.as_f64()).unwrap_or(-1.0) - 0.2).abs() < 0.001));

        // Seek at 0.2s -> back_slot must draw ON TOP of front_slot
        let anim_frame = seek_animation(anim_name.clone(), 0.2, &state).expect("seek 0.2s");
        let anim_pos_back = anim_frame
            .batches
            .iter()
            .position(|b| b.slot_name == back_slot)
            .expect("back_slot in anim");
        let anim_pos_front = anim_frame
            .batches
            .iter()
            .position(|b| b.slot_name == front_slot)
            .expect("front_slot in anim");
        assert!(anim_pos_back > anim_pos_front);

        // Move ALL keyframes at t ~= 0.2s (including drawOrder!) to 0.5s
        let mut moves = Vec::new();
        for tl in keyed.timelines.iter().filter(|tl| tl.animation == anim_name) {
            for (fi, fr) in tl.frames.iter().enumerate() {
                let ft = fr.get("time").and_then(|v| v.as_f64()).unwrap_or(0.0);
                if (ft - 0.2).abs() <= 0.01 {
                    moves.push(KeyframeMoveSpec {
                        path: tl.path.clone(),
                        frame_index: fi,
                        new_time: 0.5,
                    });
                }
            }
        }
        assert!(!moves.is_empty());
        let moved = move_keyframes(input.clone(), atlas.clone(), anim_name.clone(), moves, &state)
            .expect("summary move_keyframes");
        let moved_draw_tl = moved
            .summary
            .timelines
            .iter()
            .find(|tl| tl.animation == anim_name && tl.path == vec!["drawOrder".to_owned()])
            .expect("moved drawOrder timeline");
        assert!(moved_draw_tl
            .frames
            .iter()
            .any(|f| (f.get("time").and_then(|t| t.as_f64()).unwrap_or(-1.0) - 0.5).abs() < 0.001));
    }

    #[test]
    fn v43_move_keyframes_overwrites_timestamp_collision_cleanly() {
        let mut doc = serde_json::json!({
            "bones": [{ "name": "root" }],
            "slots": [],
            "animations": {
                "run": {
                    "bones": {
                        "root": {
                            "rotate": [
                                { "time": 0.0, "value": 10.0 },
                                { "time": 0.2, "value": 25.0 },
                                { "time": 0.4, "value": 40.0 }
                            ]
                        }
                    }
                }
            }
        });
        let moved = crate::pipeline::v43::move_keyframes(
            &mut doc,
            "run",
            &[KeyframeMoveSpec {
                path: vec!["bones".into(), "root".into(), "rotate".into()],
                frame_index: 1,
                new_time: 0.4,
            }],
        )
        .expect("v43 move_keyframes");
        let frames = doc["animations"]["run"]["bones"]["root"]["rotate"]
            .as_array()
            .unwrap();
        assert_eq!(frames.len(), 2, "collision at 0.4s must overwrite instead of duplicating");
        assert_eq!(frames[1]["value"].as_f64(), Some(25.0));
        assert_eq!(moved[0].frame_index, 1);
    }

    #[test]
    fn texture_packer_export_repack_and_unpack_roundtrip_on_crawler() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir41 = root.join("4.1.x export data test").join("Crawler");
        if !dir41.is_dir() {
            return;
        }
        let state = Mutex::new(GuiSession::default());
        let imported =
            import_folder_assets(dir41.to_string_lossy().into_owned(), &state).expect("import Crawler");
        let tmp_base = std::env::temp_dir().join(format!("spine_repack_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_base);
        let export_dir = tmp_base.join("export_repack");
        let unpack_dir = tmp_base.join("unpacked");
        let standalone_dir = tmp_base.join("standalone_pack");

        let mut pack_cfg = crate::texture_packer::TexturePackSettings::default();
        pack_cfg.repack = true;
        pack_cfg.pot = true;
        pack_cfg.strip_whitespace_x = true;
        pack_cfg.strip_whitespace_y = true;
        pack_cfg.rotation = true;
        pack_cfg.alias = true;
        pack_cfg.bleed = true;
        pack_cfg.padding_x = 2;
        pack_cfg.padding_y = 2;

        let resp = export_spine_with_pack(
            imported.input.clone(),
            Some(imported.atlas.clone()),
            export_dir.to_string_lossy().into_owned(),
            "binary".to_owned(),
            true,
            Some(".skel".to_owned()),
            None,
            None,
            Some(true),
            Some(false),
            Some(true),
            Some(false),
            Some("4.1.24".to_owned()),
            Some("attachments".to_owned()),
            Some(pack_cfg.clone()),
            &state,
        )
        .expect("export_spine_with_pack");

        assert!(
            resp.files.iter().any(|f| f.ends_with(".skel")),
            "expected exported .skel"
        );
        let repacked_atlas = resp
            .files
            .iter()
            .find(|f| f.ends_with(".atlas"))
            .expect("expected repacked .atlas")
            .clone();
        assert!(
            resp.files.iter().any(|f| f.ends_with(".png")),
            "expected repacked .png page"
        );

        // Reload the repacked export back into Spine runtime to guarantee full compatibility!
        let reload_state = Mutex::new(GuiSession::default());
        let reloaded =
            import_folder_assets(export_dir.to_string_lossy().into_owned(), &reload_state)
                .expect("reload repacked export");
        assert_eq!(reloaded.summary.bone_count, imported.summary.bone_count);
        assert!(reloaded.summary.slot_count == imported.summary.slot_count);

        // Unpack the repacked atlas -> individual PNGs -> pack again standalone
        let unpacked = unpack_texture_atlas(
            repacked_atlas,
            unpack_dir.to_string_lossy().into_owned(),
        )
        .expect("unpack_texture_atlas");
        assert!(!unpacked.is_empty(), "unpack should extract region PNGs");

        let report = pack_texture_atlas(
            unpack_dir.to_string_lossy().into_owned(),
            standalone_dir.to_string_lossy().into_owned(),
            "crawler_repacked".to_owned(),
            Some(pack_cfg),
            Some("4.1.24".to_owned()),
        )
        .expect("standalone pack_texture_atlas");
        assert!(report.page_count >= 1);
        assert!(report.region_count >= 1);
        assert!(report
            .files
            .iter()
            .any(|f| f.ends_with(".atlas") && Path::new(f).is_file()));

        let _ = fs::remove_dir_all(&tmp_base);
    }

    #[test]
    fn graph_edit_keyframes_time_and_value_with_undo_redo() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir41 = root.join("4.1.x export data test").join("Crawler");
        if !dir41.is_dir() {
            return;
        }
        let state = Mutex::new(GuiSession::default());
        let imported =
            import_folder_assets(dir41.to_string_lossy().into_owned(), &state).expect("import Crawler");
        let input = imported.input.clone();
        let atlas = Some(imported.atlas.clone());
        let rot_tl = imported
            .summary
            .timelines
            .iter()
            .find(|tl| tl.path.len() == 3 && tl.path[0] == "bones" && tl.path[2] == "rotate" && tl.keyframe_count >= 2)
            .expect("expected bone rotate timeline in Crawler")
            .clone();
        let orig_val = rot_tl.frames[1]
            .get("value")
            .or_else(|| rot_tl.frames[1].get("angle"))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let new_val = orig_val + 17.5;
        let orig_time = rot_tl.frames[1].get("time").and_then(|v| v.as_f64()).unwrap_or(0.1);
        let new_time = (orig_time + 0.05) as f32;

        let edited = edit_graph_keyframes(
            input.clone(),
            atlas.clone(),
            rot_tl.animation.clone(),
            vec![GraphKeyframeEditSpec {
                path: rot_tl.path.clone(),
                frame_index: 1,
                new_time: Some(new_time),
                field: Some("angle".to_owned()), // verify V41 auto-maps "angle" -> "value"
                new_value: Some(new_val),
            }],
            &state,
        )
        .expect("edit_graph_keyframes");
        assert_eq!(edited.moved.len(), 1);
        let updated_tl = edited
            .summary
            .timelines
            .iter()
            .find(|tl| tl.animation == rot_tl.animation && tl.path == rot_tl.path)
            .expect("updated rotate timeline");
        let updated_frame = &updated_tl.frames[edited.moved[0].frame_index];
        let got_val = updated_frame.get("value").and_then(|v| v.as_f64()).unwrap_or(0.0);
        assert!((got_val - new_val).abs() < 0.01, "expected value {new_val}, got {got_val}");

        // Undo restores original keyframe value & time
        let undone = undo_spine(input.clone(), atlas.clone(), &state).expect("undo graph edit");
        let undone_tl = undone
            .timelines
            .iter()
            .find(|tl| tl.animation == rot_tl.animation && tl.path == rot_tl.path)
            .expect("undone rotate timeline");
        let restored_val = undone_tl.frames[1]
            .get("value")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        assert!((restored_val - orig_val).abs() < 0.01);
    }

    #[test]
    fn mesh_topology_constrained_edges_linked_mesh_and_deform_keyframes() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir41 = root.join("4.1.x export data test").join("Crawler");
        if !dir41.is_dir() {
            return;
        }
        let state = Mutex::new(GuiSession::default());
        let imported =
            import_folder_assets(dir41.to_string_lossy().into_owned(), &state).expect("import Crawler");
        let input = imported.input.clone();
        let atlas = Some(imported.atlas.clone());

        // Pick an unweighted editable mesh (or convert a region attachment via auto_mesh_attachment)
        let target_mesh = if let Some(m) = imported.summary.meshes.iter().find(|m| m.editable) {
            (m.skin.clone(), m.slot.clone(), m.name.clone())
        } else {
            let reg = imported
                .summary
                .attachment_details
                .iter()
                .find(|a| a.kind == "region")
                .expect("expected at least one region attachment");
            let s = auto_mesh_attachment(
                input.clone(),
                atlas.clone(),
                reg.skin.clone(),
                reg.slot.clone(),
                reg.name.clone(),
                Some(80),
                Some(20),
                Some(0),
                Some(8),
                Some(1),
                Some(true),
                &state,
            )
            .expect("auto_mesh_attachment");
            assert!(s.meshes.iter().any(|m| m.name == reg.name && m.editable));
            (reg.skin.clone(), reg.slot.clone(), reg.name.clone())
        };

        // 1) Reset to clean 4-vertex quad
        let s_quad = edit_mesh_topology(
            input.clone(),
            atlas.clone(),
            target_mesh.0.clone(),
            target_mesh.1.clone(),
            target_mesh.2.clone(),
            "reset_quad".to_owned(),
            MeshTopologyParams::default(),
            &state,
        )
        .expect("reset_quad");
        let m_quad = s_quad
            .meshes
            .iter()
            .find(|m| m.skin == target_mesh.0 && m.slot == target_mesh.1 && m.name == target_mesh.2)
            .expect("quad mesh info");
        assert_eq!(m_quad.vertex_count, 4);
        assert_eq!(m_quad.hull, 4);
        assert_eq!(m_quad.uvs.len(), 4);
        assert_eq!(m_quad.triangles.len(), 6);

        // 2) Create internal vertex & manual orange edge
        let cx = (m_quad.vertices[0][0] + m_quad.vertices[2][0]) * 0.5 + 3.0;
        let cy = (m_quad.vertices[0][1] + m_quad.vertices[2][1]) * 0.5 + 2.0;
        let s_v = edit_mesh_topology(
            input.clone(),
            atlas.clone(),
            target_mesh.0.clone(),
            target_mesh.1.clone(),
            target_mesh.2.clone(),
            "create_vertex".to_owned(),
            MeshTopologyParams {
                x: Some(cx),
                y: Some(cy),
                connect_from: Some(0),
                ..Default::default()
            },
            &state,
        )
        .expect("create_vertex");
        let m_v = s_v
            .meshes
            .iter()
            .find(|m| m.skin == target_mesh.0 && m.slot == target_mesh.1 && m.name == target_mesh.2)
            .unwrap();
        assert_eq!(m_v.vertex_count, 5);
        assert_eq!(m_v.hull, 4);
        assert!(m_v.edges.contains(&[0, 4]), "expected manual orange edge [0, 4]");

        // 3) Modify vertex (deformed=false updates UV; deformed=true keeps UV fixed)
        let uv_before = m_v.uvs[4];
        let s_cut = edit_mesh_topology(
            input.clone(),
            atlas.clone(),
            target_mesh.0.clone(),
            target_mesh.1.clone(),
            target_mesh.2.clone(),
            "modify_vertices".to_owned(),
            MeshTopologyParams {
                moves: vec![MeshVertexMoveSpec {
                    index: 4,
                    x: cx + 8.0,
                    y: cy - 6.0,
                }],
                deformed: false,
                ..Default::default()
            },
            &state,
        )
        .expect("modify_vertices cutout");
        let m_cut = s_cut
            .meshes
            .iter()
            .find(|m| m.skin == target_mesh.0 && m.slot == target_mesh.1 && m.name == target_mesh.2)
            .unwrap();
        assert_ne!(m_cut.uvs[4], uv_before, "deformed=false must update UVs");

        let uv_after_cut = m_cut.uvs[4];
        let s_def = edit_mesh_topology(
            input.clone(),
            atlas.clone(),
            target_mesh.0.clone(),
            target_mesh.1.clone(),
            target_mesh.2.clone(),
            "modify_vertices".to_owned(),
            MeshTopologyParams {
                moves: vec![MeshVertexMoveSpec {
                    index: 4,
                    x: cx + 14.0,
                    y: cy - 9.0,
                }],
                deformed: true,
                ..Default::default()
            },
            &state,
        )
        .expect("modify_vertices deformed");
        let m_def = s_def
            .meshes
            .iter()
            .find(|m| m.skin == target_mesh.0 && m.slot == target_mesh.1 && m.name == target_mesh.2)
            .unwrap();
        assert_eq!(m_def.uvs[4], uv_after_cut, "deformed=true must keep UVs fixed");

        // 4) Create Linked Mesh sharing parent
        let linked_name = format!("{}_linked_test", target_mesh.2);
        let s_linked = edit_mesh_topology(
            input.clone(),
            atlas.clone(),
            target_mesh.0.clone(),
            target_mesh.1.clone(),
            target_mesh.2.clone(),
            "create_linked_mesh".to_owned(),
            MeshTopologyParams {
                target_skin: Some(target_mesh.0.clone()),
                new_name: Some(linked_name.clone()),
                inherit_deform: Some(true),
                ..Default::default()
            },
            &state,
        )
        .expect("create_linked_mesh");
        let lm = s_linked
            .meshes
            .iter()
            .find(|m| m.name == linked_name)
            .expect("linkedmesh appears in summary.meshes");
        assert!(lm.is_linked);
        assert_eq!(lm.parent_mesh.as_deref(), Some(target_mesh.2.as_str()));

        // 5) Key Animate-mode Deform keyframe on V41 skeleton
        let anim_name = s_linked.animations[0].name.clone();
        let mut deformed_verts = m_def.vertices.clone();
        deformed_verts[4][0] += 12.5;
        deformed_verts[4][1] -= 7.25;
        let s_keyed = upsert_deform_keyframe(
            input.clone(),
            atlas.clone(),
            anim_name.clone(),
            target_mesh.0.clone(),
            target_mesh.1.clone(),
            target_mesh.2.clone(),
            0.25,
            deformed_verts,
            &state,
        )
        .expect("upsert_deform_keyframe");
        let deform_tl = s_keyed
            .timelines
            .iter()
            .find(|tl| {
                tl.animation == anim_name
                    && tl.path
                        == vec![
                            "attachments".to_owned(),
                            target_mesh.0.clone(),
                            target_mesh.1.clone(),
                            target_mesh.2.clone(),
                            "deform".to_owned(),
                        ]
            })
            .expect("expected V41 deform timeline after upsert_deform_keyframe");
        assert!(!deform_tl.frames.is_empty());
        assert_eq!(deform_tl.frames[0].get("offset").and_then(|v| v.as_u64()), Some(8));
    }

    #[test]
    fn setup_mode_slot_attachment_activation_persists_in_workspace_frame_v41() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let dir41 = root.join("4.1.x export data test").join("Crawler");
        if !dir41.is_dir() {
            return;
        }
        let state = Mutex::new(GuiSession::default());
        let imported =
            import_folder_assets(dir41.to_string_lossy().into_owned(), &state).expect("import Crawler");
        let input = imported.input.clone();
        let atlas = Some(imported.atlas.clone());

        // Pick a slot that has an attachment in Setup pose (and is rendered)
        let target_slot = imported
            .summary
            .slots
            .iter()
            .find(|s| s.attachment_name.is_some())
            .expect("Crawler must have an attached slot")
            .clone();
        let att_name = target_slot.attachment_name.clone().unwrap();

        // 1) Clear attachment in Setup mode -> workspace_frame must omit it
        let sum_cleared = apply_slot_edit(
            input.clone(),
            atlas.clone(),
            target_slot.name.clone(),
            [1.0, 1.0, 1.0, 1.0],
            None,
            &state,
        )
        .expect("clear slot attachment");
        assert_eq!(
            sum_cleared
                .slots
                .iter()
                .find(|s| s.name == target_slot.name)
                .and_then(|s| s.attachment_name.as_deref()),
            None
        );
        let frame_cleared =
            workspace_frame_opts(input.clone(), atlas.clone(), false, &state).expect("workspace_frame cleared");
        assert!(
            !frame_cleared.batches.iter().any(|b| b.slot_name == target_slot.name),
            "cleared slot `{}` must not render in Setup workspace_frame",
            target_slot.name
        );

        // 2) Re-activate attachment in Setup mode -> workspace_frame AND set_active_skins must render it
        let sum_active = apply_slot_edit(
            input.clone(),
            atlas.clone(),
            target_slot.name.clone(),
            [1.0, 1.0, 1.0, 1.0],
            Some(att_name.clone()),
            &state,
        )
        .expect("activate slot attachment");
        assert_eq!(
            sum_active
                .slots
                .iter()
                .find(|s| s.name == target_slot.name)
                .and_then(|s| s.attachment_name.as_deref()),
            Some(att_name.as_str())
        );
        let frame_active =
            workspace_frame_opts(input.clone(), atlas.clone(), false, &state).expect("workspace_frame active");
        assert!(
            frame_active
                .batches
                .iter()
                .any(|b| b.slot_name == target_slot.name && b.attachment_name == att_name),
            "activated attachment `{att_name}` on slot `{}` must render in Setup workspace_frame",
            target_slot.name
        );
        let frame_skins = set_active_skins(
            input.clone(),
            atlas.clone(),
            vec!["default".to_owned()],
            Some(false),
            &state,
        )
        .expect("set_active_skins default");
        assert!(
            frame_skins
                .batches
                .iter()
                .any(|b| b.slot_name == target_slot.name && b.attachment_name == att_name),
            "activated attachment `{att_name}` on slot `{}` must stay rendered after set_active_skins",
            target_slot.name
        );
    }
}
