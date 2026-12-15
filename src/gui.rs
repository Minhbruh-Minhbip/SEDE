//! Desktop GUI application (`spine_toolkit_gui`) backed by `app_backend`.
//! Also supports `--web` to start the browser Web UI directly.

use spine_toolkit::app_backend::{
    self, BoneKeyframeUpsertSpec, BonePoseTransformSpec, ExportResponse, FolderImportResult,
    FolderInspectResult, GraphKeyframeEditSpec, GuiSession, KeyframeCurveSpec, KeyframeDeleteSpec,
    KeyframeMoveSpec, MeshTopologyParams, MoveKeyframeResponse, MoveKeyframesResponse,
    PreviewFrame, ScrubFrame, SpineSummary,
};
use spine_toolkit::desktop_renderer::{DesktopRendererInfo, DesktopRendererState};
use spine_toolkit::model::RenderBatch;
use std::sync::Mutex;
use tauri::State;

#[tauri::command]
fn default_export_dir() -> String {
    app_backend::default_export_dir()
}

#[tauri::command]
fn inspect_import_folder(folder: String) -> FolderInspectResult {
    app_backend::inspect_import_folder(folder)
}

#[tauri::command]
fn init_desktop_renderer(
    mode: Option<String>,
    renderer_state: State<'_, Mutex<DesktopRendererState>>,
) -> Result<DesktopRendererInfo, String> {
    let pref = mode.as_deref().unwrap_or("auto");
    let mut renderer = renderer_state
        .lock()
        .map_err(|_| "Desktop GPU renderer is locked.".to_owned())?;
    let res = renderer.init(pref);
    match &res {
        Ok(info) => app_backend::append_app_log(
            "INFO",
            &format!(
                "Desktop renderer initialized (mode={pref}, active={}, adapter={})",
                info.active_backend, info.adapter_name
            ),
        ),
        Err(err) => app_backend::append_app_log(
            "ERROR",
            &format!("Desktop renderer init failed (mode={pref}): {err}"),
        ),
    }
    res
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn render_desktop_frame(
    width: u32,
    height: u32,
    center_x: f32,
    center_y: f32,
    scale: f32,
    show_images: bool,
    show_axes: bool,
    batches: Option<Vec<RenderBatch>>,
    overlay_batches: Option<Vec<RenderBatch>>,
    session_state: State<'_, Mutex<GuiSession>>,
    renderer_state: State<'_, Mutex<DesktopRendererState>>,
) -> Result<tauri::ipc::Response, String> {
    let (page_paths, resolved_batches) =
        app_backend::session_render_inputs(session_state.inner(), batches)?;
    let overlays = overlay_batches.unwrap_or_default();
    let mut renderer = renderer_state
        .lock()
        .map_err(|_| "Desktop GPU renderer is locked.".to_owned())?;
    let bytes = renderer.render_frame_with_overlay(
        &page_paths,
        width,
        height,
        center_x,
        center_y,
        scale,
        show_images,
        show_axes,
        &resolved_batches,
        &overlays,
    )?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn import_folder_assets(
    folder: String,
    input: Option<String>,
    atlas: Option<String>,
    png_count: Option<usize>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<FolderImportResult, String> {
    let res = app_backend::import_folder_assets_with_hint(
        folder.clone(),
        input,
        atlas,
        png_count,
        state.inner(),
    );
    match &res {
        Ok(_) => app_backend::append_app_log("INFO", &format!("Imported Spine folder: {folder}")),
        Err(err) => {
            app_backend::append_app_log("ERROR", &format!("Import failed ({folder}): {err}"))
        }
    }
    res
}

#[tauri::command]
fn inspect_spine(
    input: String,
    atlas: Option<String>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::inspect_spine(input, atlas, state.inner())
}

#[tauri::command]
fn reload_spine(
    input: String,
    atlas: Option<String>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::reload_spine(input, atlas, state.inner())
}

#[tauri::command]
fn create_animation(
    input: String,
    atlas: Option<String>,
    name: String,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::create_animation(input, atlas, name, state.inner())
}

#[tauri::command]
fn save_export_preset(path: String, content: String) -> Result<(), String> {
    app_backend::save_export_preset(path, content)
}

#[tauri::command]
fn load_export_preset(path: String) -> Result<String, String> {
    app_backend::load_export_preset(path)
}

#[tauri::command]
fn export_gif(
    options: spine_toolkit::gif_export::GifExportOptions,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<ExportResponse, String> {
    let fmt = spine_toolkit::gif_export::MediaExportFormat::from_str_lossy(&options.export_format)
        .display_name();
    let dest = options.output_path.clone();
    let res = app_backend::export_gif(options, state.inner());
    match &res {
        Ok(_) => app_backend::append_app_log("INFO", &format!("Exported {fmt} -> {dest}")),
        Err(err) => app_backend::append_app_log("ERROR", &format!("Export {fmt} failed: {err}")),
    }
    res
}

#[tauri::command]
fn gif_preview_init(
    options: spine_toolkit::gif_export::GifExportOptions,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<spine_toolkit::gif_export::GifPreviewInit, String> {
    app_backend::gif_preview_init(options, state.inner())
}

#[tauri::command]
fn gif_preview_frame(
    frame_index: u32,
) -> Result<spine_toolkit::gif_export::GifPreviewFrame, String> {
    app_backend::gif_preview_frame(frame_index)
}

#[tauri::command]
fn start_gif_export(
    options: spine_toolkit::gif_export::GifExportOptions,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<spine_toolkit::gif_export::GifExportProgress, String> {
    app_backend::start_gif_export(options, state.inner())
}

#[tauri::command]
fn get_gif_export_progress(
    job_id: u64,
) -> Result<spine_toolkit::gif_export::GifExportProgress, String> {
    app_backend::get_gif_export_progress(job_id)
}

#[tauri::command]
fn cancel_gif_export(job_id: u64) -> Result<spine_toolkit::gif_export::GifExportProgress, String> {
    app_backend::cancel_gif_export(job_id)
}

#[tauri::command]
fn export_html(
    options: spine_toolkit::html_export::HtmlExportOptions,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<ExportResponse, String> {
    let mode = spine_toolkit::html_export::HtmlExportMode::from_str_lossy(&options.html_type)
        .as_str()
        .to_owned();
    let out_path = options.output_path.clone();
    let res = app_backend::export_html(options, state.inner());
    match &res {
        Ok(_) => app_backend::append_app_log(
            "INFO",
            &format!(
                "Exported HTML ({mode} / {}) -> {out_path}",
                spine_toolkit::html_export::HTML_EXPORT_SPINE_VERSION
            ),
        ),
        Err(err) => {
            app_backend::append_app_log("ERROR", &format!("Export HTML failed ({mode}): {err}"))
        }
    }
    res
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn export_spine(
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
    pack_settings: Option<spine_toolkit::texture_packer::TexturePackSettings>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<ExportResponse, String> {
    let target_ver = spine_version.clone().unwrap_or_default();
    let res = app_backend::export_spine_with_pack(
        input,
        atlas,
        output_dir.clone(),
        format.clone(),
        copy_textures,
        extension,
        json_format,
        pretty_print,
        nonessential,
        animation_cleanup,
        warnings,
        open_after_export,
        spine_version,
        pack_mode,
        pack_settings,
        state.inner(),
    );
    match &res {
        Ok(_) => app_backend::append_app_log(
            "INFO",
            &format!("Exported Spine ({format} / {target_ver}) -> {output_dir}"),
        ),
        Err(err) => app_backend::append_app_log(
            "ERROR",
            &format!("Export Spine failed ({format} / {target_ver}): {err}"),
        ),
    }
    res
}

#[tauri::command]
fn pack_texture_atlas(
    input_dir: String,
    output_dir: String,
    atlas_name: String,
    settings: Option<spine_toolkit::texture_packer::TexturePackSettings>,
    spine_version: Option<String>,
) -> Result<spine_toolkit::texture_packer::PackReport, String> {
    app_backend::pack_texture_atlas(input_dir, output_dir, atlas_name, settings, spine_version)
}

#[tauri::command]
fn unpack_texture_atlas(atlas_path: String, output_dir: String) -> Result<Vec<String>, String> {
    app_backend::unpack_texture_atlas(atlas_path, output_dir)
}

#[tauri::command]
fn apply_bone_edit(
    input: String,
    atlas: Option<String>,
    bone: String,
    property: String,
    value: f32,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::apply_bone_edit(input, atlas, bone, property, value, state.inner())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn apply_bone_transform(
    input: String,
    atlas: Option<String>,
    bone: String,
    x: f32,
    y: f32,
    rotation: f32,
    scale_x: f32,
    scale_y: f32,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::apply_bone_transform(
        input,
        atlas,
        bone,
        x,
        y,
        rotation,
        scale_x,
        scale_y,
        state.inner(),
    )
}

#[tauri::command]
fn apply_bone_transforms(
    input: String,
    atlas: Option<String>,
    transforms: Vec<BonePoseTransformSpec>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::apply_bone_transforms(input, atlas, transforms, state.inner())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn apply_bone_properties(
    input: String,
    atlas: Option<String>,
    bone: String,
    transform_mode: Option<String>,
    color: Option<String>,
    clear_color: Option<bool>,
    parent: Option<String>,
    clear_parent: Option<bool>,
    new_name: Option<String>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::apply_bone_properties(
        input,
        atlas,
        bone,
        transform_mode,
        color,
        clear_color,
        parent,
        clear_parent,
        new_name,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn update_attachment_properties(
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
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::update_attachment_properties(
        input,
        atlas,
        skin,
        slot,
        attachment,
        path,
        clear_path,
        color,
        clear_color,
        export,
        new_name,
        state.inner(),
    )
}

#[tauri::command]
fn reset_attachment_mesh(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::reset_attachment_mesh(input, atlas, skin, slot, attachment, state.inner())
}

#[tauri::command]
fn delete_attachment(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::delete_attachment(input, atlas, skin, slot, attachment, state.inner())
}

#[tauri::command]
fn duplicate_attachment(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::duplicate_attachment(input, atlas, skin, slot, attachment, state.inner())
}

#[tauri::command]
fn set_slot_bone(
    input: String,
    atlas: Option<String>,
    slot: String,
    bone: String,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::set_slot_bone(input, atlas, slot, bone, state.inner())
}

#[tauri::command]
fn reorder_draw_order(
    input: String,
    atlas: Option<String>,
    ordered_slots: Vec<String>,
    animation: Option<String>,
    time: Option<f32>,
    keyframe_mode: Option<bool>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::reorder_draw_order(
        input,
        atlas,
        ordered_slots,
        animation,
        time,
        keyframe_mode,
        state.inner(),
    )
}

#[tauri::command]
fn upsert_slot_attachment_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    slot: String,
    time: f32,
    attachment: Option<String>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::upsert_slot_attachment_keyframe(
        input,
        atlas,
        animation,
        slot,
        time,
        attachment,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn upsert_slot_attachment_keyframe_preview(
    input: String,
    atlas: Option<String>,
    animation: String,
    slot: String,
    time: f32,
    attachment: Option<String>,
    skin_names: Vec<String>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<app_backend::AttachmentEditPreview, String> {
    app_backend::upsert_slot_attachment_keyframe_preview(
        input,
        atlas,
        animation,
        slot,
        time,
        attachment,
        skin_names,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn preview_bone_transform(
    input: String,
    atlas: Option<String>,
    bone: String,
    x: f32,
    y: f32,
    rotation: f32,
    scale_x: f32,
    scale_y: f32,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<ScrubFrame, String> {
    app_backend::preview_bone_transform(
        input,
        atlas,
        bone,
        x,
        y,
        rotation,
        scale_x,
        scale_y,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn preview_pose_bone_transform(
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
    state: State<'_, Mutex<GuiSession>>,
) -> Result<ScrubFrame, String> {
    app_backend::preview_pose_bone_transform(
        input,
        atlas,
        animation,
        time,
        bone,
        x,
        y,
        rotation,
        scale_x,
        scale_y,
        state.inner(),
    )
}

#[tauri::command]
fn preview_pose_bone_transforms(
    input: String,
    atlas: Option<String>,
    animation: Option<String>,
    time: Option<f32>,
    transforms: Vec<BonePoseTransformSpec>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<ScrubFrame, String> {
    app_backend::preview_pose_bone_transforms(
        input,
        atlas,
        animation,
        time,
        transforms,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn edit_bone_structure(
    input: String,
    atlas: Option<String>,
    operation: String,
    name: String,
    parent: Option<String>,
    x: f32,
    y: f32,
    rotation: f32,
    length: f32,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::edit_bone_structure(
        input,
        atlas,
        operation,
        name,
        parent,
        x,
        y,
        rotation,
        length,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn edit_constraint_structure(
    input: String,
    atlas: Option<String>,
    operation: String,
    kind: String,
    name: String,
    bone: String,
    target: String,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::edit_constraint_structure(
        input,
        atlas,
        operation,
        kind,
        name,
        bone,
        target,
        state.inner(),
    )
}

#[tauri::command]
fn apply_slot_edit(
    input: String,
    atlas: Option<String>,
    slot: String,
    color: [f32; 4],
    attachment: Option<String>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::apply_slot_edit(input, atlas, slot, color, attachment, state.inner())
}

#[tauri::command]
fn apply_slot_edit_preview(
    input: String,
    atlas: Option<String>,
    slot: String,
    color: [f32; 4],
    attachment: Option<String>,
    skin_names: Vec<String>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<app_backend::AttachmentEditPreview, String> {
    app_backend::apply_slot_edit_preview(
        input,
        atlas,
        slot,
        color,
        attachment,
        skin_names,
        state.inner(),
    )
}

#[tauri::command]
fn apply_constraint_edit(
    input: String,
    atlas: Option<String>,
    kind: String,
    name: String,
    property: String,
    value: String,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::apply_constraint_edit(input, atlas, kind, name, property, value, state.inner())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn apply_mesh_vertex_edit(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    component_index: usize,
    value: f64,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::apply_mesh_vertex_edit(
        input,
        atlas,
        skin,
        slot,
        attachment,
        component_index,
        value,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn apply_mesh_vertex_transform(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    vertex_index: usize,
    x: f64,
    y: f64,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::apply_mesh_vertex_transform(
        input,
        atlas,
        skin,
        slot,
        attachment,
        vertex_index,
        x,
        y,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn apply_attachment_transform(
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
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::apply_attachment_transform(
        input,
        atlas,
        skin,
        slot,
        attachment,
        dx,
        dy,
        d_rot,
        scale_fx,
        scale_fy,
        pivot_x,
        pivot_y,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn auto_mesh_attachment(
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
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::auto_mesh_attachment(
        input,
        atlas,
        skin,
        slot,
        attachment,
        detail,
        concavity,
        refinement,
        alpha_thresh,
        padding,
        include_optional_fields,
        state.inner(),
    )
}

#[tauri::command]
fn remove_attachment_mesh(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::remove_attachment_mesh(input, atlas, skin, slot, attachment, state.inner())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn edit_mesh_topology(
    input: String,
    atlas: Option<String>,
    skin: String,
    slot: String,
    attachment: String,
    operation: String,
    params: MeshTopologyParams,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::edit_mesh_topology(
        input,
        atlas,
        skin,
        slot,
        attachment,
        operation,
        params,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn upsert_deform_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    skin: String,
    slot: String,
    attachment: String,
    time: f32,
    vertices: Vec<[f64; 2]>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::upsert_deform_keyframe(
        input,
        atlas,
        animation,
        skin,
        slot,
        attachment,
        time,
        vertices,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn apply_keyframe_edit(
    input: String,
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    frame_index: usize,
    property: String,
    value: String,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::apply_keyframe_edit(
        input,
        atlas,
        animation,
        path,
        frame_index,
        property,
        value,
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn upsert_bone_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    bone: String,
    property: String,
    time: f32,
    angle: Option<f32>,
    x: Option<f32>,
    y: Option<f32>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::upsert_bone_keyframe(
        input,
        atlas,
        animation,
        bone,
        property,
        time,
        angle,
        x,
        y,
        state.inner(),
    )
}

#[tauri::command]
fn upsert_bone_keyframes(
    input: String,
    atlas: Option<String>,
    animation: String,
    items: Vec<BoneKeyframeUpsertSpec>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::upsert_bone_keyframes(input, atlas, animation, items, state.inner())
}

#[tauri::command]
fn delete_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    frame_index: usize,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::delete_keyframe(input, atlas, animation, path, frame_index, state.inner())
}

#[tauri::command]
fn delete_keyframes(
    input: String,
    atlas: Option<String>,
    animation: String,
    items: Vec<KeyframeDeleteSpec>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::delete_keyframes(input, atlas, animation, items, state.inner())
}

#[tauri::command]
fn apply_keyframes_curve(
    input: String,
    atlas: Option<String>,
    animation: String,
    items: Vec<KeyframeCurveSpec>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::apply_keyframes_curve(input, atlas, animation, items, state.inner())
}

#[tauri::command]
fn preview_keyframes_curve(
    input: String,
    atlas: Option<String>,
    animation: String,
    time: f32,
    items: Vec<KeyframeCurveSpec>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<ScrubFrame, String> {
    app_backend::preview_keyframes_curve(input, atlas, animation, time, items, state.inner())
}

#[tauri::command]
fn move_keyframe(
    input: String,
    atlas: Option<String>,
    animation: String,
    path: Vec<String>,
    frame_index: usize,
    new_time: f32,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<MoveKeyframeResponse, String> {
    app_backend::move_keyframe(
        input,
        atlas,
        animation,
        path,
        frame_index,
        new_time,
        state.inner(),
    )
}

#[tauri::command]
fn move_keyframes(
    input: String,
    atlas: Option<String>,
    animation: String,
    moves: Vec<KeyframeMoveSpec>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<MoveKeyframesResponse, String> {
    app_backend::move_keyframes(input, atlas, animation, moves, state.inner())
}

#[tauri::command]
fn edit_graph_keyframes(
    input: String,
    atlas: Option<String>,
    animation: String,
    edits: Vec<GraphKeyframeEditSpec>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<MoveKeyframesResponse, String> {
    app_backend::edit_graph_keyframes(input, atlas, animation, edits, state.inner())
}

#[tauri::command]
fn start_preview(
    input: String,
    atlas: Option<String>,
    animation: String,
    looping: bool,
    start_time: Option<f32>,
    include_textures: Option<bool>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<PreviewFrame, String> {
    app_backend::start_preview_opts(
        input,
        atlas,
        animation,
        looping,
        start_time,
        include_textures.unwrap_or(true),
        state.inner(),
    )
}

#[tauri::command]
fn workspace_frame(
    input: String,
    atlas: Option<String>,
    include_textures: Option<bool>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<PreviewFrame, String> {
    app_backend::workspace_frame_opts(
        input,
        atlas,
        include_textures.unwrap_or(true),
        state.inner(),
    )
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn toggle_slot_attachment_fast(
    input: String,
    atlas: Option<String>,
    slot: String,
    color: [f32; 4],
    attachment: Option<String>,
    skin_names: Vec<String>,
    animation: Option<String>,
    time: Option<f32>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<app_backend::SlotAttachmentDelta, String> {
    app_backend::toggle_slot_attachment_fast(
        input,
        atlas,
        slot,
        color,
        attachment,
        skin_names,
        animation,
        time,
        state.inner(),
    )
}

#[tauri::command]
fn next_preview_frame(
    delta: f32,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<ScrubFrame, String> {
    app_backend::next_preview_frame(delta, state.inner())
}

#[tauri::command]
fn next_preview_frame_bin(
    delta: f32,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<tauri::ipc::Response, String> {
    let bytes = app_backend::next_preview_frame_binary(delta, state.inner())?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn get_preview_texture_bin(
    page_index: usize,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<tauri::ipc::Response, String> {
    let bytes = app_backend::read_preview_texture_bytes(page_index, state.inner())?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn seek_animation(
    animation: String,
    time: f32,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<ScrubFrame, String> {
    app_backend::seek_animation(animation, time, state.inner())
}

#[tauri::command]
fn seek_animation_bin(
    animation: String,
    time: f32,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<tauri::ipc::Response, String> {
    let bytes = app_backend::seek_animation_binary(animation, time, state.inner())?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn set_active_skins(
    input: String,
    atlas: Option<String>,
    skin_names: Vec<String>,
    reapply_animation: Option<bool>,
    animation: Option<String>,
    time: Option<f32>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<PreviewFrame, String> {
    app_backend::set_active_skins_with_pose(
        input,
        atlas,
        skin_names,
        reapply_animation,
        animation,
        time,
        state.inner(),
    )
}

#[tauri::command]
fn set_active_skins_bin(
    input: String,
    atlas: Option<String>,
    skin_names: Vec<String>,
    reapply_animation: Option<bool>,
    animation: Option<String>,
    time: Option<f32>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<tauri::ipc::Response, String> {
    let bytes = app_backend::set_active_skins_binary(
        input,
        atlas,
        skin_names,
        reapply_animation,
        animation,
        time,
        state.inner(),
    )?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn undo_spine(
    input: String,
    atlas: Option<String>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::undo_spine(input, atlas, state.inner())
}

#[tauri::command]
fn get_settings_paths() -> app_backend::SettingsPathsInfo {
    app_backend::get_settings_paths()
}

#[tauri::command]
fn load_hotkeys() -> Result<Vec<app_backend::HotkeyEntry>, String> {
    app_backend::load_hotkeys()
}

#[tauri::command]
fn open_settings_file(kind: String) -> Result<String, String> {
    app_backend::open_settings_file(kind)
}

#[tauri::command]
fn create_project_backup(state: State<'_, Mutex<GuiSession>>) -> Result<String, String> {
    app_backend::create_project_backup(state.inner())
}

#[tauri::command]
fn set_memory_limit(
    enabled: bool,
    limit_mb: u32,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<app_backend::MemoryLimitStatus, String> {
    let res = app_backend::set_memory_limit(enabled, limit_mb, state.inner());
    if let Ok(ref st) = res {
        if st.enabled {
            app_backend::append_app_log(
                "INFO",
                &format!(
                    "Memory Limit enabled: {} MB (undo cap={})",
                    st.limit_mb, st.max_undo_entries
                ),
            );
        } else {
            app_backend::append_app_log("INFO", "Memory Limit disabled");
        }
    }
    res
}

#[cfg(target_os = "windows")]
fn set_windows_console_visible(visible: bool) -> bool {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleWindow() -> *mut std::ffi::c_void;
        fn AllocConsole() -> i32;
    }
    #[link(name = "user32")]
    extern "system" {
        fn ShowWindow(hwnd: *mut std::ffi::c_void, cmd_show: i32) -> i32;
    }
    const SW_HIDE: i32 = 0;
    const SW_SHOW: i32 = 5;
    unsafe {
        let mut hwnd = GetConsoleWindow();
        if visible {
            if hwnd.is_null() {
                let _ = AllocConsole();
                hwnd = GetConsoleWindow();
            }
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_SHOW);
                return true;
            }
            false
        } else {
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_HIDE);
            }
            false
        }
    }
}

#[cfg(not(target_os = "windows"))]
fn set_windows_console_visible(visible: bool) -> bool {
    visible
}

#[tauri::command]
fn set_console_visible(visible: bool) -> Result<bool, String> {
    let shown = set_windows_console_visible(visible);
    app_backend::append_app_log(
        "INFO",
        if visible {
            "Console window shown via Settings"
        } else {
            "Console window hidden via Settings"
        },
    );
    Ok(shown)
}

#[tauri::command]
fn append_app_log_entry(level: String, message: String) {
    app_backend::append_app_log(&level, &message);
}

#[tauri::command]
fn redo_spine(
    input: String,
    atlas: Option<String>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<SpineSummary, String> {
    app_backend::redo_spine(input, atlas, state.inner())
}

#[tauri::command]
fn undo_spine_fast(
    input: String,
    atlas: Option<String>,
    animation: Option<String>,
    time: Option<f32>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<app_backend::UndoRedoResult, String> {
    app_backend::undo_spine_fast(input, atlas, animation, time, state.inner())
}

#[tauri::command]
fn redo_spine_fast(
    input: String,
    atlas: Option<String>,
    animation: Option<String>,
    time: Option<f32>,
    state: State<'_, Mutex<GuiSession>>,
) -> Result<app_backend::UndoRedoResult, String> {
    app_backend::redo_spine_fast(input, atlas, animation, time, state.inner())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--web") {
        let cfg = spine_toolkit::web_server::parse_cli_args(&args);
        spine_toolkit::web_server::serve(cfg).expect("Failed to start Spine Toolkit Web Server");
        return;
    }

    // Hide the Windows console window by default in Desktop GUI mode.
    set_windows_console_visible(false);

    // Overwrite `This_is.log` next to `spine_toolkit_gui.exe` on every launch.
    app_backend::init_app_log();
    let _ = app_backend::ensure_hotkeys_file_at(&app_backend::app_hotkeys_path());
    app_backend::append_app_log("INFO", "Launching Spine Alternative Editor Desktop GUI");

    tauri::Builder::default()
        .manage(Mutex::new(GuiSession::default()))
        .manage(Mutex::new(DesktopRendererState::default()))
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            default_export_dir,
            get_settings_paths,
            load_hotkeys,
            open_settings_file,
            create_project_backup,
            set_memory_limit,
            set_console_visible,
            append_app_log_entry,
            inspect_import_folder,
            init_desktop_renderer,
            render_desktop_frame,
            import_folder_assets,
            inspect_spine,
            reload_spine,
            create_animation,
            save_export_preset,
            load_export_preset,
            export_gif,
            export_html,
            gif_preview_init,
            gif_preview_frame,
            start_gif_export,
            get_gif_export_progress,
            cancel_gif_export,
            export_spine,
            pack_texture_atlas,
            unpack_texture_atlas,
            apply_bone_edit,
            apply_bone_transform,
            apply_bone_transforms,
            apply_bone_properties,
            preview_bone_transform,
            preview_pose_bone_transform,
            preview_pose_bone_transforms,
            edit_bone_structure,
            edit_constraint_structure,
            apply_slot_edit,
            set_slot_bone,
            reorder_draw_order,
            upsert_slot_attachment_keyframe,
            apply_constraint_edit,
            apply_mesh_vertex_edit,
            apply_mesh_vertex_transform,
            apply_attachment_transform,
            auto_mesh_attachment,
            remove_attachment_mesh,
            edit_mesh_topology,
            upsert_deform_keyframe,
            update_attachment_properties,
            reset_attachment_mesh,
            delete_attachment,
            duplicate_attachment,
            apply_keyframe_edit,
            apply_keyframes_curve,
            preview_keyframes_curve,
            upsert_bone_keyframe,
            upsert_bone_keyframes,
            delete_keyframe,
            delete_keyframes,
            move_keyframe,
            move_keyframes,
            edit_graph_keyframes,
            start_preview,
            workspace_frame,
            get_preview_texture_bin,
            next_preview_frame,
            next_preview_frame_bin,
            seek_animation,
            seek_animation_bin,
            upsert_slot_attachment_keyframe_preview,
            apply_slot_edit_preview,
            toggle_slot_attachment_fast,
            set_active_skins,
            set_active_skins_bin,
            undo_spine,
            redo_spine,
            undo_spine_fast,
            redo_spine_fast
        ])
        .run(tauri::generate_context!())
        .expect("Failed to start Spine Toolkit GUI");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gui_backend_dispatch_and_web_args_work() {
        let state = Mutex::new(GuiSession::default());
        let dir =
            app_backend::dispatch_command(&state, "default_export_dir", serde_json::json!({}))
                .unwrap();
        assert!(dir.as_str().is_some_and(|s| s.ends_with("output")));

        let cfg = spine_toolkit::web_server::parse_cli_args(&[
            "--web".to_owned(),
            "--port".to_owned(),
            "9090".to_owned(),
            "--no-open".to_owned(),
        ]);
        assert_eq!(cfg.port, Some(9090));
        assert!(!cfg.open_browser);
    }
}
