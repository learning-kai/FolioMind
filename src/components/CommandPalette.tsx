import React, { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowRight,
  Compass,
  Database,
  ExternalLink,
  FileText,
  FolderOpen,
  FolderTree,
  Globe,
  Loader2,
  Moon,
  RefreshCw,
  RotateCcw,
  Search,
  Sparkles,
  Sun,
  X,
} from "lucide-react";
import type { FileSearchHit, NavTab, SavedWebsite, WebSearchHit } from "../types";
import { api } from "../lib/api";
import { fuzzyScoreCjk } from "../lib/fuzzy";
import { HighlightText } from "./HighlightText";

interface CommandPaletteProps {
  open: boolean;
  onClose: () => void;
  theme: string;
  onSelectTab: (tab: NavTab) => void;
  onToggleTheme: () => void;
  onOrganizeNow: () => void;
  onOpenUndoModal: () => void;
  onSyncAtlas: () => void;
  onCheckUpdate: () => void;
  onQuickIndexVault: () => void;
  onNotify: (msg: string) => void;
}

interface PaletteItem {
  id: string;
  group: "智能动作" | "精准段落直达" | "直达文件（目录DNA + 简述）" | "网页智库" | "导航工作区";
  title: string;
  subtitle: string;
  badge?: string;
  icon: React.ReactNode;
  onRun: () => void | Promise<void>;
  onAltRun?: () => void | Promise<void>;
}

function looksLikeUrl(raw: string): boolean {
  const s = raw.trim();
  if (!s || s.includes(" ")) return false;
  if (/^https?:\/\/.+\..+/i.test(s)) return true;
  if (/^[a-z0-9-]+(\.[a-z0-9-]+)+(\/.*)?$/i.test(s) && !s.endsWith(".pdf") && !s.endsWith(".docx") && !s.endsWith(".md")) {
    return true;
  }
  return false;
}

