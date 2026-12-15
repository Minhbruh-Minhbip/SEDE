//! Cross-platform filesystem and OS helpers.
//!
//! - On native targets (`not(target_arch = "wasm32")`): zero-overhead pass-through to `std::fs`,
//!   `std::env::temp_dir`, `std::process::id`, and `std::time::SystemTime`.
//! - On `wasm32`: backed by an in-memory virtual filesystem (`VFS`) populated by the browser shell
//!   (File System Access API / `<input type="file">` / Drag-and-Drop) and drained after exports so
//!   the browser can save or download the generated files.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct VfsDirEntry {
    path: PathBuf,
    is_dir: bool,
    is_file: bool,
}

impl VfsDirEntry {
    pub fn path(&self) -> PathBuf {
        self.path.clone()
    }

    pub fn file_name(&self) -> OsString {
        self.path
            .file_name()
            .map(OsString::from)
            .unwrap_or_default()
    }

    pub fn is_dir(&self) -> bool {
        self.is_dir
    }

    pub fn is_file(&self) -> bool {
        self.is_file
    }
}

#[cfg(any(target_arch = "wasm32", test))]
pub mod mem_vfs {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::{Mutex, OnceLock};

    #[derive(Default)]
    struct VfsState {
        files: BTreeMap<String, Vec<u8>>,
        dirs: BTreeSet<String>,
        exports: Vec<String>,
    }

