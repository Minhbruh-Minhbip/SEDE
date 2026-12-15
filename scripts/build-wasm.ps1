# Builds the pure-Rust Spine processing core as WebAssembly (`spine_toolkit.wasm`)
# and copies it to both `gui/spine_toolkit.wasm` and `web/spine_toolkit.wasm`.
# UI assets (`index.html`, `styles.css`, `app.js`, `gpu-renderer.js`) stay pure HTML/CSS/JS.

param(
    [string]$TargetDir = "target/wasm",
    [switch]$SkipOpt
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    $installed = rustup target list --installed
    if (-not ($installed -contains "wasm32-unknown-unknown")) {
        Write-Host "Installing Rust target wasm32-unknown-unknown..."
        rustup target add wasm32-unknown-unknown
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    }

    Write-Host "Compiling spine_toolkit Rust core to wasm32-unknown-unknown (wasm-release)..."
    cargo rustc --target-dir $TargetDir --lib --target wasm32-unknown-unknown `
        --no-default-features --features wasm --profile wasm-release --crate-type cdylib
    if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

    $rawWasm = Join-Path $RepoRoot "$TargetDir\wasm32-unknown-unknown\wasm-release\spine_toolkit.wasm"
    if (-not (Test-Path $rawWasm)) {
        throw "Expected Wasm output not found: $rawWasm"
    }

    $guiOut = Join-Path $RepoRoot "gui\spine_toolkit.wasm"
    $webOut = Join-Path $RepoRoot "web\spine_toolkit.wasm"

    $wasmOpt = Get-Command wasm-opt -ErrorAction SilentlyContinue
    if (-not $SkipOpt -and $wasmOpt) {
        Write-Host "Optimizing Wasm binary with wasm-opt -Os..."
        & $wasmOpt.Source -Os `
            --enable-bulk-memory `
            --enable-nontrapping-float-to-int `
            --enable-sign-ext `
            --enable-mutable-globals `
            $rawWasm -o $guiOut
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
    } else {
        Copy-Item -Path $rawWasm -Destination $guiOut -Force
    }

    $webDir = Split-Path -Parent $webOut
    if (-not (Test-Path $webDir)) {
        New-Item -ItemType Directory -Path $webDir -Force | Out-Null
    }
    Copy-Item -Path $guiOut -Destination $webOut -Force

    $sizeKb = [Math]::Round((Get-Item $guiOut).Length / 1024.0, 1)
    Write-Host "Built spine_toolkit.wasm ($sizeKb KB) -> gui/spine_toolkit.wasm & web/spine_toolkit.wasm"
} finally {
    Pop-Location
}
