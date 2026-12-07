// build.rs – compiles spine-cpp into a static library, generates web bundle alongside gui, and optionally runs bindgen
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());

    if env::var_os("CARGO_FEATURE_GUI").is_some() || env::var_os("CARGO_FEATURE_WEB").is_some() {
        generate_web_build(&manifest_dir);
    }

    if env::var_os("CARGO_FEATURE_GUI").is_some() {
        tauri_build::build();
    }
    let spine_cpp_src = manifest_dir
        .join("spine_godot")
        .join("spine-cpp")
        .join("src")
        .join("spine");
    let spine_cpp_inc = manifest_dir
        .join("spine_godot")
        .join("spine-cpp")
        .join("include");
    let wrapper_src = manifest_dir.join("src").join("spine_wrapper.cpp");
    let spine41_cpp_src = manifest_dir
        .join("spine-4.1-godot")
        .join("spine-cpp")
        .join("src")
        .join("spine");
    let spine41_cpp_inc = manifest_dir
        .join("spine-4.1-godot")
        .join("spine-cpp")
        .join("include");
    let wrapper41_src = manifest_dir.join("src").join("spine41_wrapper.cpp");

    // ── 1. Compile all spine-cpp .cpp files + our C++ wrapper ──────────────
    let cpp_sources: Vec<PathBuf> = glob::glob(spine_cpp_src.join("*.cpp").to_str().unwrap())
        .expect("glob failed")
        .filter_map(|e| e.ok())
        .collect();

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .std("c++14")
        .include(&spine_cpp_inc)
        .file(&wrapper_src)
        // tell spine-cpp it is NOT being built inside Godot / UE4
        .define("SPINE_COCOS2DX_NORMAL", None);

    for src in &cpp_sources {
        build.file(src);
    }

    build.compile("spine_runtime");

    let spine41_sources: Vec<PathBuf> = glob::glob(spine41_cpp_src.join("*.cpp").to_str().unwrap())
        .expect("Spine 4.1 source glob failed")
        .filter_map(|entry| entry.ok())
        .collect();

    let mut build41 = cc::Build::new();
    build41
        .cpp(true)
        .std("c++14")
        .include(&spine41_cpp_inc)
        .file(&wrapper41_src)
        .define("SPINE_COCOS2DX_NORMAL", None);

    for src in &spine41_sources {
        build41.file(src);
    }

    build41.compile("spine_runtime_41");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rustc-link-lib=ole32");
        println!("cargo:rustc-link-lib=shell32");
        println!("cargo:rustc-link-lib=uuid");
    }

    // `cc::Build::compile` already emits `spine_runtime` before `stdc++`;
    // re-emitting `spine_runtime` afterwards reverses GNU ld link order.
    println!("cargo:rerun-if-changed=src/spine_wrapper.cpp");
    println!("cargo:rerun-if-changed=src/spine_wrapper.h");
    println!("cargo:rerun-if-changed=src/spine41_wrapper.cpp");
    println!("cargo:rerun-if-changed=src/spine41_wrapper.h");
    println!("cargo:rerun-if-changed=spine_godot/spine-cpp/include/spine/BoneData.h");
    let spine41_headers: Vec<PathBuf> =
        glob::glob(spine41_cpp_inc.join("spine").join("*.h").to_str().unwrap())
            .expect("Spine 4.1 header glob failed")
            .filter_map(|entry| entry.ok())
            .collect();
    for hdr in &spine41_headers {
        println!("cargo:rerun-if-changed={}", hdr.display());
    }
    for src in &cpp_sources {
        println!("cargo:rerun-if-changed={}", src.display());
    }
    for src in &spine41_sources {
        println!("cargo:rerun-if-changed={}", src.display());
    }

    // ── 3. Run bindgen on the wrapper header ────────────────────────────────
    //   Requires LLVM/libclang.  Skip silently if not available so the crate
    //   still compiles from the pre-generated bindings in src/spine_sys.rs.
    let libclang = env::var("LIBCLANG_PATH").unwrap_or_default();
    if !libclang.is_empty() || cfg!(target_os = "linux") || cfg!(target_os = "macos") {
        run_bindgen(&spine_cpp_inc, &manifest_dir);
    } else {
        // Print a friendly reminder; fall back to checked-in spine_sys.rs
        println!(
            "cargo:warning=LIBCLANG_PATH not set – skipping bindgen, \
             using pre-generated src/spine_sys.rs"
        );
    }
}

fn run_bindgen(inc: &PathBuf, out_dir_base: &PathBuf) {
    let wrapper_h = out_dir_base.join("src").join("spine_wrapper.h");
    let out_file = out_dir_base.join("src").join("spine_sys.rs");

    let bindings = bindgen::Builder::default()
        .header(wrapper_h.to_str().unwrap())
        .clang_arg(format!("-I{}", inc.display()))
        .clang_arg("-std=c++14")
        // Only generate bindings for our own wrapper functions
        .allowlist_function("spine_.*")
        // Suppress noisy warnings from C++ stdlib headers
        .blocklist_type("std.*")
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()))
        .generate()
        .expect("bindgen failed");

    bindings
        .write_to_file(&out_file)
        .expect("Could not write spine_sys.rs");

    println!("cargo:rerun-if-changed={}", wrapper_h.display());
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

    for out_dir in &outputs {
        write_if_changed(&out_dir.join("start-web.bat"), launch_bat);
    }
}
