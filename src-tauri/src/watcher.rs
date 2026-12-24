use crate::atlas;
use crate::config;
use crate::dedup::{norm_path_key, GlobalDedupIndex};
use crate::extractor;
use crate::models::{AppConfig, LiveEventPayload, WatcherRuntimeStatus, WatcherState};
use crate::ollama;
use crate::organizer;
use crate::updater;
use crate::win_utils;
use base64::Engine;
use chrono::Local;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::RwLock;
use walkdir::WalkDir;

const WECHAT_DOC_EXTS: &[&str] = &[
    ".pdf", ".doc", ".docx", ".ppt", ".pptx", ".xls", ".xlsx", ".md", ".txt", ".csv",
];
const SCREENSHOT_EXTS: &[&str] = &[".png", ".jpg", ".jpeg", ".webp"];

/// Panic-safe & cancel-safe RAII guard for `SharedState::busy`.
/// Eliminates TOCTOU races and permanent organizer deadlocks.
pub struct BusyGuard {
    state: Arc<SharedState>,
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        self.state
            .busy
            .store(false, std::sync::atomic::Ordering::Release);
    }
}

pub struct SharedState {
    pub config: RwLock<AppConfig>,
    pub busy: std::sync::atomic::AtomicBool,
    pub current_stage: RwLock<String>,
    pub last_activity: RwLock<Option<String>>,
    pub wechat_baseline_count: RwLock<usize>,
    pub running: RwLock<bool>,
}

