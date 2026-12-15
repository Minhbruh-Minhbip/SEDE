//! Zero-dependency `wasm32-unknown-unknown` C-ABI entrypoint exposing the full
//! Rust `spine_toolkit` backend (`app_backend::dispatch_command` + in-memory VFS)
//! to the existing HTML/CSS/JS frontend.

use crate::app_backend::{dispatch_command, GuiSession};
use crate::vfs::mem_vfs;
use std::alloc::{alloc, dealloc, Layout};
use std::path::Path;
use std::slice;
use std::sync::{Mutex, OnceLock};

#[link(wasm_import_module = "env")]
extern "C" {
    fn js_console_error(ptr: *const u8, len: usize);
}

#[derive(Default)]
struct LastResult {
    bytes: Vec<u8>,
    is_err: bool,
}

fn session_state() -> &'static Mutex<GuiSession> {
    static SESSION: OnceLock<Mutex<GuiSession>> = OnceLock::new();
    SESSION.get_or_init(|| Mutex::new(GuiSession::default()))
}

fn last_result() -> &'static Mutex<LastResult> {
    static RESULT: OnceLock<Mutex<LastResult>> = OnceLock::new();
    RESULT.get_or_init(|| Mutex::new(LastResult::default()))
}

fn set_ok_bytes(bytes: Vec<u8>) -> i32 {
    if let Ok(mut res) = last_result().lock() {
        res.bytes = bytes;
        res.is_err = false;
    }
    0
}

fn set_err_str(msg: &str) -> i32 {
    if let Ok(mut res) = last_result().lock() {
        res.bytes = msg.as_bytes().to_vec();
        res.is_err = true;
    }
    1
}

unsafe fn read_utf8_arg<'a>(ptr: *const u8, len: usize) -> Result<&'a str, String> {
    if len == 0 {
        return Ok("");
    }
    if ptr.is_null() {
        return Err("Null pointer passed to Wasm ABI".to_owned());
    }
    let slice = slice::from_raw_parts(ptr, len);
    std::str::from_utf8(slice).map_err(|e| format!("Invalid UTF-8 passed to Wasm ABI: {e}"))
}

/// Initialize the Wasm core runtime and install a browser console panic hook.
#[no_mangle]
pub extern "C" fn wasm_init() {
    static INIT: OnceLock<()> = OnceLock::new();
    INIT.get_or_init(|| {
        std::panic::set_hook(Box::new(|info| {
            let msg = format!("[spine_toolkit.wasm panic] {info}");
            unsafe {
                js_console_error(msg.as_ptr(), msg.len());
            }
        }));
        let _ = session_state();
        let _ = last_result();
    });
}

/// Allocate `len` bytes in Wasm linear memory so JS can write UTF-8 / binary payloads.
#[no_mangle]
pub extern "C" fn wasm_alloc(len: usize) -> *mut u8 {
    let size = len.max(1);
    let Ok(layout) = Layout::from_size_align(size, 1) else {
        return std::ptr::null_mut();
    };
    unsafe { alloc(layout) }
}

/// Free a buffer previously allocated via [`wasm_alloc`].
///
/// # Safety
/// `ptr` must have been returned by `wasm_alloc(len)` and not already freed.
#[no_mangle]
pub unsafe extern "C" fn wasm_dealloc(ptr: *mut u8, len: usize) {
    if ptr.is_null() {
        return;
    }
    let size = len.max(1);
    if let Ok(layout) = Layout::from_size_align(size, 1) {
        dealloc(ptr, layout);
    }
}

#[no_mangle]
pub extern "C" fn wasm_result_ptr() -> *const u8 {
    last_result()
        .lock()
        .map(|r| r.bytes.as_ptr())
        .unwrap_or(std::ptr::null())
}

#[no_mangle]
pub extern "C" fn wasm_result_len() -> usize {
    last_result().lock().map(|r| r.bytes.len()).unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn wasm_result_is_err() -> i32 {
    last_result()
        .lock()
        .map(|r| i32::from(r.is_err))
        .unwrap_or(1)
}

/// Insert or overwrite a file in the in-memory VFS.
///
/// # Safety
/// `path_ptr`/`data_ptr` must be valid for `path_len`/`data_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn wasm_vfs_put(
    path_ptr: *const u8,
    path_len: usize,
    data_ptr: *const u8,
    data_len: usize,
) -> i32 {
    let path = match read_utf8_arg(path_ptr, path_len) {
        Ok(s) => s,
        Err(e) => return set_err_str(&e),
    };
    let bytes = if data_len == 0 || data_ptr.is_null() {
        Vec::new()
    } else {
        slice::from_raw_parts(data_ptr, data_len).to_vec()
    };
    mem_vfs::put_file(path, bytes);
    set_ok_bytes(Vec::new())
}

