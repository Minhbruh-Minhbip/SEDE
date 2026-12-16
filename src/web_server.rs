//! Lightweight embedded HTTP/1.1 web server serving the Spine Web UI
//! (`web/`) and bridging all editor/preview/export API calls to `app_backend`.

use crate::app_backend::{self, GuiSession};
use anyhow::{Context, Result};
use serde::Deserialize;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct WebServerConfig {
    pub host: String,
    pub port: Option<u16>,
    pub open_browser: bool,
    pub web_dir: Option<PathBuf>,
}

impl Default for WebServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".to_owned(),
            port: None,
            open_browser: true,
            web_dir: None,
        }
    }
}

pub fn parse_cli_args(args: &[String]) -> WebServerConfig {
    let mut cfg = WebServerConfig::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--no-open" => cfg.open_browser = false,
            "--host" if i + 1 < args.len() => {
                cfg.host = args[i + 1].clone();
                i += 1;
            }
            "--port" if i + 1 < args.len() => {
                if let Ok(p) = args[i + 1].parse::<u16>() {
                    cfg.port = Some(p);
                }
                i += 1;
            }
            "--web-dir" if i + 1 < args.len() => {
                cfg.web_dir = Some(PathBuf::from(&args[i + 1]));
                i += 1;
            }
            _ => {}
        }
        i += 1;
    }
    cfg
}

pub fn serve(cfg: WebServerConfig) -> Result<()> {
    let listener = bind_listener(&cfg.host, cfg.port)?;
    let addr = listener.local_addr()?;
    let url = format!("http://{}:{}/", cfg.host, addr.port());
    let static_dir = resolve_web_dir(cfg.web_dir.as_deref());

    println!("Spine Alternative Editor (Web) listening on {url}");
    if let Some(ref d) = static_dir {
        println!("Serving static assets from {}", d.display());
    }
    if cfg.open_browser {
        open_in_browser(&url);
    }

    let state = Arc::new(Mutex::new(GuiSession::default()));
    let static_dir = Arc::new(static_dir);

    for stream_res in listener.incoming() {
        let Ok(stream) = stream_res else {
            continue;
        };
        let state_ref = Arc::clone(&state);
        let dir_ref = Arc::clone(&static_dir);
        thread::spawn(move || {
            let _ = handle_connection(stream, &state_ref, dir_ref.as_deref());
        });
    }
    Ok(())
}

fn bind_listener(host: &str, preferred_port: Option<u16>) -> Result<TcpListener> {
    if let Some(p) = preferred_port {
        return TcpListener::bind((host, p))
            .with_context(|| format!("Không thể bind web server tại {host}:{p}"));
    }
    for p in 8765..=8799 {
        if let Ok(l) = TcpListener::bind((host, p)) {
            return Ok(l);
        }
    }
    TcpListener::bind((host, 0)).with_context(|| format!("Không thể bind web server tại {host}:0"))
}

fn resolve_web_dir(explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit {
        if p.join("index.html").is_file() {
            return Some(p.to_path_buf());
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("web");
            if sibling.join("index.html").is_file() {
                return Some(sibling);
            }
        }
    }
    let manifest_web = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");
    manifest_web
        .join("index.html")
        .is_file()
        .then_some(manifest_web)
}

fn open_in_browser(url: &str) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/c", "start", "", url])
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

