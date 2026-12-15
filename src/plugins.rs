//! In-process extension points for codecs, exporters, and asset processors.
//!
//! Applications embedding `spine_toolkit` can start from
//! [`PluginRegistry::with_builtin_plugins`] (which ships independent codecs for
//! Spine JSON + 3.8/4.1/4.3 `.skel`, data & atlas exporters, and validation /
//! cleanup / scale / nonessential processors) and register custom third-party
//! extensions—either as fallbacks (`register_*`) or highest-priority overrides
//! (`register_*_front`)—without coupling extensions to the GUI or CLI.

use crate::atlas_io::{self, AtlasDoc, AtlasVersion};
use crate::codec_v38;
use crate::codec_v41;
use crate::codec_v43::{self, SpineVersion};
use crate::document::SpineDocument;
use crate::texture_packer::{self, TexturePackSettings};
use crate::vfs as fs;
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A version-aware document passed between plugins.
///
/// `source_version` retains the original version string when available, while
/// `data` remains a JSON value so unknown version-specific fields survive plugins
/// that only edit a subset of the document. Use [`PluginDocument::to_spine_document`]
/// and [`PluginDocument::from_spine_document`] to run standardized version-independent
/// edits via [`SpineDocument`].
#[derive(Debug, Clone, PartialEq)]
pub struct PluginDocument {
    pub source_version: Option<String>,
    pub data: Value,
}

impl PluginDocument {
    /// Wrap a version-independent [`SpineDocument`] for plugin processing.
    pub fn from_spine_document(doc: SpineDocument) -> Self {
        let source_version = Some(doc.effective_version_str().to_owned());
        Self {
            source_version,
            data: doc.into_value(),
        }
    }

    /// Detect the Spine version family of this plugin document.
    pub fn spine_version(&self) -> SpineVersion {
        if let Some(raw) = self.source_version.as_deref() {
            if let Ok(ver) = SpineVersion::from_arg(raw) {
                return ver;
            }
        }
        codec_v43::detect_json_version(&self.data).0
    }

    /// Convert into a version-independent [`SpineDocument`] for standardized edits.
    pub fn to_spine_document(&self) -> SpineDocument {
        SpineDocument::new(
            self.spine_version(),
            self.source_version.clone(),
            self.data.clone(),
        )
    }

    /// Mutate this plugin document using the standardized [`SpineDocument`] API.
    pub fn edit_as_document<F, R>(&mut self, edit: F) -> Result<R>
    where
        F: FnOnce(&mut SpineDocument) -> std::result::Result<R, String>,
    {
        let mut doc = SpineDocument::new(
            self.spine_version(),
            self.source_version.clone(),
            std::mem::replace(&mut self.data, Value::Null),
        );
        let result = edit(&mut doc);
        self.source_version = doc.raw_version().map(str::to_owned);
        self.data = doc.into_value();
        result.map_err(|msg| anyhow!(msg))
    }
}

impl From<SpineDocument> for PluginDocument {
    fn from(doc: SpineDocument) -> Self {
        Self::from_spine_document(doc)
    }
}

impl From<PluginDocument> for SpineDocument {
    fn from(doc: PluginDocument) -> Self {
        let version = doc.spine_version();
        SpineDocument::new(version, doc.source_version, doc.data)
    }
}

/// The serialization form requested from a codec or exporter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CodecFormat {
    Json,
    Binary,
}

/// Category of a registered plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PluginCategory {
    Codec,
    Exporter,
    Processor,
}

/// Lightweight descriptor returned by [`PluginRegistry::list_plugins`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub id: String,
    pub category: PluginCategory,
    pub description: String,
}

/// Input supplied to a codec. The bytes are read by the host once and shared
/// immutably with all candidate codecs.
#[derive(Debug, Clone)]
pub struct CodecInput<'a> {
    pub path: &'a Path,
    pub bytes: &'a [u8],
}

/// Output details supplied when a codec writes a document.
#[derive(Debug, Clone)]
pub struct CodecOutput<'a> {
    pub format: CodecFormat,
    pub path: &'a Path,
}

/// Request inspected by exporters before they claim an export operation.
#[derive(Debug, Clone)]
pub struct ExportRequest<'a> {
    pub output_dir: &'a Path,
    pub format: CodecFormat,
    pub target_version: Option<&'a str>,
}

/// Context passed to a selected exporter.
#[derive(Debug, Clone)]
pub struct ExportContext<'a> {
    pub document: &'a PluginDocument,
    pub request: ExportRequest<'a>,
}

/// Codec plugins decode source assets and encode version-aware documents.
pub trait SpineCodec: Send + Sync {
    fn id(&self) -> &'static str;

