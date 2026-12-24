import React, { Suspense, lazy, useCallback, useEffect, useRef, useState } from "react";
import { Check, Copy, RotateCcw, Sparkles, Upload, X } from "lucide-react";
import type {
  AppConfig,
  MoveRecord,
  NavTab,
  PillarStats,
  UpdateCheckResult,
  UpdateProgressPayload,
  WatcherRuntimeStatus,
} from "./types";
import { api } from "./lib/api";
import { Sidebar } from "./components/Sidebar";
import { CommandDesk } from "./components/CommandDesk";
import { CommandPalette } from "./components/CommandPalette";

const FileSearchPanel = lazy(() =>
  import("./components/FileSearchPanel").then((m) => ({ default: m.FileSearchPanel }))
);
const WebVaultPanel = lazy(() =>
  import("./components/WebVaultPanel").then((m) => ({ default: m.WebVaultPanel }))
);
const RulesEditor = lazy(() =>
  import("./components/RulesEditor").then((m) => ({ default: m.RulesEditor }))
);
const ActivityLedger = lazy(() =>
  import("./components/ActivityLedger").then((m) => ({ default: m.ActivityLedger }))
);
const AtlasPanel = lazy(() =>
  import("./components/AtlasPanel").then((m) => ({ default: m.AtlasPanel }))
);
const McpPanel = lazy(() =>
  import("./components/McpPanel").then((m) => ({ default: m.McpPanel }))
);
const SettingsPanel = lazy(() =>
  import("./components/SettingsPanel").then((m) => ({ default: m.SettingsPanel }))
);

type ToastTone = "info" | "success" | "warn" | "error";

interface ToastItem {
  id: number;
  msg: string;
  tone: ToastTone;
}

const TAB_SHORTCUTS: NavTab[] = [
  "desk",
  "search",
  "web",
  "rules",
  "ledger",
  "atlas",
  "mcp",
  "settings",
];