    fn state() -> &'static Mutex<VfsState> {
        static VFS: OnceLock<Mutex<VfsState>> = OnceLock::new();
        VFS.get_or_init(|| Mutex::new(VfsState::default()))
    }

    /// Normalize a virtual path (preserving optional `scheme://` prefix such as `mem://`).
    pub fn normalize_path_str(raw: &str) -> String {
        let replaced = raw.trim().replace('\\', "/");
        let (scheme, rest) = if let Some(idx) = replaced.find("://") {
            (&replaced[..idx + 3], &replaced[idx + 3..])
        } else if let Some(stripped) = replaced.strip_prefix('/') {
            ("/", stripped)
        } else {
            ("", replaced.as_str())
        };

        let mut parts: Vec<&str> = Vec::new();
        for seg in rest.split('/') {
            if seg.is_empty() || seg == "." {
                continue;
            }
            if seg == ".." {
                if !parts.is_empty() {
                    parts.pop();
                }
            } else {
                parts.push(seg);
            }
        }
        if scheme.is_empty() {
            parts.join("/")
        } else if scheme == "/" {
            if parts.is_empty() {
                "/".to_owned()
            } else {
                format!("/{}", parts.join("/"))
            }
        } else {
            format!("{scheme}{}", parts.join("/"))
        }
    }

    pub fn normalize_path(path: &Path) -> String {
        normalize_path_str(&path.to_string_lossy())
    }

    fn register_ancestors(dirs: &mut BTreeSet<String>, norm_file_or_dir: &str, include_self: bool) {
        if include_self && !norm_file_or_dir.is_empty() {
            dirs.insert(norm_file_or_dir.to_owned());
        }
        let mut cur = norm_file_or_dir;
        let min_len = cur.find("://").map(|i| i + 3).unwrap_or(0);
        while let Some(pos) = cur.rfind('/') {
            if pos < min_len {
                break;
            }
            let parent = if pos == 0 { "/" } else { &cur[..pos] };
            if parent.is_empty() || parent.ends_with("://") {
                break;
            }
            dirs.insert(parent.to_owned());
            if pos == 0 {
                break;
            }
            cur = parent;
        }
    }

    fn is_tmp_path(norm: &str) -> bool {
        let base = norm.rsplit('/').next().unwrap_or(norm);
        norm == "/__tmp__"
            || norm.starts_with("/__tmp__/")
            || base.starts_with(".spine-toolkit-tmp-")
    }

    pub fn put_file(path: &str, bytes: Vec<u8>) {
        let norm = normalize_path_str(path);
        if norm.is_empty() {
            return;
        }
        if let Ok(mut guard) = state().lock() {
            register_ancestors(&mut guard.dirs, &norm, false);
            guard.files.insert(norm, bytes);
        }
    }

    pub fn mkdir(path: &str) {
        let norm = normalize_path_str(path);
        if norm.is_empty() {
            return;
        }
        if let Ok(mut guard) = state().lock() {
            register_ancestors(&mut guard.dirs, &norm, true);
        }
    }

    pub fn clear_all() {
        if let Ok(mut guard) = state().lock() {
            guard.files.clear();
            guard.dirs.clear();
            guard.exports.clear();
        }
    }

    pub fn clear_exports() {
        if let Ok(mut guard) = state().lock() {
            guard.exports.clear();
        }
    }

    pub fn take_exports() -> Vec<String> {
        if let Ok(mut guard) = state().lock() {
            let drained = std::mem::take(&mut guard.exports);
            let mut seen = BTreeSet::new();
            let mut out = Vec::new();
            for p in drained {
                if guard.files.contains_key(&p) && seen.insert(p.clone()) {
                    out.push(p);
                }
            }
            out
        } else {
            Vec::new()
        }
    }

    pub fn get_file(path: &str) -> Option<Vec<u8>> {
        let norm = normalize_path_str(path);
        let guard = state().lock().ok()?;
        if let Some(bytes) = guard.files.get(&norm) {
            return Some(bytes.clone());
        }
        // Case-insensitive fallback within the same directory (Windows/Spine asset paths)
        let lower = norm.to_ascii_lowercase();
        guard
            .files
            .iter()
            .find(|(k, _)| k.to_ascii_lowercase() == lower)
            .map(|(_, v)| v.clone())
    }

    pub fn read(path: &Path) -> io::Result<Vec<u8>> {
        let norm = normalize_path(path);
        get_file(&norm).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("Virtual file not found: {}", path.display()),
            )
        })
    }

    pub fn read_to_string(path: &Path) -> io::Result<String> {
        let bytes = read(path)?;
        String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
    }

    pub fn write(path: &Path, contents: &[u8]) -> io::Result<()> {
        let norm = normalize_path(path);
        if norm.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Cannot write to empty path",
            ));
        }
        let mut guard = state()
            .lock()
            .map_err(|_| io::Error::other("VFS lock poisoned"))?;
        register_ancestors(&mut guard.dirs, &norm, false);
        guard.files.insert(norm.clone(), contents.to_vec());
        if !is_tmp_path(&norm) && !guard.exports.contains(&norm) {
            guard.exports.push(norm);
        }
        Ok(())
    }

    pub fn copy(from: &Path, to: &Path) -> io::Result<u64> {
        let data = read(from)?;
        let len = data.len() as u64;
        write(to, &data)?;
        Ok(len)
    }

    pub fn create_dir_all(path: &Path) -> io::Result<()> {
        let norm = normalize_path(path);
        if !norm.is_empty() {
            let mut guard = state()
                .lock()
                .map_err(|_| io::Error::other("VFS lock poisoned"))?;
            register_ancestors(&mut guard.dirs, &norm, true);
        }
        Ok(())
    }

    pub fn remove_file(path: &Path) -> io::Result<()> {
        let norm = normalize_path(path);
        let mut guard = state()
            .lock()
            .map_err(|_| io::Error::other("VFS lock poisoned"))?;
        guard.exports.retain(|p| p != &norm);
        if guard.files.remove(&norm).is_some() {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Virtual file not found: {}", path.display()),
            ))
        }
    }

    pub fn remove_dir_all(path: &Path) -> io::Result<()> {
        let norm = normalize_path(path);
        let prefix = if norm.ends_with('/') {
            norm.clone()
        } else {
            format!("{norm}/")
        };
        let mut guard = state()
            .lock()
            .map_err(|_| io::Error::other("VFS lock poisoned"))?;
        guard
            .files
            .retain(|k, _| k != &norm && !k.starts_with(&prefix));
        guard.dirs.retain(|k| k != &norm && !k.starts_with(&prefix));
        guard
            .exports
            .retain(|k| k != &norm && !k.starts_with(&prefix));
        Ok(())
    }

    pub fn is_file(path: &Path) -> bool {
        let norm = normalize_path(path);
        let Ok(guard) = state().lock() else {
            return false;
        };
        if guard.files.contains_key(&norm) {
            return true;
        }
        let lower = norm.to_ascii_lowercase();
        guard.files.keys().any(|k| k.to_ascii_lowercase() == lower)
    }

    pub fn is_dir(path: &Path) -> bool {
        let norm = normalize_path(path);
        if norm.is_empty() {
            return false;
        }
        let Ok(guard) = state().lock() else {
            return false;
        };
        if guard.dirs.contains(&norm) {
            return true;
        }
        let prefix = if norm.ends_with('/') {
            norm.clone()
        } else {
            format!("{norm}/")
        };
        guard.files.keys().any(|k| k.starts_with(&prefix))
    }

    pub fn exists(path: &Path) -> bool {
        is_file(path) || is_dir(path)
    }

    pub fn read_dir(path: &Path) -> io::Result<Vec<VfsDirEntry>> {
        let norm = normalize_path(path);
        let prefix = if norm.is_empty() {
            String::new()
        } else if norm.ends_with('/') {
            norm.clone()
        } else {
            format!("{norm}/")
        };
        let guard = state()
            .lock()
            .map_err(|_| io::Error::other("VFS lock poisoned"))?;
        if !norm.is_empty()
            && !guard.dirs.contains(&norm)
            && !guard.files.keys().any(|k| k.starts_with(&prefix))
        {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Virtual directory not found: {}", path.display()),
            ));
        }

        let mut seen_dirs = BTreeSet::new();
        let mut entries = Vec::new();
        for fpath in guard.files.keys() {
            let Some(rest) = fpath.strip_prefix(&prefix) else {
                continue;
            };
            if rest.is_empty() {
                continue;
            }
            if let Some(slash) = rest.find('/') {
                let child_dir = format!("{prefix}{}", &rest[..slash]);
                if seen_dirs.insert(child_dir.clone()) {
                    entries.push(VfsDirEntry {
                        path: PathBuf::from(child_dir),
                        is_dir: true,
                        is_file: false,
                    });
                }
            } else {
                entries.push(VfsDirEntry {
                    path: PathBuf::from(fpath),
                    is_dir: false,
                    is_file: true,
                });
            }
        }
        for dpath in &guard.dirs {
            let Some(rest) = dpath.strip_prefix(&prefix) else {
                continue;
            };
            if !rest.is_empty() && !rest.contains('/') && seen_dirs.insert(dpath.clone()) {
                entries.push(VfsDirEntry {
                    path: PathBuf::from(dpath),
                    is_dir: true,
                    is_file: false,
                });
            }
        }
        Ok(entries)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    std::fs::read(path)
}

