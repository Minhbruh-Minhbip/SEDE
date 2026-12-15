//! import backend responsibilities.
use super::*;

pub fn import_folder_assets(
    folder: String,
    state: &Mutex<GuiSession>,
) -> Result<FolderImportResult, String> {
    import_folder_assets_with_hint(folder, None, None, None, state)
}

/// Fast folder import that accepts pre-inspected skeleton/atlas paths (avoiding a
/// duplicate recursive directory crawl and repeated header reads when the import
/// dialog already inspected the folder).
pub fn import_folder_assets_with_hint(
    folder: String,
    hint_input: Option<String>,
    hint_atlas: Option<String>,
    hint_png_count: Option<usize>,
    state: &Mutex<GuiSession>,
) -> Result<FolderImportResult, String> {
    let folder_path = PathBuf::from(folder.trim());
    let (input_path, atlas_path, png_count) = match (hint_input, hint_atlas) {
        (Some(in_s), Some(at_s))
            if !in_s.trim().is_empty()
                && !at_s.trim().is_empty()
                && fs::is_file(Path::new(in_s.trim()))
                && fs::is_file(Path::new(at_s.trim())) =>
        {
            let in_p = PathBuf::from(in_s.trim());
            let at_p = PathBuf::from(at_s.trim());
            let pngs = hint_png_count.unwrap_or(1);
            (in_p, at_p, pngs)
        }
        _ => scan_import_folder(&folder_path)?,
    };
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
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.is_dir() {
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

pub(crate) fn spine_version_family(ver: SpineVersion) -> &'static str {
    match ver {
        SpineVersion::V38 => "3.8",
        SpineVersion::V41 => "4.1",
        SpineVersion::V43 => "4.3",
    }
}

pub(crate) fn check_version_pair_match(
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
    if folder.as_os_str().is_empty() || !fs::exists(folder) || !fs::is_dir(folder) {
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

    // Detect each skeleton's version ONCE (header-only) instead of repeatedly inside the O(S*A) pair loop.
    struct SkeletonProbe {
        depth: usize,
        is_json: bool,
        path: PathBuf,
        detected: Option<(SpineVersion, Option<String>)>,
    }
    struct BestPair {
        score: (bool, usize, bool, bool, String),
        skeleton: PathBuf,
        atlas: PathBuf,
    }

    let probes: Vec<SkeletonProbe> = skeletons_raw
        .into_iter()
        .map(|(depth, is_json, path)| {
            let detected = codec_v43::detect_skeleton_version(&path).ok();
            SkeletonProbe {
                depth,
                is_json,
                path,
                detected,
            }
        })
        .collect();

    let mut best: Option<BestPair> = None;
    for probe in &probes {
        let s_stem = probe
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let is_41_json = probe.is_json
            && probe
                .detected
                .as_ref()
                .is_some_and(|(version, _)| *version == SpineVersion::V41);
        for (a_depth, a_path) in &atlases_raw {
            let a_stem = a_path.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            let stem_match = s_stem.eq_ignore_ascii_case(a_stem);
            let same_dir = probe.path.parent() == a_path.parent();
            let score = (
                !(stem_match && same_dir),
                probe.depth + a_depth,
                is_41_json,
                !probe.is_json,
                probe.path.to_string_lossy().into_owned(),
            );
            let take = match &best {
                Some(prev) => score < prev.score,
                None => true,
            };
            if take {
                best = Some(BestPair {
                    score,
                    skeleton: probe.path.clone(),
                    atlas: a_path.clone(),
                });
            }
        }
    }

    let chosen_skel_path = best
        .as_ref()
        .map(|b| b.skeleton.clone())
        .or_else(|| probes.first().map(|p| p.path.clone()));
    let chosen_atlas_path = best
        .as_ref()
        .map(|b| b.atlas.clone())
        .or_else(|| atlases_raw.first().map(|(_, p)| p.clone()));

    let mut detected_skel_pair: Option<(String, SpineVersion, Option<String>, bool)> = None;
    let mut skel_infos = Vec::with_capacity(probes.len());
    for probe in &probes {
        let name = relative_display_name(folder, &probe.path);
        let is_selected = chosen_skel_path.as_ref() == Some(&probe.path);
        let (version, version_family, detected_opt) = match &probe.detected {
            Some((ver, raw)) => {
                let family = spine_version_family(*ver).to_owned();
                let ver_text = raw.clone().unwrap_or_else(|| format!("{family} (default)"));
                (ver_text, family, Some((*ver, raw.clone())))
            }
            None => ("unreadable".to_owned(), "unknown".to_owned(), None),
        };
        if is_selected {
            if let Some((ver, raw)) = detected_opt {
                detected_skel_pair = Some((name.clone(), ver, raw, probe.is_json));
            }
        }
        skel_infos.push(ImportFileVersionInfo {
            name,
            path: probe.path.to_string_lossy().into_owned(),
            kind: if probe.is_json { "json" } else { "skel" }.to_owned(),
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
    if probes.is_empty() {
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

pub(crate) fn scan_import_folder(folder: &Path) -> Result<(PathBuf, PathBuf, usize), String> {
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