    fn description(&self) -> &'static str {
        "Spine asset codec"
    }

    fn supports_input(&self, path: &Path, bytes: &[u8]) -> bool;

    fn decode(&self, input: CodecInput<'_>) -> Result<PluginDocument>;

    fn supports_output(&self, document: &PluginDocument, format: CodecFormat) -> bool;

    fn encode(&self, document: &PluginDocument, output: CodecOutput<'_>) -> Result<Vec<u8>>;
}

/// Exporter plugins package a document and any assets required by their format.
pub trait SpineExporter: Send + Sync {
    fn id(&self) -> &'static str;

    fn description(&self) -> &'static str {
        "Spine asset exporter"
    }

    fn supports(&self, request: &ExportRequest<'_>, document: &PluginDocument) -> bool;

    fn export(&self, context: ExportContext<'_>) -> Result<Vec<PathBuf>>;
}

/// Asset processors implement independent transformations (for example validation,
/// atlas preparation, optimization, or project-specific metadata handling).
pub trait AssetProcessor: Send + Sync {
    fn id(&self) -> &'static str;

    fn description(&self) -> &'static str {
        "Spine asset processor"
    }

    fn process(&self, document: &mut PluginDocument, options: &Value) -> Result<()>;
}

/// Registry for extensions provided by an embedding application.
///
/// Registration order is stable: when several plugins support an operation, the
/// first registered plugin is selected. Duplicate IDs are rejected across all
/// extension categories to keep diagnostics and configuration unambiguous.
#[derive(Default, Clone)]
pub struct PluginRegistry {
    codecs: Vec<Arc<dyn SpineCodec>>,
    exporters: Vec<Arc<dyn SpineExporter>>,
    processors: Vec<Arc<dyn AssetProcessor>>,
}

impl PluginRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a registry pre-populated with all built-in Spine codecs, exporters,
    /// and asset processors.
    pub fn with_builtin_plugins() -> Self {
        let mut reg = Self::new();
        // Built-in codecs
        let _ = reg.register_codec(SpineJsonCodec);
        let _ = reg.register_codec(SpineV43BinaryCodec);
        let _ = reg.register_codec(SpineV41BinaryCodec);
        let _ = reg.register_codec(SpineV38BinaryCodec);
        // Built-in exporters
        let _ = reg.register_exporter(SpineDataExporter);
        let _ = reg.register_exporter(TextureAtlasExporter);
        // Built-in asset processors
        let _ = reg.register_processor(ValidateSkeletonProcessor);
        let _ = reg.register_processor(AnimationCleanupProcessor);
        let _ = reg.register_processor(ScaleSkeletonProcessor);
        let _ = reg.register_processor(StripNonessentialProcessor);
        reg
    }

    pub fn register_codec(&mut self, plugin: impl SpineCodec + 'static) -> Result<()> {
        self.ensure_unique_id(plugin.id())?;
        self.codecs.push(Arc::new(plugin));
        Ok(())
    }

    /// Register a codec at highest dispatch priority (evaluated before built-ins).
    pub fn register_codec_front(&mut self, plugin: impl SpineCodec + 'static) -> Result<()> {
        self.ensure_unique_id(plugin.id())?;
        self.codecs.insert(0, Arc::new(plugin));
        Ok(())
    }

    pub fn register_exporter(&mut self, plugin: impl SpineExporter + 'static) -> Result<()> {
        self.ensure_unique_id(plugin.id())?;
        self.exporters.push(Arc::new(plugin));
        Ok(())
    }

    /// Register an exporter at highest dispatch priority (evaluated before built-ins).
    pub fn register_exporter_front(&mut self, plugin: impl SpineExporter + 'static) -> Result<()> {
        self.ensure_unique_id(plugin.id())?;
        self.exporters.insert(0, Arc::new(plugin));
        Ok(())
    }

    pub fn register_processor(&mut self, plugin: impl AssetProcessor + 'static) -> Result<()> {
        self.ensure_unique_id(plugin.id())?;
        self.processors.push(Arc::new(plugin));
        Ok(())
    }

    pub fn codec_ids(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.codecs.iter().map(|plugin| plugin.id())
    }

    pub fn exporter_ids(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.exporters.iter().map(|plugin| plugin.id())
    }

    pub fn processor_ids(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.processors.iter().map(|plugin| plugin.id())
    }

    /// Enumerate metadata for all registered plugins across all categories.
    pub fn list_plugins(&self) -> Vec<PluginDescriptor> {
        let mut out =
            Vec::with_capacity(self.codecs.len() + self.exporters.len() + self.processors.len());
        for c in &self.codecs {
            out.push(PluginDescriptor {
                id: c.id().to_owned(),
                category: PluginCategory::Codec,
                description: c.description().to_owned(),
            });
        }
        for e in &self.exporters {
            out.push(PluginDescriptor {
                id: e.id().to_owned(),
                category: PluginCategory::Exporter,
                description: e.description().to_owned(),
            });
        }
        for p in &self.processors {
            out.push(PluginDescriptor {
                id: p.id().to_owned(),
                category: PluginCategory::Processor,
                description: p.description().to_owned(),
            });
        }
        out
    }

    /// Decode a file directly from disk using the first matching codec.
    pub fn decode_file(&self, path: &Path) -> Result<PluginDocument> {
        let bytes = fs::read(path).with_context(|| format!("Failed to read {}", path.display()))?;
        self.decode(path, &bytes)
    }

    /// Decode with the first registered codec that recognizes the input.
    pub fn decode(&self, path: &Path, bytes: &[u8]) -> Result<PluginDocument> {
        let plugin = self
            .codecs
            .iter()
            .find(|plugin| plugin.supports_input(path, bytes))
            .ok_or_else(|| anyhow!("No registered codec accepts {}", path.display()))?;
        plugin.decode(CodecInput { path, bytes })
    }

    /// Encode using the first registered codec that supports this document/format.
    pub fn encode(
        &self,
        document: &PluginDocument,
        format: CodecFormat,
        path: &Path,
    ) -> Result<Vec<u8>> {
        let plugin = self
            .codecs
            .iter()
            .find(|plugin| plugin.supports_output(document, format))
            .ok_or_else(|| anyhow!("No registered codec can write {format:?}"))?;
        plugin.encode(document, CodecOutput { format, path })
    }

    /// Run an exporter plugin selected for this request.
    pub fn export(
        &self,
        document: &PluginDocument,
        request: ExportRequest<'_>,
    ) -> Result<Vec<PathBuf>> {
        let plugin = self
            .exporters
            .iter()
            .find(|plugin| plugin.supports(&request, document))
            .ok_or_else(|| anyhow!("No registered exporter accepts this request"))?;
        plugin.export(ExportContext { document, request })
    }

    /// Run a processor by its registered ID.
    pub fn process(&self, id: &str, document: &mut PluginDocument, options: &Value) -> Result<()> {
        let plugin = self
            .processors
            .iter()
            .find(|plugin| plugin.id() == id)
            .ok_or_else(|| anyhow!("No asset processor registered with ID `{id}`"))?;
        plugin.process(document, options)
    }

    /// Execute a sequence of `(processor_id, options)` stages over a document.
    pub fn process_pipeline(
        &self,
        stages: &[(&str, Value)],
        document: &mut PluginDocument,
    ) -> Result<()> {
        for (id, opts) in stages {
            self.process(id, document, opts)?;
        }
        Ok(())
    }

    fn ensure_unique_id(&self, id: &str) -> Result<()> {
        let duplicate = self.codecs.iter().any(|plugin| plugin.id() == id)
            || self.exporters.iter().any(|plugin| plugin.id() == id)
            || self.processors.iter().any(|plugin| plugin.id() == id);
        if duplicate {
            return Err(anyhow!("Plugin ID `{id}` is already registered"));
        }
        Ok(())
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Built-in Codecs
// ═══════════════════════════════════════════════════════════════════════════════

/// Built-in JSON codec supporting Spine 3.8, 4.1, and 4.3 JSON documents.
pub struct SpineJsonCodec;

impl SpineCodec for SpineJsonCodec {
    fn id(&self) -> &'static str {
        "builtin.codec.spine-json"
    }

    fn description(&self) -> &'static str {
        "Built-in Spine 3.8 / 4.1 / 4.3 JSON skeleton codec"
    }

    fn supports_input(&self, path: &Path, bytes: &[u8]) -> bool {
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        {
            return true;
        }
        let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
        trimmed
            .iter()
            .find(|b| !b.is_ascii_whitespace())
            .is_some_and(|b| *b == b'{')
    }

    fn decode(&self, input: CodecInput<'_>) -> Result<PluginDocument> {
        let bytes = input
            .bytes
            .strip_prefix(&[0xEF, 0xBB, 0xBF])
            .unwrap_or(input.bytes);
        let data: Value = serde_json::from_slice(bytes)
            .with_context(|| format!("Invalid Spine JSON in {}", input.path.display()))?;
        let (ver, raw) = codec_v43::detect_json_version(&data);
        Ok(PluginDocument {
            source_version: Some(raw.unwrap_or_else(|| ver.export_str().to_owned())),
            data,
        })
    }

    fn supports_output(&self, _document: &PluginDocument, format: CodecFormat) -> bool {
        format == CodecFormat::Json
    }

    fn encode(&self, document: &PluginDocument, _output: CodecOutput<'_>) -> Result<Vec<u8>> {
        serde_json::to_vec_pretty(&document.data).context("Failed to serialize Spine JSON document")
    }
}