#[cfg(target_arch = "wasm32")]
pub fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    mem_vfs::read(path.as_ref())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    std::fs::read_to_string(path)
}

#[cfg(target_arch = "wasm32")]
pub fn read_to_string(path: impl AsRef<Path>) -> io::Result<String> {
    mem_vfs::read_to_string(path.as_ref())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    std::fs::write(path, contents)
}

#[cfg(target_arch = "wasm32")]
pub fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    mem_vfs::write(path.as_ref(), contents.as_ref())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    std::fs::copy(from, to)
}

#[cfg(target_arch = "wasm32")]
pub fn copy(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<u64> {
    mem_vfs::copy(from.as_ref(), to.as_ref())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

#[cfg(target_arch = "wasm32")]
pub fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    mem_vfs::create_dir_all(path.as_ref())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    std::fs::remove_file(path)
}

#[cfg(target_arch = "wasm32")]
pub fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    mem_vfs::remove_file(path.as_ref())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    std::fs::remove_dir_all(path)
}

#[cfg(target_arch = "wasm32")]
pub fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    mem_vfs::remove_dir_all(path.as_ref())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn is_file(path: impl AsRef<Path>) -> bool {
    path.as_ref().is_file()
}

#[cfg(target_arch = "wasm32")]
pub fn is_file(path: impl AsRef<Path>) -> bool {
    mem_vfs::is_file(path.as_ref())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn is_dir(path: impl AsRef<Path>) -> bool {
    path.as_ref().is_dir()
}

#[cfg(target_arch = "wasm32")]
pub fn is_dir(path: impl AsRef<Path>) -> bool {
    mem_vfs::is_dir(path.as_ref())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn exists(path: impl AsRef<Path>) -> bool {
    path.as_ref().exists()
}

#[cfg(target_arch = "wasm32")]
pub fn exists(path: impl AsRef<Path>) -> bool {
    mem_vfs::exists(path.as_ref())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn read_dir(path: impl AsRef<Path>) -> io::Result<Vec<VfsDirEntry>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let p = entry.path();
        let ft = entry.file_type().ok();
        let is_dir = ft.map(|t| t.is_dir()).unwrap_or_else(|| p.is_dir());
        let is_file = ft.map(|t| t.is_file()).unwrap_or_else(|| p.is_file());
        out.push(VfsDirEntry {
            path: p,
            is_dir,
            is_file,
        });
    }
    Ok(out)
}

#[cfg(target_arch = "wasm32")]
pub fn read_dir(path: impl AsRef<Path>) -> io::Result<Vec<VfsDirEntry>> {
    mem_vfs::read_dir(path.as_ref())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn temp_dir() -> PathBuf {
    std::env::temp_dir()
}

#[cfg(target_arch = "wasm32")]
pub fn temp_dir() -> PathBuf {
    PathBuf::from("/__tmp__")
}

#[cfg(not(target_arch = "wasm32"))]
pub fn process_id() -> u32 {
    std::process::id()
}

#[cfg(target_arch = "wasm32")]
pub fn process_id() -> u32 {
    1
}

#[cfg(not(target_arch = "wasm32"))]
pub fn unix_timestamp_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(target_arch = "wasm32")]
pub fn unix_timestamp_secs() -> u64 {
    #[link(wasm_import_module = "env")]
    extern "C" {
        fn js_now_ms() -> f64;
    }
    let ms = unsafe { js_now_ms() };
    if ms.is_finite() && ms > 0.0 {
        (ms / 1000.0) as u64
    } else {
        0
    }
}

/// Read at most `max_len` leading bytes from a file (avoids loading multi-MB files for header checks).
#[cfg(not(target_arch = "wasm32"))]
pub fn read_prefix(path: impl AsRef<Path>, max_len: usize) -> io::Result<Vec<u8>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut buf = vec![0u8; max_len];
    let mut total = 0usize;
    while total < buf.len() {
        match file.read(&mut buf[total..])? {
            0 => break,
            n => total += n,
        }
    }
    buf.truncate(total);
    Ok(buf)
}