export default function App() {
  const [activeTab, setActiveTabState] = useState<NavTab>(() => {
    try {
      const saved = sessionStorage.getItem("foliomind_active_tab") as NavTab | null;
      if (saved && TAB_SHORTCUTS.includes(saved)) return saved;
    } catch {}
    return "desk";
  });
  const [visitedTabs, setVisitedTabs] = useState<Record<NavTab, boolean>>(() => ({
    desk: true,
    search: activeTab === "search",
    web: activeTab === "web",
    rules: activeTab === "rules",
    ledger: activeTab === "ledger",
    atlas: activeTab === "atlas",
    mcp: activeTab === "mcp",
    settings: activeTab === "settings",
  }));
  const setActiveTab = useCallback((tab: NavTab) => {
    setActiveTabState(tab);
    setVisitedTabs((prev) => (prev[tab] ? prev : { ...prev, [tab]: true }));
    try {
      sessionStorage.setItem("foliomind_active_tab", tab);
    } catch {}
  }, []);
  const [config, setConfig] = useState<AppConfig | null>(null);
  const [stats, setStats] = useState<PillarStats | null>(null);
  const [runtime, setRuntime] = useState<WatcherRuntimeStatus | null>(null);
  const [history, setHistory] = useState<MoveRecord[]>([]);
  const [isDragging, setIsDragging] = useState(false);
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const [copiedToastId, setCopiedToastId] = useState<number | null>(null);
  const toastTimersRef = useRef<Map<number, number>>(new Map());
  const [paletteOpen, setPaletteOpen] = useState(false);

  const [appVersion, setAppVersion] = useState<string>("1.3.0");
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgressPayload | null>(null);
  const [liveStage, setLiveStage] = useState<string | null>(null);
  const [bgWebJobs, setBgWebJobs] = useState<string[]>([]);

  // Self-learning Undo Modal state
  const [undoModalBatch, setUndoModalBatch] = useState<string | null | undefined>(undefined);
  const [undoOpen, setUndoOpen] = useState(false);
  const [undoReason, setUndoReason] = useState("");
  const [undoBusy, setUndoBusy] = useState(false);

  const dismissToast = useCallback((id: number) => {
    const timer = toastTimersRef.current.get(id);
    if (timer !== undefined) {
      window.clearTimeout(timer);
      toastTimersRef.current.delete(id);
    }
    setToasts((prev) => prev.filter((t) => t.id !== id));
  }, []);

  const scheduleToastDismiss = useCallback(
    (id: number, ms: number) => {
      const existing = toastTimersRef.current.get(id);
      if (existing !== undefined) window.clearTimeout(existing);
      const timer = window.setTimeout(() => {
        toastTimersRef.current.delete(id);
        setToasts((prev) => prev.filter((t) => t.id !== id));
      }, ms);
      toastTimersRef.current.set(id, timer);
    },
    []
  );

  const pauseToastTimer = useCallback((id: number) => {
    const existing = toastTimersRef.current.get(id);
    if (existing !== undefined) {
      window.clearTimeout(existing);
      toastTimersRef.current.delete(id);
    }
  }, []);

  const notify = useCallback(
    (msg: string, tone?: ToastTone) => {
      const inferred: ToastTone =
        tone ||
        (msg.includes("失败") || msg.includes("异常") || msg.includes("无法")
          ? "error"
          : msg.includes("完成") || msg.includes("已保存") || msg.includes("已收录") || msg.includes("已复制")
          ? "success"
          : "info");
      const id = Date.now() + Math.floor(Math.random() * 1000);
      setToasts((prev) => [...prev.slice(-2), { id, msg, tone: inferred }]);
      scheduleToastDismiss(id, inferred === "error" ? 8000 : 4500);
    },
    [scheduleToastDismiss]
  );

  const refreshAll = useCallback(async () => {
    try {
      const [cfg, st, rt, hist, ver] = await Promise.all([
        api.getConfig(),
        api.getStats(),
        api.getRuntimeStatus(),
        api.getHistory(),
        api.getAppVersion().catch(() => "1.1.0"),
      ]);
      setConfig(cfg);
      setStats(st);
      setRuntime(rt);
      setHistory(hist);
      setAppVersion(ver);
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
    api
      .consumePendingOpenPalette()
      .then((shouldOpen) => {
        if (shouldOpen) setPaletteOpen(true);
      })
      .catch(() => {});
    const unlistenOpenPalettePromise = api.onOpenPalette(() => {
      setPaletteOpen(true);
    });
    const timer = setInterval(() => {
      // Pause background IPC polling while minimized to tray or hidden
      if (document.visibilityState === "visible") {
        refreshRuntimeOnly();
      }
    }, 3500);
    const onVisibility = () => {
      if (document.visibilityState === "visible") {
        refreshRuntimeOnly();
      }
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      clearInterval(timer);
      document.removeEventListener("visibilitychange", onVisibility);
      unlistenOpenPalettePromise.then((u) => u()).catch(() => {});
    };
  }, [refreshAll, refreshRuntimeOnly]);

  // Global Keyboard Shortcuts: Ctrl+K (Palette), Ctrl+1..8 (Tabs), `/` (Instant Search), Esc (Modals)
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && undoOpen && !undoBusy) {
        e.preventDefault();
        setUndoOpen(false);
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setPaletteOpen((prev) => !prev);
        return;
      }
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey) {
        const idx = Number(e.key) - 1;
        if (idx >= 0 && idx < TAB_SHORTCUTS.length) {
          e.preventDefault();
          setPaletteOpen(false);
          setActiveTab(TAB_SHORTCUTS[idx]);
          return;
        }
      }
      const tag = (e.target as HTMLElement | null)?.tagName?.toLowerCase();
      const isEditing =
        tag === "input" || tag === "textarea" || (e.target as HTMLElement | null)?.isContentEditable;
      if (!isEditing && !e.ctrlKey && !e.metaKey && !e.altKey && e.key === "/") {
        e.preventDefault();
        setPaletteOpen(false);
        setActiveTab("search");
        window.setTimeout(() => window.dispatchEvent(new CustomEvent("foliomind:focus-search")), 40);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [setActiveTab, undoOpen, undoBusy]);

  // Global Paste-URL-Anywhere: pressing Ctrl+V with a URL outside text inputs queues an instant background clip
  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      const tag = (e.target as HTMLElement | null)?.tagName?.toLowerCase();
      const isEditing =
        tag === "input" || tag === "textarea" || (e.target as HTMLElement | null)?.isContentEditable;
      if (isEditing || paletteOpen || undoOpen) return;
      const text = e.clipboardData?.getData("text/plain")?.trim() || "";
      if (!/^https?:\/\/[^\s]+$/i.test(text)) return;
      e.preventDefault();
      api
        .queueClipWebsite(text, "")
        .then(() => notify(`⚡ 已秒存网址并加入后台 AI 提炼队列：${text.slice(0, 60)}`, "success"))
        .catch((err) => notify(`秒存网址失败：${String(err)}`, "error"));
    };
    window.addEventListener("paste", onPaste);
    return () => window.removeEventListener("paste", onPaste);
  }, [notify, paletteOpen, undoOpen]);

  // Live Rust backend events + Smart Updater events + Native OS drag-and-drop
  useEffect(() => {
    let unlistenEv: (() => void) | undefined;
    let unlistenDrop: (() => void) | undefined;
    let unlistenUpdateAvail: (() => void) | undefined;
    let unlistenUpdateProg: (() => void) | undefined;
    let unlistenNav: (() => void) | undefined;
    let unlistenWebJobs: (() => void) | undefined;
    let unlistenWebJobDone: (() => void) | undefined;

    api.getWebBackgroundJobs().then(setBgWebJobs).catch(() => {});

    api
      .onLiveEvent((ev) => {
        if (ev.kind === "stage") {
          setLiveStage(ev.message);
        } else if (ev.kind === "web_saved" || ev.kind === "index_done") {
          setLiveStage(null);
        }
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
          notify(ev.message, "success");
          refreshAll();
        }
      })
      .then((fn) => {
        unlistenEv = fn;
      });

    api
      .onUpdateAvailable((info) => {
        setUpdateInfo(info);
        if (info.has_update && !info.is_skipped) {
          notify(`发现新版本 v${info.latest_version}，可前往「引擎设置」一键更新`, "info");
        }
      })
      .then((fn) => {
        unlistenUpdateAvail = fn;
      });

    api
      .onUpdateProgress((prog) => {
        setUpdateProgress(prog);
      })
      .then((fn) => {
        unlistenUpdateProg = fn;
      });

    api
      .onNavigate((tab) => {
        if (TAB_SHORTCUTS.includes(tab as NavTab)) {
          setActiveTab(tab as NavTab);
        }
      })
      .then((fn) => {
        unlistenNav = fn;
      });

    api
      .onWebJobs((ids) => {
        setBgWebJobs(ids);
      })
      .then((fn) => {
        unlistenWebJobs = fn;
      });

    api
      .onWebJobDone((ev) => {
        setLiveStage(null);
        notify(ev.message, ev.ok ? "success" : "error");
      })
      .then((fn) => {
        unlistenWebJobDone = fn;
      });

    api
      .onFileDrop(
        () => setIsDragging(true),
        () => setIsDragging(false),
        async (paths) => {
          try {
            const [moved, copied] = await api.dispatchPathsToInbox(paths);
            notify(
              `已投递 ${moved + copied} 项（移入 ${moved} · 保护复制 ${copied}），3 秒后自动深度分类`,
              "success"
            );
            refreshAll();
          } catch (e) {
            notify(`投递失败：${String(e)}`, "error");
          }
        }
      )
      .then((fn) => {
        unlistenDrop = fn;
      });

    return () => {
      unlistenEv?.();
      unlistenDrop?.();
      unlistenUpdateAvail?.();
      unlistenUpdateProg?.();
      unlistenNav?.();
      unlistenWebJobs?.();
      unlistenWebJobDone?.();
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
    notify(nextTheme === "midnight" ? "已切换至「深夜书房」主题" : "已切换至「宣纸浅色」主题", "info");
  };

  const handleToggleRunning = async () => {
    const next = !(runtime?.running ?? true);
    await api.toggleWatcherRunning(next);
    refreshRuntimeOnly();
    notify(next ? "已恢复 5 合 1 后台自动守护" : "已暂停后台自动监听", "info");
  };

  const handleQuickOrganize = async () => {
    try {
      const recs = await api.triggerOrganizeNow();
      notify(
        recs.length ? `深度整理完成：共处理 ${recs.length} 项` : "整理箱当前为空，无需处理",
        "success"
      );
      refreshAll();
    } catch (e) {
      notify(`整理失败：${String(e)}`, "error");
    }
  };

  const handleQuickSyncAtlas = async () => {
    try {
      const res = await api.syncAtlas();
      notify(`Obsidian 全景图谱已刷新（写入 ${res.notes_written} 份笔记）`, "success");
    } catch (e) {
      notify(`刷新图谱失败：${String(e)}`, "error");
    }
  };

  const handleQuickCheckUpdate = async () => {
    setActiveTab("settings");
    try {
      const res = await api.checkUpdate();
      setUpdateInfo(res);
      notify(res.message, res.has_update ? "info" : "success");
    } catch (e) {
      notify(`检查更新失败：${String(e)}`, "error");
    }
  };

  const handleQuickIndexVault = async () => {
    setActiveTab("search");
    try {
      const res = await api.indexVaultBriefs({ maxFiles: 25, writeSidecars: true });
      notify(
        `增量建档完成：新识别 ${res.newly_analyzed} 份，写入 ${res.sidecars_written} 个目录 DNA 文件`,
        "success"
      );
    } catch (e) {
      notify(`建档失败：${String(e)}`, "error");
    }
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
        `已安全撤回 ${res.restored_count} 项至防回吸目录${res.rule_learned ? "，并永久记住了你的纠偏偏好！" : ""}`,
        "success"
      );
      refreshAll();
    } catch (e) {
      notify(`撤回失败：${String(e)}`, "error");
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
          background: "var(--paper-bg)",
          color: "var(--ink-secondary)",
        }}
      >
        <div style={{ display: "flex", flexDirection: "column", alignItems: "center", gap: 12 }}>
          <div className="wake-pulse-badge">
            <Sparkles size={20} color="var(--seal-red)" />
          </div>
          <div className="font-serif" style={{ fontSize: 16, fontWeight: 700, color: "var(--ink-primary)" }}>
            FolioMind 智匣
          </div>
          <div style={{ fontSize: 12.5, opacity: 0.78 }}>正在连接本地 Rust 核心引擎...</div>
        </div>
      </div>
    );
  }

  return (
    <div className="app-shell">
      <Sidebar
        activeTab={activeTab}
        onSelectTab={setActiveTab}
        onOpenPalette={() => setPaletteOpen(true)}
        pendingCount={stats?.inbox_pending ?? 0}
        runtime={runtime}
        onToggleRunning={handleToggleRunning}
        theme={config.theme || "archival"}
        onToggleTheme={handleToggleTheme}
        appVersion={appVersion}
        updateInfo={updateInfo}
      />

      <main className="main-viewport">
        <Suspense fallback={<div className="card empty-state">正在加载工作区...</div>}>
          {/* Lazy-mounted keep-alive tabs: 0ms tab switching with 100% preserved search/scroll state */}
          {visitedTabs.desk && (
            <div className="view-fade" style={{ display: activeTab === "desk" ? "block" : "none" }}>
              <CommandDesk
                config={config}
                stats={stats}
                runtime={runtime}
                history={history}
                isDragging={isDragging}
                onRefresh={refreshAll}
                onUpdateConfig={handleSaveConfig}
                onOpenUndoModal={openUndoModal}
                onOpenPalette={() => setPaletteOpen(true)}
                onSelectTab={setActiveTab}
                onNotify={notify}
              />
            </div>
          )}
          {visitedTabs.search && (
            <div className="view-fade" style={{ display: activeTab === "search" ? "block" : "none" }}>
              <FileSearchPanel config={config} liveStage={liveStage} onNotify={notify} />
            </div>
          )}
          {visitedTabs.web && (
            <div className="view-fade" style={{ display: activeTab === "web" ? "block" : "none" }}>
              <WebVaultPanel liveStage={liveStage} onNotify={notify} />
            </div>
          )}
          {visitedTabs.rules && (
            <div className="view-fade" style={{ display: activeTab === "rules" ? "block" : "none" }}>
              <RulesEditor onNotify={notify} />
            </div>
          )}
          {visitedTabs.ledger && (
            <div className="view-fade" style={{ display: activeTab === "ledger" ? "block" : "none" }}>
              <ActivityLedger history={history} onOpenUndoModal={openUndoModal} />
            </div>
          )}
          {visitedTabs.atlas && (
            <div className="view-fade" style={{ display: activeTab === "atlas" ? "block" : "none" }}>
              <AtlasPanel config={config} stats={stats} onNotify={notify} />
            </div>
          )}
          {visitedTabs.mcp && (
            <div className="view-fade" style={{ display: activeTab === "mcp" ? "block" : "none" }}>
              <McpPanel config={config} onNotify={notify} />
            </div>
          )}
          {visitedTabs.settings && (
            <div className="view-fade" style={{ display: activeTab === "settings" ? "block" : "none" }}>
              <SettingsPanel
                config={config}
                runtime={runtime}
                appVersion={appVersion}
                updateInfo={updateInfo}
                updateProgress={updateProgress}
                onUpdateInfoChange={setUpdateInfo}
                onSaveConfig={handleSaveConfig}
                onRefreshRuntime={refreshRuntimeOnly}
                onNotify={notify}
              />
            </div>
          )}
        </Suspense>
      </main>

      {/* Global Ctrl+K Command Palette */}
      <CommandPalette
        open={paletteOpen}
        onClose={() => setPaletteOpen(false)}
        theme={config.theme || "archival"}
        onSelectTab={setActiveTab}
        onToggleTheme={handleToggleTheme}
        onOrganizeNow={handleQuickOrganize}
        onOpenUndoModal={() => openUndoModal(undefined)}
        onSyncAtlas={handleQuickSyncAtlas}
        onCheckUpdate={handleQuickCheckUpdate}
        onQuickIndexVault={handleQuickIndexVault}
        onNotify={notify}
      />

      {/* Full-Window Tactile Drop Curtain (works on ANY tab!) */}
      {isDragging && activeTab !== "desk" && (
        <div className="drop-curtain">
          <div className="drop-curtain-card">
            <div className="drop-icon-box" style={{ margin: "0 auto 14px" }}>
              <Upload size={26} />
            </div>
            <div className="font-serif" style={{ fontSize: 22, fontWeight: 700, marginBottom: 6 }}>
              松开即可投递至 FolioMind 整理箱
            </div>
            <div style={{ fontSize: 13.5, color: "var(--ink-secondary)" }}>
              3 秒后自动触发本地 AI 深度分类、生成文档内容简述并写入目录 DNA（赋能 Win顺 检索）
            </div>
          </div>
        </div>
      )}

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
                autoFocus
                className="text-input"
                placeholder="例如：这类外部范例应该放到 写作模板与参考范例，不要放进本人正式提交目录（回车直接撤回）"
                value={undoReason}
                onChange={(e) => setUndoReason(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !undoBusy) {
                    e.preventDefault();
                    confirmUndo();
                  }
                }}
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

      {/* Cross-Tab Background Web Queue Capsule */}
      {bgWebJobs.length > 0 && activeTab !== "web" && (
        <div
          style={{
            position: "fixed",
            right: 20,
            bottom: 20,
            zIndex: 900,
            display: "flex",
            alignItems: "center",
            gap: 10,
            padding: "8px 14px",
            borderRadius: 999,
            background: "var(--paper-card, #FAF7F2)",
            border: "1px solid rgba(184, 59, 40, 0.3)",
            boxShadow: "0 6px 20px rgba(44, 42, 38, 0.12)",
            fontSize: 12,
            color: "var(--ink-primary)",
          }}
        >
          <span className="live-dot-pulse" />
          <div style={{ display: "flex", flexDirection: "column", gap: 1, maxWidth: 260 }}>
            <span style={{ fontWeight: 600 }}>
              后台深度识别中 · 剩余 {bgWebJobs.length} 项
            </span>
            {liveStage && (
              <span
                style={{
                  fontSize: 11,
                  color: "var(--ink-secondary)",
                  overflow: "hidden",
                  textOverflow: "ellipsis",
                  whiteSpace: "nowrap",
                }}
              >
                {liveStage}
              </span>
            )}
          </div>
          <button
            className="btn btn-ghost btn-sm"
            style={{ padding: "2px 8px", fontSize: 12 }}
            onClick={() => setActiveTab("web")}
          >
            查看
          </button>
          <button
            className="btn btn-ghost btn-sm"
            style={{ padding: "2px 6px", fontSize: 12, color: "var(--seal-red)" }}
            title="停止剩余后台任务"
            onClick={() => {
              api.cancelWebBackgroundJobs().catch(() => {});
              setBgWebJobs([]);
              notify("已停止剩余后台识别队列", "info");
            }}
          >
            <X size={13} />
          </button>
        </div>
      )}

      {/* Multi-Toast Notification Stack (hover-to-pause + copyable errors) */}
      {toasts.length > 0 && (
        <div className="toast-stack">
          {toasts.map((t) => (
            <div
              key={t.id}
              className={`inapp-toast tone-${t.tone}`}
              onMouseEnter={() => pauseToastTimer(t.id)}
              onMouseLeave={() => scheduleToastDismiss(t.id, t.tone === "error" ? 3500 : 2000)}
              onClick={() => dismissToast(t.id)}
              title="悬停可暂停消失 · 点击关闭"
              style={{ display: "flex", alignItems: "center", gap: 10 }}
            >
              <span style={{ flex: 1 }}>{t.msg}</span>
              {t.tone === "error" && (
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  style={{ padding: "2px 6px", fontSize: 11, flexShrink: 0 }}
                  title="复制报错内容"
                  onClick={(e) => {
                    e.stopPropagation();
                    navigator.clipboard?.writeText(t.msg).catch(() => {});
                    setCopiedToastId(t.id);
                    window.setTimeout(() => setCopiedToastId((cur) => (cur === t.id ? null : cur)), 1500);
                  }}
                >
                  {copiedToastId === t.id ? <Check size={12} /> : <Copy size={12} />}
                </button>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