fn handle_connection(
    mut stream: TcpStream,
    session: &Mutex<GuiSession>,
    web_dir: Option<&Path>,
) -> Result<()> {
    // Eliminate Windows loopback Nagle + delayed-ACK latency spikes (40-200ms).
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));

    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    let mut header_line = String::new();
    let mut body = Vec::new();

    loop {
        request_line.clear();
        match reader.read_line(&mut request_line) {
            Ok(0) => return Ok(()),
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock
                        | ErrorKind::TimedOut
                        | ErrorKind::ConnectionReset
                        | ErrorKind::ConnectionAborted
                        | ErrorKind::BrokenPipe
                ) =>
            {
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        }

        let parts: Vec<&str> = request_line.split_whitespace().collect();
        if parts.len() < 2 {
            let _ = write_response(
                &mut stream,
                400,
                "text/plain; charset=utf-8",
                b"Bad Request",
                false,
            );
            return Ok(());
        }
        let method = parts[0].to_owned();
        let raw_target = parts[1].to_owned();
        let path_only = raw_target.split('?').next().unwrap_or("/");

        let mut content_length = 0usize;
        let mut keep_alive = false;
        loop {
            header_line.clear();
            if reader.read_line(&mut header_line)? == 0 {
                keep_alive = false;
                break;
            }
            let trimmed = header_line.trim_end_matches(&['\r', '\n'][..]);
            if trimmed.is_empty() {
                break;
            }
            if let Some((k, v)) = trimmed.split_once(':') {
                let key = k.trim();
                let val = v.trim();
                if key.eq_ignore_ascii_case("content-length") {
                    content_length = val.parse::<usize>().unwrap_or(0);
                } else if key.eq_ignore_ascii_case("connection") {
                    keep_alive = val
                        .split(',')
                        .any(|tok| tok.trim().eq_ignore_ascii_case("keep-alive"));
                }
            }
        }

        let clamped_len = content_length.min(32 * 1024 * 1024);
        body.resize(clamped_len, 0);
        if clamped_len > 0 {
            reader.read_exact(&mut body)?;
        }

        if method == "OPTIONS" {
            write_response(
                &mut stream,
                204,
                "text/plain; charset=utf-8",
                &[],
                keep_alive,
            )?;
        } else if method == "GET" && path_only == "/api/health" {
            write_json(
                &mut stream,
                200,
                &serde_json::json!({ "ok": true, "mode": "rust-web" }),
                keep_alive,
            )?;
        } else if method == "POST" {
            if let Some(cmd) = path_only.strip_prefix("/api/invoke/") {
                let cmd_clean = cmd.trim_matches('/');
                let args_res: Result<serde_json::Value, _> = if body.is_empty() {
                    Ok(serde_json::json!({}))
                } else {
                    serde_json::from_slice(&body)
                };
                match args_res {
                    Err(e) => {
                        write_json(
                            &mut stream,
                            400,
                            &serde_json::json!({ "error": format!("JSON không hợp lệ: {e}") }),
                            keep_alive,
                        )?;
                    }
                    Ok(args) => match app_backend::dispatch_command(session, cmd_clean, args) {
                        Ok(val) => write_json(&mut stream, 200, &val, keep_alive)?,
                        Err(err) => write_json(
                            &mut stream,
                            400,
                            &serde_json::json!({ "error": err }),
                            keep_alive,
                        )?,
                    },
                }
            } else if path_only == "/api/dialog/open" {
                let opts: OpenDialogRequest = if body.is_empty() {
                    OpenDialogRequest::default()
                } else {
                    serde_json::from_slice(&body).unwrap_or_default()
                };
                match run_open_dialog(opts) {
                    Ok(path) => write_json(
                        &mut stream,
                        200,
                        &serde_json::json!({ "path": path }),
                        keep_alive,
                    )?,
                    Err(e) => write_json(
                        &mut stream,
                        400,
                        &serde_json::json!({ "error": e }),
                        keep_alive,
                    )?,
                }
            } else if path_only == "/api/dialog/save" {
                let opts: SaveDialogRequest = if body.is_empty() {
                    SaveDialogRequest::default()
                } else {
                    serde_json::from_slice(&body).unwrap_or_default()
                };
                match run_save_dialog(opts) {
                    Ok(path) => write_json(
                        &mut stream,
                        200,
                        &serde_json::json!({ "path": path }),
                        keep_alive,
                    )?,
                    Err(e) => write_json(
                        &mut stream,
                        400,
                        &serde_json::json!({ "error": e }),
                        keep_alive,
                    )?,
                }
            } else {
                write_response(
                    &mut stream,
                    404,
                    "text/plain; charset=utf-8",
                    b"Not Found",
                    keep_alive,
                )?;
            }
        } else if method == "GET" {
            let asset_name = if path_only == "/" {
                "index.html"
            } else {
                path_only.trim_start_matches('/')
            };
            if let Some((bytes, mime)) = load_static_asset(asset_name, web_dir) {
                write_response(&mut stream, 200, mime, &bytes, keep_alive)?;
            } else {
                write_response(
                    &mut stream,
                    404,
                    "text/plain; charset=utf-8",
                    b"Not Found",
                    keep_alive,
                )?;
            }
        } else {
            write_response(
                &mut stream,
                404,
                "text/plain; charset=utf-8",
                b"Not Found",
                keep_alive,
            )?;
        }

        if !keep_alive {
            return Ok(());
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DialogFilter {
    #[serde(default)]
    name: String,
    #[serde(default)]
    extensions: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OpenDialogRequest {
    #[serde(default)]
    directory: bool,
    #[serde(default)]
    multiple: bool,
    #[serde(default)]
    filters: Vec<DialogFilter>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveDialogRequest {
    #[serde(default)]
    default_path: Option<String>,
    #[serde(default)]
    filters: Vec<DialogFilter>,
}

#[cfg(target_os = "windows")]
fn run_win_file_dialog(
    mode: i32,
    default_name: &str,
    filters: &[DialogFilter],
) -> Result<Option<Vec<String>>, String> {
    use std::os::windows::process::CommandExt;

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let ps_quote = |s: &str| -> String { format!("'{}'", s.replace('\'', "''")) };

    let filter_str = if let Some(first) = filters.first() {
        let patterns: Vec<String> = filters
            .iter()
            .flat_map(|f| f.extensions.iter())
            .filter(|ext| !ext.is_empty())
            .map(|ext| format!("*.{}", ext.trim_start_matches('.')))
            .collect();
        let desc = if filters.len() == 1 && !first.name.is_empty() {
            first.name.clone()
        } else {
            "Files".to_owned()
        };
        if patterns.is_empty() {
            "All Files (*.*)|*.*".to_owned()
        } else {
            let pat = patterns.join(";");
            format!("{desc} ({pat})|{pat}|All Files (*.*)|*.*")
        }
    } else {
        "All Files (*.*)|*.*".to_owned()
    };

    let script = match mode {
        1 => "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8;\
              Add-Type -AssemblyName System.Windows.Forms;\
              $d=New-Object System.Windows.Forms.FolderBrowserDialog;\
              if($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK){Write-Output $d.SelectedPath}"
            .to_owned(),
        3 => format!(
            "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8;\
             Add-Type -AssemblyName System.Windows.Forms;\
             $d=New-Object System.Windows.Forms.SaveFileDialog;\
             $d.FileName={};\
             $d.Filter={};\
             if($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK){{Write-Output $d.FileName}}",
            ps_quote(default_name),
            ps_quote(&filter_str)
        ),
        _ => {
            let multi = if mode == 2 { "$d.Multiselect=$true;" } else { "" };
            format!(
                "[Console]::OutputEncoding=[System.Text.Encoding]::UTF8;\
                 Add-Type -AssemblyName System.Windows.Forms;\
                 $d=New-Object System.Windows.Forms.OpenFileDialog;\
                 {multi}\
                 $d.Filter={};\
                 if($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK){{$d.FileNames | ForEach-Object {{Write-Output $_}}}}",
                ps_quote(&filter_str)
            )
        }
    };

    let out = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("Failed to open Windows file dialog: {e}"))?;

    if !out.status.success() {
        return Err("Failed to open Windows file dialog.".to_owned());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let paths: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if paths.is_empty() {
        Ok(None)
    } else {
        Ok(Some(paths))
    }
}

#[cfg(not(target_os = "windows"))]
fn run_unix_dialog_fallback(mode: i32, default_name: &str) -> Result<Option<Vec<String>>, String> {
    #[cfg(target_os = "macos")]
    {
        let script = match mode {
            1 => "POSIX path of (choose folder)",
            3 => "POSIX path of (choose file name)",
            _ => "POSIX path of (choose file)",
        };
        let _ = default_name;
        let out = std::process::Command::new("osascript")
            .args(["-e", script])
            .output()
            .map_err(|e| format!("Không chạy được osascript: {e}"))?;
        if !out.status.success() {
            return Ok(None);
        }
        let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        return Ok(if s.is_empty() { None } else { Some(vec![s]) });
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let mut cmd = std::process::Command::new("zenity");
        cmd.arg("--file-selection");
        match mode {
            1 => {
                cmd.arg("--directory");
            }
            2 => {
                cmd.arg("--multiple").arg("--separator=\n");
            }
            3 => {
                cmd.arg("--save");
                if !default_name.is_empty() {
                    cmd.arg(format!("--filename={default_name}"));
                }
            }
            _ => {}
        }
        let out = cmd
            .output()
            .map_err(|e| format!("Không mở được zenity dialog: {e}"))?;
        if !out.status.success() {
            return Ok(None);
        }
        let paths: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        return Ok(if paths.is_empty() { None } else { Some(paths) });
    }
}

fn run_open_dialog(opts: OpenDialogRequest) -> Result<serde_json::Value, String> {
    let mode = if opts.directory {
        1
    } else if opts.multiple {
        2
    } else {
        0
    };
    let filters = opts.filters;
    std::thread::spawn(move || {
        #[cfg(target_os = "windows")]
        let picked = run_win_file_dialog(mode, "", &filters)?;
        #[cfg(not(target_os = "windows"))]
        let picked = {
            let _ = filters;
            run_unix_dialog_fallback(mode, "")?
        };
        Ok(match picked {
            None => serde_json::Value::Null,
            Some(list) if mode == 2 => {
                serde_json::Value::Array(list.into_iter().map(serde_json::Value::String).collect())
            }
            Some(mut list) => serde_json::Value::String(list.remove(0)),
        })
    })
    .join()
    .map_err(|_| "Không mở được hộp thoại chọn file/thư mục.".to_owned())?
}

fn run_save_dialog(opts: SaveDialogRequest) -> Result<serde_json::Value, String> {
    let default_name = opts.default_path.unwrap_or_default();
    let filters = opts.filters;
    std::thread::spawn(move || {
        #[cfg(target_os = "windows")]
        let picked = run_win_file_dialog(3, &default_name, &filters)?;
        #[cfg(not(target_os = "windows"))]
        let picked = {
            let _ = filters;
            run_unix_dialog_fallback(3, &default_name)?
        };
        Ok(match picked {
            Some(mut list) if !list.is_empty() => serde_json::Value::String(list.remove(0)),
            _ => serde_json::Value::Null,
        })
    })
    .join()
    .map_err(|_| "Không mở được hộp thoại lưu file.".to_owned())?
}

fn load_static_asset(name: &str, web_dir: Option<&Path>) -> Option<(Vec<u8>, &'static str)> {
    if name.contains("..") || name.contains('\\') {
        return None;
    }
    let mime = match name.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "application/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("ico") => "image/x-icon",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        _ => return None,
    };
    if let Some(dir) = web_dir {
        let path = dir.join(name);
        if path.is_file() {
            if let Ok(bytes) = fs::read(path) {
                return Some((bytes, mime));
            }
        }
    }
    let embedded: Option<&'static [u8]> = match name {
        "index.html" => Some(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/gui/index.html"
        ))),
        "styles.css" => Some(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/gui/styles.css"
        ))),
        "app.js" => Some(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/gui/app.js"
        ))),
        "gpu-renderer.js" => Some(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/gui/gpu-renderer.js"
        ))),
        "web-bridge.js" => Some(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/gui/web-bridge.js"
        ))),
        "web-standalone.js" => Some(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/gui/web-standalone.js"
        ))),
        "icon.ico" => Some(include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/gui/icon.ico"
        ))),
        _ => None,
    };
    embedded.map(|b| (b.to_vec(), mime))
}

