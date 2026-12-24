use crate::config;
use crate::models::{AppConfig, SavedWebsite, WebDavSyncStatus};
use crate::web_clipper;
use anyhow::{Context, Result};
use base64::Engine;
use chrono::Local;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

const REMOTE_FILENAME: &str = "foliomind-web-vault.json";
const TOMBSTONE_FILENAME: &str = "web_vault_tombstones.json";
const MOBILE_INBOX_DIR: &str = "inbox_clips";

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct RemoteWebVaultPayload {
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    #[serde(default)]
    updated_at: String,
    #[serde(default)]
    items: Vec<SavedWebsite>,
    #[serde(default)]
    tombstones: HashMap<String, String>,
}

fn default_schema_version() -> u32 {
    1
}

fn status_store() -> &'static RwLock<WebDavSyncStatus> {
    static STORE: OnceLock<RwLock<WebDavSyncStatus>> = OnceLock::new();
    STORE.get_or_init(|| RwLock::new(WebDavSyncStatus::default()))
}

fn sync_mutex() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

/// Caches WebDAV directories already confirmed to exist so MKCOL isn't repeated on every sync.
fn verified_dirs() -> &'static RwLock<HashSet<String>> {
    static DIRS: OnceLock<RwLock<HashSet<String>>> = OnceLock::new();
    DIRS.get_or_init(|| RwLock::new(HashSet::new()))
}

/// Caches last-seen ETag + parsed RemoteWebVaultPayload per file URL so unchanged cloud files
/// short-circuit via HTTP 304 Not Modified (0 bytes downloaded, 0 JSON parsed).
fn remote_etag_cache() -> &'static RwLock<HashMap<String, (String, RemoteWebVaultPayload)>> {
    static ETAGS: OnceLock<RwLock<HashMap<String, (String, RemoteWebVaultPayload)>>> = OnceLock::new();
    ETAGS.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Drops cached WebDAV cloud payloads during idle tray standby.
pub fn evict_idle_caches() {
    if let Ok(mut guard) = remote_etag_cache().write() {
        guard.clear();
        guard.shrink_to_fit();
    }
}

/// Generation counter for coalescing rapid consecutive background sync triggers (e.g., batch tab clip).
static BG_SYNC_GEN: AtomicU64 = AtomicU64::new(0);

fn tombstones_path() -> PathBuf {
    config::app_data_dir().join(TOMBSTONE_FILENAME)
}

pub fn load_tombstones() -> HashMap<String, String> {
    fs::read_to_string(tombstones_path())
        .ok()
        .and_then(|raw| serde_json::from_str::<HashMap<String, String>>(&raw).ok())
        .unwrap_or_default()
}

pub fn save_tombstones(map: &HashMap<String, String>) {
    let dir = config::app_data_dir();
    let _ = fs::create_dir_all(&dir);
    if let Ok(body) = serde_json::to_string_pretty(map) {
        let path = tombstones_path();
        let tmp = path.with_extension("json.tmp");
        if fs::write(&tmp, body).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }
}

pub fn record_tombstone(id: &str) {
    let mut map = load_tombstones();
    map.insert(
        id.to_string(),
        Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
    );
    save_tombstones(&map);
}

pub fn clear_tombstone(id: &str) {
    let mut map = load_tombstones();
    if map.remove(id).is_some() {
        save_tombstones(&map);
    }
}

pub fn is_webdav_configured(cfg: &AppConfig) -> bool {
    !cfg.webdav_url.trim().is_empty()
        && !cfg.webdav_username.trim().is_empty()
        && !cfg.webdav_password.trim().is_empty()
}

pub fn get_sync_status(cfg: &AppConfig) -> WebDavSyncStatus {
    let mut st = status_store()
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();
    st.enabled = cfg.webdav_enabled;
    st.auto_sync = cfg.webdav_auto_sync;
    st.configured = is_webdav_configured(cfg);
    st.local_count = web_clipper::load_websites_arc().len();
    st
}

