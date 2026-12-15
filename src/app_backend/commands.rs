//! commands backend responsibilities.
use super::*;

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
    #[serde(default)]
    input: Option<String>,
    #[serde(default)]
    atlas: Option<String>,
    #[serde(default, alias = "png_count")]
    png_count: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UndoRedoFastArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    #[serde(default)]
    animation: Option<String>,
    #[serde(default)]
    time: Option<f32>,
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
#[serde(untagged)]
enum ExportHtmlDispatchArgs {
    Wrapped {
        options: crate::html_export::HtmlExportOptions,
    },
    Flat(crate::html_export::HtmlExportOptions),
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
struct ApplySlotEditPreviewArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    slot: String,
    color: [f32; 4],
    #[serde(default)]
    attachment: Option<String>,
    #[serde(default, alias = "skin_names")]
    skin_names: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ToggleSlotAttachmentFastArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    slot: String,
    color: [f32; 4],
    #[serde(default)]
    attachment: Option<String>,
    #[serde(default, alias = "skin_names")]
    skin_names: Vec<String>,
    #[serde(default)]
    animation: Option<String>,
    #[serde(default)]
    time: Option<f32>,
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
    #[serde(default)]
    animation: Option<String>,
    #[serde(default)]
    time: Option<f32>,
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpsertSlotAttachmentKeyframePreviewArgs {
    input: String,
    #[serde(default)]
    atlas: Option<String>,
    animation: String,
    slot: String,
    time: f32,
    #[serde(default)]
    attachment: Option<String>,
    #[serde(default, alias = "skin_names")]
    skin_names: Vec<String>,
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
            to_json(import_folder_assets_with_hint(
                a.folder,
                a.input,
                a.atlas,
                a.png_count,
                state,
            ))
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
        "export_html" => {
            let a: ExportHtmlDispatchArgs = parse_args(args)?;
            let opts = match a {
                ExportHtmlDispatchArgs::Wrapped { options } => options,
                ExportHtmlDispatchArgs::Flat(options) => options,
            };
            to_json(export_html(opts, state))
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
        "apply_slot_edit_preview" => {
            let a: ApplySlotEditPreviewArgs = parse_args(args)?;
            to_json(apply_slot_edit_preview(
                a.input,
                a.atlas,
                a.slot,
                a.color,
                a.attachment,
                a.skin_names,
                state,
            ))
        }
        "toggle_slot_attachment_fast" => {
            let a: ToggleSlotAttachmentFastArgs = parse_args(args)?;
            to_json(toggle_slot_attachment_fast(
                a.input,
                a.atlas,
                a.slot,
                a.color,
                a.attachment,
                a.skin_names,
                a.animation,
                a.time,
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
            to_json(set_active_skins_with_pose(
                a.input,
                a.atlas,
                a.skin_names,
                a.reapply_animation,
                a.animation,
                a.time,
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
        "upsert_slot_attachment_keyframe_preview" => {
            let a: UpsertSlotAttachmentKeyframePreviewArgs = parse_args(args)?;
            to_json(upsert_slot_attachment_keyframe_preview(
                a.input,
                a.atlas,
                a.animation,
                a.slot,
                a.time,
                a.attachment,
                a.skin_names,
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
        "undo_spine_fast" => {
            let a: UndoRedoFastArgs = parse_args(args)?;
            to_json(undo_spine_fast(
                a.input,
                a.atlas,
                a.animation,
                a.time,
                state,
            ))
        }
        "redo_spine_fast" => {
            let a: UndoRedoFastArgs = parse_args(args)?;
            to_json(redo_spine_fast(
                a.input,
                a.atlas,
                a.animation,
                a.time,
                state,
            ))
        }
        other => Err(format!("Unknown backend command: `{other}`.")),
    }
}

#[cfg(test)]
mod parity_tests {
    use super::*;
    use std::collections::HashSet;

    const GUI_APP: &str = include_str!("../../gui/app.js");
    const TAURI_GUI: &str = include_str!("../gui.rs");
    const WEB_STANDALONE: &str = include_str!("../../gui/web-standalone.js");
    const DESKTOP_ONLY_COMMANDS: &[&str] = &[
        "init_desktop_renderer",
        "render_desktop_frame",
        "seek_animation_bin",
        "next_preview_frame_bin",
        "get_preview_texture_bin",
        "set_active_skins_bin",
        "set_console_visible",
    ];

    fn frontend_invoke_commands(source: &str) -> HashSet<String> {
        let mut commands = HashSet::new();
        let mut rest = source;
        while let Some(index) = rest.find("invoke(") {
            rest = &rest[index + "invoke(".len()..];
            let rest_after_space = rest.trim_start();
            let Some(quote) = rest_after_space
                .chars()
                .next()
                .filter(|c| *c == '\'' || *c == '"')
            else {
                continue;
            };
            let value = &rest_after_space[quote.len_utf8()..];
            if let Some(end) = value.find(quote) {
                commands.insert(value[..end].to_owned());
                rest = &value[end + quote.len_utf8()..];
            }
        }
        commands
    }

    fn dispatched_commands(source: &str) -> HashSet<String> {
        source
            .lines()
            .filter_map(|line| {
                let line = line.trim();
                let command = line.strip_prefix('"')?;
                let (command, suffix) = command.split_once('"')?;
                suffix
                    .trim_start()
                    .starts_with("=>")
                    .then(|| command.to_owned())
            })
            .collect()
    }

    fn tauri_commands(source: &str) -> HashSet<String> {
        let Some(start) = source.find("tauri::generate_handler![") else {
            return HashSet::new();
        };
        let block = &source[start + "tauri::generate_handler![".len()..];
        let Some(end) = block.find("])") else {
            return HashSet::new();
        };
        block[..end]
            .lines()
            .map(|line| line.trim().trim_end_matches(','))
            .filter(|name| {
                !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
            .map(str::to_owned)
            .collect()
    }

    #[test]
    fn every_gui_frontend_command_is_available_to_the_web_backend() {
        let frontend = frontend_invoke_commands(GUI_APP);
        let dispatched = dispatched_commands(include_str!("commands.rs"));
        let tauri = tauri_commands(TAURI_GUI);
        let missing: Vec<_> = frontend
            .difference(&dispatched)
            .filter(|command| !DESKTOP_ONLY_COMMANDS.contains(&command.as_str()))
            .cloned()
            .collect();
        assert!(
            missing.is_empty(),
            "GUI commands missing from Web dispatch: {missing:?}"
        );
        let missing_gui: Vec<_> = frontend.difference(&tauri).cloned().collect();
        assert!(
            missing_gui.is_empty(),
            "GUI frontend commands missing from Tauri: {missing_gui:?}"
        );
        let tauri_only: HashSet<_> = tauri.difference(&dispatched).map(String::as_str).collect();
        assert_eq!(
            tauri_only,
            DESKTOP_ONLY_COMMANDS.iter().copied().collect(),
            "Only native desktop renderer commands may bypass Web dispatch"
        );
    }

    #[test]
    fn preview_command_arguments_accept_gui_camel_case_payloads() {
        let slot: ApplySlotEditPreviewArgs = parse_args(serde_json::json!({
            "input": "rig.json",
            "slot": "body",
            "color": [1.0, 1.0, 1.0, 1.0],
            "attachment": "body-image",
            "skinNames": ["default"]
        }))
        .unwrap();
        assert_eq!(slot.skin_names, ["default"]);

        let keyframe: UpsertSlotAttachmentKeyframePreviewArgs = parse_args(serde_json::json!({
            "input": "rig.json",
            "animation": "walk",
            "slot": "body",
            "time": 0.5,
            "attachment": "body-image",
            "skinNames": ["default"]
        }))
        .unwrap();
        assert_eq!(keyframe.animation, "walk");
        assert_eq!(keyframe.skin_names, ["default"]);
    }

    #[test]
    fn standalone_web_delegates_commands_to_rust_wasm_core() {
        assert!(WEB_STANDALONE.contains("spine_toolkit.wasm"));
        assert!(WEB_STANDALONE.contains("ex.wasm_invoke("));

        let state = Mutex::new(GuiSession::default());
        for (command, args) in [
            (
                "apply_slot_edit_preview",
                serde_json::json!({
                    "input": "missing-preview-rig.json",
                    "slot": "body",
                    "color": [1.0, 1.0, 1.0, 1.0],
                    "skinNames": []
                }),
            ),
            (
                "upsert_slot_attachment_keyframe_preview",
                serde_json::json!({
                    "input": "missing-preview-rig.json",
                    "animation": "idle",
                    "slot": "body",
                    "time": 0.0,
                    "skinNames": []
                }),
            ),
            (
                "toggle_slot_attachment_fast",
                serde_json::json!({
                    "input": "missing-preview-rig.json",
                    "slot": "body",
                    "skinNames": []
                }),
            ),
            (
                "undo_spine_fast",
                serde_json::json!({
                    "input": "missing-preview-rig.json",
                    "skinNames": []
                }),
            ),
            (
                "redo_spine_fast",
                serde_json::json!({
                    "input": "missing-preview-rig.json",
                    "skinNames": []
                }),
            ),
        ] {
            let error = dispatch_command(&state, command, args).unwrap_err();
            assert!(
                !error.starts_with("Unknown backend command"),
                "{command} was not registered in the shared Rust/Wasm command dispatcher"
            );
        }
    }

    #[test]
    fn preview_dispatch_commands_are_registered() {
        let state = Mutex::new(GuiSession::default());
        for (command, args) in [
            (
                "apply_slot_edit_preview",
                serde_json::json!({
                    "input": "missing-preview-rig.json",
                    "slot": "body",
                    "color": [1.0, 1.0, 1.0, 1.0],
                    "skinNames": []
                }),
            ),
            (
                "upsert_slot_attachment_keyframe_preview",
                serde_json::json!({
                    "input": "missing-preview-rig.json",
                    "animation": "idle",
                    "slot": "body",
                    "time": 0.0,
                    "skinNames": []
                }),
            ),
        ] {
            let error = dispatch_command(&state, command, args).unwrap_err();
            assert!(
                !error.starts_with("Unknown backend command"),
                "{command} was not registered in the Web backend"
            );
        }
    }
}
