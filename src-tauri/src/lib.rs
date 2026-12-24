pub mod atlas;
pub mod browser_bridge;
pub mod config;
pub mod dedup;
pub mod dna;
pub mod extractor;
pub mod fast_index;
pub mod file_intel;
pub mod mcp;
pub mod mcp_server;
pub mod models;
pub mod ollama;
pub mod organizer;
pub mod pinyin_match;
pub mod updater;
pub mod vector_index;
pub mod watcher;
pub mod web_clipper;
pub mod webdav_sync;
pub mod win_utils;

use crate::models::{
    AppConfig, AtlasSyncResult, FileSearchResponse, FolderDnaReport, KnowledgeEntry, MoveRecord,
    OllamaStatus, PillarStats, SavedWebsite, UndoResult, UpdateApplyResult,
    UpdateCheckResult, VaultIndexResult, WatcherRuntimeStatus, WebDavSyncStatus,
};
use crate::watcher::SharedState;
use std::sync::Arc;
use tauri::{
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, State, WindowEvent,
};

#[tauri::command]
async fn get_config(state: State<'_, Arc<SharedState>>) -> Result<AppConfig, String> {
    Ok(state.config.read().await.clone())
}

#[tauri::command]
async fn save_config(
    cfg: AppConfig,
    state: State<'_, Arc<SharedState>>,
) -> Result<AppConfig, String> {
    config::save_config(&cfg).map_err(|e| e.to_string())?;
    config::ensure_base_dirs(&cfg);
    *state.config.write().await = cfg.clone();
    Ok(cfg)
}

#[tauri::command]
async fn get_rules(state: State<'_, Arc<SharedState>>) -> Result<String, String> {
    let cfg = state.config.read().await.clone();
    Ok(config::read_rules_text(&cfg))
}

