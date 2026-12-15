// build.rs – generates web bundle alongside gui and invokes tauri_build when building desktop GUI.
// Pure Rust build: zero C/C++ compiler or Esoteric Software runtime dependencies.
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    // Skip desktop/web bundling when cross-compiling the core library to wasm32.
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());

    if env::var_os("CARGO_FEATURE_GUI").is_some() || env::var_os("CARGO_FEATURE_WEB").is_some() {
        generate_web_build(&manifest_dir);
    }

    if env::var_os("CARGO_FEATURE_GUI").is_some() {
        tauri_build::build();
    }
}

fn write_if_changed(path: &Path, bytes: &[u8]) {
    if let Ok(existing) = fs::read(path) {
        if existing == bytes {
            return;
        }
    }
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::write(path, bytes).expect("Failed to write web build asset");
}

fn resolve_profile_dir() -> Option<PathBuf> {
    let out_dir = PathBuf::from(env::var_os("OUT_DIR")?);
    for ancestor in out_dir.ancestors() {
        if ancestor.file_name().and_then(|n| n.to_str()) == Some("build") {
            return ancestor.parent().map(Path::to_path_buf);
        }
    }
    None
}

fn generate_web_build(manifest_dir: &Path) {
    let gui_dir = manifest_dir.join("gui");
    let files = [
        "index.html",
        "styles.css",
        "app.js",
        "gpu-renderer.js",
        "web-bridge.js",
        "web-standalone.js",
        "icon.ico",
    ];

    let mut outputs = vec![manifest_dir.join("web")];
    if let Some(profile_dir) = resolve_profile_dir() {
        outputs.push(profile_dir.join("web"));
    }

    let launch_bat = b"@echo off\r\nset SCRIPT_DIR=%~dp0\r\nif exist \"%SCRIPT_DIR%..\\spine_toolkit_web.exe\" (\r\n  \"%SCRIPT_DIR%..\\spine_toolkit_web.exe\" --web-dir \"%SCRIPT_DIR%\" %*\r\n  exit /b %errorlevel%\r\n)\r\nif exist \"%SCRIPT_DIR%..\\spine_toolkit_gui.exe\" (\r\n  \"%SCRIPT_DIR%..\\spine_toolkit_gui.exe\" --web --web-dir \"%SCRIPT_DIR%\" %*\r\n  exit /b %errorlevel%\r\n)\r\nif exist \"%SCRIPT_DIR%..\\target\\debug\\spine_toolkit_web.exe\" (\r\n  \"%SCRIPT_DIR%..\\target\\debug\\spine_toolkit_web.exe\" --web-dir \"%SCRIPT_DIR%\" %*\r\n  exit /b %errorlevel%\r\n)\r\npython -m http.server 8765 --directory \"%SCRIPT_DIR%\"\r\n";

    for name in &files {
        let src = gui_dir.join(name);
        println!("cargo:rerun-if-changed={}", src.display());
        let data = if *name == "index.html" {
            let html = fs::read_to_string(&src).expect("Failed to read gui/index.html");
            html.replace(
                "<span id=\"envVersionTag\" class=\"version-tag\">DESKTOP</span>",
                "<span id=\"envVersionTag\" class=\"version-tag\">WEB</span>",
            )
            .replace(
                "<title>Spine Export Data Editor</title>",
                "<title>Spine Export Data Editor (Web)</title>",
            )
            .into_bytes()
        } else {
            fs::read(&src).unwrap_or_else(|e| panic!("Failed to read {}: {e}", src.display()))
        };
        for out_dir in &outputs {
            write_if_changed(&out_dir.join(name), &data);
        }
    }

    let wasm_src = gui_dir.join("spine_toolkit.wasm");
    println!("cargo:rerun-if-changed={}", wasm_src.display());
    if let Ok(wasm_bytes) = fs::read(&wasm_src) {
        for out_dir in &outputs {
            write_if_changed(&out_dir.join("spine_toolkit.wasm"), &wasm_bytes);
        }
    }

    for out_dir in &outputs {
        write_if_changed(&out_dir.join("start-web.bat"), launch_bat);
    }
}