impl SharedState {
    pub fn new(cfg: AppConfig) -> Self {
        Self {
            config: RwLock::new(cfg),
            busy: std::sync::atomic::AtomicBool::new(false),
            current_stage: RwLock::new("待命中 · 5 合 1 静默守护已就绪".to_string()),
            last_activity: RwLock::new(None),
            wechat_baseline_count: RwLock::new(0),
            running: RwLock::new(true),
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(std::sync::atomic::Ordering::Acquire)
    }

    pub fn try_acquire_busy(self: &Arc<Self>) -> Option<BusyGuard> {
        self.busy
            .compare_exchange(
                false,
                true,
                std::sync::atomic::Ordering::AcqRel,
                std::sync::atomic::Ordering::Acquire,
            )
            .ok()
            .map(|_| BusyGuard {
                state: Arc::clone(self),
            })
    }

    pub async fn status(&self) -> WatcherRuntimeStatus {
        WatcherRuntimeStatus {
            running: *self.running.read().await,
            busy: self.is_busy(),
            current_stage: self.current_stage.read().await.clone(),
            last_activity: self.last_activity.read().await.clone(),
            wechat_baseline_count: *self.wechat_baseline_count.read().await,
            autostart_enabled: win_utils::is_autostart_enabled(),
        }
    }
}

fn emit_live(app: &AppHandle, kind: &str, msg: &str) {
    let payload = LiveEventPayload {
        kind: kind.to_string(),
        message: msg.to_string(),
        timestamp: Local::now().format("%H:%M:%S").to_string(),
    };
    let _ = app.emit("foliomind://event", payload);
}

fn load_watcher_state() -> WatcherState {
    fs::read_to_string(config::watcher_state_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_watcher_state(ws: &WatcherState) {
    let p = config::watcher_state_path();
    if let Ok(body) = serde_json::to_string_pretty(ws) {
        let _ = config::atomic_write_bytes(&p, body.as_bytes());
    }
}

fn mtime_ns_from_meta(m: &fs::Metadata) -> i64 {
    m.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

fn collect_wechat_docs(root: &Path, recent_only: bool) -> Vec<(PathBuf, i64, u64)> {
    if !root.exists() {
        return Vec::new();
    }
    let mut month_dirs = Vec::new();
    let mut results = Vec::new();
    if let Ok(rd) = fs::read_dir(root) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_dir() {
                month_dirs.push(p);
            } else if p.is_file() {
                let ext = extractor::ext_lower(&p);
                let name = entry.file_name().to_string_lossy().to_string();
                if !name.starts_with("~$") && WECHAT_DOC_EXTS.iter().any(|e| *e == ext) {
                    if let Ok(m) = entry.metadata() {
                        if m.len() > 0 {
                            results.push((p.clone(), mtime_ns_from_meta(&m), m.len()));
                        }
                    }
                }
            }
        }
    }
    month_dirs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    let scan = if recent_only {
        &month_dirs[..month_dirs.len().min(3)]
    } else {
        &month_dirs[..]
    };
    for dir in scan {
        for entry in WalkDir::new(dir).into_iter().flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if name.starts_with("~$") || name.starts_with('.') {
                continue;
            }
            let ext = extractor::ext_lower(entry.path());
            if !WECHAT_DOC_EXTS.iter().any(|e| *e == ext) {
                continue;
            }
            if let Ok(m) = entry.metadata() {
                if m.len() > 0 {
                    results.push((entry.path().to_path_buf(), mtime_ns_from_meta(&m), m.len()));
                }
            }
        }
    }
    results
}

async fn poll_wechat(
    cfg: &AppConfig,
    ws: &mut WatcherState,
    pending_sizes: &mut HashMap<String, u64>,
    state: &Arc<SharedState>,
    app: &AppHandle,
) {
    if !cfg.enable_wechat_copy || cfg.wechat_files_dir.trim().is_empty() {
        return;
    }
    let root = Path::new(&cfg.wechat_files_dir);
    if !root.exists() {
        return;
    }

    if ws.wechat_seen.is_none() {
        let mut seen = HashMap::new();
        for (p, mt, _) in collect_wechat_docs(root, false) {
            seen.insert(norm_path_key(&p), mt);
        }
        *state.wechat_baseline_count.write().await = seen.len();
        ws.wechat_seen = Some(seen);
        save_watcher_state(ws);
        return;
    }

    let seen = ws.wechat_seen.as_mut().unwrap();
    *state.wechat_baseline_count.write().await = seen.len();

    let mut ready = Vec::new();
    for (p, mt, sz) in collect_wechat_docs(root, true) {
        let key = norm_path_key(&p);
        if seen.contains_key(&key) {
            continue;
        }
        if pending_sizes.get(&key) == Some(&sz) {
            ready.push((p, mt, key.clone()));
            pending_sizes.remove(&key);
        } else {
            pending_sizes.insert(key, sz);
        }
    }
    if ready.is_empty() {
        return;
    }

    let mut dedup = GlobalDedupIndex::load();
    dedup.refresh_root(Path::new(&cfg.sync_root));
    let inbox = Path::new(&cfg.inbox_dir);
    let _ = fs::create_dir_all(inbox);

    for (p, mt, key) in ready {
        let (_, dup) = dedup.find_duplicate(&p);
        if dup.is_some() {
            seen.insert(key, mt);
            continue;
        }
        let fname = p
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "wechat_doc".to_string());
        let mut dst = inbox.join(&fname);
        if dst.exists() {
            let ext = extractor::ext_lower(&p);
            let stem = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or(fname.clone());
            let mut i = 2usize;
            while inbox.join(format!("{stem}_{i}{ext}")).exists() {
                i += 1;
            }
            dst = inbox.join(format!("{stem}_{i}{ext}"));
        }
        if fs::copy(&p, &dst).is_ok() {
            seen.insert(key, mt);
            emit_live(
                app,
                "wechat_copy",
                &format!("微信新文档已安全复制送入整理箱：{fname}"),
            );
        }
    }
    save_watcher_state(ws);
}

