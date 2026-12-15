//! session backend responsibilities.
use super::*;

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
/// Cached snapshot on the undo/redo stack.
///
/// Storing the previously compiled `SpineAsset`, converted 3.8 preview JSON (for 4.3),
/// and bone color map makes Undo/Redo an O(1) swap (~0.1 ms) instead of re-converting
/// and re-parsing the entire skeleton on C++. Older entries beyond the live-asset cap
/// release `.asset` while preserving `.doc` so deep undo history remains lightweight.
pub(super) struct HistoryEntry {
    pub(super) doc: serde_json::Value,
    pub(super) preview_38: Option<serde_json::Value>,
    pub(super) bone_colors: std::collections::HashMap<String, String>,
    pub(super) asset: Option<SpineAsset>,
    pub(super) applied_skins: Option<Vec<String>>,
}

#[derive(Default)]
pub struct GuiSession {
    pub(super) input: Option<PathBuf>,
    pub(super) atlas: Option<String>,
    pub(super) asset: Option<SpineAsset>,
    pub(super) source_json: Option<serde_json::Value>,
    pub(super) source_version: SpineVersion,
    pub(super) source_version_label: Option<String>,
    pub(super) atlas_version_label: Option<String>,
    pub(super) source_v43_json: Option<serde_json::Value>,
    pub(super) source_v41_json: Option<serde_json::Value>,
    pub(super) source_v41_nonessential: bool,
    pub(super) source_edited: bool,
    pub(super) bone_colors: std::collections::HashMap<String, String>,
    pub(super) active_skins: Vec<String>,
    pub(super) applied_skins: Option<Vec<String>>,
    pub(super) undo_stack: Vec<HistoryEntry>,
    pub(super) redo_stack: Vec<HistoryEntry>,
    pub(super) last_batches: Vec<RenderBatch>,
    pub(super) cached_texture_paths: Vec<String>,
    pub(super) cached_textures: Vec<PreviewTexture>,
    pub(super) in_setup_pose: bool,
}

impl GuiSession {
    pub(super) fn active_native_doc(&self) -> Option<&serde_json::Value> {
        match self.source_version {
            SpineVersion::V43 => self.source_v43_json.as_ref().or(self.source_json.as_ref()),
            SpineVersion::V41 => self.source_v41_json.as_ref(),
            SpineVersion::V38 => self.source_json.as_ref(),
        }
    }

    /// Snapshot the active loaded asset as a version-independent `SpineDocument`.
    pub fn active_document(&self) -> Option<crate::document::SpineDocument> {
        let doc = self.active_native_doc()?.clone();
        Some(crate::document::SpineDocument::new(
            self.source_version,
            self.source_version_label.clone(),
            doc,
        ))
    }

    pub(super) fn reset_loaded_state(&mut self, clear_atlas: bool) {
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
        self.applied_skins = None;
        self.last_batches.clear();
        self.cached_texture_paths.clear();
        self.cached_textures.clear();
        self.in_setup_pose = false;
    }
}

/// Apply `session.active_skins` to `session.asset.skel` ONLY when the runtime
/// skeleton does not already have that exact skin combination applied.
/// Returns `Ok(true)` if C++ `set_skins` was invoked, `Ok(false)` when skipped.
pub(super) fn sync_asset_skins_if_needed(session: &mut GuiSession) -> Result<bool, String> {
    if session.applied_skins.as_deref() == Some(session.active_skins.as_slice()) {
        return Ok(false);
    }
    let asset = session
        .asset
        .as_ref()
        .ok_or_else(|| "No Spine data loaded.".to_owned())?;
    let skin_refs: Vec<&str> = session.active_skins.iter().map(|s| s.as_str()).collect();
    asset
        .skel
        .set_skins(&skin_refs)
        .map_err(|e| e.to_string())?;
    session.applied_skins = Some(session.active_skins.clone());
    Ok(true)
}

#[derive(Serialize, Clone)]
pub struct PreviewTexture {
    pub(super) data_url: String,
}

#[derive(Serialize)]
pub struct PreviewFrame {
    pub(super) batches: Vec<RenderBatch>,
    pub(super) textures: Vec<PreviewTexture>,
    pub(super) bones: Vec<BoneInfo>,
}
