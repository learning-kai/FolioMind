use crate::models::AppConfig;
use anyhow::{Context, Result};
use reqwest::Client;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// Process-wide shared HTTP client with connection pooling and TCP keep-alive.
/// Eliminates repeated rustls root-cert initialization and TLS handshakes per call.
pub fn shared_http_client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .pool_max_idle_per_host(8)
            .tcp_keepalive(Some(Duration::from_secs(60)))
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

pub const DEFAULT_RULES_TEMPLATE: &str = r#"# Personal Profile, Archiving Rules & AI Permanent Memory

> FolioMind reads this file with highest priority before every classification run.
> Edit it anytime in plain language (Chinese or English) — changes take effect immediately.

## 1. Personal Identity & Core Tracks
- Role: Customize your role, major, or work focus here so the AI distinguishes your own formal documents from external reference templates or teammates' files.
- Code & Engineering Track: All Git repositories, source archives, scripts, plugins, and server configs go strictly to your Local Projects Vault (never synced to cloud document storage).

## 2. Permanent Classification Rules
- Keep multi-file packs dropped in the same batch cohesive inside one clear thematic folder.
- Keep same-source format pairs (e.g., `.docx` and `.pdf` of the same document) together in the same folder.
- Rename ambiguous filenames (`1.pdf`, `download(2).pdf`) into clear descriptive names while preserving technical filenames for code and installers.
- If a file's content is too sparse or ambiguous (`confidence < 0.60`), route it honestly to `Daily\NeedsReview` instead of guessing.

## 3. Auto-Learned Correction Memory
"#;

pub fn app_data_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("FolioMind")
}

pub fn config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

pub fn hash_cache_path() -> PathBuf {
    app_data_dir().join("sync_hash_index.json")
}

pub fn undo_log_path() -> PathBuf {
    app_data_dir().join("inbox_undo_log.jsonl")
}

pub fn knowledge_index_path() -> PathBuf {
    app_data_dir().join("file_knowledge_index.json")
}

pub fn watcher_state_path() -> PathBuf {
    app_data_dir().join("watcher_state.json")
}

pub fn mcp_servers_path() -> PathBuf {
    app_data_dir().join("mcp_servers.json")
}

pub fn saved_websites_path() -> PathBuf {
    app_data_dir().join("saved_websites.json")
}

pub fn rules_path(cfg: &AppConfig) -> PathBuf {
    PathBuf::from(&cfg.inbox_dir).join("00_整理规则与记忆.md")
}

pub fn markdown_log_path(cfg: &AppConfig) -> PathBuf {
    PathBuf::from(&cfg.inbox_dir).join("_整理记录.md")
}

pub fn load_config() -> AppConfig {
    let path = config_path();
    if path.exists() {
        if let Ok(raw) = fs::read_to_string(&path) {
            let clean = raw.trim_start_matches('\u{feff}');
            if let Ok(cfg) = serde_json::from_str::<AppConfig>(clean) {
                return cfg;
            }
        }
    }
    let cfg = AppConfig::default();
    let _ = save_config(&cfg);
    cfg
}

pub fn save_config(cfg: &AppConfig) -> Result<()> {
    let dir = app_data_dir();
    fs::create_dir_all(&dir).context("create FolioMind config directory")?;
    let path = config_path();
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_string_pretty(cfg)?;
    fs::write(&tmp, body).context("write temp config")?;
    fs::rename(&tmp, &path).context("replace config.json")?;
    Ok(())
}

pub fn ensure_rules_file(cfg: &AppConfig) -> PathBuf {
    let rp = rules_path(cfg);
    if !rp.exists() {
        if let Some(parent) = rp.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::write(&rp, DEFAULT_RULES_TEMPLATE);
    }
    rp
}

pub fn read_rules_text(cfg: &AppConfig) -> String {
    let rp = ensure_rules_file(cfg);
    fs::read_to_string(rp).unwrap_or_else(|_| DEFAULT_RULES_TEMPLATE.to_string())
}

pub fn write_rules_text(cfg: &AppConfig, content: &str) -> Result<()> {
    let rp = rules_path(cfg);
    if let Some(parent) = rp.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = rp.with_extension("md.tmp");
    fs::write(&tmp, content)?;
    fs::rename(&tmp, &rp)?;
    Ok(())
}

pub fn ensure_base_dirs(cfg: &AppConfig) {
    let _ = fs::create_dir_all(&cfg.inbox_dir);
    let _ = fs::create_dir_all(Path::new(&cfg.sync_root).join(&cfg.daily_subdir));
    for sub in [
        "01_独立软件与工具",
        "02_考研与学习应用",
        "03_课程与比赛代码",
        "04_脚本与插件",
        "05_服务器与API历史工程",
    ] {
        let _ = fs::create_dir_all(Path::new(&cfg.projects_root).join(sub));
    }
}
