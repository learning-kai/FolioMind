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
  ollama_url: string;
  brain_model: string;
  vision_model: string;
  fallback_model: string;
  num_ctx: number;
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

export type NavTab = "desk" | "rules" | "ledger" | "atlas" | "mcp" | "settings";