fn set_status(st: WebDavSyncStatus) {
    if let Ok(mut g) = status_store().write() {
        *g = st;
    }
}

fn basic_auth_header(username: &str, password: &str) -> String {
    let raw = format!("{username}:{password}");
    let encoded = base64::engine::general_purpose::STANDARD.encode(raw.as_bytes());
    format!("Basic {encoded}")
}

fn normalize_dav_dir_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        anyhow::bail!("请填写 WebDAV 服务器地址");
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        anyhow::bail!("WebDAV 地址必须以 https:// 或 http:// 开头");
    }
    Ok(trimmed.to_string())
}

fn remote_file_url(dir_url: &str) -> String {
    format!("{dir_url}/{REMOTE_FILENAME}")
}

async fn ensure_remote_dir(dir_url: &str, auth: &str) -> Result<()> {
    let client = config::shared_http_client();
    let mkcol = Method::from_bytes(b"MKCOL").unwrap();
    let resp = client
        .request(mkcol, format!("{dir_url}/"))
        .header("Authorization", auth)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .context("无法连接到 WebDAV 服务器，请检查网络或地址")?;

    let code = resp.status().as_u16();
    // 201 Created, 405 Already Exists, 200/204/301/302 OK
    if matches!(code, 200 | 201 | 204 | 301 | 302 | 405) {
        return Ok(());
    }
    if code == 401 {
        anyhow::bail!("WebDAV 认证失败（401）：请检查账号邮箱或应用密码是否正确");
    }
    if code == 403 {
        anyhow::bail!("WebDAV 拒绝访问（403）：请确认目录路径有写入权限");
    }
    if code == 409 {
        anyhow::bail!("WebDAV 上级目录不存在（409）：请先在网盘中创建父目录或直接填写根目录子路径");
    }
    anyhow::bail!("WebDAV 创建目录返回异常状态码：{code}");
}

pub async fn test_webdav_connection(
    url: &str,
    username: &str,
    password: &str,
) -> Result<String> {
    let dir_url = normalize_dav_dir_url(url)?;
    if username.trim().is_empty() || password.trim().is_empty() {
        anyhow::bail!("请填写 WebDAV 账号与应用密码");
    }
    let auth = basic_auth_header(username.trim(), password.trim());
    ensure_remote_dir(&dir_url, &auth).await?;

    let client = config::shared_http_client();
    let resp = client
        .get(remote_file_url(&dir_url))
        .header("Authorization", &auth)
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .context("连接 WebDAV 探测文件失败")?;

    let code = resp.status().as_u16();
    if code == 200 {
        let count = resp
            .json::<RemoteWebVaultPayload>()
            .await
            .map(|p| p.items.len())
            .unwrap_or(0);
        return Ok(format!("连接成功！云端已发现 {count} 条网页智库记录"));
    }
    if code == 404 {
        return Ok("连接成功！云端目录已就绪，首次同步将自动上传本地网页智库".to_string());
    }
    if code == 401 {
        anyhow::bail!("WebDAV 认证失败（401）：请检查账号或应用密码");
    }
    anyhow::bail!("WebDAV 探测返回状态码：{code}");
}

