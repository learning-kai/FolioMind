export interface AppConfig {
  inbox_dir: string;
  sync_root: string;
  university_subdir: string;
  daily_subdir: string;
  projects_root: string;
  obsidian_vault: string;
  wechat_files_dir: string;
  screenshots_dir: string;
  bookmarks_md_path: string;
  ocr_output_dir: string;
  ai_provider: "ollama" | "openai" | string;
  ollama_url: string;
  brain_model: string;
  vision_model: string;
  fallback_model: string;
  num_ctx: number;
  openai_base_url: string;
  openai_api_key: string;
  openai_model: string;
  openai_vision_model: string;
  enable_inbox_watcher: boolean;
  enable_wechat_copy: boolean;
  enable_screenshots_watcher: boolean;
  enable_bookmarks_sync: boolean;
  enable_auto_ocr: boolean;
  enable_self_critic: boolean;
  enable_toast_notifications: boolean;
  minimize_to_tray: boolean;
  confidence_threshold: number;
  critic_threshold: number;
  theme: "archival" | "midnight" | string;
  enable_auto_update_check: boolean;
  update_repo: string;
  update_mirror_prefix: string;
  skipped_update_version: string;
  webdav_enabled: boolean;
  webdav_url: string;
  webdav_username: string;
  webdav_password: string;
  webdav_auto_sync: boolean;
}

export interface WebDavSyncStatus {
  enabled: boolean;
  auto_sync: boolean;
  configured: boolean;
  state: "idle" | "syncing" | "ok" | "error" | string;
  last_sync_at?: string | null;
  last_message: string;
  local_count: number;
  remote_count: number;
  pulled: number;
  pushed: number;
  deleted: number;
}


export interface MoveRecord {
  batch_id: string;
  timestamp: string;
  action: "moved" | "duplicate_skipped" | string;
  src: string;
  src_name: string;
  dst: string;
  moved_dup_to?: string | null;
  target_root: "SYNC" | "PROJECTS" | string;
  created_dirs: string[];
  confidence: number;
  summary: string;
  tags: string[];
  reason: string;
  ownership_analysis: string;
  folder_dna_comparison: string;
  batch_strategy: string;
  brain_model: string;
}

export interface PillarStats {
  inbox_pending: number;
  sync_files: number;
  university_files: number;
  daily_files: number;
  project_repos: number;
  ai_indexed_items: number;
  total_batches: number;
}

export interface OllamaStatus {
  reachable: boolean;
  url: string;
  models: string[];
  error?: string | null;
}

export interface WatcherRuntimeStatus {
  running: boolean;
  busy: boolean;
  current_stage: string;
  last_activity?: string | null;
  wechat_baseline_count: number;
  autostart_enabled: boolean;
}

export interface UndoResult {
  batch_id: string;
  restored_count: number;
  restored_names: string[];
  restored_dir: string;
  rule_learned: boolean;
}

export interface AtlasSyncResult {
  notes_written: number;
  canvas_path: string;
  atlas_dir: string;
  bookmarks_count: number;
  elapsed_ms: number;
}

export interface LiveEventPayload {
  kind: string;
  message: string;
  timestamp: string;
}

export interface McpServerConfig {
  id: string;
  name: string;
  transport: "stdio" | "http" | string;
  enabled: boolean;
  command: string;
  args: string[];
  env: Record<string, string>;
  url: string;
  headers: Record<string, string>;
  description: string;
}

export interface McpToolInfo {
  server_id: string;
  server_name: string;
  name: string;
  description: string;
  input_schema: Record<string, unknown>;
}

export interface McpProbeResult {
  server_id: string;
  ok: boolean;
  latency_ms: number;
  server_info: string;
  tools: McpToolInfo[];
  error?: string | null;
}

export interface McpToolCallResult {
  ok: boolean;
  server_id: string;
  tool_name: string;
  latency_ms: number;
  content_text: string;
  raw: unknown;
  error?: string | null;
}

export interface ExposedToolSpec {
  name: string;
  description: string;
  input_schema: Record<string, unknown>;
}

export interface DetectedMcpClient {
  id: string;
  label: string;
  config_path: string;
  exists: boolean;
  registered: boolean;
}