export const CommandPalette: React.FC<CommandPaletteProps> = ({
  open,
  onClose,
  theme,
  onSelectTab,
  onToggleTheme,
  onOrganizeNow,
  onOpenUndoModal,
  onSyncAtlas,
  onCheckUpdate,
  onQuickIndexVault,
  onNotify,
}) => {
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const [fileHits, setFileHits] = useState<FileSearchHit[]>([]);
  const [paraHits, setParaHits] = useState<
    Array<{
      source_kind: "file" | "web";
      title: string;
      target: string;
      badge: string;
      para_index: number;
      heading: string;
      snippet: string;
      score: number;
      matched_terms: string[];
    }>
  >([]);
  const [paraMode, setParaMode] = useState<string>("lexical");
  const [aiWebHits, setAiWebHits] = useState<WebSearchHit[]>([]);
  const [aiAnswer, setAiAnswer] = useState<string>("");
  const [aiExpanded, setAiExpanded] = useState<string[]>([]);
  const [websites, setWebsites] = useState<SavedWebsite[]>([]);
  const [searchingFiles, setSearchingFiles] = useState(false);
  const [aiSearching, setAiSearching] = useState(false);
  const [askingVault, setAskingVault] = useState(false);
  const [vaultAnswer, setVaultAnswer] = useState<{
    answer: string;
    sources: Array<{ kind: "file" | "web"; label: string; title: string; subtitle: string; target: string; badge: string }>;
    model_used: string;
    elapsed_ms: number;
  } | null>(null);
  const [globalHotkey, setGlobalHotkey] = useState<string>("Alt+Space");
  const [clippingUrl, setClippingUrl] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const reqSeqRef = useRef(0);

  useEffect(() => {
    if (!open) return;
    setQuery("");
    setActiveIndex(0);
    setFileHits([]);
    setParaHits([]);
    setAiWebHits([]);
    setAiAnswer("");
    setAiExpanded([]);
    setVaultAnswer(null);
    setTimeout(() => inputRef.current?.focus(), 20);
    api
      .listSavedWebsites()
      .then((list) => setWebsites(list))
      .catch(() => {});
    api
      .getGlobalHotkey()
      .then((hk) => { if (hk) setGlobalHotkey(hk); })
      .catch(() => {});
  }, [open]);

  const runAskVault = async (rawQ?: string) => {
    const q = (rawQ ?? query).trim();
    if (!q || looksLikeUrl(q) || askingVault) return;
    setAskingVault(true);
    setVaultAnswer(null);
    try {
      const res = await api.askVault(q);
      setVaultAnswer(res);
    } catch (e) {
      onNotify(`问智库失败：${String(e)}`);
    } finally {
      setAskingVault(false);
    }
  };

  const runAiSemanticSearch = async (rawQ?: string) => {
    const q = (rawQ ?? query).trim();
    if (!q || looksLikeUrl(q) || aiSearching) return;
    const seq = ++reqSeqRef.current;
    setAiSearching(true);
    try {
      const res = await api.smartFindFiles(q, {
        deepContentScan: true,
        autoBriefUnindexed: false,
        useAiSemantic: true,
        includeWebsites: true,
        limit: 8,
      });
      if (seq !== reqSeqRef.current) return;
      setFileHits(res.hits);
      setAiWebHits(res.web_hits ?? []);
      setAiAnswer(res.ai_answer || res.ai_note || "");
      setAiExpanded(res.expanded_terms ?? []);
      setActiveIndex(0);
    } catch (e) {
      if (seq === reqSeqRef.current) {
        onNotify(`AI 语义搜索失败：${String(e)}`);
      }
    } finally {
      if (seq === reqSeqRef.current) {
        setAiSearching(false);
      }
    }
  };

  // Debounced live fast file search (Folder DNA + AI Briefs)
  useEffect(() => {
    if (!open) return;
    const q = query.trim();
    setAiAnswer("");
    setAiExpanded([]);
    setAiWebHits([]);
    if (q.length < 1 || looksLikeUrl(q)) {
      reqSeqRef.current += 1;
      setFileHits([]);
      setParaHits([]);
      setSearchingFiles(false);
      return;
    }
    setSearchingFiles(true);
    const seq = ++reqSeqRef.current;
    const timer = setTimeout(async () => {
      try {
        const [res, paraRes] = await Promise.all([
          api.smartFindFiles(q, {
            deepContentScan: false,
            autoBriefUnindexed: false,
            useAiSemantic: false,
            includeWebsites: false,
            limit: 6,
          }),
          q.length >= 2 ? api.searchParagraphs(q, 4).catch(() => null) : Promise.resolve(null),
        ]);
        if (seq !== reqSeqRef.current) return;
        setFileHits(res.hits);
        if (paraRes) {
          setParaHits(paraRes.hits);
          setParaMode(paraRes.mode);
        } else {
          setParaHits([]);
        }
      } catch {
        if (seq === reqSeqRef.current) {
          setFileHits([]);
          setParaHits([]);
        }
      } finally {
        if (seq === reqSeqRef.current) setSearchingFiles(false);
      }
    }, 45);
    return () => clearTimeout(timer);
  }, [open, query]);

  const items: PaletteItem[] = useMemo(() => {
    const q = query.trim();
    const qLow = q.toLowerCase();
    const list: PaletteItem[] = [];

    // 1. Direct URL capture if user pasted a URL!
    if (looksLikeUrl(q)) {
      list.push({
        id: "quick-clip-url",
        group: "智能动作",
        title: `立即收录并 AI 识别网页：${q}`,
        subtitle: "自动抓取正文、提取核心要点并同步生成 Obsidian 笔记",
        badge: "回车直达",
        icon: <Globe size={15} color="var(--seal-red)" />,
        onRun: async () => {
          setClippingUrl(true);
          try {
            const saved = await api.clipWebsite(q);
            onNotify(`已收录并完成 AI 识别：${saved.title}`);
            onSelectTab("web");
            onClose();
          } catch (e) {
            onNotify(`收录网页失败：${String(e)}`);
          } finally {
            setClippingUrl(false);
          }
        },
      });
    } else if (q.length >= 2) {
      list.push({
        id: "quick-ai-search",
        group: "智能动作",
        title: aiSearching ? `正在本地 AI 语义检索「${q}」...` : `AI 语义搜「${q}」`,
        subtitle: "意图拆词 + 同义词扩展 + 本地文件与网页智库语义重排问答",
        badge: "Shift+Enter",
        icon: aiSearching ? (
          <Loader2 size={15} color="var(--seal-red)" className="spin-icon" />
        ) : (
          <Sparkles size={15} color="var(--seal-red)" />
        ),
        onRun: () => runAiSemanticSearch(q),
      });
    }

    // Pre-compute tiered website matches (Title > User Note > Tags/Domain > Summary)
    const scoredWebs =
      aiWebHits.length > 0
        ? []
        : qLow.length > 0
        ? websites
            .map((w) => {
              const titleLow = (w.title || "").toLowerCase();
              const noteLow = (w.user_note || "").toLowerCase();
              const metaText = [w.domain, w.category, ...(w.tags || [])].filter(Boolean).join(" ");
              const metaLow = metaText.toLowerCase();
              const bodyText = [
                w.site_type,
                w.site_positioning,
                w.summary,
                ...(w.core_features || []),
                ...(w.use_cases || []),
              ]
                .filter(Boolean)
                .join(" ");

              let score = 0;
              if (titleLow.includes(qLow)) score += 220 + (titleLow.startsWith(qLow) ? 25 : 0);
              if (noteLow && noteLow.includes(qLow)) score += 175;
              if (metaLow.includes(qLow)) score += 120;

              const titleFuzzy = fuzzyScoreCjk(qLow, w.title || "");
              const noteFuzzy = w.user_note ? fuzzyScoreCjk(qLow, w.user_note) : 0;
              const metaFuzzy = fuzzyScoreCjk(qLow, metaText);
              const bodyFuzzy = fuzzyScoreCjk(qLow, bodyText);
              score += titleFuzzy * 1.4 + noteFuzzy * 1.1 + metaFuzzy * 0.7 + bodyFuzzy * 0.35;
              return { w, score };
            })
            .filter((x) => x.score > 0)
            .sort((a, b) => b.score - a.score)
            .slice(0, 5)
        : [];

    const topWebStrong =
      (aiWebHits.length > 0 && aiWebHits[0].score >= 95) ||
      (scoredWebs.length > 0 && scoredWebs[0].score >= 160);
    const topFileExact = fileHits.length > 0 && fileHits[0].score >= 110;
    const putWebFirst = topWebStrong && !topFileExact;

    const pushFiles = () => {
      for (const hit of fileHits) {
        const subParts = [hit.ai_reason ? `✦ ${hit.ai_reason}` : "", hit.folder_dna, hit.brief]
          .filter(Boolean)
          .join(" · ");
        list.push({
          id: `file-${hit.path}`,
          group: "直达文件（目录DNA + 简述）",
          title: hit.name,
          subtitle: subParts,
          badge: hit.matched_in[0] || hit.doc_type,
          icon: <FileText size={15} color="var(--cobalt)" />,
          onRun: () => {
            api.openPath(hit.path);
            onClose();
          },
          onAltRun: () => {
            api.revealPath(hit.path);
            onClose();
          },
        });
      }
    };

    const pushWebs = () => {
      if (aiWebHits.length > 0) {
        for (const w of aiWebHits.slice(0, 4)) {
          list.push({
            id: `ai-web-${w.id}`,
            group: "网页智库",
            title: w.title,
            subtitle: `${w.ai_reason ? `✦ ${w.ai_reason} · ` : ""}${w.domain} · ${w.summary}`,
            badge: w.matched_in[0] || w.category,
            icon: <ExternalLink size={15} color="var(--sage)" />,
            onRun: () => {
              api.openPath(w.url);
              onClose();
            },
            onAltRun: () => {
              if (w.markdown_path) api.openPath(w.markdown_path);
              onClose();
            },
          });
        }
      } else {
        for (const { w } of scoredWebs) {
          list.push({
            id: `web-${w.id}`,
            group: "网页智库",
            title: w.title,
            subtitle: `${w.user_note ? `✎ ${w.user_note} · ` : ""}${w.domain} · ${w.site_positioning || w.summary}`,
            badge: w.category,
            icon: <ExternalLink size={15} color="var(--sage)" />,
            onRun: () => {
              api.openPath(w.final_url);
              onClose();
            },
            onAltRun: () => {
              if (w.markdown_path) api.openPath(w.markdown_path);
              onClose();
            },
          });
        }
      }
    };

    // 2 & 3. Order Files vs Websites dynamically so exact title/note hits always rank first
    if (putWebFirst) {
      pushWebs();
      pushFiles();
    } else {
      pushFiles();
      pushWebs();
    }

    // 3.5 Pinpoint Paragraph Hits (fuzzy memory -> exact passage inside long articles/files)
    for (const p of paraHits) {
      list.push({
        id: `para-${p.source_kind}-${p.target}-${p.para_index}`,
        group: "精准段落直达",
        title: `${p.title} · 第 ${p.para_index} 段${p.heading ? `（${p.heading}）` : ""}`,
        subtitle: p.snippet.replace(/\s+/g, " ").slice(0, 120),
        badge: paraMode === "semantic+lexical" ? `向量 ${Math.round(p.score * 100)}%` : `段落 ${Math.round(p.score * 100)}%`,
        icon: p.source_kind === "web" ? <Globe size={15} color="var(--seal-red)" /> : <FileText size={15} color="var(--cobalt)" />,
        onRun: () => {
          api.openPath(p.target);
          onClose();
        },
        onAltRun: async () => {
          try {
            await navigator.clipboard.writeText(`${p.title}（第 ${p.para_index} 段）：\n${p.snippet}`);
            onNotify("已复制命中段落原文");
          } catch {}
        },
      });
    }

    // 4. Smart Actions
    const actions: PaletteItem[] = [
      {
        id: "act-organize",
        group: "智能动作",
        title: "立即扫描并整理收件箱",
        subtitle: "触发本地 AI 深度归属辨析、目录 DNA 匹配与归档",
        badge: "整理箱",
        icon: <RefreshCw size={15} color="var(--seal-red)" />,
        onRun: () => {
          onClose();
          onOrganizeNow();
        },
      },
      {
        id: "act-index-dna",
        group: "智能动作",
        title: "增量生成目录 DNA 与文档简述（赋能 Win顺）",
        subtitle: "为未建档文件生成 AI 简述并刷新 00_目录DNA与文件简述.md",
        badge: "Win顺",
        icon: <Database size={15} color="var(--cobalt)" />,
        onRun: () => {
          onClose();
          onQuickIndexVault();
        },
      },
      {
        id: "act-rebuild-vector",
        group: "智能动作",
        title: "重建/增量更新段落级语义向量索引",
        subtitle: "切分文档与网页正文段落（检测到本地 bge-m3 / nomic-embed-text 自动开启语义向量）",
        badge: "段落索引",
        icon: <Sparkles size={15} color="var(--seal-red)" />,
        onRun: async () => {
          onClose();
          onNotify("正在后台增量构建段落级索引...");
          try {
            const st = await api.rebuildVectorIndex();
            onNotify(
              st.embedding_model
                ? `段落向量索引完成：${st.indexed_sources} 份资料 / ${st.total_chunks} 段（模型 ${st.embedding_model}）`
                : `段落索引完成：${st.indexed_sources} 份资料 / ${st.total_chunks} 段（纯词法模式；运行 ollama pull bge-m3 可解锁语义向量）`
            );
          } catch (e) {
            onNotify(`段落索引构建失败：${String(e)}`);
          }
        },
      },
      {
        id: "act-atlas",
        group: "智能动作",
        title: "刷新 Obsidian 全景知识图谱",
        subtitle: "重建目录树笔记、AI 整理动态流与全景白板",
        badge: "图谱",
        icon: <Compass size={15} color="var(--sage)" />,
        onRun: () => {
          onClose();
          onSyncAtlas();
        },
      },
      {
        id: "act-undo",
        group: "智能动作",
        title: "安全撤回最近一次整理并纠偏",
        subtitle: "退回防回吸目录并写入永久规则记忆",
        icon: <RotateCcw size={15} color="var(--brass)" />,
        onRun: () => {
          onClose();
          onOpenUndoModal();
        },
      },
      {
        id: "act-update",
        group: "智能动作",
        title: "检查软件智能更新",
        subtitle: "检测 GitHub Releases 并匹配便携版/安装包",
        icon: <Sparkles size={15} color="var(--seal-red)" />,
        onRun: () => {
          onClose();
          onCheckUpdate();
        },
      },
      {
        id: "act-theme",
        group: "智能动作",
        title: theme === "midnight" ? "切换至「宣纸浅色」主题" : "切换至「深夜书房」主题",
        subtitle: "即时切换明暗视觉风格",
        icon: theme === "midnight" ? <Sun size={15} /> : <Moon size={15} />,
        onRun: () => {
          onToggleTheme();
          onClose();
        },
      },
    ];

    const navs: PaletteItem[] = [
      { id: "nav-desk", group: "导航工作区", title: "总览与投递", subtitle: "拖拽投递、5合1守护与最近推理动态", badge: "Ctrl+1", icon: <ArrowRight size={14} />, onRun: () => { onSelectTab("desk"); onClose(); } },
      { id: "nav-search", group: "导航工作区", title: "智能找文件", subtitle: "融合目录 DNA + 内容简述 + 正文穿透找文件", badge: "Ctrl+2", icon: <Search size={14} />, onRun: () => { onSelectTab("search"); onClose(); } },
      { id: "nav-web", group: "导航工作区", title: "网页智库", subtitle: "收藏网站、本地 AI 内容识别与 Obsidian 笔记同步", badge: "Ctrl+3", icon: <Globe size={14} />, onRun: () => { onSelectTab("web"); onClose(); } },
      { id: "nav-rules", group: "导航工作区", title: "身份与规则", subtitle: "编辑 00_整理规则与记忆.md 永久偏好", badge: "Ctrl+4", icon: <ArrowRight size={14} />, onRun: () => { onSelectTab("rules"); onClose(); } },
      { id: "nav-ledger", group: "导航工作区", title: "归档账本", subtitle: "查看完整归档历史与按批次撤回", badge: "Ctrl+5", icon: <ArrowRight size={14} />, onRun: () => { onSelectTab("ledger"); onClose(); } },
      { id: "nav-atlas", group: "导航工作区", title: "知识图谱", subtitle: "Obsidian 全景白板与浏览器书签同步", badge: "Ctrl+6", icon: <FolderTree size={14} />, onRun: () => { onSelectTab("atlas"); onClose(); } },
      { id: "nav-mcp", group: "导航工作区", title: "MCP 扩展", subtitle: "14 项内置 MCP 工具与外部 AI 客户端一键接入", badge: "Ctrl+7", icon: <ArrowRight size={14} />, onRun: () => { onSelectTab("mcp"); onClose(); } },
      { id: "nav-settings", group: "导航工作区", title: "引擎设置", subtitle: "Ollama 模型、智能更新与双总库路径配置", badge: "Ctrl+8", icon: <ArrowRight size={14} />, onRun: () => { onSelectTab("settings"); onClose(); } },
    ];

    const matchText = (it: PaletteItem) =>
      !qLow ||
      fuzzyScoreCjk(qLow, `${it.title} ${it.subtitle} ${it.badge || ""}`) > 0;

    list.push(...actions.filter(matchText));
    list.push(...navs.filter(matchText));

    return list;
  }, [
    query,
    fileHits,
    paraHits,
    paraMode,
    aiWebHits,
    aiSearching,
    websites,
    theme,
    onClose,
    onSelectTab,
    onToggleTheme,
    onOrganizeNow,
    onOpenUndoModal,
    onSyncAtlas,
    onCheckUpdate,
    onQuickIndexVault,
    onNotify,
  ]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query, fileHits.length]);

  const handleKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") {
      e.preventDefault();
      onClose();
      return;
    }
    if (e.key === "Enter" && e.shiftKey && query.trim().length >= 2 && !looksLikeUrl(query)) {
      e.preventDefault();
      runAiSemanticSearch(query);
      return;
    }
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setActiveIndex((prev) => (items.length ? (prev + 1) % items.length : 0));
      return;
    }
    if (e.key === "ArrowUp") {
      e.preventDefault();
      setActiveIndex((prev) => (items.length ? (prev - 1 + items.length) % items.length : 0));
      return;
    }
    if (e.key === "Enter" && items[activeIndex]) {
      e.preventDefault();
      const target = items[activeIndex];
      if ((e.ctrlKey || e.metaKey) && target.onAltRun) {
        target.onAltRun();
      } else {
        target.onRun();
      }
    }
  };

  if (!open) return null;

  // Group items while preserving flat index
  const grouped: { group: string; entries: { item: PaletteItem; flatIdx: number }[] }[] = [];
  items.forEach((item, flatIdx) => {
    const existing = grouped.find((g) => g.group === item.group);
    if (existing) {
      existing.entries.push({ item, flatIdx });
    } else {
      grouped.push({ group: item.group, entries: [{ item, flatIdx }] });
    }
  });

  return (
    <div className="palette-backdrop" onClick={onClose}>
      <div
        className="palette-card"
        onClick={(e) => e.stopPropagation()}
        onKeyDown={handleKeyDown}
      >
        <div className="palette-input-row">
          {searchingFiles || aiSearching || askingVault || clippingUrl ? (
            <Loader2 size={16} color="var(--seal-red)" className="spin-icon" />
          ) : (
            <Search size={16} color="var(--seal-red)" />
          )}
          <input
            ref={inputRef}
            className="palette-input"
            placeholder={`全局 ${globalHotkey} 呼出 · 搜文件/网页（支持全拼/首字母如 bzxz）、粘贴网址，或点「问智库」...`}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          {query.trim().length >= 2 && !looksLikeUrl(query) && (
            <button
              className="btn btn-primary btn-sm"
              style={{ padding: "4px 9px", fontSize: 11.5, flexShrink: 0 }}
              disabled={askingVault}
              title="跨本地文档与网页智库自动召回并由本地 Ollama 汇总回答"
              onClick={() => runAskVault(query)}
            >
              <Sparkles size={12} />
              <span>{askingVault ? "汇总中..." : "问智库"}</span>
            </button>
          )}
          {query && (
            <button
              className="btn btn-ghost btn-sm"
              style={{ padding: "2px 4px" }}
              onClick={() => {
                setQuery("");
                setVaultAnswer(null);
              }}
            >
              <X size={14} />
            </button>
          )}
          <kbd className="kbd-chip">Esc</kbd>
        </div>

        {vaultAnswer && (
          <div
            className="palette-ai-banner"
            style={{ maxHeight: 260, overflowY: "auto", lineHeight: 1.65 }}
          >
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 8,
                marginBottom: 6,
              }}
            >
              <div style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 600, color: "var(--seal-red)" }}>
                <Sparkles size={13} />
                <span>本地智库 AI 汇总问答</span>
                {vaultAnswer.model_used && (
                  <span className="font-mono" style={{ fontSize: 10.5, fontWeight: 400, color: "var(--ink-muted)" }}>
                    {vaultAnswer.model_used} · {(vaultAnswer.elapsed_ms / 1000).toFixed(1)}s
                  </span>
                )}
              </div>
              <button
                className="btn btn-ghost btn-sm"
                style={{ fontSize: 11, padding: "2px 6px" }}
                onClick={async () => {
                  try {
                    await navigator.clipboard.writeText(vaultAnswer.answer);
                    onNotify("已复制智库回答");
                  } catch {}
                }}
              >
                复制答案
              </button>
            </div>
            <div style={{ whiteSpace: "pre-wrap", fontSize: 13 }}>{vaultAnswer.answer}</div>
            {vaultAnswer.sources.length > 0 && (
              <div style={{ display: "flex", flexWrap: "wrap", gap: 6, marginTop: 8 }}>
                {vaultAnswer.sources.map((src) => (
                  <button
                    key={`${src.kind}-${src.label}`}
                    className="btn btn-ghost btn-sm"
                    style={{ fontSize: 11, padding: "3px 8px", maxWidth: 260 }}
                    title={src.subtitle || src.target}
                    onClick={() => {
                      api.openPath(src.target).catch(() => {});
                    }}
                  >
                    <span style={{ color: "var(--seal-red)", fontWeight: 600 }}>[{src.label}]</span>
                    <span style={{ overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                      {src.title}
                    </span>
                  </button>
                ))}
              </div>
            )}
          </div>
        )}

        {aiAnswer && (
          <div className="palette-ai-banner">
            <div style={{ display: "flex", alignItems: "center", gap: 6, fontWeight: 600, color: "var(--seal-red)", marginBottom: 3 }}>
              <Sparkles size={13} />
              <span>AI 语义检索结论</span>
            </div>
            <div>{aiAnswer}</div>
            {aiExpanded.length > 0 && (
              <div style={{ marginTop: 4, fontSize: 11, color: "var(--ink-secondary)" }}>
                扩展语义词：{aiExpanded.slice(0, 6).join(" · ")}
              </div>
            )}
          </div>
        )}

        <div className="palette-list">
          {grouped.length === 0 ? (
            <div className="palette-empty">
              未找到直接匹配项，按回车或切换到「智能找文件」开启深度正文扫描
            </div>
          ) : (
            grouped.map((grp) => (
              <div key={grp.group} className="palette-group">
                <div className="palette-group-label">{grp.group}</div>
                {grp.entries.map(({ item, flatIdx }) => (
                  <div
                    key={item.id}
                    className={`palette-item ${flatIdx === activeIndex ? "active" : ""}`}
                    onMouseEnter={() => setActiveIndex(flatIdx)}
                    onClick={() => item.onRun()}
                  >
                    <div className="palette-item-icon">{item.icon}</div>
                    <div className="palette-item-body">
                      <div className="palette-item-title">
                        <HighlightText text={item.title} query={query} />
                      </div>
                      <div className="palette-item-sub">
                        <HighlightText text={item.subtitle} query={query} />
                      </div>
                    </div>
                    {item.onAltRun && (
                      <button
                        className="btn btn-ghost btn-sm"
                        style={{ padding: "3px 6px" }}
                        title="在资源管理器中定位（Ctrl+Enter）"
                        onClick={(e) => {
                          e.stopPropagation();
                          item.onAltRun?.();
                        }}
                      >
                        <FolderOpen size={13} />
                      </button>
                    )}
                    {item.badge && <span className="kbd-chip font-mono">{item.badge}</span>}
                  </div>
                ))}
              </div>
            ))
          )}
        </div>

        <div className="palette-footer">
          <span>
            <kbd className="kbd-chip">↑</kbd> <kbd className="kbd-chip">↓</kbd> 选择
          </span>
          <span>
            <kbd className="kbd-chip">Enter</kbd> 打开 / 执行
          </span>
          <span>
            <kbd className="kbd-chip">Ctrl+Enter</kbd> 定位文件夹
          </span>
          <span style={{ marginLeft: "auto", color: "var(--ink-muted)" }}>
            支持直接粘贴网址收录
          </span>
        </div>
      </div>
    </div>
  );
};