/// Bidirectional LWW + Tombstone merge between local and remote web vaults.
/// Returns (merged_items, merged_tombstones, pulled_count, pushed_count, deleted_count, local_changed, remote_changed).
fn merge_vaults(
    local_items: &[SavedWebsite],
    local_tombstones: &HashMap<String, String>,
    remote: &RemoteWebVaultPayload,
) -> (
    Vec<SavedWebsite>,
    HashMap<String, String>,
    usize,
    usize,
    usize,
    bool,
    bool,
) {
    // 1. Merge tombstones (keep newest deleted_at)
    let mut tombstones = local_tombstones.clone();
    for (id, ts) in &remote.tombstones {
        tombstones
            .entry(id.clone())
            .and_modify(|cur| {
                if ts > cur {
                    *cur = ts.clone();
                }
            })
            .or_insert_with(|| ts.clone());
    }

    let mut local_map: HashMap<String, &SavedWebsite> = HashMap::new();
    for it in local_items {
        local_map.insert(it.id.clone(), it);
    }
    let mut remote_map: HashMap<String, &SavedWebsite> = HashMap::new();
    for it in &remote.items {
        remote_map.insert(it.id.clone(), it);
    }

    let mut all_ids: Vec<String> = local_map.keys().cloned().collect();
    for id in remote_map.keys() {
        if !local_map.contains_key(id) {
            all_ids.push(id.clone());
        }
    }

    let mut merged: Vec<SavedWebsite> = Vec::with_capacity(all_ids.len());
    let mut pulled = 0usize;
    let mut pushed = 0usize;
    let mut deleted = 0usize;
    let mut local_changed = false;
    let mut remote_changed = false;

    for id in all_ids {
        let loc = local_map.get(&id).copied();
        let rem = remote_map.get(&id).copied();
        let tomb = tombstones.get(&id).map(|s| s.as_str());

        let winner = match (loc, rem) {
            (Some(l), Some(r)) => {
                if r.updated_at > l.updated_at {
                    pulled += 1;
                    local_changed = true;
                    r
                } else if l.updated_at > r.updated_at {
                    pushed += 1;
                    remote_changed = true;
                    l
                } else {
                    l
                }
            }
            (Some(l), None) => {
                if let Some(t) = tomb {
                    if t >= l.updated_at.as_str() {
                        deleted += 1;
                        local_changed = true;
                        continue;
                    }
                }
                pushed += 1;
                remote_changed = true;
                l
            }
            (None, Some(r)) => {
                if let Some(t) = tomb {
                    if t >= r.updated_at.as_str() {
                        deleted += 1;
                        remote_changed = true;
                        continue;
                    }
                }
                pulled += 1;
                local_changed = true;
                r
            }
            (None, None) => continue,
        };

        // Check tombstone against chosen winner
        if let Some(t) = tomb {
            if t >= winner.updated_at.as_str() {
                deleted += 1;
                if loc.is_some() {
                    local_changed = true;
                }
                if rem.is_some() {
                    remote_changed = true;
                }
                continue;
            }
        }
        merged.push(winner.clone());
    }

    // Deduplicate identical final_url created independently on two devices
    let mut by_url: HashMap<String, SavedWebsite> = HashMap::new();
    for it in merged {
        let key = if it.final_url.is_empty() {
            it.url.clone()
        } else {
            it.final_url.clone()
        };
        by_url
            .entry(key)
            .and_modify(|cur| {
                if it.updated_at > cur.updated_at {
                    *cur = it.clone();
                }
            })
            .or_insert(it);
    }

    let mut deduped: Vec<SavedWebsite> = by_url.into_values().collect();
    deduped.sort_by(|a, b| b.saved_at.cmp(&a.saved_at));

    if tombstones != *local_tombstones {
        local_changed = true;
    }
    if tombstones != remote.tombstones {
        remote_changed = true;
    }

    (
        deduped,
        tombstones,
        pulled,
        pushed,
        deleted,
        local_changed,
        remote_changed,
    )
}