export interface SelfMcpInfo {
  exe_path: string;
  args: string[];
  json_snippet: string;
  tools: ExposedToolSpec[];
  clients: DetectedMcpClient[];
}

export interface UpdateCheckResult {
  status: "update_available" | "up_to_date" | "no_release" | "error" | string;
  current_version: string;
  latest_version: string;
  has_update: boolean;
  is_skipped: boolean;
  release_name: string;
  release_notes: string;
  published_at: string;
  html_url: string;
  asset_name?: string | null;
  asset_kind?: "exe" | "zip" | "installer" | string | null;
  asset_size: number;
  download_url?: string | null;
  sha256_url?: string | null;
  checked_at: string;
  message: string;
}

export interface UpdateProgressPayload {
  stage: "downloading" | "verifying" | "applying" | "ready" | "error" | string;
  downloaded_bytes: number;
  total_bytes: number;
  percent: number;
  message: string;
}

export interface UpdateApplyResult {
  ok: boolean;
  will_restart: boolean;
  asset_kind: string;
  sha256: string;
  message: string;
}

export interface SavedWebsite {
  id: string;
  url: string;
  final_url: string;
  domain: string;
  title: string;
  raw_title: string;
  site_name: string;
  site_type: string;
  category: string;
  summary: string;
  key_points: string[];
  tags: string[];
  user_note: string;
  language: string;
  reading_minutes: number;
  word_count: number;
  content_excerpt: string;
  headings: string[];
  favicon_url: string;
  cover_image: string;
  ai_analyzed: boolean;
  ai_model: string;
  ai_error?: string | null;
  markdown_path?: string | null;
  saved_at: string;
  updated_at: string;
  site_positioning?: string;
  core_features?: string[];
  target_audience?: string;
  pricing_model?: string;
  use_cases?: string[];
  explored_pages?: string[];
}

export interface KnowledgeEntry {
  path: string;
  src_name: string;
  summary: string;
  tags: string[];
  reason: string;
  confidence: number;
  timestamp: string;
  target_root: string;
  doc_type: string;
  key_points: string[];
  entities: string[];
  folder_dna: string;
  content_snippet: string;
  file_size: number;
  mtime_secs: number;
  ai_analyzed: boolean;
}

export interface FileSearchHit {
  path: string;
  name: string;
  ext: string;
  folder_dna: string;
  brief: string;
  doc_type: string;
  key_points: string[];
  tags: string[];
  entities: string[];
  matched_in: string[];
  score: number;
  size_bytes: number;
  modified_at: string;
  ai_analyzed: boolean;
  ai_reason?: string;
}

export interface WebSearchHit {
  id: string;
  title: string;
  url: string;
  domain: string;
  category: string;
  site_type: string;
  summary: string;
  tags: string[];
  markdown_path?: string | null;
  matched_in: string[];
  score: number;
  ai_reason?: string;
}

export interface FileSearchResponse {
  query: string;
  total_scanned: number;
  indexed_count: number;
  hits: FileSearchHit[];
  elapsed_ms: number;
  ai_used?: boolean;
  ai_model?: string;
  ai_intent?: string;
  expanded_terms?: string[];
  ai_answer?: string;
  ai_note?: string | null;
  web_hits?: WebSearchHit[];
}

export interface FolderFileBrief {
  name: string;
  path: string;
  ext: string;
  size_bytes: number;
  modified_at: string;
  doc_type: string;
  brief: string;
  tags: string[];
  ai_analyzed: boolean;
}

export interface FolderDnaReport {
  dir_path: string;
  rel_path: string;
  dna_summary: string;
  file_count: number;
  subdir_count: number;
  subfolders: string[];
  files: FolderFileBrief[];
  sidecar_path?: string | null;
}

export interface VaultIndexResult {
  scanned_files: number;
  newly_analyzed: number;
  skipped_unchanged: number;
  failed: number;
  sidecars_written: number;
  global_index_path?: string | null;
  elapsed_ms: number;
}

export type NavTab = "desk" | "search" | "web" | "rules" | "ledger" | "atlas" | "mcp" | "settings";