#[tauri::command]
async fn save_rules(
    content: String,
    state: State<'_, Arc<SharedState>>,
) -> Result<(), String> {
    let cfg = state.config.read().await.clone();
    config::write_rules_text(&cfg, &content).map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_stats(state: State<'_, Arc<SharedState>>) -> Result<PillarStats, String> {
    let cfg = state.config.read().await.clone();
    tokio::task::spawn_blocking(move || organizer::compute_pillar_stats(&cfg))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_runtime_status(
    state: State<'_, Arc<SharedState>>,
) -> Result<WatcherRuntimeStatus, String> {
    Ok(state.status().await)
}

#[tauri::command]
async fn toggle_watcher_running(
    running: bool,
    state: State<'_, Arc<SharedState>>,
) -> Result<bool, String> {
    *state.running.write().await = running;
    *state.current_stage.write().await = if running {
        "待命中 · 5 合 1 静默守护已就绪".to_string()
    } else {
        "已暂停后台自动监听".to_string()
    };
    Ok(running)
}

#[tauri::command]
async fn get_history() -> Result<Vec<MoveRecord>, String> {
    let mut hist = organizer::load_undo_history();
    hist.reverse();
    Ok(hist)
}

#[tauri::command]
async fn dispatch_paths_to_inbox(
    paths: Vec<String>,
    state: State<'_, Arc<SharedState>>,
) -> Result<(usize, usize), String> {
    let cfg = state.config.read().await.clone();
    tokio::task::spawn_blocking(move || organizer::dispatch_into_inbox(&cfg, &paths))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn trigger_organize_now(
    app: AppHandle,
    state: State<'_, Arc<SharedState>>,
) -> Result<Vec<MoveRecord>, String> {
    let Some(_busy_guard) = state.inner().try_acquire_busy() else {
        return Err("当前正在执行整理任务，请稍候片刻".to_string());
    };
    let cfg = state.config.read().await.clone();
    let app_clone = app.clone();
    let res = organizer::process_inbox(&cfg, |msg| {
        let _ = app_clone.emit(
            "foliomind://event",
            models::LiveEventPayload {
                kind: "stage".to_string(),
                message: msg.to_string(),
                timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
            },
        );
    })
    .await;
    drop(_busy_guard);
    organizer::invalidate_pillar_stats_cache();

    match res {
        Ok(recs) => {
            *state.current_stage.write().await = "待命中 · 5 合 1 静默守护已就绪".to_string();
            if !recs.is_empty() {
                *state.last_activity.write().await = Some(format!(
                    "{} · 手动触发完成 {} 项",
                    chrono::Local::now().format("%H:%M:%S"),
                    recs.len()
                ));
                let _ = app.emit(
                    "foliomind://event",
                    models::LiveEventPayload {
                        kind: "batch_done".to_string(),
                        message: format!("已完成 {} 项归档", recs.len()),
                        timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                    },
                );
            }
            Ok(recs)
        }
        Err(e) => {
            *state.current_stage.write().await = format!("整理失败: {e}");
            Err(e.to_string())
        }
    }
}

#[tauri::command]
async fn undo_batch_cmd(
    batch_id: Option<String>,
    reason: Option<String>,
    state: State<'_, Arc<SharedState>>,
) -> Result<UndoResult, String> {
    let cfg = state.config.read().await.clone();
    let res = tokio::task::spawn_blocking(move || {
        let r = organizer::undo_batch(&cfg, batch_id.as_deref(), reason.as_deref());
        organizer::invalidate_pillar_stats_cache();
        r
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    Ok(res)
}

#[tauri::command]
async fn check_ollama_cmd(ollama_url: Option<String>, state: State<'_, Arc<SharedState>>) -> Result<OllamaStatus, String> {
    let url = match ollama_url {
        Some(u) if !u.trim().is_empty() => u,
        _ => state.config.read().await.ollama_url.clone(),
    };
    Ok(ollama::check_status(&url).await)
}

#[tauri::command]
async fn sync_atlas_cmd(state: State<'_, Arc<SharedState>>) -> Result<AtlasSyncResult, String> {
    let cfg = state.config.read().await.clone();
    tokio::task::spawn_blocking(move || atlas::sync_obsidian_atlas(&cfg))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn sync_bookmarks_cmd(state: State<'_, Arc<SharedState>>) -> Result<usize, String> {
    let cfg = state.config.read().await.clone();
    tokio::task::spawn_blocking(move || atlas::sync_browser_bookmarks(&cfg))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn reveal_path_cmd(path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || win_utils::reveal_in_explorer(&path))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_path_cmd(path: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || win_utils::open_with_default_app(&path))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn set_autostart_cmd(enabled: bool) -> Result<bool, String> {
    tokio::task::spawn_blocking(move || {
        win_utils::set_autostart(enabled)?;
        Ok::<bool, anyhow::Error>(win_utils::is_autostart_enabled())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn install_sendto_cmd() -> Result<String, String> {
    tokio::task::spawn_blocking(win_utils::install_sendto_shortcut)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn list_mcp_servers_cmd() -> Result<Vec<mcp::McpServerConfig>, String> {
    tokio::task::spawn_blocking(mcp::load_servers)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn upsert_mcp_server_cmd(server: mcp::McpServerConfig) -> Result<Vec<mcp::McpServerConfig>, String> {
    tokio::task::spawn_blocking(move || mcp::upsert_server(server))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_mcp_server_cmd(server_id: String) -> Result<Vec<mcp::McpServerConfig>, String> {
    tokio::task::spawn_blocking(move || mcp::delete_server(&server_id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn import_mcp_json_cmd(raw_json: String) -> Result<(usize, Vec<mcp::McpServerConfig>), String> {
    tokio::task::spawn_blocking(move || mcp::import_from_json(&raw_json))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn probe_mcp_server_cmd(server_id: String) -> Result<mcp::McpProbeResult, String> {
    Ok(mcp::probe_server(&server_id).await)
}

#[tauri::command]
async fn call_mcp_tool_cmd(
    server_id: String,
    tool_name: String,
    arguments: serde_json::Value,
) -> Result<mcp::McpToolCallResult, String> {
    Ok(mcp::call_tool(&server_id, &tool_name, arguments).await)
}

#[tauri::command]
fn get_self_mcp_info_cmd() -> Result<mcp_server::SelfMcpInfo, String> {
    Ok(mcp_server::get_self_mcp_info())
}

#[tauri::command]
fn register_self_mcp_to_client_cmd(client_id: String) -> Result<String, String> {
    mcp_server::register_into_client(&client_id).map_err(|e| e.to_string())
}

#[tauri::command]
async fn self_test_mcp_server_cmd() -> Result<mcp::McpProbeResult, String> {
    Ok(mcp::probe_self_mcp_server().await)
}

// ---------- Smart Software Updater ----------

#[tauri::command]
fn get_app_version_cmd() -> String {
    updater::CURRENT_VERSION.to_string()
}

#[tauri::command]
async fn check_update_cmd(state: State<'_, Arc<SharedState>>) -> Result<UpdateCheckResult, String> {
    let cfg = state.config.read().await.clone();
    Ok(updater::check_for_updates(&cfg).await)
}

#[tauri::command]
async fn download_and_apply_update_cmd(
    app: AppHandle,
    check: UpdateCheckResult,
    state: State<'_, Arc<SharedState>>,
) -> Result<UpdateApplyResult, String> {
    let cfg = state.config.read().await.clone();
    let res = updater::download_and_apply_update(&app, &cfg, &check)
        .await
        .map_err(|e| e.to_string())?;
    if res.will_restart {
        let app_h = app.clone();
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(650)).await;
            app_h.exit(0);
        });
    }
    Ok(res)
}

#[tauri::command]
async fn skip_update_version_cmd(
    version: String,
    state: State<'_, Arc<SharedState>>,
) -> Result<AppConfig, String> {
    let mut cfg = state.config.read().await.clone();
    cfg.skipped_update_version = version.trim().trim_start_matches(['v', 'V']).to_string();
    config::save_config(&cfg).map_err(|e| e.to_string())?;
    *state.config.write().await = cfg.clone();
    Ok(cfg)
}

// ---------- Web Vault & AI Content Recognition ----------

#[tauri::command]
fn list_saved_websites_cmd() -> Result<Vec<SavedWebsite>, String> {
    Ok(web_clipper::load_websites())
}

#[tauri::command]
async fn clip_website_cmd(
    app: AppHandle,
    url: String,
    user_note: Option<String>,
    state: State<'_, Arc<SharedState>>,
) -> Result<SavedWebsite, String> {
    let cfg = state.config.read().await.clone();
    let note = user_note.unwrap_or_default();
    let app_clone = app.clone();
    let saved = web_clipper::clip_and_save_website(&cfg, &url, &note, move |stage| {
        let _ = app_clone.emit(
            "foliomind://event",
            models::LiveEventPayload {
                kind: "stage".to_string(),
                message: stage.to_string(),
                timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
            },
        );
    })
    .await
    .map_err(|e| e.to_string())?;

    let _ = app.emit(
        "foliomind://event",
        models::LiveEventPayload {
            kind: "web_saved".to_string(),
            message: format!("已收录网页并完成智能识别：{}", saved.title),
            timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
        },
    );
    webdav_sync::trigger_background_sync(app, cfg);
    Ok(saved)
}

use std::sync::atomic::{AtomicU64, Ordering};

static WEB_JOB_CANCEL_GEN: AtomicU64 = AtomicU64::new(0);

fn web_job_semaphore() -> &'static Arc<tokio::sync::Semaphore> {
    static SEM: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
    SEM.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(2)))
}

fn web_active_jobs() -> &'static std::sync::RwLock<Vec<String>> {
    static JOBS: std::sync::OnceLock<std::sync::RwLock<Vec<String>>> = std::sync::OnceLock::new();
    JOBS.get_or_init(|| std::sync::RwLock::new(Vec::new()))
}

fn emit_web_jobs(app: &AppHandle) {
    let snapshot = web_active_jobs()
        .read()
        .map(|g| g.clone())
        .unwrap_or_default();
    let _ = app.emit("foliomind://web-jobs", snapshot);
}

#[tauri::command]
async fn get_web_background_jobs_cmd() -> Vec<String> {
    web_active_jobs()
        .read()
        .map(|g| g.clone())
        .unwrap_or_default()
}

#[tauri::command]
async fn cancel_web_background_jobs_cmd(app: AppHandle) -> usize {
    WEB_JOB_CANCEL_GEN.fetch_add(1, Ordering::SeqCst);
    let cleared = if let Ok(mut g) = web_active_jobs().write() {
        let n = g.len();
        g.clear();
        n
    } else {
        0
    };
    emit_web_jobs(&app);
    cleared
}

/// Batch-enqueues multiple website IDs for background reanalysis (supports one-click cancel).
#[tauri::command]
async fn queue_batch_reanalyze_cmd(
    app: AppHandle,
    ids: Vec<String>,
    state: State<'_, Arc<SharedState>>,
) -> Result<usize, String> {
    let cfg = state.config.read().await.clone();
    let my_cancel_gen = WEB_JOB_CANCEL_GEN.load(Ordering::SeqCst);
    let mut queued = 0usize;

    for id in ids {
        let should_queue = if let Ok(mut g) = web_active_jobs().write() {
            if g.contains(&id) {
                false
            } else {
                g.push(id.clone());
                true
            }
        } else {
            false
        };
        if !should_queue {
            continue;
        }
        queued += 1;
        let app_bg = app.clone();
        let cfg_bg = cfg.clone();
        let id_bg = id.clone();
        tauri::async_runtime::spawn(async move {
            let _permit = web_job_semaphore().acquire().await;
            if WEB_JOB_CANCEL_GEN.load(Ordering::SeqCst) != my_cancel_gen {
                return;
            }
            let app_stage = app_bg.clone();
            let res = web_clipper::reanalyze_website(&cfg_bg, &id_bg, move |stage| {
                let _ = app_stage.emit(
                    "foliomind://event",
                    models::LiveEventPayload {
                        kind: "stage".to_string(),
                        message: stage.to_string(),
                        timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                    },
                );
            })
            .await;

            if let Ok(mut g) = web_active_jobs().write() {
                g.retain(|k| k != &id_bg);
            }
            emit_web_jobs(&app_bg);

            if let Ok(updated) = res {
                let _ = app_bg.emit("foliomind://web-clipped", updated.clone());
                webdav_sync::trigger_background_sync(app_bg.clone(), cfg_bg);
            }
        });
    }
    emit_web_jobs(&app);
    Ok(queued)
}

/// Two-phase non-blocking clip: persists & emits an instant placeholder card in <10ms,
/// then upgrades it in-place once full HTML probing + local AI finishes in the background.
#[tauri::command]
async fn queue_clip_website_cmd(
    app: AppHandle,
    url: String,
    user_note: Option<String>,
    state: State<'_, Arc<SharedState>>,
) -> Result<String, String> {
    let norm = web_clipper::normalize_url(&url).map_err(|e| e.to_string())?;
    let note = user_note.unwrap_or_default();
    let placeholder = web_clipper::upsert_placeholder_website(&norm, &note)
        .map_err(|e| e.to_string())?;
    let job_key = placeholder.id.clone();
    let _ = app.emit("foliomind://web-clipped", placeholder);

    if let Ok(mut g) = web_active_jobs().write() {
        if g.contains(&job_key) {
            return Ok(job_key);
        }
        g.push(job_key.clone());
    }
    emit_web_jobs(&app);

    let cfg = state.config.read().await.clone();
    let app_bg = app.clone();
    let job_key_bg = job_key.clone();

    tauri::async_runtime::spawn(async move {
        let _permit = web_job_semaphore().acquire().await;
        let app_stage = app_bg.clone();
        let res = web_clipper::clip_and_save_website(&cfg, &norm, &note, move |stage| {
            let _ = app_stage.emit(
                "foliomind://event",
                models::LiveEventPayload {
                    kind: "stage".to_string(),
                    message: stage.to_string(),
                    timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                },
            );
        })
        .await;

        if let Ok(mut g) = web_active_jobs().write() {
            g.retain(|k| k != &job_key_bg);
        }
        emit_web_jobs(&app_bg);

        match res {
            Ok(saved) => {
                let _ = app_bg.emit("foliomind://web-clipped", saved.clone());
                let _ = app_bg.emit(
                    "foliomind://web-job-done",
                    serde_json::json!({
                        "ok": true,
                        "kind": "clip",
                        "id": saved.id,
                        "title": saved.title,
                        "message": if saved.ai_analyzed {
                            format!("后台已收录并识别：{}（{} · {}）", saved.title, saved.site_type, saved.category)
                        } else {
                            format!("后台已离线收录：{}", saved.title)
                        }
                    }),
                );
                webdav_sync::trigger_background_sync(app_bg, cfg);
            }
            Err(e) => {
                let _ = app_bg.emit(
                    "foliomind://web-job-done",
                    serde_json::json!({
                        "ok": false,
                        "kind": "clip",
                        "id": job_key_bg,
                        "title": norm,
                        "message": format!("后台收录失败（{}）：{}", norm, e)
                    }),
                );
            }
        }
    });

    Ok(job_key)
}

/// Non-blocking fire-and-forget browser extension clip: persists & emits an instant placeholder
/// card in <50ms, then runs DOM + site-probe + local AI analysis inside the shared background
/// semaphore queue so Edge/Chrome popup never blocks or gets killed on close.
pub fn queue_browser_clip_in_background(
    app: AppHandle,
    cfg: models::AppConfig,
    input: web_clipper::BrowserClipInput,
) -> Result<models::SavedWebsite, String> {
    let norm = web_clipper::normalize_url(&input.url).map_err(|e| e.to_string())?;
    let mut placeholder = web_clipper::upsert_placeholder_website(&norm, &input.user_note)
        .map_err(|e| e.to_string())?;
    let trimmed_title = input.title.trim();
    if !trimmed_title.is_empty() && placeholder.title != trimmed_title {
        placeholder.title = trimmed_title.to_string();
    }
    let job_key = placeholder.id.clone();
    let _ = app.emit("foliomind://web-clipped", placeholder.clone());

    let already_queued = if let Ok(mut g) = web_active_jobs().write() {
        if g.contains(&job_key) {
            true
        } else {
            g.push(job_key.clone());
            false
        }
    } else {
        false
    };
    if already_queued {
        return Ok(placeholder);
    }
    emit_web_jobs(&app);

    let app_bg = app.clone();
    let job_key_bg = job_key.clone();
    let fallback_title = placeholder.title.clone();

    tauri::async_runtime::spawn(async move {
        let _permit = web_job_semaphore().acquire().await;
        let res = web_clipper::clip_website_from_browser(&cfg, input).await;

        if let Ok(mut g) = web_active_jobs().write() {
            g.retain(|k| k != &job_key_bg);
        }
        emit_web_jobs(&app_bg);

        match res {
            Ok(saved) => {
                let _ = app_bg.emit("foliomind://web-clipped", saved.clone());
                let _ = app_bg.emit(
                    "foliomind://web-job-done",
                    serde_json::json!({
                        "ok": true,
                        "kind": "clip",
                        "id": saved.id,
                        "title": saved.title,
                        "message": if saved.ai_analyzed {
                            format!("后台已收录并识别：{}（{} · {}）", saved.title, saved.site_type, saved.category)
                        } else {
                            format!("后台已快速收录：{}", saved.title)
                        }
                    }),
                );
                let toast_title = saved.title.clone();
                let toast_sub = format!("{} · {}", saved.category, saved.domain);
                webdav_sync::trigger_background_sync(app_bg, cfg);
                tokio::task::spawn_blocking(move || {
                    win_utils::notify_toast(
                        "🌐 已收藏到 FolioMind 网页智库",
                        &toast_title,
                        &toast_sub,
                    );
                });
            }
            Err(e) => {
                let _ = app_bg.emit(
                    "foliomind://web-job-done",
                    serde_json::json!({
                        "ok": false,
                        "kind": "clip",
                        "id": job_key_bg,
                        "title": fallback_title,
                        "message": format!("浏览器插件后台收录失败（{}）：{}", norm, e)
                    }),
                );
            }
        }
    });

    Ok(placeholder)
}

/// Non-blocking fire-and-forget mobile (iPhone Shortcuts via WebDAV inbox) clip:
/// creates an instant placeholder card in <50ms, then runs full webpage/article extraction,
/// whole-site AI analysis, and automatic Obsidian knowledge-note archiving in the background.
pub fn queue_mobile_clip_in_background(
    app: AppHandle,
    cfg: models::AppConfig,
    url: String,
    title: String,
    user_note: String,
) -> Result<String, String> {
    let norm = web_clipper::normalize_url(&url).map_err(|e| e.to_string())?;
    let mut placeholder = web_clipper::upsert_placeholder_website(&norm, &user_note)
        .map_err(|e| e.to_string())?;
    let trimmed_title = title.trim();
    if !trimmed_title.is_empty() && placeholder.title != trimmed_title {
        placeholder.title = trimmed_title.to_string();
    }
    let job_key = placeholder.id.clone();
    let _ = app.emit("foliomind://web-clipped", placeholder.clone());

    let already_queued = if let Ok(mut g) = web_active_jobs().write() {
        if g.contains(&job_key) {
            true
        } else {
            g.push(job_key.clone());
            false
        }
    } else {
        false
    };
    if already_queued {
        return Ok(job_key);
    }
    emit_web_jobs(&app);

    let app_bg = app.clone();
    let job_key_bg = job_key.clone();
    let fallback_title = placeholder.title.clone();

    tauri::async_runtime::spawn(async move {
        let _permit = web_job_semaphore().acquire().await;
        let app_stage = app_bg.clone();
        let res = web_clipper::clip_and_save_website(&cfg, &norm, &user_note, move |stage| {
            let _ = app_stage.emit(
                "foliomind://event",
                models::LiveEventPayload {
                    kind: "stage".to_string(),
                    message: format!("[iPhone 分享] {stage}"),
                    timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                },
            );
        })
        .await;

        if let Ok(mut g) = web_active_jobs().write() {
            g.retain(|k| k != &job_key_bg);
        }
        emit_web_jobs(&app_bg);

        match res {
            Ok(saved) => {
                let _ = app_bg.emit("foliomind://web-clipped", saved.clone());
                let _ = app_bg.emit(
                    "foliomind://web-job-done",
                    serde_json::json!({
                        "ok": true,
                        "kind": "clip",
                        "id": saved.id,
                        "title": saved.title,
                        "message": if saved.ai_analyzed {
                            format!("📱 已自动收录 iPhone 分享：{}（{} · {}）", saved.title, saved.site_type, saved.category)
                        } else {
                            format!("📱 已离线收录 iPhone 分享：{}", saved.title)
                        }
                    }),
                );
                let toast_title = saved.title.clone();
                let toast_sub = format!("{} · {}", saved.category, saved.domain);
                webdav_sync::trigger_background_sync(app_bg, cfg);
                tokio::task::spawn_blocking(move || {
                    win_utils::notify_toast(
                        "📱 已自动收录来自 iPhone 的分享",
                        &toast_title,
                        &toast_sub,
                    );
                });
            }
            Err(e) => {
                let _ = app_bg.emit(
                    "foliomind://web-job-done",
                    serde_json::json!({
                        "ok": false,
                        "kind": "clip",
                        "id": job_key_bg,
                        "title": fallback_title,
                        "message": format!("iPhone 分享后台收录失败（{}）：{}", norm, e)
                    }),
                );
            }
        }
    });

    Ok(job_key)
}

/// Non-blocking fire-and-forget reanalysis: lets users rapid-fire click「重识」on multiple sites
/// and switch tabs freely while Rust processes them in the background.
#[tauri::command]
async fn queue_reanalyze_website_cmd(
    app: AppHandle,
    id: String,
    state: State<'_, Arc<SharedState>>,
) -> Result<(), String> {
    if let Ok(mut g) = web_active_jobs().write() {
        if g.contains(&id) {
            return Ok(());
        }
        g.push(id.clone());
    }
    emit_web_jobs(&app);

    let cfg = state.config.read().await.clone();
    let app_bg = app.clone();
    let id_bg = id.clone();

    tauri::async_runtime::spawn(async move {
        let _permit = web_job_semaphore().acquire().await;
        let app_stage = app_bg.clone();
        let res = web_clipper::reanalyze_website(&cfg, &id_bg, move |stage| {
            let _ = app_stage.emit(
                "foliomind://event",
                models::LiveEventPayload {
                    kind: "stage".to_string(),
                    message: stage.to_string(),
                    timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                },
            );
        })
        .await;

        if let Ok(mut g) = web_active_jobs().write() {
            g.retain(|k| k != &id_bg);
        }
        emit_web_jobs(&app_bg);

        match res {
            Ok(updated) => {
                let _ = app_bg.emit("foliomind://web-clipped", updated.clone());
                let _ = app_bg.emit(
                    "foliomind://web-job-done",
                    serde_json::json!({
                        "ok": true,
                        "kind": "reanalyze",
                        "id": updated.id,
                        "title": updated.title,
                        "message": if updated.ai_analyzed {
                            format!("后台重识完成：{}（{} · {}）", updated.title, updated.site_type, updated.category)
                        } else {
                            format!("后台已刷新正文，但本地 AI 暂不可用：{}", updated.title)
                        }
                    }),
                );
                webdav_sync::trigger_background_sync(app_bg, cfg);
            }
            Err(e) => {
                let _ = app_bg.emit(
                    "foliomind://web-job-done",
                    serde_json::json!({
                        "ok": false,
                        "kind": "reanalyze",
                        "id": id_bg,
                        "title": id_bg,
                        "message": format!("后台重识失败：{}", e)
                    }),
                );
            }
        }
    });

    Ok(())
}

#[tauri::command]
async fn reanalyze_website_cmd(
    app: AppHandle,
    id: String,
    state: State<'_, Arc<SharedState>>,
) -> Result<SavedWebsite, String> {
    let cfg = state.config.read().await.clone();
    let app_clone = app.clone();
    let updated = web_clipper::reanalyze_website(&cfg, &id, move |stage| {
        let _ = app_clone.emit(
            "foliomind://event",
            models::LiveEventPayload {
                kind: "stage".to_string(),
                message: stage.to_string(),
                timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
            },
        );
    })
    .await
    .map_err(|e| e.to_string())?;

    let _ = app.emit(
        "foliomind://event",
        models::LiveEventPayload {
            kind: "web_saved".to_string(),
            message: format!("已重新识别网页内容：{}", updated.title),
            timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
        },
    );
    webdav_sync::trigger_background_sync(app, cfg);
    Ok(updated)
}

#[tauri::command]
async fn update_website_cmd(
    app: AppHandle,
    id: String,
    user_note: String,
    category: String,
    tags: Vec<String>,
    state: State<'_, Arc<SharedState>>,
) -> Result<SavedWebsite, String> {
    let cfg = state.config.read().await.clone();
    let cfg_sync = cfg.clone();
    let updated = tokio::task::spawn_blocking(move || {
        web_clipper::update_website_metadata(&cfg, &id, user_note, category, tags)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;
    webdav_sync::trigger_background_sync(app, cfg_sync);
    Ok(updated)
}

#[tauri::command]
async fn delete_website_cmd(
    app: AppHandle,
    id: String,
    state: State<'_, Arc<SharedState>>,
) -> Result<Vec<SavedWebsite>, String> {
    let cfg = state.config.read().await.clone();
    let cfg_sync = cfg.clone();
    let next = tokio::task::spawn_blocking(move || web_clipper::delete_website(&cfg, &id))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
    webdav_sync::trigger_background_sync(app, cfg_sync);
    Ok(next)
}

#[tauri::command]
async fn get_webdav_sync_status_cmd(
    state: State<'_, Arc<SharedState>>,
) -> Result<WebDavSyncStatus, String> {
    let cfg = state.config.read().await.clone();
    Ok(webdav_sync::get_sync_status(&cfg))
}

#[tauri::command]
async fn test_webdav_connection_cmd(
    url: String,
    username: String,
    password: String,
) -> Result<String, String> {
    webdav_sync::test_webdav_connection(&url, &username, &password)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn sync_web_vault_now_cmd(
    app: AppHandle,
    state: State<'_, Arc<SharedState>>,
) -> Result<WebDavSyncStatus, String> {
    let cfg = state.config.read().await.clone();
    webdav_sync::sync_web_vault(&cfg, Some(&app))
        .await
        .map_err(|e| e.to_string())
}

// ---------- Smart File Finder, Document Briefs & Folder DNA ----------

#[tauri::command]
async fn smart_find_files_cmd(
    app: AppHandle,
    query: String,
    root_dir: Option<String>,
    deep_content_scan: Option<bool>,
    auto_brief_unindexed: Option<bool>,
    use_ai_semantic: Option<bool>,
    include_websites: Option<bool>,
    limit: Option<usize>,
    state: State<'_, Arc<SharedState>>,
) -> Result<FileSearchResponse, String> {
    let cfg = state.config.read().await.clone();
    let app_clone = app.clone();
    let ai_mode = use_ai_semantic.unwrap_or(false);
    file_intel::smart_find_files_ex(
        &cfg,
        &query,
        root_dir.as_deref(),
        deep_content_scan.unwrap_or(true),
        auto_brief_unindexed.unwrap_or(false),
        ai_mode,
        include_websites.unwrap_or(ai_mode),
        limit.unwrap_or(30),
        move |stage| {
            let _ = app_clone.emit(
                "foliomind://event",
                models::LiveEventPayload {
                    kind: "stage".to_string(),
                    message: stage.to_string(),
                    timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                },
            );
        },
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn inspect_file_cmd(
    path: String,
    force_refresh: Option<bool>,
    write_sidecar: Option<bool>,
    state: State<'_, Arc<SharedState>>,
) -> Result<KnowledgeEntry, String> {
    let cfg = state.config.read().await.clone();
    file_intel::inspect_and_brief_file(
        &cfg,
        std::path::Path::new(&path),
        force_refresh.unwrap_or(true),
        write_sidecar.unwrap_or(true),
    )
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_folder_dna_cmd(
    path: Option<String>,
    max_depth: Option<usize>,
    state: State<'_, Arc<SharedState>>,
) -> Result<FolderDnaReport, String> {
    let cfg = state.config.read().await.clone();
    let target = path
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| cfg.sync_root.clone());
    tokio::task::spawn_blocking(move || {
        file_intel::get_folder_dna_report(
            &cfg,
            std::path::Path::new(&target),
            max_depth.unwrap_or(2),
            true,
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn index_vault_briefs_cmd(
    app: AppHandle,
    root_dir: Option<String>,
    max_files: Option<usize>,
    write_sidecars: Option<bool>,
    state: State<'_, Arc<SharedState>>,
) -> Result<VaultIndexResult, String> {
    let cfg = state.config.read().await.clone();
    let app_clone = app.clone();
    let res = file_intel::batch_index_vault_briefs(
        &cfg,
        root_dir.as_deref(),
        max_files.unwrap_or(25),
        write_sidecars.unwrap_or(true),
        move |stage| {
            let _ = app_clone.emit(
                "foliomind://event",
                models::LiveEventPayload {
                    kind: "stage".to_string(),
                    message: stage.to_string(),
                    timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                },
            );
        },
    )
    .await
    .map_err(|e| e.to_string())?;

    let _ = app.emit(
        "foliomind://event",
        models::LiveEventPayload {
            kind: "index_done".to_string(),
            message: format!(
                "已完成 {} 份文档简述识别，并写入 {} 个目录 DNA 索引文件",
                res.newly_analyzed, res.sidecars_written
            ),
            timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
        },
    );
    Ok(res)
}

pub(crate) fn resolve_browser_extension_dir() -> Option<std::path::PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        let mut cur = exe.parent().map(|p| p.to_path_buf());
        for _ in 0..5 {
            if let Some(dir) = cur {
                let cand = dir.join("browser-extension");
                if cand.join("manifest.json").exists() {
                    return Some(cand);
                }
                cur = dir.parent().map(|p| p.to_path_buf());
            } else {
                break;
            }
        }
    }
    let compile_cand = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|p| p.join("browser-extension"));
    if let Some(c) = compile_cand {
        if c.join("manifest.json").exists() {
            return Some(c);
        }
    }
    None
}

#[tauri::command]
async fn get_browser_extension_info_cmd() -> Result<serde_json::Value, String> {
    let ext_dir = resolve_browser_extension_dir()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    Ok(serde_json::json!({
        "host": browser_bridge::BRIDGE_HOST,
        "port": browser_bridge::BRIDGE_PORT,
        "endpoint": format!("http://{}:{}", browser_bridge::BRIDGE_HOST, browser_bridge::BRIDGE_PORT),
        "extension_dir": ext_dir,
    }))
}

#[tauri::command]
async fn open_browser_extension_folder_cmd() -> Result<String, String> {
    let dir = resolve_browser_extension_dir()
        .ok_or_else(|| "未找到 browser-extension 插件目录，请确认文件夹位于 FolioMind 同级目录".to_string())?;
    let dir_str = dir.to_string_lossy().to_string();
    win_utils::open_with_default_app(&dir_str).map_err(|e| e.to_string())?;
    Ok(dir_str)
}



static PENDING_OPEN_PALETTE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[tauri::command]
fn consume_pending_open_palette_cmd() -> bool {
    PENDING_OPEN_PALETTE.swap(false, std::sync::atomic::Ordering::SeqCst)
}

#[tauri::command]
fn get_global_hotkey_cmd() -> String {
    win_utils::active_global_hotkey().to_string()
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VaultAnswerSource {
    pub kind: String,
    pub label: String,
    pub title: String,
    pub subtitle: String,
    pub target: String,
    pub badge: String,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct VaultAskResponse {
    pub answer: String,
    pub sources: Vec<VaultAnswerSource>,
    pub model_used: String,
    pub elapsed_ms: u64,
}

/// Local Cross-Vault AI Synthesis (「问智库」): retrieves Top-5 local files (Folder DNA + AI Briefs)
/// and Top-5 saved websites, then synthesizes a cited answer via local Ollama (100% offline).
#[tauri::command]
async fn ask_vault_cmd(
    question: String,
    state: State<'_, Arc<SharedState>>,
) -> Result<VaultAskResponse, String> {
    let q = question.trim().to_string();
    if q.is_empty() {
        return Err("请输入要询问智库的问题".to_string());
    }
    let t0 = std::time::Instant::now();
    let cfg = state.config.read().await.clone();

    // 1. Fast local retrieval across both files and websites
    let search_res = file_intel::smart_find_files_ex(
        &cfg,
        &q,
        None,
        true,
        false,
        false,
        true,
        6,
        |_| {},
    )
    .await
    .ok();

    let mut sources: Vec<VaultAnswerSource> = Vec::new();
    let mut context_blocks: Vec<String> = Vec::new();

    if let Some(ref res) = search_res {
        let inbox_prefix = cfg.inbox_dir.trim_end_matches(['\\', '/']);
        for (i, hit) in res.hits.iter().take(5).enumerate() {
            let label = format!("文档{}", i + 1);
            let rel_path = hit
                .path
                .strip_prefix(inbox_prefix)
                .unwrap_or(&hit.path)
                .trim_start_matches(['\\', '/'])
                .to_string();
            let brief = if !hit.brief.trim().is_empty() {
                hit.brief.trim().to_string()
            } else {
                hit.matched_in.join("、")
            };
            context_blocks.push(format!(
                "[{}] 文件名：{} | 路径：{} | 摘要：{}",
                label,
                hit.name,
                rel_path,
                extractor::truncate_chars(&brief, 320)
            ));
            sources.push(VaultAnswerSource {
                kind: "file".to_string(),
                label,
                title: hit.name.clone(),
                subtitle: if !brief.is_empty() {
                    extractor::truncate_chars(&brief, 110)
                } else {
                    rel_path.clone()
                },
                target: hit.path.clone(),
                badge: if !hit.doc_type.is_empty() {
                    hit.doc_type.clone()
                } else {
                    "本地文档".to_string()
                },
            });
        }
    }

    // Collect matching websites (prefer search hits, supplement with broad in-memory token match)
    let all_sites = web_clipper::load_websites_arc();
    let mut picked_ids: Vec<String> = Vec::new();
    let mut picked_sites: Vec<SavedWebsite> = Vec::new();

    if let Some(ref res) = search_res {
        for wh in &res.web_hits {
            if picked_sites.len() >= 5 {
                break;
            }
            if let Some(s) = all_sites.iter().find(|x| x.id == wh.id) {
                if !picked_ids.contains(&s.id) {
                    picked_ids.push(s.id.clone());
                    picked_sites.push(s.clone());
                }
            }
        }
    }
    if picked_sites.len() < 5 && !all_sites.is_empty() {
        let tokens: Vec<String> = q
            .to_lowercase()
            .split(|c: char| c.is_whitespace() || matches!(c, '？' | '?' | '，' | ',' | '。' | '、' | '/' | '：' | ':'))
            .filter(|s| s.chars().count() >= 2)
            .map(|s| s.to_string())
            .collect();
        let mut scored: Vec<(usize, &SavedWebsite)> = all_sites
            .iter()
            .filter(|s| !picked_ids.contains(&s.id))
            .map(|s| {
                let hay = format!(
                    "{} {} {} {} {} {} {}",
                    s.title, s.category, s.site_type, s.site_positioning, s.summary, s.tags.join(" "), s.user_note
                )
                .to_lowercase();
                let score = if tokens.is_empty() {
                    1
                } else {
                    tokens.iter().filter(|t| hay.contains(t.as_str())).count()
                };
                (score, s)
            })
            .filter(|(sc, _)| *sc > 0)
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, s) in scored.into_iter().take(5 - picked_sites.len()) {
            picked_ids.push(s.id.clone());
            picked_sites.push(s.clone());
        }
        // If user asked a general overview question, fall back to latest 5 websites
        if picked_sites.is_empty() && sources.is_empty() {
            for s in all_sites.iter().take(5) {
                picked_sites.push(s.clone());
            }
        }
    }

    for (i, s) in picked_sites.iter().enumerate() {
        let label = format!("网页{}", i + 1);
        let kp = s.key_points.join("；");
        context_blocks.push(format!(
            "[{}] 标题：{} | 分类：{} ({}) | 摘要：{} | 要点：{} | 备注：{}",
            label,
            s.title,
            s.category,
            s.site_type,
            extractor::truncate_chars(&s.summary, 280),
            extractor::truncate_chars(&kp, 240),
            extractor::truncate_chars(&s.user_note, 120)
        ));
        sources.push(VaultAnswerSource {
            kind: "web".to_string(),
            label,
            title: s.title.clone(),
            subtitle: extractor::truncate_chars(
                if !s.summary.is_empty() { &s.summary } else { &s.domain },
                110,
            ),
            target: if !s.final_url.is_empty() { s.final_url.clone() } else { s.url.clone() },
            badge: if !s.category.is_empty() { s.category.clone() } else { "网页智库".to_string() },
        });
    }

    if sources.is_empty() {
        return Ok(VaultAskResponse {
            answer: "智库中暂未检索到与该问题相关的本地文档或网页收藏。你可以换个关键词，或先收藏几篇相关资料再提问。"
                .to_string(),
            sources,
            model_used: String::new(),
            elapsed_ms: t0.elapsed().as_millis() as u64,
        });
    }

    // 2. Call local Ollama to synthesize a grounded, cited answer
    let client = config::shared_http_client();
    let endpoint = format!("{}/api/chat", cfg.ollama_url.trim_end_matches('/'));
    let system_prompt = "你是 FolioMind（智匣）的本地个人知识库问答助手。\
请严格基于下方提供的【智库检索资料】回答用户问题，用清晰、高信息密度的中文输出（可直接分点总结或对比）。\
要求：\
1. 凡引用某条资料的内容，在句末用 [文档1] 或 [网页1] 标明出处；\
2. 严禁编造资料中未提及的事实；若资料不足以回答某部分，直说缺少对应记录即可；\
3. 不要寒暄废话，直接给结论与要点。";
    let user_prompt = format!(
        "用户问题：{}\n\n【智库检索资料】\n{}",
        q,
        context_blocks.join("\n")
    );

    let mut models_to_try = vec![cfg.brain_model.clone()];
    if !cfg.fallback_model.trim().is_empty() && cfg.fallback_model != cfg.brain_model {
        models_to_try.push(cfg.fallback_model.clone());
    }

    let mut last_err = String::new();
    for model in models_to_try {
        let payload = serde_json::json!({
            "model": model,
            "stream": false,
            "options": { "temperature": 0.2, "num_ctx": 4096 },
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ]
        });
        match client
            .post(&endpoint)
            .timeout(std::time::Duration::from_secs(45))
            .json(&payload)
            .send()
            .await
        {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(body) = resp.json::<serde_json::Value>().await {
                    let content = body
                        .pointer("/message/content")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if !content.is_empty() {
                        return Ok(VaultAskResponse {
                            answer: content,
                            sources,
                            model_used: model,
                            elapsed_ms: t0.elapsed().as_millis() as u64,
                        });
                    }
                }
                last_err = "本地模型返回了空内容".to_string();
            }
            Ok(resp) => {
                last_err = format!("Ollama 返回 HTTP {}", resp.status().as_u16());
            }
            Err(e) => {
                last_err = format!("无法连接本地 Ollama：{e}");
            }
        }
    }

    Err(format!("本地 AI 汇总失败（{last_err}），请确认 Ollama 正在运行"))
}

/// Evicts all reconstructible in-memory caches and trims Windows working-set pages
/// so FolioMind sits at ~2–6 MB RAM while idling in the system tray.
#[tauri::command]
async fn search_paragraphs_cmd(
    query: String,
    limit: Option<usize>,
    state: State<'_, Arc<SharedState>>,
) -> Result<vector_index::ParagraphSearchResponse, String> {
    let cfg = state.config.read().await.clone();
    vector_index::search_paragraphs(&cfg, &query, limit.unwrap_or(8))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn rebuild_vector_index_cmd(
    state: State<'_, Arc<SharedState>>,
) -> Result<vector_index::VectorIndexStats, String> {
    let cfg = state.config.read().await.clone();
    vector_index::rebuild_incremental_index(&cfg)
        .await
        .map_err(|e| e.to_string())
}

pub fn evict_all_idle_caches_and_trim() {
    file_intel::evict_idle_caches();
    web_clipper::evict_idle_caches();
    webdav_sync::evict_idle_caches();
    vector_index::evict_idle_caches();
    organizer::invalidate_pillar_stats_cache();
    let _ = win_utils::trim_process_memory();
}

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
        return;
    }
    // Zero-WebView Tray Standby: recreate the main WebView2 window on demand (~180ms)
    if let Some(win_cfg) = app.config().app.windows.first() {
        if let Ok(win) = tauri::WebviewWindowBuilder::from_config(app, win_cfg)
            .and_then(|b| b.build())
        {
            let _ = win.show();
            let _ = win.set_focus();
        }
    }
}

pub fn run(start_minimized: bool) {
    let initial_cfg = config::load_config();
    config::ensure_base_dirs(&initial_cfg);
    config::ensure_rules_file(&initial_cfg);
    let shared = Arc::new(SharedState::new(initial_cfg));

    let shared_for_setup = shared.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(shared)
        .setup(move |app| {

            // Build native Windows System Tray menu
            let item_open = MenuItem::with_id(app, "open", "打开 FolioMind 智匣", true, None::<&str>)?;
            let item_scan = MenuItem::with_id(app, "scan", "立即扫描整理箱", true, None::<&str>)?;
            let item_inbox = MenuItem::with_id(app, "inbox", "打开整理箱文件夹", true, None::<&str>)?;
            let item_atlas = MenuItem::with_id(app, "atlas", "同步 Obsidian 全景图谱", true, None::<&str>)?;
            let item_undo = MenuItem::with_id(app, "undo", "安全撤回最近一次整理", true, None::<&str>)?;
            let item_update = MenuItem::with_id(app, "check_update", "检查软件更新", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let item_quit = MenuItem::with_id(app, "quit", "退出 FolioMind", true, None::<&str>)?;

            let menu = Menu::with_items(
                app,
                &[&item_open, &item_scan, &item_inbox, &item_atlas, &item_undo, &item_update, &sep, &item_quit],
            )?;

            let state_menu = shared_for_setup.clone();
            let mut tray_builder = TrayIconBuilder::new()
                .menu(&menu)
                .tooltip("FolioMind · 智匣（本地 AI 文件总管）")
                .on_menu_event(move |app, event| {
                    let st = state_menu.clone();
                    match event.id.as_ref() {
                        "open" => show_main_window(app),
                        "inbox" => {
                            let app_h = app.clone();
                            tauri::async_runtime::spawn(async move {
                                let dir = st.config.read().await.inbox_dir.clone();
                                let _ = win_utils::reveal_in_explorer(&dir);
                                let _ = app_h;
                            });
                        }
                        "scan" => {
                            let app_h = app.clone();
                            tauri::async_runtime::spawn(async move {
                                let Some(_busy_guard) = st.try_acquire_busy() else {
                                    return;
                                };
                                let cfg = st.config.read().await.clone();
                                let _ = organizer::process_inbox(&cfg, |_| {}).await;
                                drop(_busy_guard);
                                organizer::invalidate_pillar_stats_cache();
                                let _ = app_h.emit(
                                    "foliomind://event",
                                    models::LiveEventPayload {
                                        kind: "batch_done".into(),
                                        message: "托盘触发整理已完成".into(),
                                        timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                                    },
                                );
                            });
                        }
                        "atlas" => {
                            tauri::async_runtime::spawn(async move {
                                let cfg = st.config.read().await.clone();
                                if let Ok(res) = tokio::task::spawn_blocking(move || atlas::sync_obsidian_atlas(&cfg)).await.unwrap_or_else(|e| Err(anyhow::anyhow!(e))) {
                                    win_utils::notify_toast(
                                        "🗺️ Obsidian 全景图谱已刷新",
                                        &format!("已更新 {} 份图谱笔记与全景白板", res.notes_written),
                                        &res.atlas_dir,
                                    );
                                }
                            });
                        }
                        "undo" => {
                            tauri::async_runtime::spawn(async move {
                                let cfg = st.config.read().await.clone();
                                let _ = tokio::task::spawn_blocking(move || organizer::undo_batch(&cfg, None, None)).await;
                            });
                        }
                        "check_update" => {
                            let app_h = app.clone();
                            tauri::async_runtime::spawn(async move {
                                let cfg = st.config.read().await.clone();
                                let res = updater::check_for_updates(&cfg).await;
                                let _ = app_h.emit("foliomind://update-available", res.clone());
                                if res.has_update {
                                    win_utils::notify_toast(
                                        &format!("FolioMind 发现新版本 v{}", res.latest_version),
                                        &res.message,
                                        "请打开「引擎设置 → 智能软件更新」一键升级",
                                    );
                                    show_main_window(&app_h);
                                } else {
                                    win_utils::notify_toast(
                                        "FolioMind 更新检查",
                                        &res.message,
                                        &format!("当前版本 v{}", res.current_version),
                                    );
                                }
                            });
                        }
                        "quit" => {
                            app.exit(0);
                        }
                        _ => {}
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        show_main_window(tray.app_handle());
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            tray_builder.build(app)?;

            // Start the local Edge/Chrome Web Vault extension HTTP bridge (127.0.0.1:41937)
            browser_bridge::spawn_bridge_server(app.handle().clone(), shared_for_setup.clone());


            // Auto-pull Web Vault + iPhone WebDAV inbox on startup and every 90s (non-blocking)
            {
                let app_sync = app.handle().clone();
                let st_sync = shared_for_setup.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                    loop {
                        let cfg = st_sync.config.read().await.clone();
                        if cfg.webdav_enabled
                            && cfg.webdav_auto_sync
                            && webdav_sync::is_webdav_configured(&cfg)
                        {
                            let _ = webdav_sync::sync_web_vault(&cfg, Some(&app_sync)).await;
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(90)).await;
                    }
                });
            }

            // Start the unified 5-in-1 Tokio background watcher daemon
            watcher::spawn_background_daemon(app.handle().clone(), shared_for_setup);

            // Register native Windows global hotkey (Alt+Space, fallback Ctrl+Shift+Space)
            // to wake FolioMind from anywhere and open the Command Palette immediately
            {
                let app_hotkey = app.handle().clone();
                let _bound = win_utils::spawn_global_hotkey_listener(move || {
                    PENDING_OPEN_PALETTE.store(true, std::sync::atomic::Ordering::SeqCst);
                    let h = app_hotkey.clone();
                    let _ = app_hotkey.run_on_main_thread(move || {
                        show_main_window(&h);
                        let _ = h.emit("foliomind://open-palette", ());
                    });
                });
            }

            // Zero-WebView Tray Standby: tauri.conf.json sets `create: false` on "main" so WebView2
            // is NEVER spawned on --minimized boot (0 msedgewebview2.exe from ms 0), and only created
            // on demand after tray + browser_bridge + watcher are already up.
            if start_minimized {
                tauri::async_runtime::spawn(async {
                    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                    evict_all_idle_caches_and_trim();
                });
            } else {
                show_main_window(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Let native WM_CLOSE tear down "main" + all WebView2 COM child processes cleanly
            // (avoiding prevent_close() + synchronous window.destroy() re-entrancy deadlock on Windows).
            // RunEvent::ExitRequested keeps the Rust tray daemon alive when minimize_to_tray is enabled.
            if matches!(event, WindowEvent::Destroyed) && window.label() == "main" {
                tauri::async_runtime::spawn(async {
                    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
                    evict_all_idle_caches_and_trim();
                });
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            get_rules,
            save_rules,
            get_stats,
            get_runtime_status,
            toggle_watcher_running,
            get_history,
            dispatch_paths_to_inbox,
            trigger_organize_now,
            undo_batch_cmd,
            check_ollama_cmd,
            sync_atlas_cmd,
            sync_bookmarks_cmd,
            reveal_path_cmd,
            open_path_cmd,
            set_autostart_cmd,
            install_sendto_cmd,
            list_mcp_servers_cmd,
            upsert_mcp_server_cmd,
            delete_mcp_server_cmd,
            import_mcp_json_cmd,
            probe_mcp_server_cmd,
            call_mcp_tool_cmd,
            get_self_mcp_info_cmd,
            register_self_mcp_to_client_cmd,
            self_test_mcp_server_cmd,
            get_app_version_cmd,
            check_update_cmd,
            download_and_apply_update_cmd,
            skip_update_version_cmd,
            list_saved_websites_cmd,
            clip_website_cmd,
            queue_clip_website_cmd,
            reanalyze_website_cmd,
            queue_reanalyze_website_cmd,
            queue_batch_reanalyze_cmd,
            cancel_web_background_jobs_cmd,
            get_web_background_jobs_cmd,
            update_website_cmd,
            delete_website_cmd,
            smart_find_files_cmd,
            inspect_file_cmd,
            get_folder_dna_cmd,
            index_vault_briefs_cmd,
            get_browser_extension_info_cmd,
            open_browser_extension_folder_cmd,
            get_webdav_sync_status_cmd,
            test_webdav_connection_cmd,
            sync_web_vault_now_cmd,
            consume_pending_open_palette_cmd,
            get_global_hotkey_cmd,
            ask_vault_cmd,
            search_paragraphs_cmd,
            rebuild_vector_index_cmd,
        ])
        .build(tauri::generate_context!())
        .expect("error while building FolioMind")
        .run(|_app, event| {
            if let tauri::RunEvent::ExitRequested { api, code, .. } = event {
                // Keep tray daemon alive when the last WebView2 window is destroyed for standby;
                // explicit `app.exit(0)` passes `Some(0)` and exits cleanly.
                if code.is_none() && config::load_config().minimize_to_tray {
                    api.prevent_exit();
                }
            }
        });
}