/// Built-in binary `.skel` codec for Spine 4.3.x (pure Rust, atlas-free).
pub struct SpineV43BinaryCodec;

impl SpineCodec for SpineV43BinaryCodec {
    fn id(&self) -> &'static str {
        "builtin.codec.spine-v43-binary"
    }

    fn description(&self) -> &'static str {
        "Built-in Spine 4.3.x binary (.skel) codec"
    }

    fn supports_input(&self, path: &Path, bytes: &[u8]) -> bool {
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        {
            return false;
        }
        let (ver, _) = codec_v43::detect_skel_version_bytes(bytes);
        ver == SpineVersion::V43
    }

    fn decode(&self, input: CodecInput<'_>) -> Result<PluginDocument> {
        let data = codec_v43::read_skel_43_to_json(input.bytes)
            .with_context(|| format!("Invalid Spine 4.3 binary {}", input.path.display()))?;
        let (ver, raw) = codec_v43::detect_json_version(&data);
        Ok(PluginDocument {
            source_version: Some(raw.unwrap_or_else(|| ver.export_str().to_owned())),
            data,
        })
    }

    fn supports_output(&self, document: &PluginDocument, format: CodecFormat) -> bool {
        format == CodecFormat::Binary && document.spine_version() == SpineVersion::V43
    }

    fn encode(&self, document: &PluginDocument, _output: CodecOutput<'_>) -> Result<Vec<u8>> {
        codec_v43::write_json_to_skel_43(&document.data, true)
            .context("Failed to encode Spine 4.3 binary")
    }
}