#[cfg(target_arch = "wasm32")]
pub fn read_prefix(path: impl AsRef<Path>, max_len: usize) -> io::Result<Vec<u8>> {
    let mut bytes = mem_vfs::read(path.as_ref())?;
    bytes.truncate(max_len);
    Ok(bytes)
}

/// Inspect image `(width, height)` without decoding pixels.
#[cfg(not(target_arch = "wasm32"))]
pub fn image_dimensions(path: impl AsRef<Path>) -> Result<(u32, u32), String> {
    image::image_dimensions(path.as_ref()).map_err(|e| e.to_string())
}

#[cfg(target_arch = "wasm32")]
pub fn image_dimensions(path: impl AsRef<Path>) -> Result<(u32, u32), String> {
    let bytes = read(path.as_ref()).map_err(|e| e.to_string())?;
    image::ImageReader::new(io::Cursor::new(&bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_dimensions()
        .map_err(|e| e.to_string())
}

/// Decode an image file via `vfs` (works on both native disk and Wasm in-memory VFS).
pub fn open_image(path: impl AsRef<Path>) -> Result<image::DynamicImage, String> {
    let bytes = read(path.as_ref()).map_err(|e| e.to_string())?;
    image::load_from_memory(&bytes).map_err(|e| e.to_string())
}

/// Encode an `RgbaImage` as PNG and write it via `vfs`.
pub fn save_png(path: impl AsRef<Path>, img: &image::RgbaImage) -> Result<(), String> {
    let mut encoded = io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(img.clone())
        .write_to(&mut encoded, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    write(path.as_ref(), encoded.into_inner()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::mem_vfs;
    use std::path::Path;

    #[test]
    fn mem_vfs_handles_schemes_relative_paths_dirs_and_exports() {
        mem_vfs::clear_all();
        mem_vfs::put_file("mem://hero/hero.atlas", b"hero.png\n".to_vec());
        mem_vfs::put_file("mem://hero/sub/hero.png", vec![1, 2, 3]);

        assert!(mem_vfs::is_dir(Path::new("mem://hero")));
        assert!(mem_vfs::is_dir(Path::new("mem://hero/sub")));
        assert!(mem_vfs::is_file(Path::new("mem://hero/hero.atlas")));
        assert!(mem_vfs::is_file(Path::new("mem://hero/sub/../hero.atlas")));

        let entries = mem_vfs::read_dir(Path::new("mem://hero")).unwrap();
        assert_eq!(entries.len(), 2);

        // Writing outside /__tmp__ records in exports; /__tmp__ does not
        mem_vfs::write(Path::new("/__tmp__/scratch.atlas"), b"tmp").unwrap();
        mem_vfs::write(Path::new("mem://out/result.html"), b"<html></html>").unwrap();
        let exports = mem_vfs::take_exports();
        assert_eq!(exports, vec!["mem://out/result.html".to_owned()]);

        mem_vfs::remove_dir_all(Path::new("/__tmp__")).unwrap();
        assert!(!mem_vfs::exists(Path::new("/__tmp__/scratch.atlas")));
        mem_vfs::clear_all();
    }
}
