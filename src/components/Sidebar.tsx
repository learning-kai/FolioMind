import React from "react";
import {
  ArrowUpCircle,
  BookOpenText,
  Compass,
  FolderKanban,
  Globe,
  Moon,
  Pause,
  Play,
  Plug,
  ScrollText,
  Search,
  SlidersHorizontal,
  Sun,
} from "lucide-react";
import type { NavTab, UpdateCheckResult, WatcherRuntimeStatus } from "../types";

interface SidebarProps {
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
  onOpenPalette: () => void;
  pendingCount: number;
  runtime: WatcherRuntimeStatus | null;
  onToggleRunning: () => void;
  theme: string;
  onToggleTheme: () => void;
  appVersion: string;
  updateInfo: UpdateCheckResult | null;
}

const NAV_ITEMS: { id: NavTab; label: string; shortcut: string; icon: React.ReactNode }[] = [
  { id: "desk", label: "总览与投递", shortcut: "1", icon: <FolderKanban size={16} /> },
  { id: "search", label: "智能找文件", shortcut: "2", icon: <Search size={16} /> },
  { id: "web", label: "网页智库", shortcut: "3", icon: <Globe size={16} /> },
  { id: "rules", label: "身份与规则", shortcut: "4", icon: <BookOpenText size={16} /> },
  { id: "ledger", label: "归档账本", shortcut: "5", icon: <ScrollText size={16} /> },
  { id: "atlas", label: "知识图谱", shortcut: "6", icon: <Compass size={16} /> },
  { id: "mcp", label: "MCP 扩展", shortcut: "7", icon: <Plug size={16} /> },
  { id: "settings", label: "引擎设置", shortcut: "8", icon: <SlidersHorizontal size={16} /> },
];

export const Sidebar: React.FC<SidebarProps> = ({
  activeTab,
  onSelectTab,
  onOpenPalette,
  pendingCount,
  runtime,
  onToggleRunning,
  theme,
  onToggleTheme,
  appVersion,
  updateInfo,
}) => {
  const isBusy = runtime?.busy ?? false;
  const isRunning = runtime?.running ?? true;

  return (
    <aside className="sidebar">
      <div className="brand-lockup">
        <div className="brand-seal" aria-hidden="true">
          <svg width="24" height="24" viewBox="0 0 24 24" fill="none">
            <path
              d="M4.5 5.2C4.5 4.4 5.1 3.8 5.9 3.8H10.2C10.9 3.8 11.4 4.3 11.6 4.9L11.8 5.4H18.1C18.9 5.4 19.5 6 19.5 6.8V17.5C19.5 18.3 18.9 18.9 18.1 18.9H5.9C5.1 18.9 4.5 18.3 4.5 17.5V5.2Z"
              fill="#D6C7B0"
            />
            <rect x="4.5" y="7" width="15" height="12.5" rx="2.2" fill="#FAF7F1" />
            <rect x="6.8" y="9.6" width="7.2" height="1.5" rx="0.75" fill="#201D19" />
            <rect x="6.8" y="12.2" width="9.8" height="1.3" rx="0.65" fill="#8A8276" />
            <circle cx="17.2" cy="17.2" r="4.8" fill="#181613" />
            <circle cx="17.2" cy="17.2" r="4.0" fill="#D44A2E" />
            <path
              d="M17.2 14.6L18.0 16.4L19.8 17.2L18.0 18.0L17.2 19.8L16.4 18.0L14.6 17.2L16.4 16.4Z"
              fill="#FCF9F3"
            />
          </svg>
        </div>
        <div>
          <div className="brand-title">FolioMind</div>
          <div className="brand-sub">智匣 · Rust Core</div>
        </div>
      </div>

      {/* Global Ctrl+K Trigger */}
      <button
        className="sidebar-quick-btn"
        onClick={onOpenPalette}
        title="唤起全局极速搜索与命令面板 (Ctrl+K)"
      >
        <Search size={13} color="var(--ink-muted)" />
        <span>速搜 / 命令...</span>
        <kbd className="kbd-chip" style={{ marginLeft: "auto" }}>
          Ctrl+K
        </kbd>
      </button>

      <nav className="nav-list">
        {NAV_ITEMS.map((item) => (
          <button
            key={item.id}
            className={`nav-item ${activeTab === item.id ? "active" : ""}`}
            onClick={() => onSelectTab(item.id)}
            title={`${item.label} (Ctrl+${item.shortcut})`}
          >
            {item.icon}
            <span>{item.label}</span>
            {item.id === "desk" && pendingCount > 0 ? (
              <span className="nav-badge font-mono">{pendingCount}</span>
            ) : item.id === "settings" && updateInfo?.has_update && !updateInfo.is_skipped ? (
              <span className="nav-badge font-mono">新</span>
            ) : (
              <span className="nav-shortcut font-mono">^{item.shortcut}</span>
            )}
          </button>
        ))}
      </nav>

      <div className="sidebar-footer">
        <div className="daemon-card">
          <div className="daemon-row">
            <span style={{ display: "flex", alignItems: "center", gap: 7, fontSize: 12, fontWeight: 600 }}>
              <span className={`pulse-dot ${isBusy ? "busy" : !isRunning ? "paused" : ""}`} />
              {isBusy ? "深度推理中" : isRunning ? "5合1 守护在线" : "守护已暂停"}
            </span>
            <button
              className="btn btn-ghost btn-sm"
              style={{ padding: "3px 6px" }}
              onClick={onToggleRunning}
              title={isRunning ? "暂停后台监听" : "恢复后台监听"}
            >
              {isRunning ? <Pause size={13} /> : <Play size={13} />}
            </button>
          </div>
          <div className="daemon-stage">
            {runtime?.current_stage || "待命中 · 零依赖纯 Rust 守护"}
          </div>
        </div>

        {updateInfo?.has_update && !updateInfo.is_skipped && (
          <button
            className="update-pill-btn"
            onClick={() => onSelectTab("settings")}
            title={updateInfo.message}
          >
            <ArrowUpCircle size={14} />
            <span>发现新版本 v{updateInfo.latest_version}</span>
          </button>
        )}

        <div className="sidebar-tools">
          <button
            className="btn btn-sm"
            style={{ flex: 1 }}
            onClick={onToggleTheme}
            title="切换浅色宣纸 / 深夜书房主题"
          >
            {theme === "midnight" ? <Sun size={13} /> : <Moon size={13} />}
            <span>{theme === "midnight" ? "宣纸浅色" : "深夜书房"}</span>
          </button>
          <button
            className="btn btn-ghost btn-sm font-mono"
            style={{ padding: "4px 7px", fontSize: 11 }}
            onClick={() => onSelectTab("settings")}
            title="查看版本与智能更新"
          >
            v{appVersion}
          </button>
        </div>
      </div>
    </aside>
  );
};