async fn poll_screenshots(
    cfg: &AppConfig,
    ws: &mut WatcherState,
    pending_sizes: &mut HashMap<String, u64>,
    app: &AppHandle,
) {
    if !cfg.enable_screenshots_watcher || cfg.screenshots_dir.trim().is_empty() {
        return;
    }
    let root = Path::new(&cfg.screenshots_dir);
    if !root.exists() {
        return;
    }

    if ws.screenshots_seen.is_none() {
        let mut seen = Vec::new();
        if let Ok(rd) = fs::read_dir(root) {
            for e in rd.flatten() {
                if e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                    let ext = extractor::ext_lower(&e.path());
                    if SCREENSHOT_EXTS.iter().any(|x| *x == ext) {
                        seen.push(e.file_name().to_string_lossy().to_lowercase());
                    }
                }
            }
        }
        ws.screenshots_seen = Some(seen);
        save_watcher_state(ws);
        return;
    }

    let seen_vec = ws.screenshots_seen.as_mut().unwrap();
    let mut seen_set: HashSet<String> = seen_vec.iter().cloned().collect();
    let mut ready = Vec::new();

    if let Ok(rd) = fs::read_dir(root) {
        for e in rd.flatten() {
            if !e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let low = e.file_name().to_string_lossy().to_lowercase();
            let ext = extractor::ext_lower(&e.path());
            if !SCREENSHOT_EXTS.iter().any(|x| *x == ext) || seen_set.contains(&low) {
                continue;
            }
            let sz = e.metadata().map(|m| m.len()).unwrap_or(0);
            if sz == 0 {
                continue;
            }
            let key = format!("ss:{low}");
            if pending_sizes.get(&key) == Some(&sz) {
                ready.push(e.path());
                pending_sizes.remove(&key);
            } else {
                pending_sizes.insert(key, sz);
            }
        }
    }

    for img_p in ready {
        if let Ok(im) = image::open(&img_p) {
            let thumb = im.thumbnail(1024, 1024);
            let mut cur = Cursor::new(Vec::new());
            if thumb.write_to(&mut cur, image::ImageFormat::Jpeg).is_ok() {
                let b64 = base64::engine::general_purpose::STANDARD.encode(cur.into_inner());
                if let Ok((raw_cat, raw_title, summary)) = ollama::classify_screenshot(cfg, &b64).await {
                    let cat = if matches!(raw_cat.as_str(), "考研错题" | "学习笔记" | "日常截图") {
                        raw_cat
                    } else {
                        "日常截图".to_string()
                    };
                    let title = organizer::sanitize_name(&raw_title, false);
                    let date_tag = Local::now().format("%Y%m%d").to_string();
                    let ext = extractor::ext_lower(&img_p);
                    let dest_dir = root.join(&cat);
                    let _ = fs::create_dir_all(&dest_dir);
                    let mut dst = dest_dir.join(format!("{title}_{date_tag}{ext}"));
                    if dst.exists() {
                        let mut i = 2usize;
                        while dest_dir.join(format!("{title}_{date_tag}_{i}{ext}")).exists() {
                            i += 1;
                        }
                        dst = dest_dir.join(format!("{title}_{date_tag}_{i}{ext}"));
                    }
                    if organizer::safe_move(&img_p, &dst).is_ok() {
                        let new_n = dst.file_name().unwrap_or_default().to_string_lossy().to_string();
                        emit_live(app, "screenshot", &format!("截图自动归档 → {cat}\\{new_n}"));
                        if cfg.enable_toast_notifications {
                            win_utils::notify_toast(
                                &format!("🖼️ 截图已自动归档 → {cat}"),
                                &new_n,
                                &summary,
                            );
                        }
                    }
                }
            }
        }
        seen_set.insert(img_p.file_name().unwrap_or_default().to_string_lossy().to_lowercase());
    }

    let mut updated: Vec<String> = seen_set.into_iter().collect();
    updated.sort();
    if updated.len() > 500 {
        updated = updated.split_off(updated.len() - 500);
    }
    *seen_vec = updated;
    save_watcher_state(ws);
}

fn poll_bookmarks(cfg: &AppConfig, ws: &mut WatcherState, app: &AppHandle) {
    if !cfg.enable_bookmarks_sync {
        return;
    }
    let local_app = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    let bases = [
        local_app.join("Microsoft").join("Edge").join("User Data"),
        local_app.join("Google").join("Chrome").join("User Data"),
    ];
    let mut cur: HashMap<String, i64> = HashMap::new();
    for base in bases {
        if let Ok(rd) = fs::read_dir(base) {
            for prof in rd.flatten() {
                for f in ["Bookmarks", "AccountBookmarks"] {
                    let fp = prof.path().join(f);
                    if let Ok(meta) = fs::metadata(&fp) {
                        cur.insert(norm_path_key(&fp), mtime_ns_from_meta(&meta));
                    }
                }
            }
        }
    }
    if ws.bookmarks_mtime.is_none() {
        ws.bookmarks_mtime = Some(cur);
        save_watcher_state(ws);
        return;
    }
    if ws.bookmarks_mtime.as_ref() != Some(&cur) {
        ws.bookmarks_mtime = Some(cur);
        save_watcher_state(ws);
        if let Ok(cnt) = atlas::sync_browser_bookmarks(cfg) {
            emit_live(app, "bookmarks", &format!("浏览器书签已自动同步（共 {cnt} 条）"));
        }
    }
}

