pub mod atlas;
pub mod config;
pub mod dedup;
pub mod dna;
pub mod extractor;
pub mod mcp;
pub mod mcp_server;
pub mod models;
pub mod ollama;
pub mod organizer;
pub mod watcher;
pub mod win_utils;

use crate::models::{
    AppConfig, AtlasSyncResult, MoveRecord, OllamaStatus, PillarStats, UndoResult,
    WatcherRuntimeStatus,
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
    if *state.busy.read().await {
        return Err("当前正在执行整理任务，请稍候片刻".to_string());
    }
    let cfg = state.config.read().await.clone();
    *state.busy.write().await = true;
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
    *state.busy.write().await = false;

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
    tokio::task::spawn_blocking(move || {
        organizer::undo_batch(&cfg, batch_id.as_deref(), reason.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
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
fn reveal_path_cmd(path: String) -> Result<(), String> {
    win_utils::reveal_in_explorer(&path).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_path_cmd(path: String) -> Result<(), String> {
    win_utils::open_with_default_app(&path).map_err(|e| e.to_string())
}

#[tauri::command]
fn set_autostart_cmd(enabled: bool) -> Result<bool, String> {
    win_utils::set_autostart(enabled).map_err(|e| e.to_string())?;
    Ok(win_utils::is_autostart_enabled())
}

#[tauri::command]
fn install_sendto_cmd() -> Result<String, String> {
    win_utils::install_sendto_shortcut().map_err(|e| e.to_string())
}

#[tauri::command]
fn list_mcp_servers_cmd() -> Result<Vec<mcp::McpServerConfig>, String> {
    Ok(mcp::load_servers())
}

#[tauri::command]
fn upsert_mcp_server_cmd(server: mcp::McpServerConfig) -> Result<Vec<mcp::McpServerConfig>, String> {
    mcp::upsert_server(server).map_err(|e| e.to_string())
}

#[tauri::command]
fn delete_mcp_server_cmd(server_id: String) -> Result<Vec<mcp::McpServerConfig>, String> {
    mcp::delete_server(&server_id).map_err(|e| e.to_string())
}

#[tauri::command]
fn import_mcp_json_cmd(raw_json: String) -> Result<(usize, Vec<mcp::McpServerConfig>), String> {
    mcp::import_from_json(&raw_json).map_err(|e| e.to_string())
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

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn run(start_minimized: bool) {
    let initial_cfg = config::load_config();
    config::ensure_base_dirs(&initial_cfg);
    config::ensure_rules_file(&initial_cfg);
    let shared = Arc::new(SharedState::new(initial_cfg));

    let shared_for_setup = shared.clone();
    let shared_for_close = shared.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(shared)
        .setup(move |app| {
            // Hide main window immediately when launched with --minimized (autostart tray mode)
            if start_minimized {
                if let Some(win) = app.get_webview_window("main") {
                    let _ = win.hide();
                }
            }

            // Build native Windows System Tray menu
            let item_open = MenuItem::with_id(app, "open", "打开 FolioMind 智匣", true, None::<&str>)?;
            let item_scan = MenuItem::with_id(app, "scan", "立即扫描整理箱", true, None::<&str>)?;
            let item_inbox = MenuItem::with_id(app, "inbox", "打开整理箱文件夹", true, None::<&str>)?;
            let item_atlas = MenuItem::with_id(app, "atlas", "同步 Obsidian 全景图谱", true, None::<&str>)?;
            let item_undo = MenuItem::with_id(app, "undo", "安全撤回最近一次整理", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let item_quit = MenuItem::with_id(app, "quit", "退出 FolioMind", true, None::<&str>)?;

            let menu = Menu::with_items(
                app,
                &[&item_open, &item_scan, &item_inbox, &item_atlas, &item_undo, &sep, &item_quit],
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
                                if *st.busy.read().await {
                                    return;
                                }
                                let cfg = st.config.read().await.clone();
                                *st.busy.write().await = true;
                                let _ = organizer::process_inbox(&cfg, |_| {}).await;
                                *st.busy.write().await = false;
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

            // Start the unified 5-in-1 Tokio background watcher daemon
            watcher::spawn_background_daemon(app.handle().clone(), shared_for_setup);
            Ok(())
        })
        .on_window_event(move |window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let minimize = tauri::async_runtime::block_on(async {
                    shared_for_close.config.read().await.minimize_to_tray
                });
                if minimize {
                    api.prevent_close();
                    let _ = window.hide();
                }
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
        ])
        .run(tauri::generate_context!())
        .expect("error while running FolioMind");
}
