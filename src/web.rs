//! Standalone Web server entrypoint (`spine_toolkit_web`) serving the
//! browser UI with WebGL/WebGPU support and the full Spine Rust backend.

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cfg = spine_toolkit::web_server::parse_cli_args(&args);
    spine_toolkit::web_server::serve(cfg)
}
