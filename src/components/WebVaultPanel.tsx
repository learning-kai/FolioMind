import React, { useEffect, useMemo, useState } from "react";
import {
  BookOpen,
  Check,
  ChevronDown,
  ChevronUp,
  Clock,
  Cloud,
  CloudOff,
  Cpu,
  Edit3,
  ExternalLink,
  Eye,
  EyeOff,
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
import type { AppConfig, SavedWebsite, WebDavSyncStatus } from "../types";
import { api } from "../lib/api";
import { fuzzyScoreCjk } from "../lib/fuzzy";
import { HighlightText } from "./HighlightText";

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
  const [runningJobIds, setRunningJobIds] = useState<string[]>([]);

  const [searchQuery, setSearchQuery] = useState("");
  const [debouncedSearch, setDebouncedSearch] = useState("");
  const [selectedCategory, setSelectedCategory] = useState<string>("全部");
  const [selectedType, setSelectedType] = useState<string>("全部");

  useEffect(() => {
    if (!searchQuery.trim()) {
      setDebouncedSearch("");
      return;
    }
    const timer = window.setTimeout(() => setDebouncedSearch(searchQuery), 100);
    return () => window.clearTimeout(timer);
  }, [searchQuery]);

  const [expandedIds, setExpandedIds] = useState<Record<string, boolean>>({});
  const [editingId, setEditingId] = useState<string | null>(null);
  const [editNote, setEditNote] = useState("");
  const [editCategory, setEditCategory] = useState("");
  const [editTags, setEditTags] = useState("");
  const [savingEdit, setSavingEdit] = useState(false);
  const [extGuideOpen, setExtGuideOpen] = useState(false);
  const [extInfo, setExtInfo] = useState<{ endpoint: string; extension_dir: string } | null>(null);

  // WebDAV Cloud Sync state
  const [syncPanelOpen, setSyncPanelOpen] = useState(false);
  const [syncStatus, setSyncStatus] = useState<WebDavSyncStatus | null>(null);
  const [cfgCache, setCfgCache] = useState<AppConfig | null>(null);
  const [davEnabled, setDavEnabled] = useState(false);
  const [davAutoSync, setDavAutoSync] = useState(true);
  const [davUrl, setDavUrl] = useState("");
  const [davUser, setDavUser] = useState("");
  const [davPass, setDavPass] = useState("");
  const [showDavPass, setShowDavPass] = useState(false);
  const [davTesting, setDavTesting] = useState(false);
  const [davSyncing, setDavSyncing] = useState(false);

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
    api
      .getConfig()
      .then((cfg) => {
        setCfgCache(cfg);
        setDavEnabled(Boolean(cfg.webdav_enabled));
        setDavAutoSync(cfg.webdav_auto_sync !== false);
        setDavUrl(cfg.webdav_url || "");
        setDavUser(cfg.webdav_username || "");
        setDavPass(cfg.webdav_password || "");
      })
      .catch(() => {});
    api
      .getWebDavSyncStatus()
      .then(setSyncStatus)
      .catch(() => {});
    api
      .getWebBackgroundJobs()
      .then(setRunningJobIds)
      .catch(() => {});

    let unlistenClip: (() => void) | undefined;
    let unlistenJobs: (() => void) | undefined;
    let unlistenSync: (() => void) | undefined;
    let unlistenUpdated: (() => void) | undefined;
    api
      .onWebClipped((saved) => {
        setItems((prev) => {
          const exists = prev.some((x) => x.id === saved.id);
          return exists
            ? prev.map((x) => (x.id === saved.id ? saved : x))
            : [saved, ...prev];
        });
      })
      .then((fn) => {
        unlistenClip = fn;
      });
    api
      .onWebJobs((ids) => {
        setRunningJobIds(ids);
      })
      .then((fn) => {
        unlistenJobs = fn;
      });
    api
      .onWebSyncStatus((st) => {
        setSyncStatus(st);
      })
      .then((fn) => {
        unlistenSync = fn;
      });
    api
      .onWebVaultUpdated(() => {
        loadList();
      })
      .then((fn) => {
        unlistenUpdated = fn;
      });
    return () => {
      unlistenClip?.();
      unlistenJobs?.();
      unlistenSync?.();
      unlistenUpdated?.();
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
          it.site_positioning || "",
          it.target_audience || "",
          it.pricing_model || "",
          it.user_note,
          it.category,
          it.site_type,
          ...(it.core_features || []),
          ...(it.use_cases || []),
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
    const rawQ = debouncedSearch.trim();
    const tokens = rawQ.toLowerCase().split(/\s+/).filter(Boolean);
    const scored: Array<{ it: SavedWebsite; score: number }> = [];
    for (const it of items) {
      if (selectedCategory !== "全部" && it.category !== selectedCategory) continue;
      if (selectedType !== "全部" && it.site_type !== selectedType) continue;
      if (tokens.length === 0) {
        scored.push({ it, score: 0 });
        continue;
      }
      const hay = searchHaystacks.get(it.id) || "";
      const exactAll = tokens.every((tk) => hay.includes(tk));
      const fuzzy = exactAll ? 1.0 : fuzzyScoreCjk(rawQ, hay);
      if (!exactAll && fuzzy <= 0) continue;
      let s = Math.round(fuzzy * 60);
      const titleL = (it.title || "").toLowerCase();
      const posL = (it.site_positioning || "").toLowerCase();
      const domL = (it.domain || "").toLowerCase();
      const catL = (it.category || "").toLowerCase();
      const tagL = [...it.tags, ...(it.core_features || [])].join(" ").toLowerCase();
      for (const tk of tokens) {
        if (titleL.includes(tk)) s += 50;
        if (posL.includes(tk)) s += 35;
        if (tagL.includes(tk)) s += 25;
        if (domL.includes(tk) || catL.includes(tk)) s += 20;
      }
      if (fuzzyScoreCjk(rawQ, titleL) >= 0.6) s += 45;
      scored.push({ it, score: s });
    }
    if (tokens.length === 0) return scored.map((x) => x.it);
    return scored.sort((a, b) => b.score - a.score).map((x) => x.it);
  }, [items, searchHaystacks, debouncedSearch, selectedCategory, selectedType]);

  const aiAnalyzedCount = useMemo(
    () => items.filter((it) => it.ai_analyzed).length,
    [items]
  );

  const legacyItemIds = useMemo(
    () =>
      items
        .filter((it) => !it.ai_analyzed || !it.site_positioning?.trim())
        .map((it) => it.id),
    [items]
  );

  const handleBatchUpgradeLegacy = async () => {
    if (legacyItemIds.length === 0) return;
    try {
      const queued = await api.queueBatchReanalyze(legacyItemIds);
      onNotify(`已将 ${queued} 条旧版/未识别网页送入后台队列，可自由操作或切换页面`);
    } catch (err) {
      onNotify(`提交批量补全失败：${String(err)}`);
    }
  };

  const handleCancelJobs = async () => {
    try {
      await api.cancelWebBackgroundJobs();
      setRunningJobIds([]);
      onNotify("已停止剩余后台识别队列");
    } catch (err) {
      onNotify(`停止队列失败：${String(err)}`);
    }
  };

  const handleClip = async (e?: React.FormEvent) => {
    e?.preventDefault();
    const raw = urlInput.trim();
    if (!raw || clipping) return;
    setClipping(true);
    try {
      await api.queueClipWebsite(raw, noteInput);
      setUrlInput("");
      setNoteInput("");
      onNotify("已加入后台识别队列，可继续收藏或自由切换页面");
    } catch (err) {
      onNotify(`网址格式有误或入队失败：${String(err)}`);
    } finally {
      setClipping(false);
    }
  };

  const handleReanalyze = async (item: SavedWebsite) => {
    if (runningJobIds.includes(item.id)) return;
    setRunningJobIds((prev) => (prev.includes(item.id) ? prev : [...prev, item.id]));
    try {
      await api.queueReanalyzeWebsite(item.id);
      onNotify(`「${item.title}」已在后台重新探测与识别，无需等待`);
    } catch (err) {
      setRunningJobIds((prev) => prev.filter((x) => x !== item.id));
      onNotify(`提交后台重识失败：${String(err)}`);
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

  const handleSaveAndTestWebDav = async () => {
    if (!davUrl.trim() || !davUser.trim() || !davPass.trim()) {
      onNotify("请先填写完整的 WebDAV 地址、账号与应用密码");
      return;
    }
    setDavTesting(true);
    try {
      const testMsg = await api.testWebDavConnection(davUrl.trim(), davUser.trim(), davPass.trim());
      const baseCfg = cfgCache || (await api.getConfig());
      const nextCfg: AppConfig = {
        ...baseCfg,
        webdav_enabled: true,
        webdav_auto_sync: davAutoSync,
        webdav_url: davUrl.trim(),
        webdav_username: davUser.trim(),
        webdav_password: davPass.trim(),
      };
      const saved = await api.saveConfig(nextCfg);
      setCfgCache(saved);
      setDavEnabled(true);
      onNotify(testMsg);
      setDavSyncing(true);
      try {
        const st = await api.syncWebVaultNow();
        setSyncStatus(st);
        onNotify(st.last_message);
      } finally {
        setDavSyncing(false);
      }
    } catch (e) {
      onNotify(`WebDAV 连接失败：${String(e)}`);
    } finally {
      setDavTesting(false);
    }
  };

  const handleToggleWebDavEnabled = async (nextEnabled: boolean) => {
    setDavEnabled(nextEnabled);
    try {
      const baseCfg = cfgCache || (await api.getConfig());
      const saved = await api.saveConfig({
        ...baseCfg,
        webdav_enabled: nextEnabled,
        webdav_auto_sync: davAutoSync,
        webdav_url: davUrl.trim(),
        webdav_username: davUser.trim(),
        webdav_password: davPass.trim(),
      });
      setCfgCache(saved);
      const st = await api.getWebDavSyncStatus();
      setSyncStatus(st);
      onNotify(nextEnabled ? "已开启 WebDAV 云端自动双向同步" : "已暂停 WebDAV 云端同步");
    } catch (e) {
      onNotify(`保存同步开关失败：${String(e)}`);
    }
  };

  const handleSyncNow = async () => {
    if (davSyncing) return;
    setDavSyncing(true);
    try {
      const st = await api.syncWebVaultNow();
      setSyncStatus(st);
      await loadList();
      onNotify(st.last_message);
    } catch (e) {
      onNotify(`云端同步失败：${String(e)}`);
    } finally {
      setDavSyncing(false);
    }
  };

  const syncPillLabel = (() => {
    if (davSyncing || syncStatus?.state === "syncing") return "云端同步中...";
    if (syncStatus?.enabled && syncStatus?.configured) {
      return syncStatus.state === "error" ? "云端同步异常" : "WebDAV 已同步";
    }
    return "云端同步";
  })();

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
            onClick={() => {
              setSyncPanelOpen((v) => !v);
              setExtGuideOpen(false);
            }}
            title="配置 WebDAV 全自动双向云端同步（坚果云 / Alist / NAS）"
          >
            {davSyncing || syncStatus?.state === "syncing" ? (
              <Loader2 size={13} className="spin-icon" />
            ) : syncStatus?.enabled && syncStatus?.configured ? (
              <Cloud size={13} color="var(--seal-red)" />
            ) : (
              <CloudOff size={13} />
            )}
            <span>{syncPillLabel}</span>
          </button>
          <button
            className="btn btn-sm"
            onClick={() => {
              setExtGuideOpen((v) => !v);
              setSyncPanelOpen(false);
            }}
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

      {syncPanelOpen && (
        <section className="card" style={{ marginBottom: 16, borderColor: "var(--seal-red)" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 10 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <Cloud size={16} color="var(--seal-red)" />
              <strong className="font-serif" style={{ fontSize: 15 }}>
                WebDAV 全自动双向云端同步（坚果云 / Alist / Nextcloud / NAS 通用）
              </strong>
            </div>
            <button className="btn btn-ghost btn-sm" onClick={() => setSyncPanelOpen(false)}>
              <X size={14} />
            </button>
          </div>

          <div style={{ fontSize: 12, color: "var(--ink-muted)", marginBottom: 10 }}>
            支持任意标准 WebDAV 目录（例如坚果云「安全选项 → 第三方应用管理」生成的应用密码、Alist 或群晖 NAS），自动按修改时间增量合并与同步删除，绝不互相覆盖。
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1.6fr 1fr 1fr", gap: 8, marginBottom: 10 }}>
            <input
              className="text-input font-mono"
              placeholder="WebDAV 目录地址（以 https:// 开头，末尾可加 /FolioMind/）"
              value={davUrl}
              onChange={(e) => setDavUrl(e.target.value)}
            />
            <input
              className="text-input"
              placeholder="账号 / 邮箱"
              value={davUser}
              onChange={(e) => setDavUser(e.target.value)}
            />
            <div style={{ position: "relative", display: "flex", alignItems: "center" }}>
              <input
                className="text-input"
                style={{ width: "100%", paddingRight: 30 }}
                type={showDavPass ? "text" : "password"}
                placeholder="应用密码（非登录密码）"
                value={davPass}
                onChange={(e) => setDavPass(e.target.value)}
              />
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                style={{ position: "absolute", right: 2, padding: "2px 6px" }}
                onClick={() => setShowDavPass((v) => !v)}
                title={showDavPass ? "隐藏密码" : "显示密码"}
              >
                {showDavPass ? <EyeOff size={13} /> : <Eye size={13} />}
              </button>
            </div>
          </div>

          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 10, flexWrap: "wrap" }}>
            <div style={{ display: "flex", alignItems: "center", gap: 14, fontSize: 12.5 }}>
              <label style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
                <input
                  type="checkbox"
                  checked={davEnabled}
                  onChange={(e) => handleToggleWebDavEnabled(e.target.checked)}
                />
                <span>启用云端同步</span>
              </label>
              <label style={{ display: "inline-flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
                <input
                  type="checkbox"
                  checked={davAutoSync}
                  onChange={(e) => setDavAutoSync(e.target.checked)}
                />
                <span>全自动双向同步（启动自动拉取 + 收藏/修改/删除自动上云）</span>
              </label>
            </div>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              {davEnabled && syncStatus?.configured && (
                <button
                  type="button"
                  className="btn btn-sm"
                  onClick={handleSyncNow}
                  disabled={davSyncing || davTesting}
                >
                  {davSyncing ? <Loader2 size={13} className="spin-icon" /> : <RefreshCw size={13} />}
                  <span>立即双向同步</span>
                </button>
              )}
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={handleSaveAndTestWebDav}
                disabled={davTesting || davSyncing}
              >
                {davTesting ? <Loader2 size={13} className="spin-icon" /> : <Check size={13} />}
                <span>{davTesting ? "测试连接中..." : "测试连接并开启同步"}</span>
              </button>
            </div>
          </div>

          {syncStatus?.last_message && (
            <div style={{ marginTop: 8, fontSize: 12, color: syncStatus.state === "error" ? "var(--seal-red)" : "var(--ink-muted)" }}>
              状态：{syncStatus.last_message}
              {syncStatus.last_sync_at ? `（上次同步：${syncStatus.last_sync_at}）` : ""}
            </div>
          )}

          {davUrl.trim() && davUser.trim() && davPass.trim() && (
            <div
              style={{
                marginTop: 12,
                padding: "10px 12px",
                borderRadius: 8,
                background: "rgba(184, 59, 40, 0.04)",
                border: "1px dashed rgba(184, 59, 40, 0.28)",
                fontSize: 12.5,
                lineHeight: 1.7,
              }}
            >
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, flexWrap: "wrap", marginBottom: 4 }}>
                <strong style={{ color: "var(--seal-red)" }}>
                  📱 iPhone 快捷指令一键分享（Safari / 微信 / 知乎 / 小红书通用）
                </strong>
                <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      const cleanBase = davUrl.trim().replace(/\/+$/, "");
                      navigator.clipboard?.writeText(`${cleanBase}/inbox_clips/clip-`);
                      onNotify("已复制 iPhone 上传地址前缀（末尾拼上当前日期时间戳 + .json 即可）");
                    }}
                  >
                    复制收件箱地址前缀
                  </button>
                  <button
                    type="button"
                    className="btn btn-sm"
                    onClick={() => {
                      const raw = `${davUser.trim()}:${davPass.trim()}`;
                      const bytes = new TextEncoder().encode(raw);
                      let bin = "";
                      bytes.forEach((b) => {
                        bin += String.fromCharCode(b);
                      });
                      const authVal = `Basic ${btoa(bin)}`;
                      navigator.clipboard?.writeText(authVal);
                      onNotify("已复制 Authorization 请求头（直接粘贴到 iPhone 快捷指令）");
                    }}
                  >
                    复制 Authorization 头
                  </button>
                </div>
              </div>
              <div style={{ color: "var(--ink-secondary)" }}>
                电脑开启后每 90 秒自动拉取 <code>inbox_clips/</code>，收到网址自动走「后台全站 AI 提炼 + 知识文章归档 Obsidian」全流程；收到纯文字笔记自动存入收件箱 Markdown。
              </div>
            </div>
          )}
        </section>
      )}

      {extGuideOpen && (
        <section className="card" style={{ marginBottom: 16, borderColor: "var(--seal-red)" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 10 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <Puzzle size={16} color="var(--seal-red)" />
              <strong className="font-serif" style={{ fontSize: 15 }}>
                Edge / Chrome 网页智库插件（新手 3 步安装 · 拖拽即用）
              </strong>
            </div>
            <button className="btn btn-ghost btn-sm" onClick={() => setExtGuideOpen(false)}>
              <X size={14} />
            </button>
          </div>

          <div
            style={{
              display: "grid",
              gridTemplateColumns: "repeat(auto-fit, minmax(240px, 1fr))",
              gap: 10,
              fontSize: 12.5,
              color: "var(--ink-secondary)",
              lineHeight: 1.65,
            }}
          >
            <div
              style={{
                padding: "10px 12px",
                borderRadius: 10,
                background: "var(--bg-subtle, rgba(0,0,0,0.025))",
                border: "1px solid var(--border-subtle, rgba(0,0,0,0.07))",
              }}
            >
              <div style={{ fontWeight: 600, color: "var(--ink-primary)", marginBottom: 4 }}>
                ① 打开浏览器扩展页
              </div>
              <div>
                点下方按钮复制地址，粘贴到浏览器地址栏回车，打开页面右上角的<strong>「开发人员模式」</strong>。
              </div>
              <div style={{ display: "flex", gap: 6, marginTop: 8, flexWrap: "wrap" }}>
                <button
                  className="btn btn-ghost btn-sm"
                  style={{ fontSize: 11.5, padding: "3px 8px" }}
                  onClick={async () => {
                    try {
                      await navigator.clipboard.writeText("edge://extensions");
                      onNotify("已复制 edge://extensions，粘贴到 Edge 地址栏回车即可");
                    } catch {
                      onNotify("请手动在 Edge 地址栏输入 edge://extensions");
                    }
                  }}
                >
                  复制 Edge 扩展页地址
                </button>
                <button
                  className="btn btn-ghost btn-sm"
                  style={{ fontSize: 11.5, padding: "3px 8px" }}
                  onClick={async () => {
                    try {
                      await navigator.clipboard.writeText("chrome://extensions");
                      onNotify("已复制 chrome://extensions，粘贴到 Chrome 地址栏回车即可");
                    } catch {
                      onNotify("请手动在 Chrome 地址栏输入 chrome://extensions");
                    }
                  }}
                >
                  复制 Chrome 扩展页地址
                </button>
              </div>
            </div>

            <div
              style={{
                padding: "10px 12px",
                borderRadius: 10,
                background: "var(--bg-subtle, rgba(0,0,0,0.025))",
                border: "1px solid var(--border-subtle, rgba(0,0,0,0.07))",
              }}
            >
              <div style={{ fontWeight: 600, color: "var(--ink-primary)", marginBottom: 4 }}>
                ② 把插件文件夹直接拖进去
              </div>
              <div>
                打开下方文件夹后，<strong>直接把整个 <code>browser-extension</code> 文件夹拖进扩展页空白处</strong>即完成安装（或点「加载解压缩的扩展」粘贴路径）。
              </div>
              <div style={{ display: "flex", gap: 6, marginTop: 8, flexWrap: "wrap" }}>
                <button
                  className="btn btn-primary btn-sm"
                  style={{ fontSize: 11.5, padding: "3px 10px" }}
                  onClick={async () => {
                    try {
                      const dir = await api.openBrowserExtensionFolder();
                      onNotify(`已打开插件文件夹：${dir}`);
                    } catch (e) {
                      onNotify(`打开插件文件夹失败：${String(e)}`);
                    }
                  }}
                >
                  <FolderOpen size={12} />
                  <span>打开插件文件夹</span>
                </button>
                {extInfo?.extension_dir && (
                  <button
                    className="btn btn-ghost btn-sm"
                    style={{ fontSize: 11.5, padding: "3px 8px" }}
                    onClick={async () => {
                      try {
                        await navigator.clipboard.writeText(extInfo.extension_dir);
                        onNotify("已复制插件文件夹路径，可在「加载解压缩的扩展」里直接粘贴");
                      } catch {
                        onNotify(`插件路径：${extInfo.extension_dir}`);
                      }
                    }}
                  >
                    复制路径
                  </button>
                )}
              </div>
            </div>

            <div
              style={{
                padding: "10px 12px",
                borderRadius: 10,
                background: "var(--bg-subtle, rgba(0,0,0,0.025))",
                border: "1px solid var(--border-subtle, rgba(0,0,0,0.07))",
              }}
            >
              <div style={{ fontWeight: 600, color: "var(--ink-primary)", marginBottom: 4 }}>
                ③ 固定图标 & 后续一键升级
              </div>
              <div>
                在浏览器右上角拼图图标里把<strong>「智匣」固定到工具栏</strong>，按 <code>Alt+Shift+S</code> 随时秒存。
                以后若提示插件有新版，<strong>不用卸载重装</strong>，在扩展页点一下智匣卡片上的<strong>「重新加载」</strong>即可完成升级。
              </div>
            </div>
          </div>

          {extInfo?.extension_dir && (
            <div
              className="font-mono"
              style={{ fontSize: 11, color: "var(--ink-muted)", marginTop: 8, wordBreak: "break-all" }}
            >
              插件目录：{extInfo.extension_dir} · 本地桥接：{extInfo?.endpoint || "127.0.0.1:41937"}
            </div>
          )}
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

        {(clipping || runningJobIds.length > 0) && (
          <div className="web-stage-banner" style={{ justifyContent: "space-between" }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8, minWidth: 0 }}>
              <Loader2 size={14} color="var(--seal-red)" className="spin-icon" />
              <span>
                {runningJobIds.length > 0
                  ? `后台任务运行中（${runningJobIds.length} 项，可继续操作或自由切换页面）· ${
                      liveStage || "正在抓取与 AI 深度识别..."
                    }`
                  : liveStage || "正在提交后台任务..."}
              </span>
            </div>
            {runningJobIds.length > 0 && (
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                style={{ flexShrink: 0, color: "var(--seal-red)" }}
                onClick={handleCancelJobs}
              >
                停止队列
              </button>
            )}
          </div>
        )}
      </section>

      {/* Search & Filter Toolbar */}
      <div className="web-toolbar">
        <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
        <div className="web-search-box" style={{ flex: 1, minWidth: 220 }}>
          <Search size={14} color="var(--ink-muted)" />
          <input
            className="web-search-input"
            placeholder="支持多关键词空格搜索（如：vpn 机场 / rust 工具）..."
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
        {legacyItemIds.length > 0 && (
          <button
            type="button"
            className="btn btn-sm"
            onClick={handleBatchUpgradeLegacy}
            title="将所有尚未补全全站多维认知或离线保存的网页一键送入后台队列"
          >
            <Sparkles size={13} color="var(--seal-red)" />
            <span>一键后台补全旧卡片 ({legacyItemIds.length})</span>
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
            const isReanalyzing = runningJobIds.includes(item.id);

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
                        <h3 className="web-item-title"><HighlightText text={item.title} query={debouncedSearch} /></h3>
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
                      disabled={isReanalyzing}
                      title="点击后立即转入后台重新探测与识别，可继续操作其他卡片或切换页面"
                    >
                      {isReanalyzing ? (
                        <Loader2 size={13} className="spin-icon" />
                      ) : (
                        <Sparkles size={13} />
                      )}
                      <span>{isReanalyzing ? "后台重识中" : "重识"}</span>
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

                {/* Whole-Site Multi-Faceted Understanding */}
                {(item.site_positioning ||
                  (item.core_features && item.core_features.length > 0) ||
                  item.target_audience ||
                  item.pricing_model ||
                  (item.use_cases && item.use_cases.length > 0)) && (
                  <div
                    style={{
                      background: "rgba(184, 59, 40, 0.04)",
                      border: "1px solid rgba(184, 59, 40, 0.14)",
                      borderRadius: 8,
                      padding: "10px 12px",
                      marginBottom: 10,
                      display: "flex",
                      flexDirection: "column",
                      gap: 7,
                    }}
                  >
                    <div
                      style={{
                        display: "flex",
                        flexWrap: "wrap",
                        alignItems: "center",
                        gap: 6,
                        fontSize: 12,
                      }}
                    >
                      <span
                        style={{
                          fontWeight: 700,
                          color: "var(--seal-red)",
                          letterSpacing: "0.02em",
                        }}
                      >
                        全站多维认知
                      </span>
                      {item.target_audience && (
                        <span
                          className="pill"
                          style={{
                            background: "rgba(44, 42, 38, 0.06)",
                            color: "var(--ink-primary)",
                          }}
                        >
                          面向：{item.target_audience}
                        </span>
                      )}
                      {item.pricing_model && (
                        <span
                          className="pill"
                          style={{
                            background: "rgba(162, 123, 56, 0.12)",
                            color: "var(--brass)",
                          }}
                        >
                          模式：{item.pricing_model}
                        </span>
                      )}
                      {item.explored_pages && item.explored_pages.length > 0 && (
                        <span
                          className="pill font-mono"
                          style={{
                            background: "rgba(44, 42, 38, 0.05)",
                            color: "var(--ink-secondary)",
                            fontSize: 11,
                          }}
                          title={`已额外探测站内页面：\n${item.explored_pages.join("\n")}`}
                        >
                          已跨页探测 +{item.explored_pages.length} 页
                        </span>
                      )}
                    </div>

                    {item.site_positioning && (
                      <div
                        style={{
                          fontSize: 13,
                          lineHeight: 1.55,
                          color: "var(--ink-primary)",
                        }}
                      >
                        <HighlightText text={item.site_positioning} query={debouncedSearch} />
                      </div>
                    )}

                    {item.core_features && item.core_features.length > 0 && (
                      <div
                        style={{
                          display: "flex",
                          flexWrap: "wrap",
                          alignItems: "center",
                          gap: 5,
                          fontSize: 12,
                        }}
                      >
                        <span style={{ color: "var(--ink-muted)", fontWeight: 600 }}>核心功能：</span>
                        {item.core_features.map((feat, idx) => (
                          <span
                            key={idx}
                            style={{
                              background: "var(--paper-bg)",
                              border: "1px solid var(--border-subtle)",
                              borderRadius: 5,
                              padding: "1px 7px",
                              color: "var(--ink-primary)",
                            }}
                          >
                            {feat}
                          </span>
                        ))}
                      </div>
                    )}

                    {item.use_cases && item.use_cases.length > 0 && (
                      <div
                        style={{
                          display: "flex",
                          flexWrap: "wrap",
                          alignItems: "center",
                          gap: 5,
                          fontSize: 12,
                        }}
                      >
                        <span style={{ color: "var(--ink-muted)", fontWeight: 600 }}>适用场景：</span>
                        {item.use_cases.map((uc, idx) => (
                          <span
                            key={idx}
                            style={{
                              background: "rgba(184, 59, 40, 0.06)",
                              borderRadius: 5,
                              padding: "1px 7px",
                              color: "var(--ink-secondary)",
                            }}
                          >
                            {uc}
                          </span>
                        ))}
                      </div>
                    )}
                  </div>
                )}

                {/* AI Summary */}
                <p className="web-item-summary"><HighlightText text={item.summary} query={debouncedSearch} /></p>

                {/* Key Points */}
                {item.key_points.length > 0 && (
                  <ul className="web-keypoints">
                    {item.key_points.map((pt, idx) => (
                      <li key={idx}><HighlightText text={pt} query={debouncedSearch} /></li>
                    ))}
                  </ul>
                )}

                {/* User Note */}
                {!isEditing && item.user_note && (
                  <div className="web-user-note">
                    <BookOpen size={13} color="var(--brass)" style={{ flexShrink: 0, marginTop: 2 }} />
                    <span><HighlightText text={item.user_note} query={debouncedSearch} /></span>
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
