use crate::watcher::SharedState;
use crate::web_clipper::{self, BrowserClipInput};
use crate::win_utils;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub const BRIDGE_HOST: &str = "127.0.0.1";
pub const BRIDGE_PORT: u16 = 41937;
const MAX_REQUEST_BYTES: usize = 2 * 1024 * 1024; // 2 MB cap for DOM text payloads

pub fn spawn_bridge_server(app: AppHandle, state: Arc<SharedState>) {
    tauri::async_runtime::spawn(async move {
        let addr = format!("{BRIDGE_HOST}:{BRIDGE_PORT}");
        let listener = match TcpListener::bind(&addr).await {
            Ok(l) => l,
            Err(e) => {
                eprintln!("[FolioMind BrowserBridge] 无法监听 {addr}: {e}");
                return;
            }
        };

        loop {
            match listener.accept().await {
                Ok((stream, _peer)) => {
                    let _ = stream.set_nodelay(true);
                    let app_h = app.clone();
                    let st = state.clone();
                    tokio::spawn(async move {
                        let _ = handle_connection(stream, app_h, st).await;
                    });
                }
                Err(_) => {
                    tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                }
            }
        }
    });
}

async fn handle_connection(
    mut stream: TcpStream,
    app: AppHandle,
    state: Arc<SharedState>,
) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(8192);
    let mut tmp = [0u8; 4096];
    let header_end: usize;

    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_header_end(&buf) {
            header_end = pos;
            break;
        }
        if buf.len() > 64 * 1024 {
            write_json(&mut stream, 431, &json!({"ok": false, "error": "Header too large"})).await?;
            return Ok(());
        }
    }

    let header_str = String::from_utf8_lossy(&buf[..header_end]);
    let mut lines = header_str.split("\r\n");
    let request_line = lines.next().unwrap_or("");
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("GET").to_uppercase();
    let raw_target = parts.next().unwrap_or("/").to_string();

    let mut content_length: usize = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_length = v.trim().parse::<usize>().unwrap_or(0);
            }
        }
    }

    if content_length > MAX_REQUEST_BYTES {
        write_json(
            &mut stream,
            413,
            &json!({"ok": false, "error": "网页内容过大（超过 2MB 上限）"}),
        )
        .await?;
        return Ok(());
    }

    let body_start = header_end + 4;
    while buf.len().saturating_sub(body_start) < content_length {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let body_slice = if body_start <= buf.len() {
        let end = (body_start + content_length).min(buf.len());
        &buf[body_start..end]
    } else {
        &[]
    };

    // Handle CORS preflight cleanly for Edge / Chrome extensions
    if method == "OPTIONS" {
        write_cors_preflight(&mut stream).await?;
        return Ok(());
    }

    let (path, query_map) = split_path_query(&raw_target);

    match (method.as_str(), path) {
        ("GET", "/api/health") => {
            let ai_model = state.config.read().await.brain_model.clone();
            let web_count = web_clipper::load_websites_arc().len();
            let (ext_ver, ext_sig) = read_local_extension_meta();
            write_json(
                &mut stream,
                200,
                &json!({
                    "ok": true,
                    "app": "FolioMind",
                    "version": env!("CARGO_PKG_VERSION"),
                    "port": BRIDGE_PORT,
                    "web_count": web_count,
                    "ai_model": ai_model,
                    "extension_version": ext_ver,
                    "extension_build_sig": ext_sig,
                }),
            )
            .await?;
        }
        ("GET", "/api/web/check") => {
            let url = query_map.get("url").cloned().unwrap_or_default();
            let found = if url.trim().is_empty() {
                None
            } else {
                web_clipper::find_existing_website(&url)
            };
            write_json(
                &mut stream,
                200,
                &json!({
                    "ok": true,
                    "exists": found.is_some(),
                    "item": found,
                }),
            )
            .await?;
        }
        ("GET", "/api/web/list") => {
            let q = query_map
                .get("q")
                .map(|s| s.trim().to_lowercase())
                .unwrap_or_default();
            let limit = query_map
                .get("limit")
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(30)
                .clamp(1, 100);
            let all = web_clipper::load_websites_arc();
            let total = all.len();
            let filtered: Vec<_> = all
                .iter()
                .filter(|it| {
                    if q.is_empty() {
                        return true;
                    }
                    contains_icase(&it.title, &q)
                        || contains_icase(&it.domain, &q)
                        || contains_icase(&it.site_positioning, &q)
                        || contains_icase(&it.target_audience, &q)
                        || contains_icase(&it.pricing_model, &q)
                        || contains_icase(&it.summary, &q)
                        || contains_icase(&it.category, &q)
                        || contains_icase(&it.user_note, &q)
                        || it.core_features.iter().any(|f| contains_icase(f, &q))
                        || it.use_cases.iter().any(|u| contains_icase(u, &q))
                        || it.tags.iter().any(|t| contains_icase(t, &q))
                })
                .take(limit)
                .collect();
            write_json(
                &mut stream,
                200,
                &json!({
                    "ok": true,
                    "total": total,
                    "items": filtered,
                }),
            )
            .await?;
        }
        ("POST", "/api/web/clip") => {
            let parsed: Result<BrowserClipInput, _> = serde_json::from_slice(body_slice);
            match parsed {
                Ok(input) => {
                    let cfg = state.config.read().await.clone();
                    match web_clipper::clip_website_from_browser(&cfg, input).await {
                        Ok(saved) => {
                            let _ = app.emit("foliomind://web-clipped", saved.clone());
                            crate::webdav_sync::trigger_background_sync(app.clone(), cfg.clone());
                            let toast_title = saved.title.clone();
                            let toast_sub = format!("{} · {}", saved.category, saved.domain);
                            write_json(
                                &mut stream,
                                200,
                                &json!({
                                    "ok": true,
                                    "item": saved,
                                }),
                            )
                            .await?;
                            tokio::task::spawn_blocking(move || {
                                win_utils::notify_toast(
                                    "🌐 已收藏到 FolioMind 网页智库",
                                    &toast_title,
                                    &toast_sub,
                                );
                            });
                        }
                        Err(e) => {
                            write_json(
                                &mut stream,
                                500,
                                &json!({
                                    "ok": false,
                                    "error": e.to_string(),
                                }),
                            )
                            .await?;
                        }
                    }
                }
                Err(e) => {
                    write_json(
                        &mut stream,
                        400,
                        &json!({
                            "ok": false,
                            "error": format!("请求 JSON 格式无效: {e}"),
                        }),
                    )
                    .await?;
                }
            }
        }
        ("POST", "/api/open-app") => {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
            let _ = app.emit("foliomind://navigate", "web");
            write_json(&mut stream, 200, &json!({"ok": true})).await?;
        }
        _ => {
            write_json(
                &mut stream,
                404,
                &json!({"ok": false, "error": "Not Found"}),
            )
            .await?;
        }
    }

    Ok(())
}

