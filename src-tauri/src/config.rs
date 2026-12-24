use crate::models::AppConfig;
use anyhow::{Context, Result};
use reqwest::Client;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::Duration;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn config_cache() -> &'static RwLock<Option<AppConfig>> {
    static CACHE: OnceLock<RwLock<Option<AppConfig>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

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

/// Crash-safe, concurrency-safe atomic file write for Windows & POSIX.
/// Uses a unique PID+sequence temp filename to prevent concurrent `.tmp` collisions,
/// and retries transient Windows `PermissionDenied` rename locks (Defender / sync clients).
pub fn atomic_write_bytes(path: &Path, data: &[u8]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("create parent dir for {}", path.display()))?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let tmp = path.with_file_name(format!(".{fname}.{pid}.{seq}.tmp"));

    if let Err(e) = fs::write(&tmp, data) {
        let _ = fs::remove_file(&tmp);
        return Err(e).with_context(|| format!("write temp file {}", tmp.display()));
    }

    let mut last_err = None;
    for attempt in 0..6u32 {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) if matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::AlreadyExists) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(15 * (1u64 << attempt.min(4))));
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e).with_context(|| format!("replace {}", path.display()));
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(last_err
        .map(anyhow::Error::from)
        .unwrap_or_else(|| anyhow::anyhow!("atomic rename failed")))
    .with_context(|| format!("replace {} after retries", path.display()))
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
    if let Ok(guard) = config_cache().read() {
        if let Some(ref cached) = *guard {
            return cached.clone();
        }
    }
    let path = config_path();
    let cfg = if path.exists() {
        fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<AppConfig>(raw.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_else(|| {
                let d = AppConfig::default();
                let _ = save_config(&d);
                d
            })
    } else {
        let d = AppConfig::default();
        let _ = save_config(&d);
        d
    };
    if let Ok(mut guard) = config_cache().write() {
        *guard = Some(cfg.clone());
    }
    cfg
}

pub fn save_config(cfg: &AppConfig) -> Result<()> {
    let dir = app_data_dir();
    fs::create_dir_all(&dir).context("create FolioMind config directory")?;
    let path = config_path();
    let body = serde_json::to_string_pretty(cfg)?;
    atomic_write_bytes(&path, body.as_bytes()).context("replace config.json")?;
    if let Ok(mut guard) = config_cache().write() {
        *guard = Some(cfg.clone());
    }
    Ok(())
}

pub fn ensure_rules_file(cfg: &AppConfig) -> PathBuf {
    let rp = rules_path(cfg);
    if !rp.exists() {
        let _ = atomic_write_bytes(&rp, DEFAULT_RULES_TEMPLATE.as_bytes());
    }
    rp
}

pub fn read_rules_text(cfg: &AppConfig) -> String {
    let rp = ensure_rules_file(cfg);
    fs::read_to_string(rp).unwrap_or_else(|_| DEFAULT_RULES_TEMPLATE.to_string())
}

pub fn write_rules_text(cfg: &AppConfig, content: &str) -> Result<()> {
    let rp = rules_path(cfg);
    atomic_write_bytes(&rp, content.as_bytes())?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn atomic_write_survives_concurrent_writers() {
        let dir = std::env::temp_dir().join(format!("foliomind_atomic_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let target = Arc::new(dir.join("state.json"));

        let mut handles = Vec::new();
        for t in 0..8 {
            let p = Arc::clone(&target);
            handles.push(thread::spawn(move || {
                for i in 0..15 {
                    let payload = format!(r#"{{"thread":{t},"iter":{i}}}"#);
                    atomic_write_bytes(&p, payload.as_bytes()).unwrap();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let final_raw = fs::read_to_string(&*target).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&final_raw).unwrap();
        assert!(parsed.get("thread").is_some());
        assert!(parsed.get("iter").is_some());
        let _ = fs::remove_dir_all(&dir);
    }
}