pub async fn sync_web_vault(cfg: &AppConfig, app: Option<&AppHandle>) -> Result<WebDavSyncStatus> {
    let _guard = sync_mutex().lock().await;

    if !cfg.webdav_enabled || !is_webdav_configured(cfg) {
        let st = WebDavSyncStatus {
            enabled: cfg.webdav_enabled,
            auto_sync: cfg.webdav_auto_sync,
            configured: is_webdav_configured(cfg),
            state: "idle".to_string(),
            last_sync_at: None,
            last_message: "尚未开启或配置 WebDAV 云端同步".to_string(),
            local_count: web_clipper::load_websites_arc().len(),
            remote_count: 0,
            pulled: 0,
            pushed: 0,
            deleted: 0,
        };
        set_status(st.clone());
        return Ok(st);
    }

    let mut syncing_st = get_sync_status(cfg);
    syncing_st.state = "syncing".to_string();
    syncing_st.last_message = "正在与 WebDAV 云端双向同步...".to_string();
    set_status(syncing_st.clone());
    if let Some(h) = app {
        let _ = h.emit("foliomind://web-sync-status", syncing_st);
    }

    // Retry transient network / 429 / 5xx errors with exponential backoff (2s, 5s); never retry 401/403
    let mut result = do_sync_inner(cfg, app).await;
    for delay_secs in [2u64, 5u64] {
        let should_retry = match &result {
            Err(e) => {
                let s = e.to_string();
                !s.contains("401") && !s.contains("403") && !s.contains("409")
            }
            Ok(_) => false,
        };
        if !should_retry {
            break;
        }
        tokio::time::sleep(Duration::from_secs(delay_secs)).await;
        result = do_sync_inner(cfg, app).await;
    }
    match result {
        Ok(st) => {
            set_status(st.clone());
            if let Some(h) = app {
                let _ = h.emit("foliomind://web-sync-status", st.clone());
            }
            Ok(st)
        }
        Err(e) => {
            let err_st = WebDavSyncStatus {
                enabled: cfg.webdav_enabled,
                auto_sync: cfg.webdav_auto_sync,
                configured: true,
                state: "error".to_string(),
                last_sync_at: Some(Local::now().format("%Y-%m-%d %H:%M:%S").to_string()),
                last_message: format!("同步失败：{}", e),
                local_count: web_clipper::load_websites_arc().len(),
                remote_count: 0,
                pulled: 0,
                pushed: 0,
                deleted: 0,
            };
            set_status(err_st.clone());
            if let Some(h) = app {
                let _ = h.emit("foliomind://web-sync-status", err_st);
            }
            Err(e)
        }
    }
}