/// Built-in pure-Rust binary `.skel` codec for Spine 4.1.x (atlas-free).
pub struct SpineV41BinaryCodec;

impl SpineCodec for SpineV41BinaryCodec {
    fn id(&self) -> &'static str {
        "builtin.codec.spine-v41-binary"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust Spine 4.1.x binary (.skel) codec"
    }

    fn supports_input(&self, path: &Path, bytes: &[u8]) -> bool {
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        {
            return false;
        }
        let (ver, _) = codec_v43::detect_skel_version_bytes(bytes);
        ver == SpineVersion::V41
    }

    fn decode(&self, input: CodecInput<'_>) -> Result<PluginDocument> {
        let data = codec_v41::read_skel_41_to_json(input.bytes)
            .with_context(|| format!("Invalid Spine 4.1 binary {}", input.path.display()))?;
        let (ver, raw) = codec_v43::detect_json_version(&data);
        Ok(PluginDocument {
            source_version: Some(raw.unwrap_or_else(|| ver.export_str().to_owned())),
            data,
        })
    }

    fn supports_output(&self, document: &PluginDocument, format: CodecFormat) -> bool {
        format == CodecFormat::Binary && document.spine_version() == SpineVersion::V41
    }

    fn encode(&self, document: &PluginDocument, _output: CodecOutput<'_>) -> Result<Vec<u8>> {
        codec_v41::write_json_to_skel_41(&document.data, true, document.source_version.as_deref())
            .context("Failed to encode Spine 4.1 binary")
    }
}

/// Built-in pure-Rust binary `.skel` codec for Spine 3.8.x (atlas-free).
pub struct SpineV38BinaryCodec;