/// Reads the latest on-disk `browser-extension/manifest.json` version and file signature
/// so Edge/Chrome extensions automatically detect updates and hot-reload in place.
fn read_local_extension_meta() -> (String, String) {
    let Some(dir) = crate::resolve_browser_extension_dir() else {
        return (env!("CARGO_PKG_VERSION").to_string(), String::new());
    };
    let manifest_path = dir.join("manifest.json");
    let version = std::fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|v| v.get("version").and_then(|s| s.as_str()).map(|s| s.to_string()))
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    let mut max_mtime: u64 = 0;
    let mut total_size: u64 = 0;
    for fname in ["manifest.json", "popup.js", "popup.html", "popup.css", "background.js"] {
        if let Ok(meta) = std::fs::metadata(dir.join(fname)) {
            total_size = total_size.wrapping_add(meta.len());
            if let Ok(modified) = meta.modified() {
                if let Ok(dur) = modified.duration_since(std::time::UNIX_EPOCH) {
                    max_mtime = max_mtime.max(dur.as_secs());
                }
            }
        }
    }
    (version, format!("{max_mtime}-{total_size}"))
}

/// Zero-allocation ASCII case-insensitive substring check; falls back to Unicode only when needed.
fn contains_icase(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    if haystack.len() < needle_lower.len() {
        return false;
    }
    if haystack.is_ascii() && needle_lower.is_ascii() {
        let hb = haystack.as_bytes();
        let nb = needle_lower.as_bytes();
        return hb
            .windows(nb.len())
            .any(|w| w.iter().zip(nb).all(|(a, b)| a.to_ascii_lowercase() == *b));
    }
    haystack.to_lowercase().contains(needle_lower)
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn split_path_query(target: &str) -> (&str, HashMap<String, String>) {
    let mut map = HashMap::new();
    match target.split_once('?') {
        Some((path, query)) => {
            for pair in query.split('&') {
                if pair.is_empty() {
                    continue;
                }
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                let dk = urlencoding::decode(k).unwrap_or_else(|_| k.into()).into_owned();
                let dv = urlencoding::decode(v).unwrap_or_else(|_| v.into()).into_owned();
                map.insert(dk, dv);
            }
            (path, map)
        }
        None => (target, map),
    }
}

async fn write_cors_preflight(stream: &mut TcpStream) -> std::io::Result<()> {
    let resp = concat!(
        "HTTP/1.1 204 No Content\r\n",
        "Access-Control-Allow-Origin: *\r\n",
        "Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n",
        "Access-Control-Allow-Headers: Content-Type\r\n",
        "Access-Control-Max-Age: 86400\r\n",
        "Connection: close\r\n\r\n"
    );
    stream.write_all(resp.as_bytes()).await
}

async fn write_json(stream: &mut TcpStream, status: u16, body: &Value) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Internal Server Error",
    };
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: application/json; charset=utf-8\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Methods: GET, POST, OPTIONS\r\n\
         Access-Control-Allow-Headers: Content-Type\r\n\
         Connection: close\r\n\r\n",
        bytes.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(&bytes).await
}