async fn do_sync_inner(cfg: &AppConfig, app: Option<&AppHandle>) -> Result<WebDavSyncStatus> {
    let dir_url = normalize_dav_dir_url(&cfg.webdav_url)?;
    let auth = basic_auth_header(cfg.webdav_username.trim(), cfg.webdav_password.trim());
    let file_url = remote_file_url(&dir_url);
    let client = config::shared_http_client();

    let dir_known = verified_dirs()
        .read()
        .map(|g| g.contains(&dir_url))
        .unwrap_or(false);
    if !dir_known {
        ensure_remote_dir(&dir_url, &auth).await?;
        if let Ok(mut g) = verified_dirs().write() {
            g.insert(dir_url.clone());
        }
    }

    let cached_etag = remote_etag_cache()
        .read()
        .ok()
        .and_then(|g| g.get(&file_url).map(|(et, _)| et.clone()));

    // Pull remote payload with conditional If-None-Match (304 = 0 bytes downloaded)
    let mut req = client
        .get(&file_url)
        .header("Authorization", &auth)
        .timeout(Duration::from_secs(20));
    if let Some(ref et) = cached_etag {
        req = req.header("If-None-Match", et);   
    }
    let resp = req.send().await.context("拉取云端网页智库失败")?;

    let code = resp.status().as_u16();
    let resp_etag = resp
        .headers()
        .get(reqwest::header::ETAG)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());

    let (remote_payload, remote_missing) = if code == 304 {
        let cached = remote_etag_cache()
            .read()
            .ok()
            .and_then(|g| g.get(&file_url).map(|(_, p)| p.clone()))
            .unwrap_or_default();
        (cached, false)
    } else if code == 200 {
        let parsed = resp
            .json::<RemoteWebVaultPayload>()
            .await
            .unwrap_or_default();
        if let Some(et) = resp_etag {
            if let Ok(mut g) = remote_etag_cache().write() {
                g.insert(file_url.clone(), (et, parsed.clone()));
            }
        }
        (parsed, false)
    } else if code == 404 {
        (RemoteWebVaultPayload::default(), true)
    } else if code == 401 {
        anyhow::bail!("WebDAV 认证失败（401），请检查账号与应用密码");
    } else {
        anyhow::bail!("拉取云端数据返回异常状态码：{code}");
    };

    let local_items = web_clipper::load_websites_arc();
    let local_tombstones = load_tombstones();

    let (merged_items, merged_tombstones, pulled, pushed, deleted, local_changed, remote_changed) =
        merge_vaults(&local_items, &local_tombstones, &remote_payload);

    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();

    // Persist locally if anything changed from cloud
    if local_changed {
        web_clipper::save_websites(&merged_items)?;
        save_tombstones(&merged_tombstones);
        let cfg_bg = cfg.clone();
        let items_bg = merged_items.clone();
        tokio::task::spawn_blocking(move || {
            web_clipper::sync_web_vault_index(&cfg_bg, &items_bg);
        });
        if let Some(h) = app {
            let _ = h.emit("foliomind://web-vault-updated", merged_items.len());
        }
    }

    // Push to WebDAV if local had newer items/deletions or cloud file didn't exist yet
    if remote_changed || remote_missing {
        let upload = RemoteWebVaultPayload {
            schema_version: 1,
            updated_at: now.clone(),
            items: merged_items.clone(),
            tombstones: merged_tombstones,
        };
        let body = serde_json::to_vec(&upload)?;
        let mut put_resp = client
            .put(&file_url)
            .header("Authorization", &auth)
            .header("Content-Type", "application/json; charset=utf-8")
            .body(body.clone())
            .timeout(Duration::from_secs(25))
            .send()
            .await
            .context("上传合并后的网页智库到 WebDAV 失败")?;

        let mut put_code = put_resp.status().as_u16();
        if matches!(put_code, 404 | 409) {
            // Directory may have been deleted remotely; recreate once and retry PUT
            ensure_remote_dir(&dir_url, &auth).await?;
            put_resp = client
                .put(&file_url)
                .header("Authorization", &auth)
                .header("Content-Type", "application/json; charset=utf-8")
                .body(body)
                .timeout(Duration::from_secs(25))
                .send()
                .await
                .context("重试上传网页智库到 WebDAV 失败")?;
            put_code = put_resp.status().as_u16();
        }
        if !matches!(put_code, 200 | 201 | 204) {
            anyhow::bail!("WebDAV 上传失败，状态码：{put_code}");
        }
        if let Some(et) = put_resp
            .headers()
            .get(reqwest::header::ETAG)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string())
        {
            if let Ok(mut g) = remote_etag_cache().write() {
                g.insert(file_url.clone(), (et, upload));
            }
        } else if let Ok(mut g) = remote_etag_cache().write() {
            g.remove(&file_url);
        }
    }

    // Pull any pending mobile (iPhone Shortcuts) clips dropped into WebDAV inbox_clips/
    let mobile_pulled = pull_mobile_inbox_clips(cfg, &dir_url, &auth, app).await;

    let msg = if pulled == 0 && pushed == 0 && deleted == 0 && mobile_pulled == 0 {
        format!("云端已是最新（共 {} 条）", merged_items.len())
    } else if mobile_pulled > 0 {
        format!(
            "同步完成：接收 iPhone 分享 {} 条 · 拉取 {} 条 · 推送 {} 条（共 {} 条）",
            mobile_pulled,
            pulled,
            pushed,
            merged_items.len()
        )
    } else {
        format!(
            "同步完成：拉取 {} 条 · 推送 {} 条 · 同步删除 {} 条（共 {} 条）",
            pulled,
            pushed,
            deleted,
            merged_items.len()
        )
    };

    Ok(WebDavSyncStatus {
        enabled: cfg.webdav_enabled,
        auto_sync: cfg.webdav_auto_sync,
        configured: true,
        state: "ok".to_string(),
        last_sync_at: Some(now),
        last_message: msg,
        local_count: merged_items.len(),
        remote_count: merged_items.len(),
        pulled,
        pushed,
        deleted,
    })
}

