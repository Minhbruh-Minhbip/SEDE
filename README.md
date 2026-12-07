
# SEDE - Spine Export Data Editor

**SEDE (Spine Export Data Editor)** is an open-source Rust project designed to reconstruct Spine Projects from exported Spine data files.

The project aims to restore editable Spine project data from the following export formats:

- `.skel` - Spine binary export data.
- `.json` - Spine JSON export data.
- `.atlas` - Texture atlas data.

SEDE leverages the existing Spine runtimes developed by [Esoteric Software](https://github.com/EsotericSoftware/spine-runtimes) to interpret and process exported data, making it possible to reconstruct Spine project resources from runtime-compatible exports.

## Project Goal

The primary goal of SEDE is to bridge the gap between Spine export data and editable Spine projects by providing a tool to reconstruct project data from exported assets.

## Requirements

Before building the project, make sure you have the following tools installed:

- **MSYS2** - Required build environment and native development tools.
- **Rust** - Rust programming language toolchain.
- **Cargo** - Rust package manager and build system (included with Rust).

## Build

Clone the repository:

```bash
git clone https://github.com/Minhbruh-Minhbip/SEDE.git
cd SEDE
```

Build and run the GUI application using Cargo:

```bash
cargo run --features gui --bin spine_toolkit_gui
```

Cargo will automatically compile the required dependencies and launch the application.

## Build Output

After a successful build, the generated files will be located in:

```text
target/
└── debug/
    ├── spine_toolkit_gui.exe
    └── web/
```

| Output | Description |
|---|---|
| `target/debug/spine_toolkit_gui.exe` | Main SEDE GUI executable. |
| `target/debug/web/` | Web resources required by the application. |

## Spine Runtime

SEDE is built around the Spine runtime ecosystem maintained by Esoteric Software.

- Official repository: https://github.com/EsotericSoftware/spine-runtimes
- The runtime implementations provide the foundation for reading and interpreting Spine export data.

Please refer to the official repository for runtime-related documentation and compatibility information.