impl SpineCodec for SpineV38BinaryCodec {
    fn id(&self) -> &'static str {
        "builtin.codec.spine-v38-binary"
    }

    fn description(&self) -> &'static str {
        "Built-in pure-Rust Spine 3.8.x binary (.skel) codec"
    }

    fn supports_input(&self, path: &Path, bytes: &[u8]) -> bool {
        if path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        {
            return false;
        }
        let (ver, _) = codec_v43::detect_skel_version_bytes(bytes);
        ver == SpineVersion::V38
    }

    fn decode(&self, input: CodecInput<'_>) -> Result<PluginDocument> {
        let data = codec_v38::read_skel_38_to_json(input.bytes)
            .with_context(|| format!("Invalid Spine 3.8 binary {}", input.path.display()))?;
        let (ver, raw) = codec_v43::detect_json_version(&data);
        Ok(PluginDocument {
            source_version: Some(raw.unwrap_or_else(|| ver.export_str().to_owned())),
            data,
        })
    }

    fn supports_output(&self, document: &PluginDocument, format: CodecFormat) -> bool {
        format == CodecFormat::Binary && document.spine_version() == SpineVersion::V38
    }

    fn encode(&self, document: &PluginDocument, output: CodecOutput<'_>) -> Result<Vec<u8>> {
        let region_sizes = resolve_companion_atlas(output.path).and_then(|atlas_path| {
            let txt = fs::read_to_string(atlas_path).ok()?;
            let doc = AtlasDoc::parse(&txt).ok()?;
            let mut map = HashMap::new();
            for page in &doc.pages {
                for r in &page.regions {
                    let w = if r.orig_width > 0 {
                        r.orig_width
                    } else {
                        r.width
                    } as f32;
                    let h = if r.orig_height > 0 {
                        r.orig_height
                    } else {
                        r.height
                    } as f32;
                    map.entry(r.name.clone()).or_insert((w, h));
                }
            }
            Some(map)
        });
        codec_v38::write_json_to_skel_38_with_atlas_sizes(
            &document.data,
            true,
            region_sizes.as_ref(),
        )
        .context("Failed to encode Spine 3.8 binary")
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Built-in Exporters
// ═══════════════════════════════════════════════════════════════════════════════

/// Built-in data exporter that converts a `PluginDocument` to the requested Spine
/// target version and writes JSON or `.skel` output.
pub struct SpineDataExporter;

impl SpineExporter for SpineDataExporter {
    fn id(&self) -> &'static str {
        "builtin.exporter.spine-data"
    }

    fn description(&self) -> &'static str {
        "Built-in Spine JSON / Binary (.skel) exporter with cross-version conversion"
    }

    fn supports(&self, request: &ExportRequest<'_>, _document: &PluginDocument) -> bool {
        let target_ver = request
            .target_version
            .and_then(|v| SpineVersion::from_arg(v).ok())
            .unwrap_or(SpineVersion::V43);
        !(target_ver == SpineVersion::V41 && request.format == CodecFormat::Json)
    }

    fn export(&self, context: ExportContext<'_>) -> Result<Vec<PathBuf>> {
        fs::create_dir_all(context.request.output_dir).with_context(|| {
            format!(
                "Failed to create export directory {}",
                context.request.output_dir.display()
            )
        })?;
        let doc = context.document.to_spine_document();
        let target_ver = match context.request.target_version {
            Some(raw) if !raw.trim().is_empty() => SpineVersion::from_arg(raw)?,
            _ => doc.version(),
        };
        let converted = doc.convert_to(target_ver, context.request.target_version);
        let plugin_doc = PluginDocument::from_spine_document(converted);

        let ext = match context.request.format {
            CodecFormat::Json => "json",
            CodecFormat::Binary => "skel",
        };
        let out_path = context.request.output_dir.join(format!("skeleton.{ext}"));
        let bytes = match (target_ver, context.request.format) {
            (_, CodecFormat::Json) => SpineJsonCodec.encode(
                &plugin_doc,
                CodecOutput {
                    format: CodecFormat::Json,
                    path: &out_path,
                },
            )?,
            (SpineVersion::V43, CodecFormat::Binary) => SpineV43BinaryCodec.encode(
                &plugin_doc,
                CodecOutput {
                    format: CodecFormat::Binary,
                    path: &out_path,
                },
            )?,
            (SpineVersion::V41, CodecFormat::Binary) => SpineV41BinaryCodec.encode(
                &plugin_doc,
                CodecOutput {
                    format: CodecFormat::Binary,
                    path: &out_path,
                },
            )?,
            (SpineVersion::V38, CodecFormat::Binary) => SpineV38BinaryCodec.encode(
                &plugin_doc,
                CodecOutput {
                    format: CodecFormat::Binary,
                    path: &out_path,
                },
            )?,
        };
        fs::write(&out_path, bytes)
            .with_context(|| format!("Failed to write {}", out_path.display()))?;
        Ok(vec![out_path])
    }
}

/// Built-in texture atlas exporter that converts or repacks a source `.atlas`
/// referenced in `document.data["_atlasPath"]` for the target Spine version.
pub struct TextureAtlasExporter;

impl SpineExporter for TextureAtlasExporter {
    fn id(&self) -> &'static str {
        "builtin.exporter.texture-atlas"
    }

    fn description(&self) -> &'static str {
        "Built-in texture atlas converter & repacker exporter"
    }

    fn supports(&self, _request: &ExportRequest<'_>, document: &PluginDocument) -> bool {
        document
            .data
            .get("_atlasPath")
            .and_then(Value::as_str)
            .is_some_and(|p| fs::is_file(Path::new(p)))
    }

    fn export(&self, context: ExportContext<'_>) -> Result<Vec<PathBuf>> {
        let atlas_path = context
            .document
            .data
            .get("_atlasPath")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .ok_or_else(|| anyhow!("Document does not specify `_atlasPath`"))?;
        fs::create_dir_all(context.request.output_dir)?;
        let target_atlas = match context.request.target_version {
            Some(v) if v.trim().starts_with("3.") => AtlasVersion::V38,
            _ => AtlasVersion::V43,
        };
        let repack = context
            .document
            .data
            .get("_repackAtlas")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let stem = atlas_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("atlas");

        if repack {
            let report = texture_packer::repack_atlas(
                &atlas_path,
                context.request.output_dir,
                stem,
                None,
                &TexturePackSettings::default(),
                target_atlas,
            )
            .map_err(|e| anyhow!(e))?;
            return Ok(report.files.into_iter().map(PathBuf::from).collect());
        }

        let raw = fs::read_to_string(&atlas_path)?;
        let doc = AtlasDoc::parse(&raw).map_err(|e| anyhow!(e))?;
        let rendered = doc.render(target_atlas);
        let out_atlas = context.request.output_dir.join(format!("{stem}.atlas"));
        fs::write(&out_atlas, rendered)?;
        let mut written = vec![out_atlas];
        let src_dir = atlas_path.parent().unwrap_or_else(|| Path::new("."));
        for page in &doc.pages {
            let src_img = src_dir.join(&page.image);
            if fs::is_file(&src_img) {
                let dst_img = context.request.output_dir.join(&page.image);
                if let Some(parent) = dst_img.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&src_img, &dst_img)?;
                written.push(dst_img);
            }
        }
        Ok(written)
    }
}

