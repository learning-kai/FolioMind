import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  AppConfig,
  AtlasSyncResult,
  LiveEventPayload,
  McpProbeResult,
  McpServerConfig,
  McpToolCallResult,
  MoveRecord,
  OllamaStatus,
  PillarStats,
  SelfMcpInfo,
  UndoResult,
  WatcherRuntimeStatus,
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
  checkOllama: (ollamaUrl?: string) =>
    invoke<OllamaStatus>("check_ollama_cmd", { ollamaUrl: ollamaUrl ?? null }),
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

  onLiveEvent: (cb: (ev: LiveEventPayload) => void): Promise<UnlistenFn> =>
    listen<LiveEventPayload>("foliomind://event", (e) => cb(e.payload)),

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
