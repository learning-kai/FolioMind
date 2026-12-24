import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  AppConfig,
  AtlasSyncResult,
  FileSearchResponse,
  FolderDnaReport,
  KnowledgeEntry,
  LiveEventPayload,
  McpProbeResult,
  McpServerConfig,
  McpToolCallResult,
  MoveRecord,
  OllamaStatus,
  PillarStats,
  SavedWebsite,
  SelfMcpInfo,
  UndoResult,
  UpdateApplyResult,
  UpdateCheckResult,
  UpdateProgressPayload,
  VaultIndexResult,
  WatcherRuntimeStatus,
  WebDavSyncStatus,
} from "../types";

export const api = {
  getConfig: () => invoke<AppConfig>("get_config"),
  saveConfig: (cfg: AppConfig) => invoke<AppConfig>("save_config", { cfg }),
  getRules: () => invoke<string>("get_rules"),
  saveRules: (content: string) => invoke<void>("save_rules", { content }),
  getStats: () => invoke<PillarStats>("get_stats"),
  getRuntimeStatus: () => invoke<WatcherRuntimeStatus>("get_runtime_status"),
  toggleWatcherRunning: (running: boolean) =>
    invoke<boolean>("toggle_watcher_running", { running }),
  getHistory: () => invoke<MoveRecord[]>("get_history"),
  dispatchPathsToInbox: (paths: string[]) =>
    invoke<[number, number]>("dispatch_paths_to_inbox", { paths }),
  triggerOrganizeNow: () => invoke<MoveRecord[]>("trigger_organize_now"),
  undoBatch: (batchId?: string | null, reason?: string | null) =>
    invoke<UndoResult>("undo_batch_cmd", {
      batchId: batchId ?? null,
      reason: reason ?? null,
    }),
  checkOllama: (
    ollamaUrl?: string,
    opts?: {
      aiProvider?: string;
      openaiBaseUrl?: string;
      openaiApiKey?: string;
      openaiModel?: string;
    }
  ) =>
    invoke<OllamaStatus>("check_ollama_cmd", {
      ollamaUrl: ollamaUrl ?? null,
      aiProvider: opts?.aiProvider ?? null,
      openaiBaseUrl: opts?.openaiBaseUrl ?? null,
      openaiApiKey: opts?.openaiApiKey ?? null,
      openaiModel: opts?.openaiModel ?? null,
    }),
  syncAtlas: () => invoke<AtlasSyncResult>("sync_atlas_cmd"),
  syncBookmarks: () => invoke<number>("sync_bookmarks_cmd"),
  revealPath: (path: string) => invoke<void>("reveal_path_cmd", { path }),
  openPath: (path: string) => invoke<void>("open_path_cmd", { path }),
  setAutostart: (enabled: boolean) =>
    invoke<boolean>("set_autostart_cmd", { enabled }),
  installSendTo: () => invoke<string>("install_sendto_cmd"),

  // MCP Hub APIs
  listMcpServers: () => invoke<McpServerConfig[]>("list_mcp_servers_cmd"),
  upsertMcpServer: (server: McpServerConfig) =>
    invoke<McpServerConfig[]>("upsert_mcp_server_cmd", { server }),
  deleteMcpServer: (serverId: string) =>
    invoke<McpServerConfig[]>("delete_mcp_server_cmd", { serverId }),
  importMcpJson: (rawJson: string) =>
    invoke<[number, McpServerConfig[]]>("import_mcp_json_cmd", { rawJson }),
  probeMcpServer: (serverId: string) =>
    invoke<McpProbeResult>("probe_mcp_server_cmd", { serverId }),
  callMcpTool: (serverId: string, toolName: string, args: unknown) =>
    invoke<McpToolCallResult>("call_mcp_tool_cmd", {
      serverId,
      toolName,
      arguments: args,
    }),
  getSelfMcpInfo: () => invoke<SelfMcpInfo>("get_self_mcp_info_cmd"),
  registerSelfMcpToClient: (clientId: string) =>
    invoke<string>("register_self_mcp_to_client_cmd", { clientId }),
  selfTestMcpServer: () => invoke<McpProbeResult>("self_test_mcp_server_cmd"),

  // Smart Software Updater APIs
  getAppVersion: () => invoke<string>("get_app_version_cmd"),
  checkUpdate: () => invoke<UpdateCheckResult>("check_update_cmd"),
  downloadAndApplyUpdate: (check: UpdateCheckResult) =>
    invoke<UpdateApplyResult>("download_and_apply_update_cmd", { check }),
  skipUpdateVersion: (version: string) =>
    invoke<AppConfig>("skip_update_version_cmd", { version }),

  // Web Vault & AI Content Recognition APIs
  listSavedWebsites: () => invoke<SavedWebsite[]>("list_saved_websites_cmd"),
  clipWebsite: (url: string, userNote?: string) =>
    invoke<SavedWebsite>("clip_website_cmd", {
      url,
      userNote: userNote?.trim() ? userNote.trim() : null,
    }),
  queueClipWebsite: (url: string, userNote?: string) =>
    invoke<string>("queue_clip_website_cmd", {
      url,
      userNote: userNote?.trim() ? userNote.trim() : null,
    }),
  reanalyzeWebsite: (id: string) =>
    invoke<SavedWebsite>("reanalyze_website_cmd", { id }),
  queueReanalyzeWebsite: (id: string) =>
    invoke<void>("queue_reanalyze_website_cmd", { id }),
  queueBatchReanalyze: (ids: string[]) =>
    invoke<number>("queue_batch_reanalyze_cmd", { ids }),
  cancelWebBackgroundJobs: () =>
    invoke<number>("cancel_web_background_jobs_cmd"),
  getWebBackgroundJobs: () => invoke<string[]>("get_web_background_jobs_cmd"),
  updateWebsite: (id: string, userNote: string, category: string, tags: string[]) =>
    invoke<SavedWebsite>("update_website_cmd", { id, userNote, category, tags }),
  deleteWebsite: (id: string) =>
    invoke<SavedWebsite[]>("delete_website_cmd", { id }),

  // Smart File Finder, Document Briefs & Folder DNA APIs
  smartFindFiles: (
    query: string,
    opts?: {
      rootDir?: string | null;
      deepContentScan?: boolean;
      autoBriefUnindexed?: boolean;
      useAiSemantic?: boolean;
      includeWebsites?: boolean;
      limit?: number;
    }
  ) =>
    invoke<FileSearchResponse>("smart_find_files_cmd", {
      query,
      rootDir: opts?.rootDir ?? null,
      deepContentScan: opts?.deepContentScan ?? true,
      autoBriefUnindexed: opts?.autoBriefUnindexed ?? false,
      useAiSemantic: opts?.useAiSemantic ?? false,
      includeWebsites: opts?.includeWebsites ?? (opts?.useAiSemantic ?? false),
      limit: opts?.limit ?? 30,
    }),
  inspectFile: (path: string, forceRefresh = true, writeSidecar = true) =>
    invoke<KnowledgeEntry>("inspect_file_cmd", {
      path,
      forceRefresh,
      writeSidecar,
    }),
  getFolderDna: (path?: string | null, maxDepth = 2) =>
    invoke<FolderDnaReport>("get_folder_dna_cmd", {
      path: path ?? null,
      maxDepth,
    }),
  indexVaultBriefs: (opts?: { rootDir?: string | null; maxFiles?: number; writeSidecars?: boolean }) =>
    invoke<VaultIndexResult>("index_vault_briefs_cmd", {
      rootDir: opts?.rootDir ?? null,
      maxFiles: opts?.maxFiles ?? 25,
      writeSidecars: opts?.writeSidecars ?? true,
    }),

  pickDirectory: async (defaultPath?: string): Promise<string | null> => {
    const res = await open({
      directory: true,
      multiple: false,
      defaultPath: defaultPath || undefined,
    });
    return typeof res === "string" ? res : null;
  },

  pickFiles: async (): Promise<string[]> => {
    const res = await open({
      directory: false,
      multiple: true,
    });
    if (!res) return [];
    return Array.isArray(res) ? res : [res];
  },

  getBrowserExtensionInfo: () =>
    invoke<{ host: string; port: number; endpoint: string; extension_dir: string }>(
      "get_browser_extension_info_cmd"
    ),
  openBrowserExtensionFolder: () =>
    invoke<string>("open_browser_extension_folder_cmd"),

  getWebDavSyncStatus: () =>
    invoke<WebDavSyncStatus>("get_webdav_sync_status_cmd"),
  testWebDavConnection: (url: string, username: string, password: string) =>
    invoke<string>("test_webdav_connection_cmd", { url, username, password }),
  syncWebVaultNow: () =>
    invoke<WebDavSyncStatus>("sync_web_vault_now_cmd"),

  onLiveEvent: (cb: (ev: LiveEventPayload) => void): Promise<UnlistenFn> =>
    listen<LiveEventPayload>("foliomind://event", (e) => cb(e.payload)),

  onWebClipped: (cb: (item: SavedWebsite) => void): Promise<UnlistenFn> =>
    listen<SavedWebsite>("foliomind://web-clipped", (e) => cb(e.payload)),

  onWebJobs: (cb: (jobIds: string[]) => void): Promise<UnlistenFn> =>
    listen<string[]>("foliomind://web-jobs", (e) => cb(e.payload)),

  onWebJobDone: (
    cb: (ev: { ok: boolean; kind: string; id: string; title: string; message: string }) => void
  ): Promise<UnlistenFn> =>
    listen<{ ok: boolean; kind: string; id: string; title: string; message: string }>(
      "foliomind://web-job-done",
      (e) => cb(e.payload)
    ),

  onWebSyncStatus: (cb: (st: WebDavSyncStatus) => void): Promise<UnlistenFn> =>
    listen<WebDavSyncStatus>("foliomind://web-sync-status", (e) => cb(e.payload)),

  onWebVaultUpdated: (cb: (count: number) => void): Promise<UnlistenFn> =>
    listen<number>("foliomind://web-vault-updated", (e) => cb(e.payload)),

  onNavigate: (cb: (tab: string) => void): Promise<UnlistenFn> =>
    listen<string>("foliomind://navigate", (e) => cb(e.payload)),

  onUpdateProgress: (cb: (ev: UpdateProgressPayload) => void): Promise<UnlistenFn> =>
    listen<UpdateProgressPayload>("foliomind://update-progress", (e) => cb(e.payload)),

  onUpdateAvailable: (cb: (ev: UpdateCheckResult) => void): Promise<UnlistenFn> =>
    listen<UpdateCheckResult>("foliomind://update-available", (e) => cb(e.payload)),

  onOpenPalette: (cb: () => void): Promise<UnlistenFn> =>
    listen("foliomind://open-palette", () => cb()),

  consumePendingOpenPalette: () =>
    invoke<boolean>("consume_pending_open_palette_cmd"),

  getGlobalHotkey: () =>
    invoke<string>("get_global_hotkey_cmd"),

  askVault: (question: string) =>
    invoke<{
      answer: string;
      sources: Array<{
        kind: "file" | "web";
        label: string;
        title: string;
        subtitle: string;
        target: string;
        badge: string;
      }>;
      model_used: string;
      elapsed_ms: number;
    }>("ask_vault_cmd", { question }),

  searchParagraphs: (query: string, limit = 6) =>
    invoke<{
      hits: Array<{
        source_kind: "file" | "web";
        title: string;
        target: string;
        badge: string;
        para_index: number;
        heading: string;
        snippet: string;
        score: number;
        matched_terms: string[];
      }>;
      total_chunks: number;
      indexed_sources: number;
      embedding_model: string | null;
      mode: "semantic+lexical" | "lexical";
      elapsed_ms: number;
    }>("search_paragraphs_cmd", { query, limit }),

  rebuildVectorIndex: () =>
    invoke<{
      total_chunks: number;
      indexed_sources: number;
      newly_indexed_sources: number;
      embedding_model: string | null;
      elapsed_ms: number;
    }>("rebuild_vector_index_cmd"),

  onFileDrop: (
    onEnter: () => void,
    onLeave: () => void,
    onDrop: (paths: string[]) => void
  ): Promise<UnlistenFn> =>
    getCurrentWebview().onDragDropEvent((event) => {
      if (event.payload.type === "over" || event.payload.type === "enter") {
        onEnter();
      } else if (event.payload.type === "leave") {
        onLeave();
      } else if (event.payload.type === "drop") {
        onLeave();
        if (event.payload.paths && event.payload.paths.length > 0) {
          onDrop(event.payload.paths);
        }
      }
    }),
};
