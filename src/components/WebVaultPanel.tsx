import React, { useEffect, useMemo, useState } from "react";
import {
  BookOpen,
  Check,
  ChevronDown,
  ChevronUp,
  Clock,
  Cpu,
  Edit3,
  ExternalLink,
  FileText,
  FolderOpen,
  Globe,
  Loader2,
  Plus,
  Puzzle,
  RefreshCw,
  Search,
  Sparkles,
  Tag,
  Trash2,
  X,
} from "lucide-react";
import type { SavedWebsite } from "../types";
import { api } from "../lib/api";

interface WebVaultPanelProps {
  liveStage: string | null;
  onNotify: (msg: string) => void;
}

export const WebVaultPanel: React.FC<WebVaultPanelProps> = ({ liveStage, onNotify }) => {
  const [items, setItems] = useState<SavedWebsite[]>([]);
  const [loading, setLoading] = useState(true);
  const [urlInput, setUrlInput] = useState("");
  const [noteInput, setNoteInput] = useState("");
  const [clipping, setClipping] = useState(false);
  const [reanalyzingId, setReanalyzingId] = useState<string | null>(null);

  const [searchQuery, setSearchQuery] = useState("");
  const [selectedCategory, setSelectedCategory] = useState<string>("全部");
  const [selectedType, setSelectedType] = useState<string>("全部");

  const [expandedIds, setExpandedIds] = useState<Record<string, boolean>>({});
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editNote, setEditNote] = useState("");
  const [editCategory, setEditCategory] = useState("");
  const [editTags, setEditTags] = useState("");
  const [savingEdit, setSavingEdit] = useState(false);
  const [extGuideOpen, setExtGuideOpen] = useState(false);
  const [extInfo, setExtInfo] = useState<{ endpoint: string; extension_dir: string } | null>(null);

  const loadList = async () => {
    setLoading(true);
    try {
      const data = await api.listSavedWebsites();
      setItems(data);
    } catch (e) {
      onNotify(`加载网页智库失败：${String(e)}`);
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    loadList();
    api
      .getBrowserExtensionInfo()
      .then((info) => setExtInfo({ endpoint: info.endpoint, extension_dir: info.extension_dir }))
      .catch(() => {});
    let unlisten: (() => void) | undefined;
    api
      .onWebClipped((saved) => {
        setItems((prev) => [saved, ...prev.filter((x) => x.id !== saved.id)]);
        onNotify(`浏览器插件已收录：${saved.title}`);
      })
      .then((fn) => {
        unlisten = fn;
      });
    return () => {
      unlisten?.();
    };
  }, []);

  const categories = useMemo(() => {
    const set = new Set<string>();
    items.forEach((it) => {
      if (it.category?.trim()) set.add(it.category.trim());
    });
    return ["全部", ...Array.from(set)];
  }, [items]);

  const siteTypes = useMemo(() => {
    const set = new Set<string>();
    items.forEach((it) => {
      if (it.site_type?.trim()) set.add(it.site_type.trim());
    });
    return ["全部", ...Array.from(set)];
  }, [items]);

  const searchHaystacks = useMemo(() => {
    const map = new Map<string, string>();
    for (const it of items) {
      map.set(
        it.id,
        [
          it.title,
          it.domain,
          it.summary,
          it.user_note,
          it.category,
          it.site_type,
          ...it.tags,
          ...it.key_points,
        ]
          .join("\n")
          .toLowerCase()
      );
    }
    return map;
  }, [items]);

  const filteredItems = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    return items.filter((it) => {
      if (selectedCategory !== "全部" && it.category !== selectedCategory) return false;
      if (selectedType !== "全部" && it.site_type !== selectedType) return false;
      if (!q) return true;
      return (searchHaystacks.get(it.id) || "").includes(q);
    });
  }, [items, searchHaystacks, searchQuery, selectedCategory, selectedType]);

  const aiAnalyzedCount = useMemo(
    () => items.filter((it) => it.ai_analyzed).length,
    [items]
  );

  const handleClip = async (e?: React.FormEvent) => {
    e?.preventDefault();
    const raw = urlInput.trim();
    if (!raw || clipping) return;
    setClipping(true);
    try {
      const saved = await api.clipWebsite(raw, noteInput);
      setItems((prev) => {
        const rest = prev.filter((x) => x.id !== saved.id);
        return [saved, ...rest];
      });
      setUrlInput("");
      setNoteInput("");
      onNotify(
        saved.ai_analyzed
          ? `已收录并完成 AI 识别：${saved.title}（${saved.site_type} · ${saved.category}）`
          : `已离线收录网页：${saved.title}（可稍后点击重新识别）`
      );
    } catch (err) {
      onNotify(`收录网页失败：${String(err)}`);
    } finally {
      setClipping(false);
    }
  };

  const handleReanalyze = async (item: SavedWebsite) => {
    if (reanalyzingId) return;
    setReanalyzingId(item.id);
    try {
      const updated = await api.reanalyzeWebsite(item.id);
      setItems((prev) => prev.map((x) => (x.id === updated.id ? updated : x)));
      onNotify(
        updated.ai_analyzed
          ? `已重新完成 AI 识别：${updated.title}`
          : `网页正文已刷新，但本地 AI 暂不可用：${updated.ai_error || "请检查 Ollama"}`
      );
    } catch (err) {
      onNotify(`重新识别失败：${String(err)}`);
    } finally {
      setReanalyzingId(null);
    }
  };

  const startEdit = (item: SavedWebsite) => {
    setEditingId(item.id);
    setEditNote(item.user_note || "");
    setEditCategory(item.category || "");
    setEditTags(item.tags.join(", "));
  };

  const cancelEdit = () => {
    setEditingId(null);
  };

  const saveEdit = async (id: string) => {
    setSavingEdit(true);
    try {
      const tagList = editTags
        .split(/[,，、\s]+/)
        .map((s) => s.trim().replace(/^#/, ""))
        .filter(Boolean);
      const updated = await api.updateWebsite(id, editNote, editCategory, tagList);
      setItems((prev) => prev.map((x) => (x.id === updated.id ? updated : x)));
      setEditingId(null);
      onNotify("已更新备注、分类与标签，并同步刷新 Obsidian 笔记");
    } catch (err) {
      onNotify(`保存修改失败：${String(err)}`);
    } finally {
      setSavingEdit(false);
    }
  };

  const handleDelete = async (item: SavedWebsite) => {
    try {
      const next = await api.deleteWebsite(item.id);
      setItems(next);
      onNotify(`已从网页智库移除：${item.title}`);
    } catch (err) {
      onNotify(`删除失败：${String(err)}`);
    }
  };

  const toggleExpand = (id: string) => {
    setExpandedIds((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  return (
    <div>
      <header className="page-header">
        <div>
          <div className="page-kicker">Web Intelligence Vault · Local AI Clipper</div>
          <h1 className="page-title">网页智库与内容识别</h1>
        </div>
        <div className="page-actions">
          <div className="web-stat-strip font-mono">
            <span>共收录 {items.length} 站</span>
            <span className="web-stat-sep">·</span>
            <span>AI 已识别 {aiAnalyzedCount}</span>
          </div>
          <button
            className="btn btn-sm"
            onClick={() => setExtGuideOpen((v) => !v)}
            title="安装 Edge / Chrome 网页智库浏览器插件"
          >
            <Puzzle size={13} />
            <span>Edge / Chrome 插件</span>
          </button>
          <button className="btn btn-sm" onClick={loadList} disabled={loading}>
            <RefreshCw size={13} />
            <span>刷新</span>
          </button>
        </div>
      </header>

      {extGuideOpen && (
        <section className="card" style={{ marginBottom: 16, borderColor: "var(--seal-red)" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 8 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <Puzzle size={16} color="var(--seal-red)" />
              <strong className="font-serif" style={{ fontSize: 15 }}>
                Edge / Chrome 网页智库插件（小白 3 步零配置安装）
              </strong>
            </div>
            <button className="btn btn-ghost btn-sm" onClick={() => setExtGuideOpen(false)}>
              <X size={14} />
            </button>
          </div>
          <div style={{ fontSize: 13, color: "var(--ink-secondary)", lineHeight: 1.75 }}>
            <div>1. 点击下方按钮打开 <code>browser-extension</code> 插件文件夹。</div>
            <div>
              2. 在 Edge 地址栏打开 <code>edge://extensions</code>（Chrome 打开 <code>chrome://extensions</code>），开启<strong>「开发人员模式」</strong>。
            </div>
            <div>
              3. 点击<strong>「加载解压缩的扩展」</strong>并选中该文件夹即可。本机桥接服务已自动运行于 <code>{extInfo?.endpoint || "127.0.0.1:41937"}</code>，支持一键收藏、右键秒存、快捷键 <code>Alt+Shift+S</code> 与查智库。
            </div>
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 10, marginTop: 12, flexWrap: "wrap" }}>
            <button
              className="btn btn-primary btn-sm"
              onClick={async () => {
                try {
                  const dir = await api.openBrowserExtensionFolder();
                  onNotify(`已打开插件文件夹：${dir}`);
                } catch (e) {
                  onNotify(`打开插件文件夹失败：${String(e)}`);
                }
              }}
            >
              <FolderOpen size={13} />
              <span>打开插件文件夹</span>
            </button>
            {extInfo?.extension_dir && (
              <span className="font-mono" style={{ fontSize: 11.5, color: "var(--ink-muted)" }}>
                {extInfo.extension_dir}
              </span>
            )}
          </div>
        </section>
      )}

      {/* Capture Form Card */}
      <section className="card web-capture-card">
        <div className="web-capture-head">
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <Globe size={17} color="var(--seal-red)" />
            <h2 className="font-serif" style={{ fontSize: 18 }}>
              加入新网站 · 自动抓取与本地 AI 深度识别
            </h2>
          </div>
          <span className="form-hint" style={{ margin: 0 }}>
            自动提取正文、识别类型与核心要点，并同步生成 Obsidian Markdown 笔记
          </span>
        </div>

        <form onSubmit={handleClip} className="web-capture-form">
          <div className="web-capture-row">
            <input
              className="text-input font-mono web-url-input"
              placeholder="粘贴任意网站链接，例如 github.com/owner/repo 或技术文档、文章、工具站地址..."
              value={urlInput}
              onChange={(e) => setUrlInput(e.target.value)}
              disabled={clipping}
            />
            <button
              type="submit"
              className="btn btn-primary"
              disabled={clipping || !urlInput.trim()}
            >
              {clipping ? <Loader2 size={15} className="spin-icon" /> : <Plus size={15} />}
              <span>{clipping ? "抓取与识别中..." : "加入并智能识别"}</span>
            </button>
          </div>
          <input
            className="text-input"
            placeholder="个人备注（选填，例如：准备复现的框架 / 论文参考 / 面试高频题）"
            value={noteInput}
            onChange={(e) => setNoteInput(e.target.value)}
            disabled={clipping}
          />
        </form>

        {(clipping || reanalyzingId) && (
          <div className="web-stage-banner">
            <Sparkles size={14} color="var(--seal-red)" />
            <span>{liveStage || "正在抓取网页内容并调用本地 Ollama 模型进行结构化识别..."}</span>
          </div>
        )}
      </section>

      {/* Search & Filter Toolbar */}
      <div className="web-toolbar">
        <div className="web-search-box">
          <Search size={14} color="var(--ink-muted)" />
          <input
            className="web-search-input"
            placeholder="搜索标题、域名、摘要、核心要点、标签或个人备注..."
            value={searchQuery}
            onChange={(e) => setSearchQuery(e.target.value)}
          />
          {searchQuery && (
            <button
              className="btn btn-ghost btn-sm"
              style={{ padding: "2px 4px" }}
              onClick={() => setSearchQuery("")}
            >
              <X size={13} />
            </button>
          )}
        </div>

        <div className="web-filter-row">
          <span className="web-filter-label">分类</span>
          {categories.map((cat) => (
            <button
              key={cat}
              className={`filter-pill ${selectedCategory === cat ? "active" : ""}`}
              onClick={() => setSelectedCategory(cat)}
            >
              {cat}
            </button>
          ))}
        </div>

        {siteTypes.length > 2 && (
          <div className="web-filter-row">
            <span className="web-filter-label">类型</span>
            {siteTypes.map((st) => (
              <button
                key={st}
                className={`filter-pill ${selectedType === st ? "active" : ""}`}
                onClick={() => setSelectedType(st)}
              >
                {st}
              </button>
            ))}
          </div>
        )}
      </div>

      {/* Saved Websites List */}
      {loading ? (
        <div className="card empty-state">正在读取本地网页智库...</div>
      ) : filteredItems.length === 0 ? (
        <div className="card empty-state">
          <Globe size={28} color="var(--ink-muted)" style={{ marginBottom: 8 }} />
          <div style={{ fontWeight: 600, marginBottom: 4 }}>
            {items.length === 0 ? "尚未收录任何网站" : "没有符合当前筛选条件的网站"}
          </div>
          <div style={{ fontSize: 13, color: "var(--ink-secondary)" }}>
            {items.length === 0
              ? "在上方粘贴任意网址，FolioMind 将自动提取正文、识别站点类型与核心要点，并写入你的 Obsidian 知识图谱。"
              : "尝试清空搜索词或切换「全部」分类查看。"}
          </div>
        </div>
      ) : (
        <div className="web-list">
          {filteredItems.map((item) => {
            const isExpanded = !!expandedIds[item.id];
            const isEditing = editingId === item.id;
            const isReanalyzing = reanalyzingId === item.id;

            return (
              <article key={item.id} className="card web-item-card">
                <div className="web-item-header">
                  <div className="web-item-title-wrap">
                    <div className="web-favicon-box">
                      {item.favicon_url ? (
                        <img
                          src={item.favicon_url}
                          alt=""
                          width={16}
                          height={16}
                          onError={(e) => {
                            (e.currentTarget as HTMLImageElement).style.display = "none";
                          }}
                        />
                      ) : (
                        <Globe size={14} color="var(--ink-muted)" />
                      )}
                    </div>
                    <div style={{ minWidth: 0, flex: 1 }}>
                      <div className="web-item-title-row">
                        <h3 className="web-item-title">{item.title}</h3>
                        <span className="pill pill-type">{item.site_type}</span>
                        <span className="pill pill-cat">{item.category}</span>
                        {item.ai_analyzed ? (
                          <span className="pill pill-ai" title={`识别模型：${item.ai_model}`}>
                            <Cpu size={11} />
                            <span>AI 已识别</span>
                          </span>
                        ) : (
                          <span
                            className="pill pill-offline"
                            title={item.ai_error || "离线保存，可点击重新识别"}
                          >
                            离线摘要
                          </span>
                        )}
                      </div>
                      <div className="web-item-meta font-mono">
                        <span>{item.domain}</span>
                        <span>·</span>
                        <span>
                          <Clock size={11} style={{ verticalAlign: "-1px", marginRight: 3 }} />
                          约 {item.reading_minutes} 分钟（{item.word_count} 字）
                        </span>
                        <span>·</span>
                        <span>收录于 {item.saved_at}</span>
                      </div>
                    </div>
                  </div>

                  <div className="web-item-actions">
                    <button
                      className="btn btn-sm"
                      onClick={() => api.openPath(item.final_url)}
                      title="在默认浏览器打开原文"
                    >
                      <ExternalLink size={13} />
                      <span>访问</span>
                    </button>
                    {item.markdown_path && (
                      <button
                        className="btn btn-sm"
                        onClick={() => api.openPath(item.markdown_path!)}
                        title="打开同步生成的 Obsidian 笔记"
                      >
                        <FileText size={13} />
                        <span>笔记</span>
                      </button>
                    )}
                    <button
                      className="btn btn-sm"
                      onClick={() => handleReanalyze(item)}
                      disabled={!!reanalyzingId}
                      title="重新抓取网页并用本地 AI 识别内容"
                    >
                      {isReanalyzing ? (
                        <Loader2 size={13} className="spin-icon" />
                      ) : (
                        <Sparkles size={13} />
                      )}
                      <span>{isReanalyzing ? "识别中" : "重识"}</span>
                    </button>
                    <button
                      className="btn btn-ghost btn-sm"
                      onClick={() => (isEditing ? cancelEdit() : startEdit(item))}
                      title="编辑备注、分类与标签"
                    >
                      <Edit3 size={13} />
                    </button>
                    <button
                      className="btn btn-ghost btn-sm"
                      onClick={() => handleDelete(item)}
                      title="删除此收藏"
                    >
                      <Trash2 size={13} color="var(--seal-red)" />
                    </button>
                  </div>
                </div>

                {/* AI Summary */}
                <p className="web-item-summary">{item.summary}</p>

                {/* Key Points */}
                {item.key_points.length > 0 && (
                  <ul className="web-keypoints">
                    {item.key_points.map((pt, idx) => (
                      <li key={idx}>{pt}</li>
                    ))}
                  </ul>
                )}

                {/* User Note */}
                {!isEditing && item.user_note && (
                  <div className="web-user-note">
                    <BookOpen size={13} color="var(--brass)" style={{ flexShrink: 0, marginTop: 2 }} />
                    <span>{item.user_note}</span>
                  </div>
                )}

                {/* Inline Metadata Editor */}
                {isEditing && (
                  <div className="web-edit-box">
                    <div className="grid-2">
                      <div className="form-group" style={{ marginBottom: 8 }}>
                        <label className="form-label">知识分类</label>
                        <input
                          className="text-input"
                          value={editCategory}
                          onChange={(e) => setEditCategory(e.target.value)}
                        />
                      </div>
                      <div className="form-group" style={{ marginBottom: 8 }}>
                        <label className="form-label">标签（逗号或空格分隔）</label>
                        <input
                          className="text-input"
                          value={editTags}
                          onChange={(e) => setEditTags(e.target.value)}
                        />
                      </div>
                    </div>
                    <div className="form-group" style={{ marginBottom: 10 }}>
                      <label className="form-label">个人备注</label>
                      <input
                        className="text-input"
                        value={editNote}
                        onChange={(e) => setEditNote(e.target.value)}
                      />
                    </div>
                    <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
                      <button className="btn btn-sm" onClick={cancelEdit} disabled={savingEdit}>
                        取消
                      </button>
                      <button
                        className="btn btn-primary btn-sm"
                        onClick={() => saveEdit(item.id)}
                        disabled={savingEdit}
                      >
                        <Check size={13} />
                        <span>{savingEdit ? "保存中..." : "保存修改"}</span>
                      </button>
                    </div>
                  </div>
                )}

                {/* Footer: Tags + Expand Excerpt */}
                <div className="web-item-footer">
                  <div className="web-tags">
                    {item.tags.map((tag, idx) => (
                      <span key={idx} className="web-tag">
                        <Tag size={10} />
                        <span>{tag}</span>
                      </span>
                    ))}
                  </div>

                  {item.content_excerpt && (
                    <button
                      className="btn btn-ghost btn-sm"
                      onClick={() => toggleExpand(item.id)}
                    >
                      {isExpanded ? <ChevronUp size={13} /> : <ChevronDown size={13} />}
                      <span>{isExpanded ? "收起正文摘录" : "查看提取正文"}</span>
                    </button>
                  )}
                </div>

                {isExpanded && item.content_excerpt && (
                  <div className="web-excerpt-box">
                    <div className="web-excerpt-label">提取的网页正文摘录（用于本地 AI 识别）</div>
                    <pre className="web-excerpt-text">{item.content_excerpt}</pre>
                  </div>
                )}
              </article>
            );
          })}
        </div>
      )}
    </div>
  );
};
