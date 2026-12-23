import React, { useState } from "react";
import { Bookmark, Compass, ExternalLink, FolderOpen, RefreshCw } from "lucide-react";
import type { AppConfig, AtlasSyncResult, PillarStats } from "../types";
import { api } from "../lib/api";

interface AtlasPanelProps {
  config: AppConfig;
  stats: PillarStats | null;
  onNotify: (msg: string) => void;
}

export const AtlasPanel: React.FC<AtlasPanelProps> = ({
  config,
  stats,
  onNotify,
}) => {
  const [syncing, setSyncing] = useState(false);
  const [lastResult, setLastResult] = useState<AtlasSyncResult | null>(null);

  const atlasBase = `${config.obsidian_vault}\\00_个人文件全景知识图谱`;

  const handleSyncAtlas = async () => {
    setSyncing(true);
    try {
      const res = await api.syncAtlas();
      setLastResult(res);
      onNotify(
        `Obsidian 全景图谱与白板已刷新（${res.notes_written} 份图谱 · 书签 ${res.bookmarks_count} 条 · ${res.elapsed_ms}ms）`
      );
    } catch (e) {
      onNotify(`图谱同步失败：${String(e)}`);
    } finally {
      setSyncing(false);
    }
  };

  const handleSyncBookmarks = async () => {
    try {
      const count = await api.syncBookmarks();
      onNotify(`Edge / Chrome 浏览器书签同步完成：共 ${count} 条去重收藏`);
    } catch (e) {
      onNotify(`书签同步失败：${String(e)}`);
    }
  };

  return (
    <div>
      <header className="page-header">
        <div>
          <div className="page-kicker">Living Obsidian Knowledge Atlas</div>
          <h1 className="page-title">Obsidian 全景知识图谱</h1>
        </div>
        <div className="page-actions">
          <button className="btn" onClick={handleSyncBookmarks}>
            <Bookmark size={15} />
            <span>同步浏览器书签</span>
          </button>
          <button
            className="btn btn-primary"
            onClick={handleSyncAtlas}
            disabled={syncing}
          >
            <RefreshCw size={15} />
            <span>{syncing ? "生成中..." : "立即重建图谱与白板"}</span>
          </button>
        </div>
      </header>

      <div className="grid-2" style={{ marginBottom: 18 }}>
        <div className="card">
          <div style={{ display: "flex", alignItems: "center", gap: 9, marginBottom: 10 }}>
            <Compass size={18} color="var(--seal-red)" />
            <h2 className="font-serif" style={{ fontSize: 18 }}>
              全景导航与白板直达
            </h2>
          </div>
          <p style={{ fontSize: 13, color: "var(--ink-secondary)", marginBottom: 14 }}>
            每次 FolioMind 整理完新文件，都会自动把归档路径、AI 摘要、标签与置信度同步写入你的 Obsidian 知识库，找文件直接搜图谱即可一键直达原件。
          </p>
          <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
            <button
              className="btn"
              style={{ justifyContent: "space-between" }}
              onClick={() => api.openPath(`${atlasBase}\\00_个人资产全景总图.md`)}
            >
              <span>🗺️ 打开 00_个人资产全景总图.md</span>
              <ExternalLink size={14} />
            </button>
            <button
              className="btn"
              style={{ justifyContent: "space-between" }}
              onClick={() => api.openPath(`${atlasBase}\\00_个人资产全景白板.canvas`)}
            >
              <span>🎨 打开 00_个人资产全景白板.canvas</span>
              <ExternalLink size={14} />
            </button>
            <button
              className="btn"
              style={{ justifyContent: "space-between" }}
              onClick={() => api.openPath(`${atlasBase}\\00_最近自动整理动态.md`)}
            >
              <span>📥 打开 00_最近自动整理动态.md</span>
              <ExternalLink size={14} />
            </button>
            <button
              className="btn"
              style={{ justifyContent: "space-between" }}
              onClick={() => api.revealPath(atlasBase)}
            >
              <span>📁 在资源管理器中打开图谱目录</span>
              <FolderOpen size={14} />
            </button>
          </div>
        </div>

        <div className="card">
          <h2 className="font-serif" style={{ fontSize: 18, marginBottom: 10 }}>
            当前双总库资产规模
          </h2>
          <div className="switch-row">
            <span>☁️ 云同步文档总库</span>
            <span className="font-mono" style={{ fontWeight: 700 }}>
              {(stats?.sync_files ?? 0).toLocaleString()} 份
            </span>
          </div>
          <div className="switch-row">
            <span>💻 本地代码项目库</span>
            <span className="font-mono" style={{ fontWeight: 700 }}>
              {stats?.project_repos ?? 0} 个项目
            </span>
          </div>
          <div className="switch-row">
            <span>🧠 AI 摘要与标签条目</span>
            <span className="font-mono" style={{ fontWeight: 700 }}>
              {stats?.ai_indexed_items ?? 0} 条
            </span>
          </div>
          <div className="switch-row">
            <span>🔖 书签导出路径</span>
            <span className="font-mono" style={{ fontSize: 11.5, color: "var(--ink-secondary)" }}>
              {config.bookmarks_md_path}
            </span>
          </div>
          {lastResult && (
            <div
              style={{
                marginTop: 12,
                padding: "9px 12px",
                borderRadius: 8,
                background: "var(--sage-soft)",
                color: "var(--sage)",
                fontSize: 12.5,
              }}
            >
              最近一次全量重建耗时 <b>{lastResult.elapsed_ms} ms</b> · 生成 {lastResult.notes_written} 份图谱与白板
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
