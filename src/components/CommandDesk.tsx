import React, { useState } from "react";
import {
  Brain,
  Cloud,
  Code2,
  Compass,
  Database,
  FolderOpen,
  Globe,
  Inbox,
  RefreshCw,
  RotateCcw,
  Search,
  Sparkles,
  Upload,
} from "lucide-react";
import type {
  AppConfig,
  MoveRecord,
  NavTab,
  PillarStats,
  WatcherRuntimeStatus,
} from "../types";
import { api } from "../lib/api";

interface CommandDeskProps {
  config: AppConfig;
  stats: PillarStats | null;
  runtime: WatcherRuntimeStatus | null;
  history: MoveRecord[];
  isDragging: boolean;
  onRefresh: () => void;
  onUpdateConfig: (cfg: AppConfig) => Promise<void>;
  onOpenUndoModal: (batchId?: string) => void;
  onOpenPalette: () => void;
  onSelectTab: (tab: NavTab) => void;
  onNotify: (msg: string, tone?: "info" | "success" | "warn" | "error") => void;
}

export const CommandDesk: React.FC<CommandDeskProps> = ({
  config,
  stats,
  runtime,
  history,
  isDragging,
  onRefresh,
  onUpdateConfig,
  onOpenUndoModal,
  onOpenPalette,
  onSelectTab,
  onNotify,
}) => {
  const [scanning, setScanning] = useState(false);

  const handlePickFiles = async () => {
    try {
      const files = await api.pickFiles();
      if (files.length === 0) return;
      const [moved, copied] = await api.dispatchPathsToInbox(files);
      onNotify(`已投递 ${moved + copied} 项进入整理箱（移入 ${moved} · 复制 ${copied}）`);
      onRefresh();
    } catch (e) {
      onNotify(`投递失败：${String(e)}`);
    }
  };

  const handleOrganizeNow = async () => {
    setScanning(true);
    try {
      const recs = await api.triggerOrganizeNow();
      if (recs.length === 0) {
        onNotify("整理箱当前为空，无需处理");
      } else {
        onNotify(`深度整理完成：共处理 ${recs.length} 项`);
      }
      onRefresh();
    } catch (e) {
      onNotify(`执行失败：${String(e)}`);
    } finally {
      setScanning(false);
    }
  };

  const toggleFlag = async (
    key:
      | "enable_inbox_watcher"
      | "enable_wechat_copy"
      | "enable_screenshots_watcher"
      | "enable_auto_ocr"
      | "enable_bookmarks_sync"
  ) => {
    const next = { ...config, [key]: !config[key] };
    await onUpdateConfig(next);
  };

  const recent = history.slice(0, 6);

  return (
    <div>
      <header className="page-header">
        <div>
          <div className="page-kicker">Chief-of-Staff Local Archivist</div>
          <h1 className="page-title">总览与智能投递台</h1>
        </div>
        <div className="page-actions">
          <button
            className="btn"
            onClick={() => api.revealPath(config.inbox_dir)}
          >
            <FolderOpen size={15} />
            <span>打开整理箱</span>
          </button>
          <button
            className="btn"
            onClick={() => onOpenUndoModal(undefined)}
            disabled={history.length === 0}
          >
            <RotateCcw size={15} />
            <span>撤回最近一批</span>
          </button>
          <button
            className="btn btn-primary"
            onClick={handleOrganizeNow}
            disabled={scanning || runtime?.busy}
          >
            <RefreshCw size={15} className={scanning || runtime?.busy ? "spin" : ""} />
            <span>{scanning || runtime?.busy ? "27B 思考中..." : "立即扫描整理"}</span>
          </button>
        </div>
      </header>

      {/* Live Busy Stage Banner */}
      {runtime?.busy && (
        <div className="live-thinking-bar">
          <span className="pulse-dot busy" />
          <span style={{ fontWeight: 600 }}>本地 AI 正在运行</span>
          <span style={{ color: "var(--ink-secondary)" }}>{runtime.current_stage}</span>
        </div>
      )}

      {/* Tactile Archival Drop Zone */}
      <div
        className={`drop-zone ${isDragging ? "drag-active" : ""}`}
        onClick={handlePickFiles}
        role="button"
        tabIndex={0}
      >
        <div className="drop-zone-left">
          <div className="drop-icon-box">
            <Upload size={22} />
          </div>
          <div>
            <div className="drop-title">
              {isDragging
                ? "松开鼠标，立即交给 27B 首席总管归档"
                : "拖拽任意文件 / 文件夹到这里，或点击选择投递"}
            </div>
            <div className="drop-desc">
              微信 / QQ / Obsidian 原件自动保护性复制 · 自动全局 SHA-256 查重 ·{" "}
              <span className="font-mono">{config.brain_model}</span> 归属辨析 + 目录 DNA 匹配 + 反思自审
            </div>
          </div>
        </div>
        <span className="pill pill-seal font-mono">
          <Sparkles size={12} /> v3.0 CoT
        </span>
      </div>

      {/* Quick Omni-Action Strip */}
      <div className="omni-strip">
        <button className="omni-btn" onClick={onOpenPalette}>
          <Search size={14} color="var(--seal-red)" />
          <span>极速命令面板：搜文件 / 贴网址 / 切动作</span>
          <kbd className="kbd-chip" style={{ marginLeft: "auto" }}>Ctrl+K</kbd>
        </button>
        <button className="omni-btn" onClick={() => onSelectTab("search")}>
          <Database size={14} color="var(--cobalt)" />
          <span>智能找文件 & 目录 DNA</span>
          <kbd className="kbd-chip" style={{ marginLeft: "auto" }}>Ctrl+2</kbd>
        </button>
        <button className="omni-btn" onClick={() => onSelectTab("web")}>
          <Globe size={14} color="var(--sage)" />
          <span>网页智库 AI 识别</span>
          <kbd className="kbd-chip" style={{ marginLeft: "auto" }}>Ctrl+3</kbd>
        </button>
        <button className="omni-btn" onClick={() => onSelectTab("atlas")}>
          <Compass size={14} color="var(--brass)" />
          <span>Obsidian 全景图谱</span>
          <kbd className="kbd-chip" style={{ marginLeft: "auto" }}>Ctrl+6</kbd>
        </button>
      </div>

      {/* Two-Pillar Live Telemetry (Clickable) */}
      <section className="grid-4">
        <button
          className="stat-card stat-card-btn"
          onClick={() => api.revealPath(config.sync_root)}
          title="点击在资源管理器中打开云同步文档库"
        >
          <div className="stat-label">
            <span>☁️ 云同步文档库</span>
            <Cloud size={15} color="var(--sage)" />
          </div>
          <div className="stat-value font-mono">
            {(stats?.sync_files ?? 0).toLocaleString()}
          </div>
          <div className="stat-sub">
            {config.university_subdir} {stats?.university_files ?? 0} · {config.daily_subdir}{" "}
            {stats?.daily_files ?? 0}
          </div>
        </button>

        <button
          className="stat-card stat-card-btn"
          onClick={() => api.revealPath(config.projects_root)}
          title="点击在资源管理器中打开本地代码项目库"
        >
          <div className="stat-label">
            <span>💻 本地代码项目库</span>
            <Code2 size={15} color="var(--cobalt)" />
          </div>
          <div className="stat-value font-mono">{stats?.project_repos ?? 0}</div>
          <div className="stat-sub">独立工程 · 严格隔离不上云</div>
        </button>

        <button
          className="stat-card stat-card-btn"
          onClick={() => api.revealPath(config.inbox_dir)}
          title="点击打开智能整理收件箱"
        >
          <div className="stat-label">
            <span>📥 整理箱待处理</span>
            <Inbox size={15} color="var(--seal-red)" />
          </div>
          <div className="stat-value font-mono">{stats?.inbox_pending ?? 0}</div>
          <div className="stat-sub">拖入 3 秒后自动触发深度分类</div>
        </button>

        <button
          className="stat-card stat-card-btn"
          onClick={() => onSelectTab("search")}
          title="点击前往智能找文件查看全部已建档简述"
        >
          <div className="stat-label">
            <span>🧠 AI 知识索引条目</span>
            <Brain size={15} color="var(--brass)" />
          </div>
          <div className="stat-value font-mono">{stats?.ai_indexed_items ?? 0}</div>
          <div className="stat-sub">共完成 {stats?.total_batches ?? 0} 批次智能归档</div>
        </button>
      </section>

      {/* 5-in-1 Lightweight Pipeline Switches */}
      <section className="pipeline-strip">
        <button
          className={`pipe-chip ${config.enable_inbox_watcher ? "on" : ""}`}
          onClick={() => toggleFlag("enable_inbox_watcher")}
        >
          <div className="pipe-head">
            <span>整理箱监听</span>
            <span className="font-mono" style={{ fontSize: 11 }}>
              {config.enable_inbox_watcher ? "ON" : "OFF"}
            </span>
          </div>
          <div className="pipe-sub">文件 & 同盘文件夹 2s 感知</div>
        </button>

        <button
          className={`pipe-chip ${config.enable_wechat_copy ? "on" : ""}`}
          onClick={() => toggleFlag("enable_wechat_copy")}
        >
          <div className="pipe-head">
            <span>微信文档复制</span>
            <span className="font-mono" style={{ fontSize: 11 }}>
              {config.enable_wechat_copy ? "ON" : "OFF"}
            </span>
          </div>
          <div className="pipe-sub">
            基线 {runtime?.wechat_baseline_count ?? 0} 份 · 只复制不删原件
          </div>
        </button>

        <button
          className={`pipe-chip ${config.enable_screenshots_watcher ? "on" : ""}`}
          onClick={() => toggleFlag("enable_screenshots_watcher")}
        >
          <div className="pipe-head">
            <span>截图识图归档</span>
            <span className="font-mono" style={{ fontSize: 11 }}>
              {config.enable_screenshots_watcher ? "ON" : "OFF"}
            </span>
          </div>
          <div className="pipe-sub">{config.vision_model} 自动命名</div>
        </button>

        <button
          className={`pipe-chip ${config.enable_auto_ocr ? "on" : ""}`}
          onClick={() => toggleFlag("enable_auto_ocr")}
        >
          <div className="pipe-head">
            <span>扫描 PDF OCR</span>
            <span className="font-mono" style={{ fontSize: 11 }}>
              {config.enable_auto_ocr ? "ON" : "OFF"}
            </span>
          </div>
          <div className="pipe-sub">Windows 原生 WinRT 中文识别</div>
        </button>

        <button
          className={`pipe-chip ${config.enable_bookmarks_sync ? "on" : ""}`}
          onClick={() => toggleFlag("enable_bookmarks_sync")}
        >
          <div className="pipe-head">
            <span>书签自动同步</span>
            <span className="font-mono" style={{ fontSize: 11 }}>
              {config.enable_bookmarks_sync ? "ON" : "OFF"}
            </span>
          </div>
          <div className="pipe-sub">Edge / Chrome 增量导出 MD</div>
        </button>
      </section>

      {/* Live 27B Chief-of-Staff Reasoning Feed */}
      <section>
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            marginBottom: 12,
          }}
        >
          <h2 className="font-serif" style={{ fontSize: 18 }}>
            最近 27B 深度推理归档档案
          </h2>
          <span style={{ fontSize: 12, color: "var(--ink-muted)" }}>
            展示最新 6 条 · 完整记录见左侧「归档账本」
          </span>
        </div>

        {recent.length === 0 ? (
          <div className="card empty-state">
            <p style={{ fontSize: 14, color: "var(--ink-secondary)", marginBottom: 6 }}>
              暂无归档记录
            </p>
            <p style={{ fontSize: 12.5 }}>
              直接往上方投递区拖入文件或文件夹，即可看到 27B 模型的归属辨析、目录 DNA 对比与自动命名过程。
            </p>
          </div>
        ) : (
          <div className="dossier-list">
            {recent.map((rec, idx) => {
              const confPct = Math.round((rec.confidence || 0) * 100);
              const isDup = rec.action === "duplicate_skipped";
              const isLow = !isDup && rec.confidence < config.confidence_threshold;
              return (
                <article key={`${rec.batch_id}-${idx}`} className="dossier-card">
                  <div className="dossier-top">
                    <div className="dossier-title">
                      <span>{rec.src_name}</span>
                      {isDup ? (
                        <span className="pill pill-warn">♻️ 全局查重跳过</span>
                      ) : rec.target_root === "PROJECTS" ? (
                        <span className="pill pill-proj">💻 本地项目库</span>
                      ) : (
                        <span className="pill pill-sync">☁️ 云同步文档</span>
                      )}
                      {!isDup && (
                        <span
                          className={`pill font-mono ${isLow ? "pill-warn" : "pill-seal"}`}
                        >
                          {confPct}% {isLow ? "待人工确认" : "把握"}
                        </span>
                      )}
                      {rec.created_dirs?.length > 0 && (
                        <span className="pill pill-tag">🆕 自主新建目录</span>
                      )}
                    </div>
                    <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                      <span className="font-mono" style={{ fontSize: 11.5, color: "var(--ink-muted)" }}>
                        {rec.timestamp.replace("T", " ")}
                      </span>
                      <button
                        className="btn btn-ghost btn-sm"
                        onClick={() => api.revealPath(rec.dst)}
                        title="在资源管理器中定位"
                      >
                        <FolderOpen size={13} />
                      </button>
                    </div>
                  </div>

                  <div className="dossier-path font-mono">→ {rec.dst}</div>

                  {(rec.summary || rec.ownership_analysis || rec.reason) && (
                    <div className="dossier-reasoning">
                      {rec.summary && (
                        <div>
                          <span className="reasoning-label">摘要</span>
                          {rec.summary}
                        </div>
                      )}
                      {rec.ownership_analysis && (
                        <div>
                          <span className="reasoning-label">归属辨析</span>
                          {rec.ownership_analysis}
                        </div>
                      )}
                      {rec.folder_dna_comparison && (
                        <div>
                          <span className="reasoning-label">目录 DNA</span>
                          {rec.folder_dna_comparison}
                        </div>
                      )}
                      {!rec.ownership_analysis && rec.reason && (
                        <div>
                          <span className="reasoning-label">分类理由</span>
                          {rec.reason}
                        </div>
                      )}
                    </div>
                  )}

                  {rec.tags?.length > 0 && (
                    <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginTop: 9 }}>
                      {rec.tags.map((t) => (
                        <span key={t} className="pill pill-tag font-mono">
                          #{t}
                        </span>
                      ))}
                    </div>
                  )}
                </article>
              );
            })}
          </div>
        )}
      </section>
    </div>
  );
};
