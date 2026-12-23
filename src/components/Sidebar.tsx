import React from "react";
import {
  BookOpenText,
  Compass,
  FolderKanban,
  Moon,
  Pause,
  Play,
  ScrollText,
  SlidersHorizontal,
  Sun,
} from "lucide-react";
import type { NavTab, WatcherRuntimeStatus } from "../types";

interface SidebarProps {
  activeTab: NavTab;
  onSelectTab: (tab: NavTab) => void;
  pendingCount: number;
  runtime: WatcherRuntimeStatus | null;
  onToggleRunning: () => void;
  theme: string;
  onToggleTheme: () => void;
}

const NAV_ITEMS: { id: NavTab; label: string; icon: React.ReactNode }[] = [
  { id: "desk", label: "总览与投递", icon: <FolderKanban size={16} /> },
  { id: "rules", label: "身份与规则", icon: <BookOpenText size={16} /> },
  { id: "ledger", label: "归档账本", icon: <ScrollText size={16} /> },
  { id: "atlas", label: "知识图谱", icon: <Compass size={16} /> },
  { id: "settings", label: "引擎设置", icon: <SlidersHorizontal size={16} /> },
];

export const Sidebar: React.FC<SidebarProps> = ({
  activeTab,
  onSelectTab,
  pendingCount,
  runtime,
  onToggleRunning,
  theme,
  onToggleTheme,
}) => {
  const isBusy = runtime?.busy ?? false;
  const isRunning = runtime?.running ?? true;

  return (
    <aside className="sidebar">
      <div className="brand-lockup">
        <div className="brand-seal" aria-hidden="true">
          <svg width="22" height="22" viewBox="0 0 24 24" fill="none">
            <rect x="6" y="3" width="13" height="15" rx="2" fill="#D5CCB8" />
            <rect x="4" y="6" width="13" height="15" rx="2" fill="#F7F4EE" />
            <rect x="6.5" y="9.5" width="7" height="1.5" rx="0.75" fill="#1A1815" />
            <rect x="6.5" y="12.5" width="8.5" height="1.4" rx="0.7" fill="#9A9388" />
            <circle cx="17.5" cy="17.5" r="4.2" fill="#C84B31" />
            <path d="M17.5 15.2L19.8 17.5L17.5 19.8L15.2 17.5Z" fill="#F7F4EE" />
          </svg>
        </div>
        <div>
          <div className="brand-title">FolioMind</div>
          <div className="brand-sub">智匣 · Rust Core</div>
        </div>
      </div>

      <nav className="nav-list">
        {NAV_ITEMS.map((item) => (
          <button
            key={item.id}
            className={`nav-item ${activeTab === item.id ? "active" : ""}`}
            onClick={() => onSelectTab(item.id)}
          >
            {item.icon}
            <span>{item.label}</span>
            {item.id === "desk" && pendingCount > 0 && (
              <span className="nav-badge font-mono">{pendingCount}</span>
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
        </div>
      </div>
    </aside>
  );
};