// ═══════════════════════════════════════════════════════════════════════════════
// Built-in Asset Processors
// ═══════════════════════════════════════════════════════════════════════════════

/// Validates bone hierarchy (acyclic parents), slot->bone references, and constraint references.
pub struct ValidateSkeletonProcessor;

impl AssetProcessor for ValidateSkeletonProcessor {
    fn id(&self) -> &'static str {
        "builtin.processor.validate"
    }

    fn description(&self) -> &'static str {
        "Validate bone hierarchy, slot references, and constraint integrity"
    }

    fn process(&self, document: &mut PluginDocument, _options: &Value) -> Result<()> {
        let doc = document.to_spine_document();
        doc.validate_structure().map_err(|errors| {
            anyhow!(
                "Skeleton validation failed ({} issues): {}",
                errors.len(),
                errors.join("; ")
            )
        })
    }
}

/// Scales skeleton dimensions and setup-pose bone lengths/positions by `options["factor"]`.
pub struct ScaleSkeletonProcessor;

impl AssetProcessor for ScaleSkeletonProcessor {
    fn id(&self) -> &'static str {
        "builtin.processor.scale"
    }

    fn description(&self) -> &'static str {
        "Scale setup-pose skeleton bone lengths and coordinates uniformly"
    }

    fn process(&self, document: &mut PluginDocument, options: &Value) -> Result<()> {
        let factor = options.get("factor").and_then(Value::as_f64).unwrap_or(1.0) as f32;
        document.edit_as_document(|doc| doc.scale_skeleton(factor))
    }
}

/// Removes redundant setup-pose-only keyframes in bone timelines across animations.
pub struct AnimationCleanupProcessor;

impl AssetProcessor for AnimationCleanupProcessor {
    fn id(&self) -> &'static str {
        "builtin.processor.animation-cleanup"
    }

    fn description(&self) -> &'static str {
        "Remove redundant default setup-pose bone animation tracks"
    }

    fn process(&self, document: &mut PluginDocument, _options: &Value) -> Result<()> {
        let Some(animations) = document
            .data
            .get_mut("animations")
            .and_then(Value::as_object_mut)
        else {
            return Ok(());
        };
        for anim in animations.values_mut() {
            let Some(bones_map) = anim.get_mut("bones").and_then(Value::as_object_mut) else {
                continue;
            };
            bones_map.retain(|_, tracks| {
                let Some(track_obj) = tracks.as_object_mut() else {
                    return true;
                };
                track_obj.retain(|prop, frames_val| {
                    let Some(frames) = frames_val.as_array() else {
                        return true;
                    };
                    !is_redundant_bone_track(prop, frames)
                });
                !track_obj.is_empty()
            });
            if bones_map.is_empty() {
                if let Some(anim_obj) = anim.as_object_mut() {
                    anim_obj.remove("bones");
                }
            }
        }
        Ok(())
    }
}

/// Strips nonessential editor metadata (`export: false` attachments, mesh `edges`/`width`/`height`, bone colors).
pub struct StripNonessentialProcessor;

impl AssetProcessor for StripNonessentialProcessor {
    fn id(&self) -> &'static str {
        "builtin.processor.strip-nonessential"
    }

    fn description(&self) -> &'static str {
        "Strip nonessential editor metadata and attachments marked export=false"
    }

    fn process(&self, document: &mut PluginDocument, _options: &Value) -> Result<()> {
        if let Some(bones) = document.data.get_mut("bones").and_then(Value::as_array_mut) {
            for bone in bones {
                if let Some(obj) = bone.as_object_mut() {
                    obj.remove("color");
                }
            }
        }
        if let Some(skins) = document.data.get_mut("skins") {
            if let Some(arr) = skins.as_array_mut() {
                for skin in arr {
                    if let Some(atts) = skin.get_mut("attachments").and_then(Value::as_object_mut) {
                        strip_nonessential_slot_maps(atts);
                    }
                }
            } else if let Some(map) = skins.as_object_mut() {
                for skin_val in map.values_mut() {
                    if let Some(atts) = skin_val.as_object_mut() {
                        strip_nonessential_slot_maps(atts);
                    }
                }
            }
        }
        Ok(())
    }
}