/// Non-blocking debounced background sync helper called after local mutations or on startup.
/// Coalesces rapid bursts (e.g., batch-clipping 20 browser tabs) into 1 single WebDAV sync.
pub fn trigger_background_sync(app: AppHandle, cfg: AppConfig) {
    if !cfg.webdav_enabled || !cfg.webdav_auto_sync || !is_webdav_configured(&cfg) {
        return;
    }
    let my_gen = BG_SYNC_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_millis(1500)).await;
        if BG_SYNC_GEN.load(Ordering::SeqCst) != my_gen {
            return;
        }
        let _ = sync_web_vault(&cfg, Some(&app)).await;
    });
}

#[derive(Debug, Clone, Deserialize, Default)]
struct MobileInboxClip {
    #[serde(default)]
    url: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    source: String,
}

fn extract_first_url_and_note(raw_url: &str, raw_text: &str, raw_note: &str) -> (Option<String>, String) {
    static URL_RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = URL_RE.get_or_init(|| {
        regex::Regex::new(r#"https?://[^\s<>"'\]）)】]+"#).unwrap()
    });

    let combined = format!("{} {} {}", raw_url.trim(), raw_text.trim(), raw_note.trim());
    let found_url = re.find(&combined).map(|m| {
        m.as_str()
            .trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | '，' | '。' | '!' | '！'))
            .to_string()
    });

    let mut note_parts: Vec<String> = Vec::new();
    for piece in [raw_note.trim(), raw_text.trim()] {
        if piece.is_empty() {
            continue;
        }
        let cleaned = if let Some(ref u) = found_url {
            piece.replace(u.as_str(), "").trim().to_string()
        } else {
            piece.to_string()
        };
        if !cleaned.is_empty() && !note_parts.iter().any(|p| p == &cleaned) {
            note_parts.push(cleaned);
        }
    }
    (found_url, note_parts.join("\n"))
}

fn resolve_webdav_href(base_dir_url: &str, href: &str) -> Option<String> {
    let trimmed = href.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        return Some(trimmed.to_string());
    }
    if trimmed.starts_with('/') {
        let parsed = reqwest::Url::parse(base_dir_url).ok()?;
        let host = parsed.host_str()?;
        let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
        return Some(format!("{}://{}{}{}", parsed.scheme(), host, port, trimmed));
    }
    Some(format!("{}/{}", base_dir_url.trim_end_matches('/'), trimmed.trim_start_matches('/')))
}

