import React, { useMemo, useState } from "react";
import { FolderOpen, RotateCcw, Search } from "lucide-react";
import type { MoveRecord } from "../types";
import { api } from "../lib/api";

interface ActivityLedgerProps {
  history: MoveRecord[];
  onOpenUndoModal: (batchId: string) => void;
}

export const ActivityLedger: React.FC<ActivityLedgerProps> = ({
  history,
  onOpenUndoModal,
}) => {
  const [query, setQuery] = useState("");
  const [filterRoot, setFilterRoot] = useState<"ALL" | "SYNC" | "PROJECTS" | "DUP">("ALL");

  const batches = useMemo(() => {
    const q = query.trim().toLowerCase();
    const filtered = history.filter((r) => {
      if (filterRoot === "DUP" && r.action !== "duplicate_skipped") return false;
      if (filterRoot === "SYNC" && (r.action === "duplicate_skipped" || r.target_root !== "SYNC")) return false;
      if (filterRoot === "PROJECTS" && (r.action === "duplicate_skipped" || r.target_root !== "PROJECTS")) return false;
      if (!q) return true;
      return (
        r.src_name.toLowerCase().includes(q) ||
        r.dst.toLowerCase().includes(q) ||
        r.summary.toLowerCase().includes(q) ||
        r.tags.some((t) => t.toLowerCase().includes(q))
      );
    });

    const grouped = new Map<string, MoveRecord[]>();
    for (const item of filtered) {
      const list = grouped.get(item.batch_id) || [];
      list.push(item);
      grouped.set(item.batch_id, list);
    }
    return Array.from(grouped.entries());
  }, [history, query, filterRoot]);

  return (
    <div>
      <header className="page-header">
        <div>
          <div className="page-kicker">Auditable Ledger & Self-Learning Undo</div>
          <h1 className="page-title">归档账本与安全撤回</h1>
        </div>
        <div className="page-actions">
          <div style={{ position: "relative", display: "flex", alignItems: "center" }}>
            <Search
              size={14}
              style={{ position: "absolute", left: 10, color: "var(--ink-muted)" }}
            />
            <input
              className="text-input"
              style={{ paddingLeft: 32, width: 240 }}
              placeholder="搜索文件名、路径、摘要或标签..."
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
          </div>
          {(["ALL", "SYNC", "PROJECTS", "DUP"] as const).map((k) => (
            <button
              key={k}
              className={`btn btn-sm ${filterRoot === k ? "btn-primary" : ""}`}
              onClick={() => setFilterRoot(k)}
            >
              {k === "ALL" ? "全部" : k === "SYNC" ? "☁️ 云盘" : k === "PROJECTS" ? "💻 项目" : "♻️ 查重"}
            </button>
          ))}
        </div>
      </header>

      {batches.length === 0 ? (
        <div className="card empty-state">没有匹配的归档记录。</div>
      ) : (
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          {batches.map(([batchId, items]) => {
            const strategy = items.find((i) => i.batch_strategy)?.batch_strategy;
            return (
              <section key={batchId} className="card">
                <div
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    paddingBottom: 12,
                    marginBottom: 12,
                    borderBottom: "1px solid var(--border-hairline)",
                  }}
                >
                  <div>
                    <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                      <span className="font-mono" style={{ fontWeight: 700, fontSize: 13 }}>
                        批次 {batchId}
                      </span>
                      <span className="pill pill-tag">{items.length} 项</span>
                      {items[0]?.brain_model && (
                        <span className="pill pill-seal font-mono">{items[0].brain_model}</span>
                      )}
                    </div>
                    {strategy && (
                      <div style={{ fontSize: 12.5, color: "var(--ink-secondary)", marginTop: 4 }}>
                        🧠 {strategy}
                      </div>
                    )}
                  </div>
                  <button
                    className="btn btn-sm"
                    onClick={() => onOpenUndoModal(batchId)}
                  >
                    <RotateCcw size={13} />
                    <span>撤回此批并纠偏</span>
                  </button>
                </div>

                <div className="dossier-list">
                  {items.map((rec, idx) => (
                    <div
                      key={`${batchId}-${idx}`}
                      style={{
                        padding: "10px 12px",
                        borderRadius: 9,
                        background: "var(--bg-inset)",
                        display: "flex",
                        flexDirection: "column",
                        gap: 5,
                      }}
                    >
                      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 10 }}>
                        <div style={{ fontWeight: 600, fontSize: 13.5, display: "flex", alignItems: "center", gap: 7, flexWrap: "wrap" }}>
                          <span>{rec.src_name}</span>
                          <span className={`pill font-mono ${rec.action === "duplicate_skipped" ? "pill-warn" : rec.target_root === "PROJECTS" ? "pill-proj" : "pill-sync"}`}>
                            {rec.action === "duplicate_skipped"
                              ? "查重跳过"
                              : `${Math.round(rec.confidence * 100)}%`}
                          </span>
                        </div>
                        <button
                          className="btn btn-ghost btn-sm"
                          onClick={() => api.revealPath(rec.dst)}
                        >
                          <FolderOpen size={13} />
                          <span>定位</span>
                        </button>
                      </div>
                      <div className="font-mono" style={{ fontSize: 11.5, color: "var(--ink-secondary)", wordBreak: "break-all" }}>
                        → {rec.dst}
                      </div>
                      {rec.summary && (
                        <div style={{ fontSize: 12.5, color: "var(--ink-secondary)" }}>
                          {rec.summary}
                        </div>
                      )}
                    </div>
                  ))}
                </div>
              </section>
            );
          })}
        </div>
      )}
    </div>
  );
};
