use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub inbox_dir: String,
    pub sync_root: String,
    pub university_subdir: String,
    pub daily_subdir: String,
    pub projects_root: String,
    pub obsidian_vault: String,
    pub wechat_files_dir: String,
    pub screenshots_dir: String,
    pub bookmarks_md_path: String,
    pub ocr_output_dir: String,
    pub ollama_url: String,
    pub brain_model: String,
    pub vision_model: String,
    pub fallback_model: String,
    pub num_ctx: u32,
    pub enable_inbox_watcher: bool,
    pub enable_wechat_copy: bool,
    pub enable_screenshots_watcher: bool,
    pub enable_bookmarks_sync: bool,
    pub enable_auto_ocr: bool,
    pub enable_self_critic: bool,
    pub enable_toast_notifications: bool,
    pub minimize_to_tray: bool,
    pub confidence_threshold: f64,
    pub critic_threshold: f64,
    pub theme: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        let dl = dirs::download_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("Downloads"))
            .join("Organize");
        let docs = dirs::document_dir().unwrap_or_else(|| std::path::PathBuf::from("Documents"));
        let pics = dirs::picture_dir()
            .unwrap_or_else(|| std::path::PathBuf::from("Pictures"))
            .join("Screenshots");
        let home = dirs::home_dir().unwrap_or_else(|| std::path::PathBuf::from("."));

        Self {
            inbox_dir: dl.to_string_lossy().to_string(),
            sync_root: home.join("CloudSync").to_string_lossy().to_string(),
            university_subdir: "Study".to_string(),
            daily_subdir: "Daily".to_string(),
            projects_root: home.join("Projects").to_string_lossy().to_string(),
            obsidian_vault: docs.join("ObsidianVault").to_string_lossy().to_string(),
            wechat_files_dir: String::new(),
            screenshots_dir: pics.to_string_lossy().to_string(),
            bookmarks_md_path: docs
                .join("BrowserBookmarks.md")
                .to_string_lossy()
                .to_string(),
            ocr_output_dir: docs
                .join("ScannedPdfOCR")
                .to_string_lossy()
                .to_string(),
            ollama_url: "http://127.0.0.1:11434".to_string(),
            brain_model: "bonsai-2:27b".to_string(),
            vision_model: "mimo-v2.6:9b".to_string(),
            fallback_model: "mimo-v2.6:9b".to_string(),
            num_ctx: 12288,
            enable_inbox_watcher: true,
            enable_wechat_copy: false,
            enable_screenshots_watcher: true,
            enable_bookmarks_sync: true,
            enable_auto_ocr: true,
            enable_self_critic: true,
            enable_toast_notifications: true,
            minimize_to_tray: true,
            confidence_threshold: 0.60,
            critic_threshold: 0.85,
            theme: "archival".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanDecision {
    #[serde(default)]
    pub index: usize,
    #[serde(default)]
    pub ownership_analysis: String,
    #[serde(default)]
    pub folder_dna_comparison: String,
    #[serde(default = "default_sync_root_tag")]
    pub target_root: String,
    #[serde(default)]
    pub rel_folder: String,
    #[serde(default)]
    pub create_new_folder: bool,
    #[serde(default)]
    pub new_name: String,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub brain_model: String,
}

fn default_sync_root_tag() -> String {
    "SYNC".to_string()
}

fn default_confidence() -> f64 {
    0.85
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaPlanResponse {
    #[serde(default)]
    pub batch_strategy: String,
    #[serde(default)]
    pub audit_notes: String,
    #[serde(default)]
    pub decisions: Vec<PlanDecision>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MoveRecord {
    pub batch_id: String,
    pub timestamp: String,
    pub action: String, // "moved" | "duplicate_skipped"
    pub src: String,
    pub src_name: String,
    pub dst: String,
    #[serde(default)]
    pub moved_dup_to: Option<String>,
    #[serde(default)]
    pub target_root: String,
    #[serde(default)]
    pub created_dirs: Vec<String>,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub ownership_analysis: String,
    #[serde(default)]
    pub folder_dna_comparison: String,
    #[serde(default)]
    pub batch_strategy: String,
    #[serde(default)]
    pub brain_model: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KnowledgeEntry {
    pub path: String,
    #[serde(default)]
    pub src_name: String,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default)]
    pub timestamp: String,
    #[serde(default)]
    pub target_root: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PillarStats {
    pub inbox_pending: usize,
    pub sync_files: usize,
    pub university_files: usize,
    pub daily_files: usize,
    pub project_repos: usize,
    pub ai_indexed_items: usize,
    pub total_batches: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OllamaStatus {
    pub reachable: bool,
    pub url: String,
    pub models: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WatcherRuntimeStatus {
    pub running: bool,
    pub busy: bool,
    pub current_stage: String,
    pub last_activity: Option<String>,
    pub wechat_baseline_count: usize,
    pub autostart_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UndoResult {
    pub batch_id: String,
    pub restored_count: usize,
    pub restored_names: Vec<String>,
    pub restored_dir: String,
    pub rule_learned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AtlasSyncResult {
    pub notes_written: usize,
    pub canvas_path: String,
    pub atlas_dir: String,
    pub bookmarks_count: usize,
    pub elapsed_ms: u128,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WatcherState {
    #[serde(default)]
    pub wechat_seen: Option<HashMap<String, i64>>,
    #[serde(default)]
    pub screenshots_seen: Option<Vec<String>>,
    #[serde(default)]
    pub pdf_seen: Option<HashMap<String, i64>>,
    #[serde(default)]
    pub bookmarks_mtime: Option<HashMap<String, i64>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveEventPayload {
    pub kind: String, // "stage" | "batch_done" | "screenshot" | "wechat_copy" | "bookmarks" | "ocr" | "error"
    pub message: String,
    pub timestamp: String,
}