fn collect_json_strings(val: &serde_json::Value, out: &mut Vec<String>) {
    match val {
        serde_json::Value::String(s) => {
            let t = s.trim();
            if !t.is_empty() {
                out.push(t.to_string());
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                collect_json_strings(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for (_, v) in map {
                collect_json_strings(v, out);
            }
        }
        _ => {}
    }
}

fn save_mobile_text_note_to_obsidian(cfg: &AppConfig, title: &str, body: &str) -> PathBuf {
    let base_dir = if !cfg.sync_root.trim().is_empty() && std::path::Path::new(&cfg.sync_root).exists() {
        PathBuf::from(&cfg.sync_root).join("00_收件箱")
    } else if !cfg.inbox_dir.trim().is_empty() {
        PathBuf::from(&cfg.inbox_dir)
    } else {
        config::app_data_dir().join("mobile_notes")
    };
    let _ = fs::create_dir_all(&base_dir);
    let ts = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let now_str = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let safe_title = if title.trim().is_empty() {
        format!("iPhone 知识随手记 {ts}")
    } else {
        title.trim().to_string()
    };
    let file_path = base_dir.join(format!("iPhone_随手记_{ts}.md"));
    let md = format!(
        "---\ntitle: \"{}\"\nsource: iPhone\ncreated_at: {}\ntags:\n  - iPhone随手记\n  - 知识收件箱\n---\n\n# {}\n\n{}\n",
        safe_title.replace('"', "'"),
        now_str,
        safe_title,
        body.trim()
    );
    let _ = fs::write(&file_path, md);
    file_path
}

fn emit_mobile_inbox_event(app: &AppHandle, kind: &str, ok: bool, message: impl Into<String>) {
    let _ = app.emit(
        "foliomind://web-job-done",
        serde_json::json!({
            "kind": kind,
            "id": "",
            "ok": ok,
            "message": message.into(),
        }),
    );
}

/// Polls `{webdav_url}/inbox_clips/` for JSON or TXT files dropped by iPhone Shortcuts,
/// dispatches each URL into FolioMind's non-blocking background AI + Obsidian knowledge pipeline
/// (or saves pure text snippets as Obsidian notes), and deletes processed inbox files.
async fn pull_mobile_inbox_clips(
    cfg: &AppConfig,
    dir_url: &str,
    auth: &str,
    app: Option<&AppHandle>,
) -> usize {
    let Some(app_handle) = app else {
        return 0;
    };
    let inbox_dir_url = format!("{}/{}", dir_url.trim_end_matches('/'), MOBILE_INBOX_DIR);
    let inbox_known = verified_dirs()
        .read()
        .map(|g| g.contains(&inbox_dir_url))
        .unwrap_or(false);
    if !inbox_known {
        if ensure_remote_dir(&inbox_dir_url, auth).await.is_ok() {
            if let Ok(mut g) = verified_dirs().write() {
                g.insert(inbox_dir_url.clone());
            }
        } else {
            return 0;
        }
    }

    let client = config::shared_http_client();
    let propfind = match Method::from_bytes(b"PROPFIND") {
        Ok(m) => m,
        Err(_) => return 0,
    };
    let propfind_body = r#"<?xml version="1.0" encoding="utf-8"?><D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/></D:prop></D:propfind>"#;
    let resp = match client
        .request(propfind, format!("{inbox_dir_url}/"))
        .header("Authorization", auth)
        .header("Depth", "1")
        .header("Content-Type", "application/xml; charset=utf-8")
        .body(propfind_body)
        .timeout(Duration::from_secs(15))
        .send()
        .await
    {
        Ok(r) if matches!(r.status().as_u16(), 200 | 207) => r,
        Ok(r) if r.status().as_u16() == 404 => return 0,
        Ok(r) => {
            emit_mobile_inbox_event(
                app_handle,
                "mobile_inbox",
                false,
                format!("📱 检查手机收件箱失败（WebDAV HTTP {}）", r.status().as_u16()),
            );
            return 0;
        }
        Err(e) => {
            emit_mobile_inbox_event(
                app_handle,
                "mobile_inbox",
                false,
                format!("📱 检查手机收件箱网络失败：{e}"),
            );
            return 0;
        }
    };
    let xml = resp.text().await.unwrap_or_default();
    if xml.is_empty() {
        return 0;
    }

    static HREF_RE: OnceLock<regex::Regex> = OnceLock::new();
    let href_re = HREF_RE.get_or_init(|| {
        regex::Regex::new(r"(?is)<(?:[a-z0-9_]+:)?href[^>]*>([^<]+)</(?:[a-z0-9_]+:)?href>").unwrap()
    });

    let mut file_urls: Vec<String> = Vec::new();
    for cap in href_re.captures_iter(&xml) {
        let raw_href = cap.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        if raw_href.is_empty() || raw_href.ends_with('/') {
            continue;
        }
        let trimmed_href = raw_href.trim_end_matches('/');
        if trimmed_href
            .to_lowercase()
            .ends_with(&format!("/{MOBILE_INBOX_DIR}"))
        {
            continue;
        }
        let file_name = trimmed_href.rsplit('/').next().unwrap_or("");
        if file_name.is_empty() || file_name.starts_with('.') {
            continue;
        }
        if let Some(full) = resolve_webdav_href(&inbox_dir_url, raw_href) {
            if !file_urls.contains(&full) {
                file_urls.push(full);
            }
        }
    }

    let mut processed = 0usize;
    for item_url in file_urls.into_iter().take(20) {
        let body_text = match client
            .get(&item_url)
            .header("Authorization", auth)
            .timeout(Duration::from_secs(15))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r.text().await.unwrap_or_default(),
            Ok(r) => {
                emit_mobile_inbox_event(
                    app_handle,
                    "mobile_inbox",
                    false,
                    format!("📱 拉取手机分享文件失败（HTTP {}）", r.status().as_u16()),
                );
                continue;
            }
            Err(e) => {
                emit_mobile_inbox_event(
                    app_handle,
                    "mobile_inbox",
                    false,
                    format!("📱 拉取手机分享文件失败：{e}"),
                );
                continue;
            }
        };
        let trimmed = body_text.trim();
        if trimmed.is_empty() {
            emit_mobile_inbox_event(
                app_handle,
                "mobile_inbox",
                false,
                "📱 收到一条空内容的 iPhone 分享（已跳过，请从 Safari/App「共享」菜单触发，不要直接点运行）",
            );
            let _ = client.delete(&item_url).header("Authorization", auth).send().await;
            continue;
        }

        let (url_opt, title, raw_note, src_tag) =
            if let Ok(clip) = serde_json::from_str::<MobileInboxClip>(trimmed) {
                let (u, n) = extract_first_url_and_note(&clip.url, &clip.text, &clip.note);
                let src = if clip.source.trim().is_empty() {
                    "iPhone".to_string()
                } else {
                    clip.source.trim().to_string()
                };
                (u, clip.title, n, src)
            } else if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
                let mut parts: Vec<String> = Vec::new();
                collect_json_strings(&val, &mut parts);
                let joined = parts.join("\n");
                let (u, n) = extract_first_url_and_note("", &joined, "");
                (u, String::new(), n, "iPhone".to_string())
            } else {
                let (u, n) = extract_first_url_and_note("", trimmed, "");
                (u, String::new(), n, "iPhone".to_string())
            };

        let tagged_note = if raw_note.trim().is_empty() {
            format!("[{src_tag} 分享]")
        } else {
            format!("[{src_tag} 分享] {}", raw_note.trim())
        };

        let handled = if let Some(found_url) = url_opt {
            match crate::queue_mobile_clip_in_background(
                app_handle.clone(),
                cfg.clone(),
                found_url.clone(),
                title,
                tagged_note,
            ) {
                Ok(_) => {
                    emit_mobile_inbox_event(
                        app_handle,
                        "mobile_inbox",
                        true,
                        format!("📱 收到 iPhone 分享，已加入后台 AI 提炼队列：{found_url}"),
                    );
                    true
                }
                Err(e) => {
                    emit_mobile_inbox_event(
                        app_handle,
                        "mobile_inbox",
                        false,
                        format!("📱 iPhone 分享入队失败（{found_url}）：{e}"),
                    );
                    false
                }
            }
        } else if !raw_note.trim().is_empty() {
            let cfg_note = cfg.clone();
            let title_note = title.clone();
            let body_note = tagged_note.clone();
            let app_note = app_handle.clone();
            tokio::task::spawn_blocking(move || {
                let saved_path = save_mobile_text_note_to_obsidian(&cfg_note, &title_note, &body_note);
                let fname = saved_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("iPhone_随手记.md");
                emit_mobile_inbox_event(
                    &app_note,
                    "mobile_note",
                    true,
                    format!("📱 已归档 iPhone 随手记到 Obsidian：{fname}"),
                );
                crate::win_utils::notify_toast(
                    "📱 已归档 iPhone 知识随手记",
                    if title_note.trim().is_empty() { "已写入 Obsidian 收件箱" } else { &title_note },
                    "纯文本知识片段已自动转为 Markdown 笔记",
                );
            });
            true
        } else {
            emit_mobile_inbox_event(
                app_handle,
                "mobile_inbox",
                false,
                "📱 收到一条空内容的 iPhone 分享（已跳过，请从 Safari/App「共享」菜单触发，不要直接点运行）",
            );
            true
        };

        if handled {
            processed += 1;
            let _ = client
                .delete(&item_url)
                .header("Authorization", auth)
                .timeout(Duration::from_secs(10))
                .send()
                .await;
        }
    }

    processed
}