fn write_json(
    stream: &mut TcpStream,
    status: u16,
    value: &serde_json::Value,
    keep_alive: bool,
) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    write_response(
        stream,
        status,
        "application/json; charset=utf-8",
        &bytes,
        keep_alive,
    )
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
    keep_alive: bool,
) -> Result<()> {
    let reason = match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Error",
    };
    let conn_hdr = if keep_alive {
        "Connection: keep-alive\r\nKeep-Alive: timeout=15\r\n"
    } else {
        "Connection: close\r\n"
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Cache-Control: no-store\r\n\
         {conn_hdr}\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    if !body.is_empty() {
        stream.write_all(body)?;
    }
    stream.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn send_http_request(
        session: &Arc<Mutex<GuiSession>>,
        web_dir: Option<&Path>,
        raw_req: &str,
    ) -> (u16, String) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let sess = Arc::clone(session);
        let dir_owned = web_dir.map(Path::to_path_buf);
        let srv = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            handle_connection(stream, &sess, dir_owned.as_deref()).expect("handle_connection");
        });

        let mut client = TcpStream::connect(addr).expect("connect");
        client.write_all(raw_req.as_bytes()).expect("write request");
        client.flush().unwrap();

        let mut raw_resp = Vec::new();
        client.read_to_end(&mut raw_resp).expect("read response");
        srv.join().unwrap();

        let text = String::from_utf8_lossy(&raw_resp).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        (status, body.to_owned())
    }

    #[test]
    fn cli_args_parse_correctly() {
        let args = vec![
            "--no-open".to_owned(),
            "--host".to_owned(),
            "0.0.0.0".to_owned(),
            "--port".to_owned(),
            "9123".to_owned(),
            "--web-dir".to_owned(),
            "web".to_owned(),
        ];
        let cfg = parse_cli_args(&args);
        assert!(!cfg.open_browser);
        assert_eq!(cfg.host, "0.0.0.0");
        assert_eq!(cfg.port, Some(9123));
        assert_eq!(cfg.web_dir.as_deref(), Some(Path::new("web")));
    }

    #[test]
    fn http_static_health_and_invoke_roundtrip() {
        let session = Arc::new(Mutex::new(GuiSession::default()));
        let web_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("web");

        let (st_root, body_root) = send_http_request(
            &session,
            Some(&web_dir),
            "GET / HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(st_root, 200);
        assert!(body_root.contains("workspaceGpuCanvas"));
        assert!(body_root.contains("gpu-renderer.js"));
        assert!(body_root.contains("WEB"));

        let (st_js, body_js) = send_http_request(
            &session,
            Some(&web_dir),
            "GET /gpu-renderer.js HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(st_js, 200);
        assert!(body_js.contains("SpineGpuRenderer"));

        let (st_bridge, body_bridge) = send_http_request(
            &session,
            Some(&web_dir),
            "GET /web-bridge.js HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(st_bridge, 200);
        assert!(body_bridge.contains("__TAURI__"));

        let (st_404, _) = send_http_request(
            &session,
            Some(&web_dir),
            "GET /nonexistent.js HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(st_404, 404);

        let (st_health, body_health) = send_http_request(
            &session,
            Some(&web_dir),
            "GET /api/health HTTP/1.1\r\nHost: localhost\r\n\r\n",
        );
        assert_eq!(st_health, 200);
        let health_json: serde_json::Value = serde_json::from_str(&body_health).unwrap();
        assert_eq!(health_json["ok"], true);
        assert_eq!(health_json["mode"], "rust-web");

        let (st_dir, body_dir) = send_http_request(
            &session,
            Some(&web_dir),
            "POST /api/invoke/default_export_dir HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n{}",
        );
        assert_eq!(st_dir, 200);
        assert!(serde_json::from_str::<String>(&body_dir).is_ok());

        let tmp_dir =
            std::env::temp_dir().join(format!("spine_toolkit_web_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).unwrap();
        image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 255, 255, 255]))
            .save(tmp_dir.join("hero.png"))
            .unwrap();
        fs::write(
            tmp_dir.join("hero.atlas"),
            "hero.png\nsize: 16, 16\nformat: RGBA8888\nfilter: Linear, Linear\nrepeat: none\nbody\n  bounds: 0, 0, 16, 16\n",
        )
        .unwrap();
        fs::write(
            tmp_dir.join("hero.json"),
            r#"{"skeleton":{"spine":"4.3.26"},"bones":[{"name":"root"}],"slots":[{"name":"body","bone":"root","attachment":"body"}],"skins":[{"name":"default","attachments":{"body":{"body":{"width":16,"height":16}}}}],"animations":{"idle":{}}}"#,
        )
        .unwrap();

        let payload = serde_json::json!({ "folder": tmp_dir.to_string_lossy() }).to_string();
        let req_import = format!(
            "POST /api/invoke/import_folder_assets HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            payload.len(),
            payload
        );
        let (st_imp, body_imp) = send_http_request(&session, Some(&web_dir), &req_import);
        assert_eq!(st_imp, 200, "import failed: {body_imp}");
        let imp_json: serde_json::Value = serde_json::from_str(&body_imp).unwrap();
        assert_eq!(
            imp_json["summary"]["bones"].as_array().map(|a| a.len()),
            Some(1)
        );
        let input_path = imp_json["input"].as_str().expect("input");
        let atlas_path = imp_json["atlas"].as_str().expect("atlas");

        let frame_payload =
            serde_json::json!({ "input": input_path, "atlas": atlas_path }).to_string();
        let req_frame = format!(
            "POST /api/invoke/workspace_frame HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
            frame_payload.len(),
            frame_payload
        );
        let (st_frame, body_frame) = send_http_request(&session, Some(&web_dir), &req_frame);
        let _ = fs::remove_dir_all(&tmp_dir);
        assert_eq!(st_frame, 200, "workspace_frame failed: {body_frame}");
        let frame_json: serde_json::Value = serde_json::from_str(&body_frame).unwrap();
        assert!(!frame_json["batches"].as_array().unwrap().is_empty());
        assert!(!frame_json["bones"].as_array().unwrap().is_empty());
        assert!(!frame_json["textures"].as_array().unwrap().is_empty());
    }

    #[test]
    fn http_keep_alive_reuses_single_tcp_connection() {
        let session = Arc::new(Mutex::new(GuiSession::default()));
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
        let addr = listener.local_addr().unwrap();
        let sess = Arc::clone(&session);
        let srv = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            handle_connection(stream, &sess, None).expect("handle_connection");
        });

        let mut client = TcpStream::connect(addr).expect("connect");
        // Send two consecutive requests on the SAME TCP socket: 1st keep-alive, 2nd close.
        let req1 = "GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: keep-alive\r\n\r\n";
        let req2 = "GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
        client.write_all(req1.as_bytes()).unwrap();
        client.write_all(req2.as_bytes()).unwrap();
        client.flush().unwrap();

        let mut raw_resp = Vec::new();
        client
            .read_to_end(&mut raw_resp)
            .expect("read both responses");
        srv.join().unwrap();

        let text = String::from_utf8_lossy(&raw_resp);
        let ok_count = text.matches("HTTP/1.1 200 OK").count();
        assert_eq!(
            ok_count, 2,
            "Expected 2 responses over 1 keep-alive connection: {text}"
        );
        assert!(text.contains("Connection: keep-alive"));
        assert!(text.contains("Connection: close"));
    }
}
