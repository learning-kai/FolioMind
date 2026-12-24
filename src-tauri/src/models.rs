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
    #[serde(default = "default_ai_provider")]
    pub ai_provider: String,
    pub ollama_url: String,
    pub brain_model: String,
    pub vision_model: String,
    pub fallback_model: String,
    pub num_ctx: u32,
    #[serde(default = "default_openai_base_url")]
    pub openai_base_url: String,
    #[serde(default)]
    pub openai_api_key: String,
    #[serde(default = "default_openai_model")]
    pub openai_model: String,
    #[serde(default)]
    pub openai_vision_model: String,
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
    #[serde(default = "default_true")]
    pub enable_auto_update_check: bool,
    #[serde(default = "default_update_repo")]
    pub update_repo: String,
    #[serde(default)]
    pub update_mirror_prefix: String,
    #[serde(default)]
    pub skipped_update_version: String,
    #[serde(default)]
    pub webdav_enabled: bool,
    #[serde(default)]
    pub webdav_url: String,
    #[serde(default)]
    pub webdav_username: String,
    #[serde(default)]
    pub webdav_password: String,
    #[serde(default = "default_true")]
    pub webdav_auto_sync: bool,
}

fn default_true() -> bool {
    true
}

fn default_update_repo() -> String {
    "learning-kai/FolioMind".to_string()
}

fn default_ai_provider() -> String {
    "ollama".to_string()
}

fn default_openai_base_url() -> String {
    "https://api.deepseek.com/v1".to_string()
}

fn default_openai_model() -> String {
    "deepseek-chat".to_string()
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
            ai_provider: default_ai_provider(),
            ollama_url: "http://127.0.0.1:11434".to_string(),
            brain_model: "bonsai-2:27b".to_string(),
            vision_model: "mimo-v2.6:9b".to_string(),
            fallback_model: "mimo-v2.6:9b".to_string(),
            num_ctx: 12288,
            openai_base_url: default_openai_base_url(),
            openai_api_key: String::new(),
            openai_model: default_openai_model(),
            openai_vision_model: String::new(),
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
            enable_auto_update_check: true,
            update_repo: default_update_repo(),
            update_mirror_prefix: String::new(),
            skipped_update_version: String::new(),
            webdav_enabled: false,
            webdav_url: String::new(),
            webdav_username: String::new(),
            webdav_password: String::new(),
            webdav_auto_sync: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WebDavSyncStatus {
    pub enabled: bool,
    pub auto_sync: bool,
    pub configured: bool,
    pub state: String,
    pub last_sync_at: Option<String>,
    pub last_message: String,
    pub local_count: usize,
    pub remote_count: usize,
    pub pulled: usize,
    pub pushed: usize,
    pub deleted: usize,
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
    #[serde(default)]
    pub doc_type: String,
    #[serde(default)]
    pub key_points: Vec<String>,
    #[serde(default)]
    pub entities: Vec<String>,
    #[serde(default)]
    pub folder_dna: String,
    #[serde(default)]
    pub content_snippet: String,
    #[serde(default)]
    pub file_size: u64,
    #[serde(default)]
    pub mtime_secs: i64,
    #[serde(default)]
    pub ai_analyzed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileSearchHit {
    pub path: String,
    pub name: String,
    pub ext: String,
    pub folder_dna: String,
    pub brief: String,
    pub doc_type: String,
    pub key_points: Vec<String>,
    pub tags: Vec<String>,
    pub entities: Vec<String>,
    pub matched_in: Vec<String>,
    pub score: f64,
    pub size_bytes: u64,
    pub modified_at: String,
    pub ai_analyzed: bool,
    #[serde(default)]
    pub ai_reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WebSearchHit {
    pub id: String,
    pub title: String,
    pub url: String,
    pub domain: String,
    pub category: String,
    pub site_type: String,
    pub summary: String,
    pub tags: Vec<String>,
    pub markdown_path: Option<String>,
    pub matched_in: Vec<String>,
    pub score: f64,
    #[serde(default)]
    pub ai_reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FileSearchResponse {
    pub query: String,
    pub total_scanned: usize,
    pub indexed_count: usize,
    pub hits: Vec<FileSearchHit>,
    pub elapsed_ms: u128,
    #[serde(default)]
    pub ai_used: bool,
    #[serde(default)]
    pub ai_model: String,
    #[serde(default)]
    pub ai_intent: String,
    #[serde(default)]
    pub expanded_terms: Vec<String>,
    #[serde(default)]
    pub ai_answer: String,
    #[serde(default)]
    pub ai_note: Option<String>,
    #[serde(default)]
    pub web_hits: Vec<WebSearchHit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderFileBrief {
    pub name: String,
    pub path: String,
    pub ext: String,
    pub size_bytes: u64,
    pub modified_at: String,
    pub doc_type: String,
    pub brief: String,
    pub tags: Vec<String>,
    pub ai_analyzed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderDnaReport {
    pub dir_path: String,
    pub rel_path: String,
    pub dna_summary: String,
    pub file_count: usize,
    pub subdir_count: usize,
    pub subfolders: Vec<String>,
    pub files: Vec<FolderFileBrief>,
    pub sidecar_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultIndexResult {
    pub scanned_files: usize,
    pub newly_analyzed: usize,
    pub skipped_unchanged: usize,
    pub failed: usize,
    pub sidecars_written: usize,
    pub global_index_path: Option<String>,
    pub elapsed_ms: u128,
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
    pub kind: String, // "stage" | "batch_done" | "screenshot" | "wechat_copy" | "bookmarks" | "ocr" | "web_saved" | "error"
    pub message: String,
    pub timestamp: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateCheckResult {
    pub status: String, // "update_available" | "up_to_date" | "no_release" | "error"
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub is_skipped: bool,
    pub release_name: String,
    pub release_notes: String,
    pub published_at: String,
    pub html_url: String,
    pub asset_name: Option<String>,
    pub asset_kind: Option<String>, // "exe" | "zip" | "installer"
    pub asset_size: u64,
    pub download_url: Option<String>,
    pub sha256_url: Option<String>,
    pub checked_at: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateProgressPayload {
    pub stage: String, // "downloading" | "verifying" | "applying" | "ready" | "error"
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: f64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateApplyResult {
    pub ok: bool,
    pub will_restart: bool,
    pub asset_kind: String,
    pub sha256: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedWebsite {
    pub id: String,
    pub url: String,
    pub final_url: String,
    pub domain: String,
    pub title: String,
    pub raw_title: String,
    pub site_name: String,
    pub site_type: String,
    pub category: String,
    pub summary: String,
    pub key_points: Vec<String>,
    pub tags: Vec<String>,
    pub user_note: String,
    pub language: String,
    pub reading_minutes: usize,
    pub word_count: usize,
    pub content_excerpt: String,
    pub headings: Vec<String>,
    pub favicon_url: String,
    pub cover_image: String,
    pub ai_analyzed: bool,
    pub ai_model: String,
    pub ai_error: Option<String>,
    pub markdown_path: Option<String>,
    pub saved_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub site_positioning: String,
    #[serde(default)]
    pub core_features: Vec<String>,
    #[serde(default)]
    pub target_audience: String,
    #[serde(default)]
    pub pricing_model: String,
    #[serde(default)]
    pub use_cases: Vec<String>,
    #[serde(default)]
    pub explored_pages: Vec<String>,
}
