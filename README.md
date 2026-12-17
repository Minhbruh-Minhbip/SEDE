
# ![Icon](https://github.com/Minhbruh-Minhbip/SEDE/blob/rust-source/icons/icon.ico) SEDE - Spine Export Data Editor

**SEDE (Spine Export Data Editor)** is a source-available Rust project designed to reconstruct Spine Projects from Spine Export Data.

The project aims to restore editable Spine Project from the following export formats:

- `.skel` - Spine binary export data **or** `.json` - Spine JSON export data.
- `.atlas` - Texture atlas data.
- `.png` - Texture data.

SEDE implements a custom [Rust](https://rust-lang.org/tools/install/) parser and runtime to interpret and process Spine export data, making it possible to reconstruct editable Spine project resources from runtime-compatible exports.

## Supported Spine Export Data Version (will be updated soon)
- 4.3.26
- 4.1.24
- 4.1.23
- 4.1.19
- 4.1.17
- 3.8.75

#### Wanna more Supported Spine Export Data Version?  Send example export data at **[here](https://discord.gg/9KEpB2U22c)**

## Project Goal

The primary goal of SEDE is recovering Spine projects by using exist Spine Export Data and editable Spine projects by providing a tool to reconstruct project data from exported assets.

## Requirements

Before building the project, make sure you have the following tools installed:

- **[MSYS2](https://www.msys2.org/)** - Required build environment and native development tools.
- **[Rust](https://rust-lang.org/tools/install/)** - Primary programming language toolchain.
- **Cargo** - Rust package manager and build system (included with Rust).

## Build

Clone the repository:

```bash
git clone https://github.com/Minhbruh-Minhbip/SEDE.git
cd SEDE
```

Build and run the GUI application using Cargo:

```bash
# Release build
cargo run --release --features gui,custom-protocol --bin sede_gui
# Or dev build
cargo run --features gui --bin sede_gui
```

Cargo will automatically compile the required dependencies and launch the application.

## Build Output

After a successful build, the generated files will be located in:

## Dev:
```text
target/
└── debug/
    ├── sede_gui.exe
    └── web/
```

| Output | Description |
|---|---|
| `target/debug/sede_gui.exe` | GUI |
| `target/debug/web/` | Web |

## Release:
```text
target/
└── release/
    ├── sede_gui.exe
    └── web/
```

| Output | Description |
|---|---|
| `target/release/sede_gui.exe` | GUI |
| `target/release/web/` | Web |

## Release:
```text
target/
└── release/
    ├── sede_gui.exe
    └── web/
```

| Output | Description |
|---|---|
| `target/release/sede_gui.exe` | GUI |
| `target/release/web/` | Web |