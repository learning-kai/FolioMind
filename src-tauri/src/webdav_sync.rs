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

    let msg = if pulled == 0 && pushed == 0 && deleted == 0 {
        format!("云端已是最新（共 {} 条）", merged_items.len())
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
