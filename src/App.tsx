import React, { useCallback, useEffect, useState } from "react";
import { RotateCcw, X } from "lucide-react";
import type {
  AppConfig,
  MoveRecord,
  NavTab,
  PillarStats,
  WatcherRuntimeStatus,
} from "./types";
import { api } from "./lib/api";
import { Sidebar } from "./components/Sidebar";
import { CommandDesk } from "./components/CommandDesk";
import { RulesEditor } from "./components/RulesEditor";
import { ActivityLedger } from "./components/ActivityLedger";
import { AtlasPanel } from "./components/AtlasPanel";
import { McpPanel } from "./components/McpPanel";
import { SettingsPanel } from "./components/SettingsPanel";

export default function App() {
  const [activeTab, setActiveTab] = useState<NavTab>("desk");
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [stats, setStats] = useState<PillarStats | null>(null);
  const [runtime, setRuntime] = useState<WatcherRuntimeStatus | null>(null);
  const [history, setHistory] = useState<MoveRecord[]>([]);
  const [isDragging, setIsDragging] = useState(false);
  const [toast, setToast] = useState<string | null>(null);

  // Self-learning Undo Modal state
  const [undoModalBatch, setUndoModalBatch] = useState<string | null | undefined>(undefined);
  const [undoOpen, setUndoOpen] = useState(false);
  const [undoReason, setUndoReason] = useState("");
  const [undoBusy, setUndoBusy] = useState(false);

  const notify = useCallback((msg: string) => {
    setToast(msg);
    setTimeout(() => {
      setToast((cur) => (cur === msg ? null : cur));
    }, 4200);
  }, []);

  const refreshAll = useCallback(async () => {
    try {
      const [cfg, st, rt, hist] = await Promise.all([
        api.getConfig(),
        api.getStats(),
        api.getRuntimeStatus(),
        api.getHistory(),
      ]);
      setConfig(cfg);
      setStats(st);
      setRuntime(rt);
      setHistory(hist);
      document.documentElement.setAttribute("data-theme", cfg.theme || "archival");
    } catch (e) {
      console.error("Failed to load state:", e);
    }
  }, []);

  const refreshRuntimeOnly = useCallback(async () => {
    try {
      const rt = await api.getRuntimeStatus();
      setRuntime(rt);
    } catch {}
  }, []);

  useEffect(() => {
    refreshAll();
    const timer = setInterval(refreshRuntimeOnly, 3500);
    return () => clearInterval(timer);
  }, [refreshAll, refreshRuntimeOnly]);

  // Live Rust backend events + Native OS drag-and-drop into window
  useEffect(() => {
    let unlistenEv: (() => void) | undefined;
    let unlistenDrop: (() => void) | undefined;

    api
      .onLiveEvent((ev) => {
        setRuntime((prev) =>
          prev
            ? {
                ...prev,
                current_stage: ev.message,
                busy: ev.kind === "stage",
              }
            : prev
        );
        if (ev.kind === "batch_done" || ev.kind === "screenshot" || ev.kind === "wechat_copy") {
          notify(ev.message);
          refreshAll();
        }
      })
      .then((fn) => {
        unlistenEv = fn;
      });

    api
      .onFileDrop(
        () => setIsDragging(true),
        () => setIsDragging(false),
        async (paths) => {
          try {
            const [moved, copied] = await api.dispatchPathsToInbox(paths);
            notify(`已投递 ${moved + copied} 项（移入 ${moved} · 保护复制 ${copied}），3 秒后自动深度分类`);
            refreshAll();
          } catch (e) {
            notify(`投递失败：${String(e)}`);
          }
        }
      )
      .then((fn) => {
        unlistenDrop = fn;
      });

    return () => {
      unlistenEv?.();
      unlistenDrop?.();
    };
  }, [notify, refreshAll]);

  const handleSaveConfig = async (next: AppConfig) => {
    const saved = await api.saveConfig(next);
    setConfig(saved);
    document.documentElement.setAttribute("data-theme", saved.theme || "archival");
  };

  const handleToggleTheme = async () => {
    if (!config) return;
    const nextTheme = config.theme === "midnight" ? "archival" : "midnight";
    await handleSaveConfig({ ...config, theme: nextTheme });
  };

  const handleToggleRunning = async () => {
    const next = !(runtime?.running ?? true);
    await api.toggleWatcherRunning(next);
    refreshRuntimeOnly();
    notify(next ? "已恢复 5 合 1 后台自动守护" : "已暂停后台自动监听");
  };

  const openUndoModal = (batchId?: string) => {
    setUndoModalBatch(batchId);
    setUndoReason("");
    setUndoOpen(true);
  };

  const confirmUndo = async () => {
    setUndoBusy(true);
    try {
      const res = await api.undoBatch(undoModalBatch ?? null, undoReason.trim() || null);
      setUndoOpen(false);
      notify(
        `已安全撤回 ${res.restored_count} 项至防回吸目录${res.rule_learned ? "，并永久记住了你的纠偏偏好！" : ""}`
      );
      refreshAll();
    } catch (e) {
      notify(`撤回失败：${String(e)}`);
    } finally {
      setUndoBusy(false);
    }
  };

  if (!config) {
    return (
      <div
        style={{
          height: "100vh",
          display: "grid",
          placeItems: "center",
          color: "var(--ink-secondary)",
        }}
      >
        正在唤醒 FolioMind Rust 核心引擎...
      </div>
    );
  }

  return (
    <div className="app-shell">
      <Sidebar
        activeTab={activeTab}
        onSelectTab={setActiveTab}
        pendingCount={stats?.inbox_pending ?? 0}
        runtime={runtime}
        onToggleRunning={handleToggleRunning}
        theme={config.theme || "archival"}
        onToggleTheme={handleToggleTheme}
      />

      <main className="main-viewport">
        {activeTab === "desk" && (
          <CommandDesk
            config={config}
            stats={stats}
            runtime={runtime}
            history={history}
            isDragging={isDragging}
            onRefresh={refreshAll}
            onUpdateConfig={handleSaveConfig}
            onOpenUndoModal={openUndoModal}
            onNotify={notify}
          />
        )}
        {activeTab === "rules" && <RulesEditor onNotify={notify} />}
        {activeTab === "ledger" && (
          <ActivityLedger history={history} onOpenUndoModal={openUndoModal} />
        )}
        {activeTab === "atlas" && (
          <AtlasPanel config={config} stats={stats} onNotify={notify} />
        )}
        {activeTab === "mcp" && <McpPanel config={config} onNotify={notify} />}
        {activeTab === "settings" && (
          <SettingsPanel
            config={config}
            runtime={runtime}
            onSaveConfig={handleSaveConfig}
            onRefreshRuntime={refreshRuntimeOnly}
            onNotify={notify}
          />
        )}
      </main>

      {/* Self-Learning Undo Modal */}
      {undoOpen && (
        <div className="modal-backdrop" onClick={() => !undoBusy && setUndoOpen(false)}>
          <div className="modal-card" onClick={(e) => e.stopPropagation()}>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 12 }}>
              <h3 className="font-serif" style={{ fontSize: 19, display: "flex", alignItems: "center", gap: 8 }}>
                <RotateCcw size={17} color="var(--seal-red)" />
                <span>安全撤回 & 教会 AI 永久纠偏</span>
              </h3>
              <button className="btn btn-ghost btn-sm" onClick={() => setUndoOpen(false)}>
                <X size={15} />
              </button>
            </div>
            <p style={{ fontSize: 13, color: "var(--ink-secondary)", marginBottom: 14 }}>
              撤回的文件将安全放回 <span className="font-mono">_已撤回_编辑规则后拖出重试</span> 目录（不会被守护进程立刻重新抓走），并自动清理空的新建文件夹。
            </p>
            <div className="form-group">
              <label className="form-label">告诉 AI 为什么这次分错了（选填，将永久写入你的规则记忆）</label>
              <input
                className="text-input"
                placeholder="例如：这类外部范例应该放到 写作模板与参考范例，不要放进本人正式提交目录"
                value={undoReason}
                onChange={(e) => setUndoReason(e.target.value)}
              />
            </div>
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 16 }}>
              <button className="btn" onClick={() => setUndoOpen(false)} disabled={undoBusy}>
                取消
              </button>
              <button className="btn btn-primary" onClick={confirmUndo} disabled={undoBusy}>
                {undoBusy ? "正在撤回..." : "确认安全撤回"}
              </button>
            </div>
          </div>
        </div>
      )}

      {toast && <div className="inapp-toast">{toast}</div>}
    </div>
  );
}