/// Register a virtual directory path in the in-memory VFS.
///
/// # Safety
/// `path_ptr` must be valid for `path_len` UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn wasm_vfs_mkdir(path_ptr: *const u8, path_len: usize) -> i32 {
    let path = match read_utf8_arg(path_ptr, path_len) {
        Ok(s) => s,
        Err(e) => return set_err_str(&e),
    };
    mem_vfs::mkdir(path);
    set_ok_bytes(Vec::new())
}

/// Remove a file or directory tree from the in-memory VFS.
///
/// # Safety
/// `path_ptr` must be valid for `path_len` UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn wasm_vfs_remove(path_ptr: *const u8, path_len: usize) -> i32 {
    let path = match read_utf8_arg(path_ptr, path_len) {
        Ok(s) => s,
        Err(e) => return set_err_str(&e),
    };
    let p = Path::new(path);
    if mem_vfs::is_file(p) {
        let _ = mem_vfs::remove_file(p);
    } else {
        let _ = mem_vfs::remove_dir_all(p);
    }
    set_ok_bytes(Vec::new())
}

/// Clear all virtual files and reset the loaded Spine session.
#[no_mangle]
pub extern "C" fn wasm_vfs_clear() {
    mem_vfs::clear_all();
    if let Ok(mut s) = session_state().lock() {
        *s = GuiSession::default();
    }
}

/// Clear the list of pending exported file paths recorded by VFS writes.
#[no_mangle]
pub extern "C" fn wasm_vfs_clear_exports() {
    mem_vfs::clear_exports();
}

/// Drain the list of exported file paths written since the last call as a JSON array in `LAST_RESULT`.
#[no_mangle]
pub extern "C" fn wasm_vfs_take_exports() -> i32 {
    let paths = mem_vfs::take_exports();
    match serde_json::to_vec(&paths) {
        Ok(bytes) => set_ok_bytes(bytes),
        Err(e) => set_err_str(&format!("Failed to serialize export list: {e}")),
    }
}

/// Read raw bytes of a file from the in-memory VFS into `LAST_RESULT`.
///
/// # Safety
/// `path_ptr` must be valid for `path_len` UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn wasm_vfs_read(path_ptr: *const u8, path_len: usize) -> i32 {
    let path = match read_utf8_arg(path_ptr, path_len) {
        Ok(s) => s,
        Err(e) => return set_err_str(&e),
    };
    match mem_vfs::get_file(path) {
        Some(bytes) => set_ok_bytes(bytes),
        None => set_err_str(&format!("Virtual file not found: {path}")),
    }
}

/// Invoke any backend command (`app_backend::dispatch_command`) with JSON arguments.
/// Writes UTF-8 JSON response (or UTF-8 error message) into `LAST_RESULT`.
///
/// # Safety
/// `cmd_ptr`/`args_ptr` must be valid for `cmd_len`/`args_len` UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn wasm_invoke(
    cmd_ptr: *const u8,
    cmd_len: usize,
    args_ptr: *const u8,
    args_len: usize,
) -> i32 {
    let cmd = match read_utf8_arg(cmd_ptr, cmd_len) {
        Ok(s) => s,
        Err(e) => return set_err_str(&e),
    };
    let args_str = match read_utf8_arg(args_ptr, args_len) {
        Ok(s) => s,
        Err(e) => return set_err_str(&e),
    };
    let args_val: serde_json::Value = if args_str.trim().is_empty() {
        serde_json::json!({})
    } else {
        match serde_json::from_str(args_str) {
            Ok(v) => v,
            Err(e) => return set_err_str(&format!("Invalid JSON arguments for `{cmd}`: {e}")),
        }
    };

    match dispatch_command(session_state(), cmd, args_val) {
        Ok(val) => match serde_json::to_vec(&val) {
            Ok(bytes) => set_ok_bytes(bytes),
            Err(e) => set_err_str(&format!("Failed to serialize response for `{cmd}`: {e}")),
        },
        Err(err) => set_err_str(&err),
    }
}