fn spawn_auto_ocr_if_scanned(cfg: AppConfig, pdf_paths: Vec<String>, app: AppHandle) {
    if !cfg.enable_auto_ocr || cfg.ocr_output_dir.trim().is_empty() || pdf_paths.is_empty() {
        return;
    }
    tauri::async_runtime::spawn_blocking(move || {
        for p_str in pdf_paths {
            let p = Path::new(&p_str);
            if !p.is_file() || !p_str.to_lowercase().ends_with(".pdf") {
                continue;
            }
            let (pages, txt) = extractor::extract_pdf_text(p, 500);
            if pages == 0 || pages > 60 || txt.chars().count() >= 60 {
                continue;
            }
            let stem = p
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "scan".to_string());
            let out_md = Path::new(&cfg.ocr_output_dir).join(format!("{stem}.ocr.md"));
            if out_md.exists() {
                continue;
            }
            if let Ok((done_pages, chars)) = win_utils::ocr_scanned_pdf_winrt(p, &out_md) {
                emit_live(
                    &app,
                    "ocr",
                    &format!("扫描件自动 OCR 完成：{stem}.pdf（{done_pages} 页 / {chars} 字）"),
                );
            }
        }
    });
}

/// Spawn periodic smart update checker (15s after launch, then every 6 hours).
fn spawn_update_checker(app: AppHandle, state: Arc<SharedState>) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(15)).await;
        loop {
            let cfg = state.config.read().await.clone();
            if cfg.enable_auto_update_check {
                let res = updater::check_for_updates(&cfg).await;
                if res.has_update && !res.is_skipped {
                    let _ = app.emit("foliomind://update-available", res.clone());
                    if cfg.enable_toast_notifications {
                        win_utils::notify_toast(
                            &format!("FolioMind 发现新版本 v{}", res.latest_version),
                            &res.message,
                            "前往「引擎设置 → 智能软件更新」可一键热更新",
                        );
                    }
                }
            }
            tokio::time::sleep(Duration::from_secs(6 * 3600)).await;
        }
    });
}