fn strip_nonessential_slot_maps(slots: &mut Map<String, Value>) {
    for slot_val in slots.values_mut() {
        let Some(slot_map) = slot_val.as_object_mut() else {
            continue;
        };
        slot_map.retain(|_, val| val.get("export").and_then(Value::as_bool) != Some(false));
        for att in slot_map.values_mut() {
            if let Some(obj) = att.as_object_mut() {
                obj.remove("export");
                let is_mesh = matches!(
                    obj.get("type").and_then(Value::as_str),
                    Some("mesh" | "linkedmesh")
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

fn is_redundant_bone_track(prop: &str, frames: &[Value]) -> bool {
    if frames.is_empty() {
        return true;
    }
    frames.iter().all(|f| match prop {
        "rotate" => {
            f.get("value")
                .or_else(|| f.get("angle"))
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .abs()
                < 1e-4
        }
        "translate" | "shear" => {
            f.get("x").and_then(Value::as_f64).unwrap_or(0.0).abs() < 1e-4
                && f.get("y").and_then(Value::as_f64).unwrap_or(0.0).abs() < 1e-4
        }
        "translatex" | "translatey" | "shearx" | "sheary" => {
            f.get("value").and_then(Value::as_f64).unwrap_or(0.0).abs() < 1e-4
        }
        "scale" => {
            (f.get("x").and_then(Value::as_f64).unwrap_or(1.0) - 1.0).abs() < 1e-4
                && (f.get("y").and_then(Value::as_f64).unwrap_or(1.0) - 1.0).abs() < 1e-4
        }
        "scalex" | "scaley" => {
            (f.get("value").and_then(Value::as_f64).unwrap_or(1.0) - 1.0).abs() < 1e-4
        }
        _ => false,
    })
}

fn resolve_companion_atlas(path: &Path) -> Option<PathBuf> {
    let direct = path.with_extension("atlas");
    if fs::is_file(&direct) {
        return Some(direct);
    }
    let parent = path.parent()?;
    let mut atlases: Vec<PathBuf> = fs::read_dir(parent)
        .ok()?
        .into_iter()
        .filter(|e| e.is_file())
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("atlas"))
        })
        .collect();
    atlases.sort();
    // Prefer an atlas whose version can be read cleanly
    atlases.into_iter().find(|p| {
        fs::read_to_string(p).is_ok_and(|t| !atlas_io::detect_atlas_version(&t).label().is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct JsonCodec;

    impl SpineCodec for JsonCodec {
        fn id(&self) -> &'static str {
            "test-json"
        }
        fn supports_input(&self, path: &Path, _: &[u8]) -> bool {
            path.extension().is_some_and(|ext| ext == "json")
        }
        fn decode(&self, input: CodecInput<'_>) -> Result<PluginDocument> {
            let data = serde_json::from_slice(input.bytes)?;
            Ok(PluginDocument {
                source_version: Some("4.3.26".into()),
                data,
            })
        }
        fn supports_output(&self, _: &PluginDocument, format: CodecFormat) -> bool {
            format == CodecFormat::Json
        }
        fn encode(&self, document: &PluginDocument, _: CodecOutput<'_>) -> Result<Vec<u8>> {
            Ok(serde_json::to_vec(&document.data)?)
        }
    }

    struct AddMetadata;
    impl AssetProcessor for AddMetadata {
        fn id(&self) -> &'static str {
            "add-metadata"
        }
        fn process(&self, document: &mut PluginDocument, _: &Value) -> Result<()> {
            document.data["pluginMetadata"] = json!(true);
            Ok(())
        }
    }

    struct DuplicateIdProcessor;
    impl AssetProcessor for DuplicateIdProcessor {
        fn id(&self) -> &'static str {
            "test-json"
        }
        fn process(&self, _: &mut PluginDocument, _: &Value) -> Result<()> {
            Ok(())
        }
    }

    struct JsonExporter;
    impl SpineExporter for JsonExporter {
        fn id(&self) -> &'static str {
            "json-exporter"
        }
        fn supports(&self, request: &ExportRequest<'_>, _: &PluginDocument) -> bool {
            request.format == CodecFormat::Json
        }
        fn export(&self, context: ExportContext<'_>) -> Result<Vec<PathBuf>> {
            let path = context.request.output_dir.join("export.json");
            std::fs::write(&path, serde_json::to_vec(&context.document.data)?)?;
            Ok(vec![path])
        }
    }

    #[test]
    fn registry_dispatches_codec_processor_and_exporter() {
        let mut registry = PluginRegistry::new();
        registry.register_codec(JsonCodec).unwrap();
        registry.register_processor(AddMetadata).unwrap();
        registry.register_exporter(JsonExporter).unwrap();

        let path = Path::new("asset.json");
        let mut doc = registry.decode(path, br#"{"bones":[]}"#).unwrap();
        assert_eq!(doc.source_version.as_deref(), Some("4.3.26"));
        registry
            .process("add-metadata", &mut doc, &Value::Null)
            .unwrap();
        assert_eq!(doc.data["pluginMetadata"], true);
        assert_eq!(
            registry.encode(&doc, CodecFormat::Json, path).unwrap(),
            serde_json::to_vec(&doc.data).unwrap()
        );

        let output = tempfile::tempdir().unwrap();
        let written = registry
            .export(
                &doc,
                ExportRequest {
                    output_dir: output.path(),
                    format: CodecFormat::Json,
                    target_version: doc.source_version.as_deref(),
                },
            )
            .unwrap();
        assert_eq!(written, vec![output.path().join("export.json")]);
        assert_eq!(registry.codec_ids().collect::<Vec<_>>(), vec!["test-json"]);
        assert_eq!(
            registry.exporter_ids().collect::<Vec<_>>(),
            vec!["json-exporter"]
        );
        assert_eq!(
            registry.processor_ids().collect::<Vec<_>>(),
            vec!["add-metadata"]
        );
    }

    #[test]
    fn registry_rejects_duplicate_ids_and_reports_unsupported_input() {
        let mut registry = PluginRegistry::new();
        registry.register_codec(JsonCodec).unwrap();
        assert!(registry.register_processor(DuplicateIdProcessor).is_err());
        assert!(registry.decode(Path::new("asset.skel"), b"binary").is_err());
    }

    #[test]
    fn builtin_plugins_decode_process_pipeline_and_export_43_binary_and_json() {
        let mut registry = PluginRegistry::with_builtin_plugins();
        assert!(registry.list_plugins().len() >= 10);

        let raw_json = br#"{
            "skeleton": { "spine": "4.3.26", "width": 100, "height": 100 },
            "bones": [
                { "name": "root", "color": "ff0000ff" },
                { "name": "arm", "parent": "root", "length": 40, "x": 10, "y": 20 }
            ],
            "slots": [
                { "name": "s1", "bone": "arm", "attachment": "img1" }
            ],
            "skins": [
                {
                    "name": "default",
                    "attachments": {
                        "s1": {
                            "img1": { "width": 32, "height": 32 },
                            "hidden_att": { "width": 16, "height": 16, "export": false }
                        }
                    }
                }
            ],
            "animations": {
                "idle": {
                    "bones": {
                        "arm": { "rotate": [{ "value": 0.0 }], "translatex": [{ "value": 12.0 }] }
                    }
                }
            }
        }"#;

        let mut doc = registry.decode(Path::new("hero.json"), raw_json).unwrap();
        assert_eq!(doc.spine_version(), SpineVersion::V43);

        // Run chained built-in processor pipeline: validate -> scale(0.5) -> cleanup -> strip-nonessential
        registry
            .process_pipeline(
                &[
                    ("builtin.processor.validate", Value::Null),
                    ("builtin.processor.scale", json!({ "factor": 0.5 })),
                    ("builtin.processor.animation-cleanup", Value::Null),
                    ("builtin.processor.strip-nonessential", Value::Null),
                ],
                &mut doc,
            )
            .unwrap();

        let spine_doc = doc.to_spine_document();
        assert!((spine_doc.bones()[1].length - 20.0).abs() < 1e-3);
        assert!((spine_doc.bones()[1].x - 5.0).abs() < 1e-3);
        // Redundant zero rotate track removed, non-zero translatex kept
        assert!(doc.data["animations"]["idle"]["bones"]["arm"]
            .get("rotate")
            .is_none());
        assert!(doc.data["animations"]["idle"]["bones"]["arm"]
            .get("translatex")
            .is_some());
        // export:false attachment stripped & bone color stripped
        assert!(doc.data["skins"][0]["attachments"]["s1"]
            .get("hidden_att")
            .is_none());
        assert!(doc.data["bones"][0].get("color").is_none());

        // Export 4.3 binary through built-in exporter and decode it back through built-in 4.3 binary codec
        let out_dir = tempfile::tempdir().unwrap();
        let files = registry
            .export(
                &doc,
                ExportRequest {
                    output_dir: out_dir.path(),
                    format: CodecFormat::Binary,
                    target_version: Some("4.3.26"),
                },
            )
            .unwrap();
        assert_eq!(files.len(), 1);
        let reloaded = registry.decode_file(&files[0]).unwrap();
        assert_eq!(reloaded.spine_version(), SpineVersion::V43);
        assert!((reloaded.to_spine_document().bones()[1].length - 20.0).abs() < 1e-2);

        // Register a front override processor/exporter to prove extensibility over built-ins
        registry.register_exporter_front(JsonExporter).unwrap();
        let override_files = registry
            .export(
                &doc,
                ExportRequest {
                    output_dir: out_dir.path(),
                    format: CodecFormat::Json,
                    target_version: Some("4.3.26"),
                },
            )
            .unwrap();
        assert_eq!(override_files, vec![out_dir.path().join("export.json")]);
    }
}
