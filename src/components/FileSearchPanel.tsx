import React, { useEffect, useRef, useState } from "react";
import {
  Copy,
  Cpu,
  Database,
  ExternalLink,
  FileText,
  FolderOpen,
  FolderTree,
  Globe,
  Loader2,
  Search,
  Sparkles,
  Tag,
  X,
} from "lucide-react";
import type {
  AppConfig,
  FileSearchHit,
  FileSearchResponse,
  FolderDnaReport,
  VaultIndexResult,
} from "../types";
import { api } from "../lib/api";
import { HighlightText } from "./HighlightText";

interface FileSearchPanelProps {
  config: AppConfig;
  liveStage: string | null;
  onNotify: (msg: string, tone?: "info" | "success" | "warn" | "error") => void;
}

type SearchScope = "all" | "sync" | "projects";

function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

function parentDirOf(filePath: string): string {
  const idx = Math.max(filePath.lastIndexOf("\\"), filePath.lastIndexOf("/"));
  return idx > 0 ? filePath.slice(0, idx) : filePath;
}

const QUICK_FILTERS = ["PDF", "Word", "笔记", "报告", "代码", "模板"];

export const FileSearchPanel: React.FC<FileSearchPanelProps> = ({
  config,
  liveStage,
  onNotify,
}) => {
  const [query, setQuery] = useState("");
  const [scope, setScope] = useState<SearchScope>("all");
  const [deepScan, setDeepScan] = useState(true);
  const [includeWebsites, setIncludeWebsites] = useState(true);
  const [onlyUnindexed, setOnlyUnindexed] = useState(false);
  const [searching, setSearching] = useState(false);
  const [aiSearching, setAiSearching] = useState(false);
  const [result, setResult] = useState<FileSearchResponse | null>(null);
  const [inspectingPath, setInspectingPath] = useState<string | null>(null);
  const [indexing, setIndexing] = useState(false);
  const [lastIndexRes, setLastIndexRes] = useState<VaultIndexResult | null>(null);

  // Recent Search History (persisted locally for 1-click repeat queries)
  const [recentSearches, setRecentSearches] = useState<string[]>(() => {
    try {
      const raw = localStorage.getItem("foliomind_recent_searches");
      const parsed = raw ? JSON.parse(raw) : [];
      return Array.isArray(parsed) ? parsed.filter((s) => typeof s === "string").slice(0, 6) : [];
    } catch {
      return [];
    }
  });
  const rememberSearch = (term: string) => {
    const clean = term.trim();
    if (clean.length < 2 || QUICK_FILTERS.includes(clean)) return;
    setRecentSearches((prev) => {
      const next = [clean, ...prev.filter((x) => x !== clean)].slice(0, 6);
      try {
        localStorage.setItem("foliomind_recent_searches", JSON.stringify(next));
      } catch {}
      return next;
    });
  };

  // Folder DNA Drawer state
  const [dnaDrawer, setDnaDrawer] = useState<FolderDnaReport | null>(null);
  const [dnaLoading, setDnaLoading] = useState(false);

  const searchInputRef = useRef<HTMLInputElement>(null);
  const reqSeqRef = useRef(0);

  const resolveRootDir = (): string | null => {
    if (scope === "sync") return config.sync_root;
    if (scope === "projects") return config.projects_root;
    return null;
  };

  const runSearch = async (
    qOverride?: string,
    scopeOverride?: SearchScope,
    aiSemantic = false
  ) => {
    const q = qOverride !== undefined ? qOverride : query;
    const sc = scopeOverride !== undefined ? scopeOverride : scope;
    const rootDir =
      sc === "sync"
        ? config.sync_root
        : sc === "projects"
        ? config.projects_root
        : null;
    if (aiSemantic) {
      if (!q.trim()) {
        onNotify("请先输入自然语言问句或关键词，再启动 AI 语义搜索", "warn");
        return;
      }
      setAiSearching(true);
    } else {
      setSearching(true);
    }
    const seq = ++reqSeqRef.current;
    try {
      const res = await api.smartFindFiles(q, {
        rootDir,
        deepContentScan: deepScan,
        autoBriefUnindexed: false,
        useAiSemantic: aiSemantic,
        includeWebsites,
        limit: 40,
      });
      if (seq !== reqSeqRef.current) return;
      setResult(res);
      if (q.trim() && (aiSemantic || res.hits.length > 0)) {
        rememberSearch(q);
      }
      if (aiSemantic && res.ai_note) {
        onNotify(res.ai_note, "warn");
      }
    } catch (e) {
      if (seq !== reqSeqRef.current) return;
      onNotify(`${aiSemantic ? "AI 语义搜索" : "智能搜索"}失败：${String(e)}`, "error");
    } finally {
      if (seq === reqSeqRef.current) {
        if (aiSemantic) {
          setAiSearching(false);
        } else {
          setSearching(false);
        }
      }
    }
  };

  // Auto-focus search bar on mount, respond to global `/` shortcut, and close DNA drawer on Esc
  useEffect(() => {
    searchInputRef.current?.focus();
    const onFocusSearch = () => {
      searchInputRef.current?.focus();
      searchInputRef.current?.select();
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape" && dnaDrawer) {
        setDnaDrawer(null);
      }
    };
    window.addEventListener("foliomind:focus-search", onFocusSearch);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("foliomind:focus-search", onFocusSearch);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [dnaDrawer]);

  // Debounced live fast search when query or scope changes (tuned for 30s RAM snapshot speed)
  useEffect(() => {
    const timer = setTimeout(() => {
      runSearch(query, scope, false);
    }, 110);
    return () => clearTimeout(timer);
  }, [query, scope, deepScan, includeWebsites]);

  const handleInspect = async (hit: FileSearchHit) => {
    if (inspectingPath) return;
    setInspectingPath(hit.path);
    try {
      const entry = await api.inspectFile(hit.path, true, true);
      setResult((prev) => {
        if (!prev) return prev;
        return {
          ...prev,
          hits: prev.hits.map((h) =>
            h.path === hit.path
              ? {
                  ...h,
                  brief: entry.summary,
                  doc_type: entry.doc_type || h.doc_type,
                  key_points: entry.key_points,
                  tags: entry.tags,
                  entities: entry.entities,
                  folder_dna: entry.folder_dna || h.folder_dna,
                  ai_analyzed: entry.ai_analyzed,
                }
              : h
          ),
        };
      });
      onNotify(
        entry.ai_analyzed
          ? `已完成内容识别并写入目录 DNA 简述：${hit.name}`
          : `已提取正文（本地 AI 暂不可用）：${hit.name}`,
        entry.ai_analyzed ? "success" : "warn"
      );
    } catch (e) {
      onNotify(`文档识别失败：${String(e)}`, "error");
    } finally {
      setInspectingPath(null);
    }
  };

  const handleOpenFolderDna = async (filePath: string) => {
    const dir = parentDirOf(filePath);
    setDnaLoading(true);
    try {
      const report = await api.getFolderDna(dir, 2);
      setDnaDrawer(report);
    } catch (e) {
      onNotify(`读取目录 DNA 失败：${String(e)}`, "error");
    } finally {
      setDnaLoading(false);
    }
  };

  const handleBatchIndex = async () => {
    if (indexing) return;
    setIndexing(true);
    try {
      const res = await api.indexVaultBriefs({
        rootDir: resolveRootDir(),
        maxFiles: 25,
        writeSidecars: true,
      });
      setLastIndexRes(res);
      onNotify(
        `增量建档完成：新识别 ${res.newly_analyzed} 份，跳过未变 ${res.skipped_unchanged} 份，写入 ${res.sidecars_written} 个目录 DNA 文件（Win顺 可直接搜到）`,
        "success"
      );
      runSearch();
    } catch (e) {
      onNotify(`批量建档失败：${String(e)}`, "error");
    } finally {
      setIndexing(false);
    }
  };

  const handleCopyPath = async (p: string) => {
    try {
      await navigator.clipboard.writeText(p);
      onNotify("已复制文件完整路径", "success");
    } catch {
      onNotify("复制失败，请手动查看路径", "warn");
    }
  };

  const displayedHits = (result?.hits ?? []).filter((h) =>
    onlyUnindexed ? !h.ai_analyzed : true
  );

  return (
    <div>
      <header className="page-header">
        <div>
          <div className="page-kicker">Smart File Finder · Folder DNA + Content Briefs</div>
          <h1 className="page-title">智能找文件与目录 DNA 简述</h1>
        </div>
        <div className="page-actions">
          <button
            className="btn btn-primary"
            onClick={handleBatchIndex}
            disabled={indexing}
            title="增量识别未建档文档内容，并在各目录生成 00_目录DNA与文件简述.md 与总索引，赋能 Win顺 / Obsidian / MCP 秒搜"
          >
            {indexing ? <Loader2 size={14} className="spin-icon" /> : <Database size={14} />}
            <span>{indexing ? "增量建档中..." : "生成目录 DNA 与简述（赋能 Win顺）"}</span>
          </button>
        </div>
      </header>

      {/* Search Bar Card */}
      <section className="card" style={{ marginBottom: 16 }}>
        <form
          onSubmit={(e) => {
            e.preventDefault();
            runSearch(query, scope, query.trim().length > 0);
          }}
          className="web-capture-form"
        >
          <div className="web-capture-row">
            <div className="web-search-box" style={{ flex: 1 }}>
              {searching || aiSearching ? (
                <Loader2 size={15} color="var(--seal-red)" className="spin-icon" />
              ) : (
                <Search size={15} color="var(--seal-red)" />
              )}
              <input
                ref={searchInputRef}
                className="web-search-input"
                placeholder="边输边极速搜，按回车或点「AI 语义搜」用自然语言找文件与网页（如：上次整理的考研复试简历模板在哪）..."
                value={query}
                onChange={(e) => setQuery(e.target.value)}
              />
              {query && (
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  style={{ padding: "2px 4px" }}
                  onClick={() => setQuery("")}
                >
                  <X size={13} />
                </button>
              )}
            </div>
            <button
              type="submit"
              className="btn btn-primary"
              disabled={aiSearching || !query.trim()}
              title="调用本地 Ollama 进行意图拆解、同义词扩展、语义重排与文件+网页联合问答"
            >
              {aiSearching ? <Loader2 size={14} className="spin-icon" /> : <Sparkles size={14} />}
              <span>{aiSearching ? "AI 语义检索中..." : "AI 语义搜"}</span>
            </button>
            <button
              type="button"
              className="btn"
              disabled={searching}
              onClick={() => runSearch(query, scope, false)}
              title="极速多信号关键词检索（不调用大模型，毫秒级）"
            >
              <Search size={14} />
              <span>极速搜</span>
            </button>
          </div>

          <div
            style={{
              display: "flex",
              alignItems: "center",
              justifyContent: "space-between",
              gap: 12,
              flexWrap: "wrap",
              marginTop: 4,
            }}
          >
            <div className="web-filter-row">
              <span className="web-filter-label">范围</span>
              {(
                [
                  { id: "all", label: "全部总库" },
                  { id: "sync", label: "云同步文档库" },
                  { id: "projects", label: "本地代码项目库" },
                ] as { id: SearchScope; label: string }[]
              ).map((s) => (
                <button
                  type="button"
                  key={s.id}
                  className={`filter-pill ${scope === s.id ? "active" : ""}`}
                  onClick={() => setScope(s.id)}
                >
                  {s.label}
                </button>
              ))}
              <span className="web-filter-label" style={{ marginLeft: 8 }}>
                快筛
              </span>
              {QUICK_FILTERS.map((kw) => (
                <button
                  type="button"
                  key={kw}
                  className={`filter-pill ${query === kw ? "active" : ""}`}
                  onClick={() => setQuery(query === kw ? "" : kw)}
                >
                  {kw}
                </button>
              ))}
              <button
                type="button"
                className={`filter-pill ${onlyUnindexed ? "active" : ""}`}
                onClick={() => setOnlyUnindexed((v) => !v)}
              >
                仅看未建简述
              </button>
              {recentSearches.length > 0 && (
                <>
                  <span className="web-filter-label" style={{ marginLeft: 8 }}>
                    最近
                  </span>
                  {recentSearches.map((kw) => (
                    <button
                      type="button"
                      key={`recent-${kw}`}
                      className={`filter-pill ${query === kw ? "active" : ""}`}
                      onClick={() => setQuery(kw)}
                    >
                      {kw}
                    </button>
                  ))}
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    style={{ padding: "2px 6px", fontSize: 11, opacity: 0.7 }}
                    title="清空最近搜索历史"
                    onClick={() => {
                      setRecentSearches([]);
                      try {
                        localStorage.removeItem("foliomind_recent_searches");
                      } catch {}
                    }}
                  >
                    <X size={11} />
                  </button>
                </>
              )}
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 14, flexWrap: "wrap" }}>
              <label
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: 6,
                  fontSize: 12.5,
                  color: "var(--ink-secondary)",
                  cursor: "pointer",
                }}
              >
                <input
                  type="checkbox"
                  checked={includeWebsites}
                  onChange={(e) => setIncludeWebsites(e.target.checked)}
                />
                <span>AI 搜同步检索网页智库</span>
              </label>

              <label
                style={{
                  display: "inline-flex",
                  alignItems: "center",
                  gap: 6,
                  fontSize: 12.5,
                  color: "var(--ink-secondary)",
                  cursor: "pointer",
                }}
              >
                <input
                  type="checkbox"
                  checked={deepScan}
                  onChange={(e) => setDeepScan(e.target.checked)}
                />
                <span>深度正文扫描</span>
              </label>
            </div>
          </div>
        </form>

        {(indexing || aiSearching) && (
          <div className="web-stage-banner">
            <Sparkles size={14} color="var(--seal-red)" />
            <span>
              {liveStage ||
                (aiSearching
                  ? "正在调用本地 Ollama 理解搜索意图、扩展语义词并重排候选..."
                  : "正在增量提取文档正文并生成目录 DNA 与内容简述...")}
            </span>
          </div>
        )}

        {lastIndexRes && !indexing && !aiSearching && (
          <div
            className="web-stage-banner"
            style={{ background: "var(--sage-soft)", color: "var(--sage)" }}
          >
            <FolderTree size={14} />
            <span>
              最近建档：扫描 {lastIndexRes.scanned_files} 份文档 · 新识别{" "}
              {lastIndexRes.newly_analyzed} 份 · 跳过未变更 {lastIndexRes.skipped_unchanged} 份 ·
              已写入 {lastIndexRes.sidecars_written} 个目录{" "}
              <span className="font-mono">00_目录DNA与文件简述.md</span>
              {lastIndexRes.global_index_path ? " 与全局总索引" : ""}
            </span>
          </div>
        )}
      </section>

      {/* AI Semantic Answer & Query Expansion Card */}
      {result && (result.ai_used || result.ai_note) && (
        <section className="card ai-search-card" style={{ marginBottom: 16 }}>
          <div className="ai-search-header">
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <Sparkles size={15} color="var(--seal-red)" />
              <span style={{ fontWeight: 600, fontSize: 13.5 }}>
                {result.ai_used ? "本地 AI 语义检索结论" : "AI 检索降级提示"}
              </span>
              {result.ai_model && (
                <span className="pill pill-ai font-mono">{result.ai_model}</span>
              )}
            </div>
            <span className="font-mono" style={{ fontSize: 11.5, color: "var(--ink-muted)" }}>
              {result.elapsed_ms}ms
            </span>
          </div>

          {result.ai_note && (
            <div style={{ fontSize: 12.5, color: "var(--brass)", marginTop: 6 }}>
              {result.ai_note}
            </div>
          )}

          {result.ai_answer && (
            <p className="ai-search-answer">{result.ai_answer}</p>
          )}

          {result.ai_intent && (
            <div className="ai-search-intent">
              <span style={{ color: "var(--ink-muted)" }}>意图理解：</span>
              <span>{result.ai_intent}</span>
            </div>
          )}

          {result.expanded_terms && result.expanded_terms.length > 0 && (
            <div className="ai-expanded-row">
              <span style={{ fontSize: 11.5, color: "var(--ink-muted)" }}>语义扩展词：</span>
              {result.expanded_terms.map((term) => (
                <button
                  key={term}
                  type="button"
                  className="ai-expanded-chip"
                  onClick={() => {
                    setQuery(term);
                    runSearch(term, scope, false);
                  }}
                  title="点击用此扩展词快速筛选"
                >
                  {term}
                </button>
              ))}
            </div>
          )}
        </section>
      )}

      {/* Summary Metrics Strip */}
      {result && (
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            marginBottom: 12,
            fontSize: 12.5,
            color: "var(--ink-secondary)",
            flexWrap: "wrap",
            gap: 8,
          }}
        >
          <span className="font-mono">
            {result.query
              ? `命中 ${displayedHits.length} 份文件${
                  result.web_hits && result.web_hits.length > 0
                    ? ` · ${result.web_hits.length} 条网页`
                    : ""
                }（扫描 ${result.total_scanned} 文件 · AI 已读懂 ${result.indexed_count} 份，其余按文件名/路径极速搜 · 耗时 ${result.elapsed_ms}ms）`
              : `AI 已读懂 ${result.indexed_count} 份精选文件（其余全部本地文件均支持极速搜），当前展示最近 ${displayedHits.length} 份`}
          </span>
          <span style={{ fontSize: 12, color: "var(--ink-muted)" }}>
            MCP <span className="font-mono">foliomind_smart_find</span> 已默认支持本地 AI 语义搜索
          </span>
        </div>
      )}

      {/* Matched Saved Websites (when AI Search enabled web vault union) */}
      {result?.web_hits && result.web_hits.length > 0 && (
        <section style={{ marginBottom: 16 }}>
          <div className="form-label" style={{ marginBottom: 8, display: "flex", alignItems: "center", gap: 6 }}>
            <Globe size={13} color="var(--sage)" />
            <span>网页智库联合命中（{result.web_hits.length} 条）</span>
          </div>
          <div className="web-hit-grid">
            {result.web_hits.map((w) => (
              <article key={w.id} className="card web-hit-mini-card">
                <div style={{ display: "flex", alignItems: "flex-start", justifyContent: "space-between", gap: 10 }}>
                  <div style={{ minWidth: 0, flex: 1 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                      <strong style={{ fontSize: 13.5 }}>
                        <HighlightText text={w.title} query={result.query} />
                      </strong>
                      <span className="pill pill-type">{w.category}</span>
                      {w.matched_in.slice(0, 2).map((m) => (
                        <span key={m} className="pill pill-seal">
                          {m}
                        </span>
                      ))}
                    </div>
                    <div className="font-mono" style={{ fontSize: 11.5, color: "var(--ink-muted)", marginTop: 2 }}>
                      {w.domain}
                    </div>
                  </div>
                  <div style={{ display: "flex", gap: 6, flexShrink: 0 }}>
                    <button
                      className="btn btn-sm"
                      onClick={() => api.openPath(w.url)}
                      title="在浏览器中打开原网页"
                    >
                      <ExternalLink size={12} />
                      <span>访问</span>
                    </button>
                    {w.markdown_path && (
                      <button
                        className="btn btn-sm"
                        onClick={() => api.openPath(w.markdown_path!)}
                        title="打开同步生成的 Obsidian 笔记"
                      >
                        <FileText size={12} />
                        <span>笔记</span>
                      </button>
                    )}
                  </div>
                </div>
                {w.ai_reason && (
                  <div className="ai-reason-line">
                    <Sparkles size={11} />
                    <span>{w.ai_reason}</span>
                  </div>
                )}
                {w.summary && (
                  <p style={{ margin: "6px 0 0", fontSize: 12.5, color: "var(--ink-secondary)", lineHeight: 1.55 }}>
                    {w.summary}
                  </p>
                )}
              </article>
            ))}
          </div>
        </section>
      )}

      {/* Results List */}
      {!result || displayedHits.length === 0 ? (
        <div className="card empty-state">
          <FileText size={28} color="var(--ink-muted)" style={{ marginBottom: 8 }} />
          <div style={{ fontWeight: 600, marginBottom: 4 }}>
            {query ? "未找到匹配的文档" : "尚未建立文件简述档案"}
          </div>
          <div style={{ fontSize: 13, color: "var(--ink-secondary)" }}>
            {query
              ? "可以尝试更换关键词、切换到「全部总库」，或点击右上角「生成目录 DNA 与简述」为存量文件建立内容简述。"
              : "点击右上角「生成目录 DNA 与简述（赋能 Win顺）」即可批量为常用目录生成 AI 内容简述与目录 DNA 档案。"}
          </div>
        </div>
      ) : (
        <div className="web-list">
          {displayedHits.map((hit) => {
            const isInspecting = inspectingPath === hit.path;
            return (
              <article key={hit.path} className="card web-item-card">
                <div className="web-item-header">
                  <div style={{ flex: 1, minWidth: 240 }}>
                    <div className="web-item-title-row">
                      <h3 className="web-item-title"><HighlightText text={hit.name} query={query} /></h3>
                      <span className="pill pill-type">{hit.doc_type}</span>
                      {hit.matched_in.map((m) => (
                        <span key={m} className="pill pill-seal">
                          命中：{m}
                        </span>
                      ))}
                      {hit.ai_analyzed ? (
                        <span className="pill pill-ai">
                          <Cpu size={11} />
                          <span>AI 简述</span>
                        </span>
                      ) : (
                        <span className="pill pill-offline">未建简述</span>
                      )}
                    </div>

                    <button
                      type="button"
                      className="dna-ribbon dna-ribbon-btn font-mono"
                      onClick={() => handleOpenFolderDna(hit.path)}
                      title="点击透视该目录的完整 DNA 与同目录所有文件简述"
                    >
                      <FolderTree size={12} color="var(--cobalt)" style={{ flexShrink: 0 }} />
                      <span><HighlightText text={hit.folder_dna} query={query} /></span>
                    </button>

                    <div className="web-item-meta font-mono">
                      <span>{formatSize(hit.size_bytes)}</span>
                      <span>·</span>
                      <span>修改于 {hit.modified_at}</span>
                      <span>·</span>
                      <span style={{ wordBreak: "break-all" }}><HighlightText text={hit.path} query={query} /></span>
                    </div>
                  </div>

                  <div className="web-item-actions">
                    <button
                      className="btn btn-sm"
                      onClick={() => api.openPath(hit.path)}
                      title="使用默认程序打开文件"
                    >
                      <FileText size={13} />
                      <span>打开</span>
                    </button>
                    <button
                      className="btn btn-sm"
                      onClick={() => api.revealPath(hit.path)}
                      title="在资源管理器中定位文件"
                    >
                      <FolderOpen size={13} />
                      <span>定位</span>
                    </button>
                    <button
                      className="btn btn-sm"
                      onClick={() => handleInspect(hit)}
                      disabled={!!inspectingPath}
                      title="调用本地 AI 实时精读内容并更新目录 DNA 简述"
                    >
                      {isInspecting ? (
                        <Loader2 size={13} className="spin-icon" />
                      ) : (
                        <Sparkles size={13} />
                      )}
                      <span>{isInspecting ? "识别中" : hit.ai_analyzed ? "刷新简述" : "AI 识别简述"}</span>
                    </button>
                    <button
                      className="btn btn-ghost btn-sm"
                      onClick={() => handleCopyPath(hit.path)}
                      title="复制完整路径"
                    >
                      <Copy size={13} />
                    </button>
                  </div>
                </div>

                {hit.ai_reason && (
                  <div className="ai-reason-line">
                    <Sparkles size={11} />
                    <span>AI 命中理由：{hit.ai_reason}</span>
                  </div>
                )}

                {hit.brief ? (
                  <p className="web-item-summary"><HighlightText text={hit.brief} query={query} /></p>
                ) : (
                  <p className="web-item-summary" style={{ color: "var(--ink-muted)", fontSize: 12.5 }}>
                    尚未生成内容简述，点击右上角「AI 识别简述」即可实时阅读文档正文并写入所在目录的{" "}
                    <span className="font-mono">00_目录DNA与文件简述.md</span>。
                  </p>
                )}

                {hit.key_points.length > 0 && (
                  <ul className="web-keypoints">
                    {hit.key_points.map((pt, idx) => (
                      <li key={idx}><HighlightText text={pt} query={query} /></li>
                    ))}
                  </ul>
                )}

                {(hit.tags.length > 0 || hit.entities.length > 0) && (
                  <div className="web-item-footer">
                    <div className="web-tags">
                      {hit.tags.map((t, idx) => (
                        <span key={`t-${idx}`} className="web-tag">
                          <Tag size={10} />
                          <span>{t}</span>
                        </span>
                      ))}
                      {hit.entities.map((e, idx) => (
                        <span
                          key={`e-${idx}`}
                          className="web-tag"
                          style={{ background: "var(--cobalt-soft)", color: "var(--cobalt)" }}
                        >
                          {e}
                        </span>
                      ))}
                    </div>
                  </div>
                )}
              </article>
            );
          })}
        </div>
      )}

      {/* Folder DNA Inspector Modal */}
      {(dnaDrawer || dnaLoading) && (
        <div className="modal-backdrop" onClick={() => !dnaLoading && setDnaDrawer(null)}>
          <div
            className="modal-card"
            style={{ width: 680, maxHeight: "82vh", display: "flex", flexDirection: "column" }}
            onClick={(e) => e.stopPropagation()}
          >
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                marginBottom: 12,
              }}
            >
              <h3 className="font-serif" style={{ fontSize: 18, display: "flex", alignItems: "center", gap: 8 }}>
                <FolderTree size={17} color="var(--cobalt)" />
                <span>目录 DNA 全景透视</span>
              </h3>
              <button className="btn btn-ghost btn-sm" onClick={() => setDnaDrawer(null)}>
                <X size={15} />
              </button>
            </div>

            {dnaLoading || !dnaDrawer ? (
              <div className="empty-state">
                <Loader2 size={20} className="spin-icon" />
                <div style={{ marginTop: 8 }}>正在解析目录 DNA 与文件简述...</div>
              </div>
            ) : (
              <div style={{ overflowY: "auto", paddingRight: 4 }}>
                <div className="dna-ribbon font-mono" style={{ marginBottom: 8 }}>
                  {dnaDrawer.dna_summary}
                </div>
                <div className="font-mono" style={{ fontSize: 11.5, color: "var(--ink-muted)", marginBottom: 12 }}>
                  {dnaDrawer.dir_path} · {dnaDrawer.file_count} 个文件 · {dnaDrawer.subdir_count} 个子目录
                </div>

                <div style={{ display: "flex", gap: 8, marginBottom: 14, flexWrap: "wrap" }}>
                  <button
                    className="btn btn-sm"
                    onClick={() => api.revealPath(dnaDrawer.dir_path)}
                  >
                    <FolderOpen size={13} />
                    <span>打开此文件夹</span>
                  </button>
                  {dnaDrawer.sidecar_path && (
                    <button
                      className="btn btn-sm"
                      onClick={() => api.openPath(dnaDrawer.sidecar_path!)}
                    >
                      <FileText size={13} />
                      <span>打开 00_目录DNA与文件简述.md</span>
                    </button>
                  )}
                </div>

                {dnaDrawer.subfolders.length > 0 && (
                  <div style={{ marginBottom: 12 }}>
                    <div className="form-label" style={{ marginBottom: 6 }}>
                      子目录结构
                    </div>
                    <div className="web-tags">
                      {dnaDrawer.subfolders.map((sf) => (
                        <span key={sf} className="web-tag font-mono">
                          {sf}
                        </span>
                      ))}
                    </div>
                  </div>
                )}

                <div className="form-label" style={{ marginBottom: 8 }}>
                  目录内文件简述清单（{dnaDrawer.files.length} 项）
                </div>
                <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                  {dnaDrawer.files.map((f) => (
                    <div
                      key={f.path}
                      style={{
                        padding: "9px 11px",
                        borderRadius: 8,
                        border: "1px solid var(--border-hairline)",
                        background: "var(--bg-inset)",
                      }}
                    >
                      <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 8 }}>
                        <span style={{ fontWeight: 600, fontSize: 13 }}>{f.name}</span>
                        <div style={{ display: "flex", alignItems: "center", gap: 6 }}>
                          <span className="pill pill-type">{f.doc_type}</span>
                          <button
                            className="btn btn-ghost btn-sm"
                            style={{ padding: "2px 6px" }}
                            onClick={() => api.openPath(f.path)}
                          >
                            打开
                          </button>
                        </div>
                      </div>
                      <div style={{ fontSize: 12.5, color: "var(--ink-secondary)", marginTop: 4 }}>
                        {f.brief || "尚未生成 AI 简述"}
                      </div>
                    </div>
                  ))}
                </div>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
};