/// Spawn the unified 5-in-1 Tokio background daemon cleanly tied to the Tauri AppHandle.
pub fn spawn_background_daemon(app: AppHandle, state: Arc<SharedState>) {
    spawn_update_checker(app.clone(), state.clone());
    tauri::async_runtime::spawn(async move {
        let mut ws = load_watcher_state();
        let mut pending_sizes: HashMap<String, u64> = HashMap::new();
        let mut last_snapshot: Vec<String> = Vec::new();
        let mut first_seen: Option<Instant> = None;
        let mut cooldown: HashMap<String, Instant> = HashMap::new();

        let mut last_wechat = Instant::now() - Duration::from_secs(60);
        let mut last_ss = Instant::now() - Duration::from_secs(60);
        let mut last_bm = Instant::now() - Duration::from_secs(60);
        let mut last_mem_trim = Instant::now();
        let mut idle_sleep_secs: u64 = 2;

        loop {
            tokio::time::sleep(Duration::from_secs(idle_sleep_secs)).await;
            if !*state.running.read().await {
                idle_sleep_secs = 15;
                continue;
            }

            let in_standby = app.get_webview_window("main").is_none();
            let cfg = state.config.read().await.clone();
            let wechat_interval = if in_standby { 30 } else { 10 };
            let ss_interval = if in_standby { 20 } else { 6 };
            let bm_interval = if in_standby { 120 } else { 30 };

            // 1. WeChat safe copy (10s active / 30s standby; skipped when disabled)
            if cfg.enable_wechat_copy && last_wechat.elapsed() >= Duration::from_secs(wechat_interval) {
                last_wechat = Instant::now();
                poll_wechat(&cfg, &mut ws, &mut pending_sizes, &state, &app).await;
            }

            // 2. Inbox v3.0 Smart Organizer (every 2s + 3s debounce)
            if cfg.enable_inbox_watcher && !state.is_busy() {
                let now = Instant::now();
                let items: Vec<String> = organizer::list_pending_inbox_paths(&cfg)
                    .into_iter()
                    .filter_map(|p| p.file_name().map(|s| s.to_string_lossy().to_string()))
                    .filter(|n| {
                        cooldown
                            .get(n)
                            .map(|t| now.duration_since(*t) > Duration::from_secs(60))
                            .unwrap_or(true)
                    })
                    .collect();

                if items.is_empty() {
                    last_snapshot.clear();
                    first_seen = None;
                } else if items != last_snapshot {
                    last_snapshot = items.clone();
                    first_seen = Some(now);
                    *state.current_stage.write().await =
                        format!("检测到 {} 项新文件，等待稳定防抖...", items.len());
                    emit_live(&app, "stage", &format!("检测到 {} 项新文件", items.len()));
                } else if first_seen
                    .map(|t| now.duration_since(t) >= Duration::from_secs(3))
                    .unwrap_or(false)
                {
                    if let Some(_busy_guard) = state.try_acquire_busy() {
                        let app_clone = app.clone();
                        let res = organizer::process_inbox(&cfg, |msg| {
                            emit_live(&app_clone, "stage", msg);
                        })
                        .await;
                        drop(_busy_guard);
                        organizer::invalidate_pillar_stats_cache();

                        match res {
                            Ok(recs) if !recs.is_empty() => {
                                let pdfs: Vec<String> = recs
                                    .iter()
                                    .filter(|r| r.action == "moved" && r.dst.to_lowercase().ends_with(".pdf"))
                                    .map(|r| r.dst.clone())
                                    .collect();
                                spawn_auto_ocr_if_scanned(cfg.clone(), pdfs, app.clone());
                                let summary = format!("已完成 {} 项深度归档", recs.len());
                                *state.last_activity.write().await =
                                    Some(format!("{} · {summary}", Local::now().format("%H:%M:%S")));
                                *state.current_stage.write().await =
                                    "待命中 · 5 合 1 静默守护已就绪".to_string();
                                emit_live(&app, "batch_done", &summary);
                            }
                            Ok(_) => {
                                *state.current_stage.write().await =
                                    "待命中 · 5 合 1 静默守护已就绪".to_string();
                            }
                            Err(e) => {
                                for n in &items {
                                    cooldown.insert(n.clone(), Instant::now());
                                }
                                let err_s = format!("整理遇到异常（60s 后重试）: {e}");
                                *state.current_stage.write().await = err_s.clone();
                                emit_live(&app, "error", &err_s);
                            }
                        }
                    }
                    last_snapshot.clear();
                    first_seen = None;
                }
            }

            // 3. Screenshots auto-organize (6s active / 20s standby; skipped when disabled)
            if cfg.enable_screenshots_watcher
                && !state.is_busy()
                && last_ss.elapsed() >= Duration::from_secs(ss_interval)
            {
                last_ss = Instant::now();
                poll_screenshots(&cfg, &mut ws, &mut pending_sizes, &app).await;
            }

            // 4. Bookmarks auto-sync (30s active / 120s standby)
            if last_bm.elapsed() >= Duration::from_secs(bm_interval) {
                last_bm = Instant::now();
                poll_bookmarks(&cfg, &mut ws, &app);
            }

            // 5. Adaptive idle backoff + periodic memory trim in tray standby
            if in_standby && last_snapshot.is_empty() && !state.is_busy() {
                idle_sleep_secs = (idle_sleep_secs * 2).min(12);
                if last_mem_trim.elapsed() >= Duration::from_secs(300) {
                    last_mem_trim = Instant::now();
                    crate::evict_all_idle_caches_and_trim();
                }
            } else {
                idle_sleep_secs = 2;
            }
        }
    });
}
