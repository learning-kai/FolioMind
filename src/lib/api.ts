import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  AppConfig,
  AtlasSyncResult,
  LiveEventPayload,
  MoveRecord,
  OllamaStatus,
  PillarStats,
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
