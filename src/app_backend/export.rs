//! export backend responsibilities.
use super::*;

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

pub fn unpack_texture_atlas(atlas_path: String, output_dir: String) -> Result<Vec<String>, String> {
    let src = PathBuf::from(atlas_path.trim());
    let dst = PathBuf::from(output_dir.trim());
    if atlas_path.trim().is_empty() || !fs::is_file(&src) {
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
pub(crate) fn export_spine_with_session(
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
                return Err(
                    "Spine 4.1 JSON export is not supported yet; please select .skel.".to_owned(),
                );
            }
            let noness_v41 = if session.source_version == SpineVersion::V41 {
                nonessential.unwrap_or(session.source_v41_nonessential)
            } else {
                noness
            };
            if session.source_version == SpineVersion::V41
                && !session.source_edited
                && !anim_cleanup
            {
                let asset = session
                    .asset
                    .as_ref()
                    .ok_or_else(|| "Chưa nạp dữ liệu Spine 4.1 để export.".to_owned())?;
                asset
                    .data
                    .export_binary_v41(skel_out_str, noness_v41, Some(target_version.export_str()))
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
                    .export_binary_v41(skel_out_str, noness_v41, Some(target_version.export_str()))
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
                        let tmp_asset =
                            SpineAsset::load_json_value_v38(effective_atlas_str, &prepared)
                                .map_err(|e| format!("{e:#}"))?;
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
                let is_image_folder_mode = pack_mode.is_some_and(|m| {
                    m.eq_ignore_ascii_case("image_folder") || m.eq_ignore_ascii_case("imagefolder")
                });
                let image_folder_dir = if is_image_folder_mode {
                    session
                        .active_native_doc()
                        .and_then(|doc| doc.get("skeleton"))
                        .and_then(|skel| skel.get("images"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|raw| {
                            let p = PathBuf::from(raw);
                            if p.is_absolute() {
                                p
                            } else {
                                input_path
                                    .parent()
                                    .unwrap_or_else(|| Path::new("."))
                                    .join(p)
                            }
                        })
                        .filter(|dir| {
                            fs::is_dir(dir)
                                && fs::read_dir(dir).ok().is_some_and(|entries| {
                                    entries.into_iter().any(|e| {
                                        e.path()
                                            .extension()
                                            .and_then(|ext| ext.to_str())
                                            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
                                    })
                                })
                        })
                } else {
                    None
                };

                let report = if let Some(img_dir) = image_folder_dir {
                    crate::texture_packer::pack_image_folder(
                        &img_dir,
                        &output_path,
                        atlas_stem,
                        cfg,
                        target_atlas,
                    )?
                } else {
                    let used_regions = if pack_mode
                        .map(|m| m.eq_ignore_ascii_case("attachments"))
                        .unwrap_or(true)
                    {
                        session
                            .active_native_doc()
                            .map(collect_used_attachment_regions)
                    } else {
                        None
                    };
                    crate::texture_packer::repack_atlas(
                        atlas_src,
                        &output_path,
                        atlas_stem,
                        used_regions.as_ref(),
                        cfg,
                        target_atlas,
                    )?
                };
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

pub(crate) fn export_runtime_asset_v38_json(
    asset: &SpineAsset,
) -> Result<serde_json::Value, String> {
    let raw = asset.data.export_json_string().map_err(|e| e.to_string())?;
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
    let doc = crate::atlas_io::AtlasDoc::parse(&text).map_err(|e| {
        format!(
            "Không thể phân tích file atlas `{}`: {e}",
            atlas_src.display()
        )
    })?;
    let rendered = doc.render(target_atlas);
    let tmp_dir = atlas_src
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(fs::temp_dir);
    let tmp_atlas = tmp_dir.join(format!(
        ".spine-toolkit-tmp-atlas-{}-{}.atlas",
        fs::process_id(),
        EDIT_FILE_ID.fetch_add(1, Ordering::Relaxed)
    ));
    if let Some(parent) = tmp_atlas.parent() {
        let _ = fs::create_dir_all(parent);
    }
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

pub fn get_gif_export_progress(
    job_id: u64,
) -> Result<crate::gif_export::GifExportProgress, String> {
    crate::gif_export::get_gif_export_job(job_id)
}

pub fn cancel_gif_export(job_id: u64) -> Result<crate::gif_export::GifExportProgress, String> {
    crate::gif_export::cancel_gif_export_job(job_id)
}

fn clear_attachment_export_false_flags(doc: &mut serde_json::Value) {
    let clear_skin_atts = |atts: &mut serde_json::Value| {
        let Some(slots) = atts.as_object_mut() else {
            return;
        };
        for slot_val in slots.values_mut() {
            let Some(slot_map) = slot_val.as_object_mut() else {
                continue;
            };
            for att_val in slot_map.values_mut() {
                if let Some(obj) = att_val.as_object_mut() {
                    if obj.get("export").and_then(serde_json::Value::as_bool) == Some(false) {
                        obj.remove("export");
                    }
                }
            }
        }
    };
    if let Some(skins) = doc.get_mut("skins") {
        if let Some(arr) = skins.as_array_mut() {
            for skin in arr {
                if let Some(atts) = skin.get_mut("attachments") {
                    clear_skin_atts(atts);
                }
            }
        } else if let Some(obj) = skins.as_object_mut() {
            for skin_val in obj.values_mut() {
                clear_skin_atts(skin_val);
            }
        }
    }
}

fn collect_skin_names_from_doc(doc: &serde_json::Value) -> Vec<String> {
    let mut names = Vec::new();
    if let Some(arr) = doc.get("skins").and_then(serde_json::Value::as_array) {
        for sk in arr {
            if let Some(n) = sk.get("name").and_then(serde_json::Value::as_str) {
                names.push(n.to_owned());
            }
        }
    } else if let Some(obj) = doc.get("skins").and_then(serde_json::Value::as_object) {
        names.extend(obj.keys().cloned());
    }
    names
}

pub fn export_html(
    options: crate::html_export::HtmlExportOptions,
    state: &Mutex<GuiSession>,
) -> Result<ExportResponse, String> {
    let mut session = state
        .lock()
        .map_err(|_| "GUI session is unavailable".to_owned())?;
    export_html_with_session(&mut session, &options)
}

pub(crate) fn export_html_with_session(
    session: &mut GuiSession,
    options: &crate::html_export::HtmlExportOptions,
) -> Result<ExportResponse, String> {
    let input_path = PathBuf::from(&options.input);
    let raw_out = options.output_path.trim();
    if raw_out.is_empty() {
        return Err("Please choose an Output file for HTML export.".to_owned());
    }

    ensure_session(session, &options.input, options.atlas.as_deref())?;
    let stem = input_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("skeleton");

    let mut out_file = PathBuf::from(raw_out);
    if !raw_out.contains("://") && out_file.is_relative() {
        let base_dir = input_path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        out_file = base_dir.join(out_file);
    }
    if fs::is_dir(&out_file) || raw_out.ends_with('/') || raw_out.ends_with('\\') {
        out_file = out_file.join(format!("{stem}.html"));
    } else if out_file.extension().is_none() {
        out_file.set_extension("html");
    }
    if let Some(parent) = out_file.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Cannot create HTML export directory: {e}"))?;
    }

    let atlas_src = resolve_atlas(&input_path, options.atlas.as_deref())
        .ok_or_else(|| "An .atlas file is required for HTML export.".to_owned())?;

    let mut export_warnings = Vec::new();

    // HTML export is locked to Spine 4.3.26 to match @esotericsoftware/spine-player@4.3
    // and @esotericsoftware/spine-webcomponents@4.3.
    let mut doc43 = build_v43_export_doc(session, SpineVersion::V43)?;
    if options.export_all {
        clear_attachment_export_false_flags(&mut doc43);
    }
    let prepared = prepare_export_json(&doc43, false, false, &mut export_warnings);

    // Prepare 4.3 atlas text + PNG page bytes (with optional Texture Packer repacking)
    struct TempDirGuard(Option<PathBuf>);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            if let Some(dir) = self.0.take() {
                let _ = fs::remove_dir_all(dir);
            }
        }
    }
    let _tmp_repack_dir;
    let (atlas_source_dir, atlas_raw_text) =
        if let Some(cfg) = options.pack_settings.as_ref().filter(|c| c.repack) {
            let tmp_dir = fs::temp_dir().join(format!(
                "spine-toolkit-html-pack-{}-{}",
                fs::process_id(),
                EDIT_FILE_ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&tmp_dir)
                .map_err(|e| format!("Failed to create temporary directory for atlas pack: {e}"))?;
            let guard = TempDirGuard(Some(tmp_dir.clone()));
            let used_regions = if options.export_all {
                None
            } else {
                Some(collect_used_attachment_regions(&prepared))
            };
            let report = crate::texture_packer::repack_atlas(
                &atlas_src,
                &tmp_dir,
                stem,
                used_regions.as_ref(),
                cfg,
                AtlasVersion::V43,
            )?;
            export_warnings.extend(report.warnings);
            let repacked_atlas = report
                .files
                .iter()
                .map(PathBuf::from)
                .find(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("atlas"))
                })
                .unwrap_or_else(|| tmp_dir.join(format!("{stem}.atlas")));
            let text = fs::read_to_string(&repacked_atlas).map_err(|e| {
                format!(
                    "Failed to read repacked atlas `{}`: {e}",
                    repacked_atlas.display()
                )
            })?;
            let dir = repacked_atlas
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or(tmp_dir);
            _tmp_repack_dir = Some(guard);
            (dir, text)
        } else {
            _tmp_repack_dir = None;
            let text = fs::read_to_string(&atlas_src)
                .map_err(|e| format!("Failed to read atlas `{}`: {e}", atlas_src.display()))?;
            let dir = atlas_src
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from("."));
            (dir, text)
        };

    let mut atlas_doc = crate::atlas_io::AtlasDoc::parse(&atlas_raw_text)
        .map_err(|e| format!("Failed to parse atlas for HTML export: {e}"))?;

    let mut atlas_regions = std::collections::HashSet::new();
    let mut texture_pages: Vec<(String, Vec<u8>)> = Vec::new();
    let mut used_page_names = std::collections::HashSet::new();
    for (idx, page) in atlas_doc.pages.iter_mut().enumerate() {
        for region in &page.regions {
            atlas_regions.insert(region.name.clone());
        }
        let img_path = atlas_source_dir.join(&page.image);
        let bytes = fs::read(&img_path).map_err(|e| {
            format!(
                "Failed to read texture page `{}` for HTML export: {e}",
                img_path.display()
            )
        })?;
        let base_name = Path::new(&page.image)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("atlas.png")
            .to_owned();
        let unique_name = if used_page_names.insert(base_name.clone()) {
            base_name
        } else {
            let alt = format!("page_{}_{base_name}", idx + 1);
            used_page_names.insert(alt.clone());
            alt
        };
        page.image = unique_name.clone();
        texture_pages.push((unique_name, bytes));
    }
    let atlas_v43_text = atlas_doc.render(AtlasVersion::V43);

    // Adapt JSON to @esotericsoftware/spine-core@4.3 `SkeletonJson` schema and prune
    // any attachments missing from the embedded atlas so Spine Player & Web Components load cleanly.
    let mut runtime_json = crate::html_export::adapt_json_for_spine_43_web_runtime(
        &prepared,
        &atlas_regions,
        &mut export_warnings,
    );
    set_skeleton_spine_version(
        &mut runtime_json,
        crate::html_export::HTML_EXPORT_SPINE_VERSION,
    );
    let skeleton_bytes = serde_json::to_vec(&runtime_json)
        .map_err(|e| format!("Failed to serialize Spine 4.3.26 JSON for HTML export: {e}"))?;

    // Resolve initial animation
    let available_anims: Vec<String> = runtime_json
        .get("animations")
        .and_then(serde_json::Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let selected_animation = match options
        .animation
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "<none>")
    {
        Some(anim) if available_anims.iter().any(|a| a == anim) => Some(anim.to_owned()),
        Some(missing) => {
            export_warnings.push(format!(
                "Selected animation `{missing}` was not found in exported skeleton."
            ));
            available_anims.first().cloned()
        }
        None => None,
    };

    // Resolve initial skin(s)
    let available_skins = collect_skin_names_from_doc(&runtime_json);
    let selected_skins: Vec<String> = if options.skin_mode.eq_ignore_ascii_case("single") {
        match options
            .skin_name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "<none>")
        {
            Some(name) if available_skins.iter().any(|s| s == name) => vec![name.to_owned()],
            Some(missing) => {
                export_warnings.push(format!(
                    "Selected skin `{missing}` was not found in exported skeleton."
                ));
                Vec::new()
            }
            None => Vec::new(),
        }
    } else {
        session
            .active_skins
            .iter()
            .filter(|s| available_skins.iter().any(|avail| avail == *s))
            .cloned()
            .collect()
    };

    let embedded = crate::html_export::HtmlEmbeddedAssets {
        title: stem.to_owned(),
        skeleton_filename: format!("{stem}.json"),
        skeleton_bytes,
        atlas_filename: format!("{stem}.atlas"),
        atlas_text: atlas_v43_text,
        texture_pages,
        animation: selected_animation,
        skins: selected_skins,
    };

    let html = crate::html_export::render_standalone_html(&embedded, options)?;
    fs::write(&out_file, html.as_bytes())
        .map_err(|e| format!("Failed to write HTML export `{}`: {e}", out_file.display()))?;

    if options.open_after_export {
        open_folder_in_explorer(&out_file);
    }

    Ok(ExportResponse {
        files: vec![out_file.to_string_lossy().into_owned()],
        warnings: if options.warnings {
            export_warnings
        } else {
            Vec::new()
        },
    })
}
