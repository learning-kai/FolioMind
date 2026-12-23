import React, { useEffect, useState } from "react";
import {
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Code,
  Copy,
  Edit3,
  Play,
  Plug,
  Plus,
  RefreshCw,
  Server,
  Trash2,
  Upload,
  Wrench,
  X,
  XCircle,
} from "lucide-react";
import type {
  AppConfig,
  McpProbeResult,
  McpServerConfig,
  McpToolCallResult,
  McpToolInfo,
  SelfMcpInfo,
} from "../types";
import { api } from "../lib/api";

interface McpPanelProps {
  config: AppConfig;
  onNotify: (msg: string) => void;
}

const EMPTY_SERVER: McpServerConfig = {
  id: "",
  name: "",
  transport: "stdio",
  enabled: true,
  command: "",
  args: [],
  env: {},
  url: "",
  headers: {},
  description: "",
};

const QUICK_TEMPLATES: { label: string; server: McpServerConfig }[] = [
  {
    label: "本地文件系统 (npx)",
    server: {
      id: "filesystem",
      name: "Filesystem 文件服务",
      transport: "stdio",
      enabled: true,
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-filesystem", "D:\\Documents"],
      env: {},
      url: "",
      headers: {},
      description: "官方文件系统 MCP，读写检索指定目录",
    },
  },
  {
    label: "远程 HTTP / SSE MCP",
    server: {
      id: "remote-mcp",
      name: "远程 HTTP MCP",
      transport: "http",
      enabled: true,
      command: "",
      args: [],
      env: {},
      url: "https://example.com/mcp",
      headers: { Authorization: "Bearer YOUR_TOKEN" },
      description: "支持 Streamable HTTP 与 SSE 协议的云端 MCP",
    },
  },
];

function buildArgsTemplate(schema: Record<string, unknown>): string {
  const props = (schema?.properties as Record<string, { type?: string }> | undefined) || {};
  const required = (schema?.required as string[] | undefined) || [];
  const sample: Record<string, unknown> = {};
  const keys = required.length > 0 ? required : Object.keys(props).slice(0, 3);
  for (const k of keys) {
    const t = props[k]?.type;
    if (t === "number" || t === "integer") sample[k] = 10;
    else if (t === "boolean") sample[k] = false;
    else if (t === "array") sample[k] = [];
    else if (t === "object") sample[k] = {};
    else sample[k] = "";
  }
  return JSON.stringify(sample, null, 2);
}

function parseKeyValueLines(raw: string, sep: "=" | ":"): Record<string, string> {
  const out: Record<string, string> = {};
  for (const line of raw.split("\n")) {
    const t = line.trim();
    if (!t || t.startsWith("#")) continue;
    const idx = t.indexOf(sep);
    if (idx > 0) {
      out[t.slice(0, idx).trim()] = t.slice(idx + 1).trim();
    }
  }
  return out;
}

function formatKeyValueLines(map: Record<string, string>, sep: "=" | ":"): string {
  return Object.entries(map || {})
    .map(([k, v]) => `${k}${sep === ":" ? ": " : "="}${v}`)
    .join("\n");
}

export const McpPanel: React.FC<McpPanelProps> = ({ onNotify }) => {
  // Section 1: FolioMind as Native MCP Server (let external AI agents call FolioMind!)
  const [selfInfo, setSelfInfo] = useState<SelfMcpInfo | null>(null);
  const [selfTest, setSelfTest] = useState<McpProbeResult | null>(null);
  const [selfTesting, setSelfTesting] = useState(false);
  const [copiedJson, setCopiedJson] = useState(false);
  const [showSelfTools, setShowSelfTools] = useState(true);

  // Section 2: External MCP Registry (Add / Import / Probe / Test tools)
  const [servers, setServers] = useState<McpServerConfig[]>([]);
  const [probes, setProbes] = useState<Record<string, McpProbeResult>>({});
  const [probingId, setProbingId] = useState<string | null>(null);
  const [expandedId, setExpandedId] = useState<string | null>(null);

  const [editOpen, setEditOpen] = useState(false);
  const [draft, setDraft] = useState<McpServerConfig>(EMPTY_SERVER);
  const [argsText, setArgsText] = useState("");
  const [envText, setEnvText] = useState("");
  const [headersText, setHeadersText] = useState("");

  const [importOpen, setImportOpen] = useState(false);
  const [importJson, setImportJson] = useState(
    '{\n  "mcpServers": {\n    "my-server": {\n      "command": "npx",\n      "args": ["-y", "@modelcontextprotocol/server-memory"]\n    }\n  }\n}'
  );

  const [activeTool, setActiveTool] = useState<McpToolInfo | null>(null);
  const [toolArgsJson, setToolArgsJson] = useState("{}");
  const [toolRunning, setToolRunning] = useState(false);
  const [toolResult, setToolResult] = useState<McpToolCallResult | null>(null);

  const refreshAll = async () => {
    try {
      const [info, list] = await Promise.all([
        api.getSelfMcpInfo(),
        api.listMcpServers(),
      ]);
      setSelfInfo(info);
      setServers(list);
    } catch (e) {
      onNotify(`加载 MCP 状态失败：${String(e)}`);
    }
  };

  useEffect(() => {
    refreshAll();
  }, []);

  const handleCopySnippet = async () => {
    if (!selfInfo) return;
    try {
      await navigator.clipboard.writeText(selfInfo.json_snippet);
      setCopiedJson(true);
      onNotify("已复制 FolioMind MCP JSON 配置，可直接粘贴到任何支持 MCP 的 AI 客户端");
      setTimeout(() => setCopiedJson(false), 2200);
    } catch {
      onNotify("复制失败，请手动选中下方 JSON 复制");
    }
  };

  const handleRegisterClient = async (clientId: string, label: string) => {
    try {
      const cfgPath = await api.registerSelfMcpToClient(clientId);
      onNotify(`已一键将 FolioMind MCP 写入 ${label}：${cfgPath}`);
      refreshAll();
    } catch (e) {
      onNotify(`注册失败：${String(e)}`);
    }
  };

  const handleSelfTest = async () => {
    setSelfTesting(true);
    try {
      const res = await api.selfTestMcpServer();
      setSelfTest(res);
      if (res.ok) {
        onNotify(`FolioMind MCP Server 握手通过：暴露 ${res.tools.length} 个工具（${res.latency_ms}ms）`);
      } else {
        onNotify(`自检失败：${res.error}`);
      }
    } catch (e) {
      onNotify(`自检异常：${String(e)}`);
    } finally {
      setSelfTesting(false);
    }
  };

  const openAddModal = (tpl?: McpServerConfig) => {
    const base = tpl ? { ...tpl } : { ...EMPTY_SERVER };
    setDraft(base);
    setArgsText((base.args || []).join("\n"));
    setEnvText(formatKeyValueLines(base.env || {}, "="));
    setHeadersText(formatKeyValueLines(base.headers || {}, ":"));
    setEditOpen(true);
  };

  const handleSaveServer = async () => {
    if (!draft.name.trim() && !draft.id.trim()) {
      onNotify("请填写 MCP 名称");
      return;
    }
    if (draft.transport === "stdio" && !draft.command.trim()) {
      onNotify("Stdio MCP 请填写启动命令（command）");
      return;
    }
    if (draft.transport === "http" && !draft.url.trim()) {
      onNotify("HTTP/SSE MCP 请填写 URL 地址");
      return;
    }
    const payload: McpServerConfig = {
      ...draft,
      args: argsText
        .split("\n")
        .map((s) => s.trim())
        .filter(Boolean),
      env: parseKeyValueLines(envText, "="),
      headers: parseKeyValueLines(headersText, ":"),
    };
    try {
      const next = await api.upsertMcpServer(payload);
      setServers(next);
      setEditOpen(false);
      onNotify(`已保存 MCP 配置：${payload.name || payload.id}`);
    } catch (e) {
      onNotify(`保存失败：${String(e)}`);
    }
  };

  const handleToggleEnabled = async (srv: McpServerConfig) => {
    try {
      const next = await api.upsertMcpServer({ ...srv, enabled: !srv.enabled });
      setServers(next);
    } catch (e) {
      onNotify(`切换失败：${String(e)}`);
    }
  };

  const handleDelete = async (srv: McpServerConfig) => {
    try {
      const next = await api.deleteMcpServer(srv.id);
      setServers(next);
      onNotify(`已移除 MCP：${srv.name}`);
    } catch (e) {
      onNotify(`删除失败：${String(e)}`);
    }
  };

  const handleImportJson = async () => {
    try {
      const [cnt, list] = await api.importMcpJson(importJson);
      setServers(list);
      setImportOpen(false);
      onNotify(`成功导入 ${cnt} 个 MCP 服务器配置！`);
    } catch (e) {
      onNotify(`导入失败：${String(e)}`);
    }
  };

  const handleProbe = async (serverId: string) => {
    setProbingId(serverId);
    try {
      const res = await api.probeMcpServer(serverId);
      setProbes((prev) => ({ ...prev, [serverId]: res }));
      if (res.ok) {
        setExpandedId(serverId);
        onNotify(`连接成功：发现 ${res.tools.length} 个工具（${res.latency_ms}ms）`);
      } else {
        onNotify(`连接失败：${res.error || "未知错误"}`);
      }
    } catch (e) {
      onNotify(`探测异常：${String(e)}`);
    } finally {
      setProbingId(null);
    }
  };

  const openToolRunner = (tool: McpToolInfo) => {
    setActiveTool(tool);
    setToolArgsJson(buildArgsTemplate(tool.input_schema));
    setToolResult(null);
  };

  const handleRunTool = async () => {
    if (!activeTool) return;
    let parsed: unknown = {};
    try {
      parsed = toolArgsJson.trim() ? JSON.parse(toolArgsJson) : {};
    } catch (e) {
      onNotify(`参数 JSON 格式有误：${String(e)}`);
      return;
    }
    setToolRunning(true);
    try {
      const res = await api.callMcpTool(activeTool.server_id, activeTool.name, parsed);
      setToolResult(res);
    } catch (e) {
      onNotify(`调用失败：${String(e)}`);
    } finally {
      setToolRunning(false);
    }
  };

  return (
    <div>
      <header className="page-header">
        <div>
          <div className="page-kicker">Model Context Protocol · Pure Rust Server & Registry</div>
          <h1 className="page-title">MCP 服务与扩展接入</h1>
        </div>
        <div className="page-actions">
          <button className="btn" onClick={handleSelfTest} disabled={selfTesting}>
            <RefreshCw size={14} />
            <span>{selfTesting ? "握手中..." : "自检智匣 MCP 服务"}</span>
          </button>
          <button className="btn" onClick={() => setImportOpen(true)}>
            <Upload size={14} />
            <span>JSON 导入</span>
          </button>
          <button className="btn btn-primary" onClick={() => openAddModal()}>
            <Plus size={15} />
            <span>添加 MCP</span>
          </button>
        </div>
      </header>

      {/* Primary Hero: FolioMind AS a Native Stdio MCP Server (Let External AI Call FolioMind!) */}
      <section className="card" style={{ marginBottom: 22 }}>
        <div
          style={{
            display: "flex",
            alignItems: "flex-start",
            justifyContent: "space-between",
            gap: 14,
            flexWrap: "wrap",
            marginBottom: 14,
          }}
        >
          <div>
            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
              <Server size={18} color="var(--seal-red)" />
              <h2 className="font-serif" style={{ fontSize: 19 }}>
                FolioMind 原生 MCP Server（让外部 AI 调用智匣）
              </h2>
              <span className="pill pill-seal font-mono">FolioMind.exe --mcp</span>
              {selfTest && (
                <span className={`pill font-mono ${selfTest.ok ? "pill-sync" : "pill-seal"}`}>
                  {selfTest.ok ? <CheckCircle2 size={11} /> : <XCircle size={11} />}
                  {selfTest.ok
                    ? `自检通过 · ${selfTest.tools.length} 工具 · ${selfTest.latency_ms}ms`
                    : "自检失败"}
                </span>
              )}
            </div>
            <p style={{ fontSize: 13, color: "var(--ink-secondary)", marginTop: 5 }}>
              智匣内置标准 JSON-RPC 2.0 Stdio MCP 服务端，无需任何 Python/Node 运行时。把下面配置添加到 Antigravity、Claude Desktop、Cursor 或 Cherry Studio，外部 AI 就能直接帮你整理文件、查归档、撤回纠偏、刷新 Obsidian 图谱。
            </p>
          </div>
          <button className="btn btn-sm" onClick={handleCopySnippet}>
            {copiedJson ? <Check size={13} /> : <Copy size={13} />}
            <span>{copiedJson ? "已复制 JSON" : "复制标准 MCP JSON"}</span>
          </button>
        </div>

        {/* One-Click Register into Detected AI Clients */}
        {selfInfo && (
          <div className="grid-2" style={{ marginBottom: 14 }}>
            <div>
              <div className="form-label" style={{ marginBottom: 8 }}>
                一键接入本机 AI 客户端
              </div>
              <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
                {selfInfo.clients.map((c) => (
                  <div
                    key={c.id}
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      padding: "9px 12px",
                      borderRadius: 9,
                      background: "var(--bg-inset)",
                      border: "1px solid var(--border-hairline)",
                      gap: 10,
                    }}
                  >
                    <div style={{ minWidth: 0 }}>
                      <div style={{ fontWeight: 600, fontSize: 13, display: "flex", alignItems: "center", gap: 6 }}>
                        <span>{c.label}</span>
                        {c.registered && (
                          <span className="pill pill-sync font-mono">已接入</span>
                        )}
                      </div>
                      <div
                        className="font-mono"
                        style={{
                          fontSize: 11,
                          color: "var(--ink-muted)",
                          overflow: "hidden",
                          textOverflow: "ellipsis",
                          whiteSpace: "nowrap",
                        }}
                      >
                        {c.config_path}
                      </div>
                    </div>
                    <button
                      className={`btn btn-sm ${c.registered ? "" : "btn-primary"}`}
                      onClick={() => handleRegisterClient(c.id, c.label)}
                    >
                      {c.registered ? "更新路径" : "一键添加"}
                    </button>
                  </div>
                ))}
              </div>
            </div>

            <div>
              <div className="form-label" style={{ marginBottom: 8 }}>
                通用 MCP 配置代码（适用于任何 MCP 客户端）
              </div>
              <pre
                className="font-mono"
                style={{
                  padding: "12px 14px",
                  borderRadius: 9,
                  background: "var(--bg-inset)",
                  border: "1px solid var(--border-hairline)",
                  fontSize: 11.5,
                  lineHeight: 1.55,
                  overflowX: "auto",
                  margin: 0,
                }}
              >
                {selfInfo.json_snippet}
              </pre>
            </div>
          </div>
        )}

        {/* Exposed 10 Native Tools Showcase */}
        {selfInfo && (
          <div style={{ paddingTop: 10, borderTop: "1px dashed var(--border-hairline)" }}>
            <button
              className="btn btn-ghost btn-sm"
              style={{ paddingLeft: 2, fontWeight: 600 }}
              onClick={() => setShowSelfTools((v) => !v)}
            >
              {showSelfTools ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
              <Wrench size={13} />
              <span>对外暴露的 {selfInfo.tools.length} 个原生 MCP 工具</span>
            </button>

            {showSelfTools && (
              <div
                style={{
                  marginTop: 10,
                  display: "grid",
                  gridTemplateColumns: "repeat(2, minmax(0, 1fr))",
                  gap: 8,
                }}
              >
                {selfInfo.tools.map((t) => (
                  <div
                    key={t.name}
                    style={{
                      padding: "8px 11px",
                      borderRadius: 8,
                      background: "var(--bg-inset)",
                      border: "1px solid var(--border-hairline)",
                    }}
                  >
                    <div className="font-mono" style={{ fontSize: 12.5, fontWeight: 600, color: "var(--ink-primary)" }}>
                      {t.name}
                    </div>
                    <div style={{ fontSize: 11.5, color: "var(--ink-secondary)", marginTop: 2 }}>
                      {t.description}
                    </div>
                  </div>
                ))}
              </div>
            )}
          </div>
        )}
      </section>

      {/* Secondary Section: External MCP Registry (Clean Add / Import / Probe / Test) */}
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
            外部 MCP 配置管理（{servers.length}）
          </h2>
          <span className="font-mono" style={{ fontSize: 11.5, color: "var(--ink-muted)" }}>
            仅保存在本机 %APPDATA%\FolioMind\mcp_servers.json
          </span>
        </div>

        {servers.length === 0 ? (
          <div className="card empty-state" style={{ padding: "28px 20px" }}>
            <p style={{ fontSize: 13.5, color: "var(--ink-secondary)", marginBottom: 10 }}>
              还没有添加外部 MCP 配置（点击右上角「添加 MCP」或「JSON 导入」即可管理与调试任意 Stdio / HTTP MCP）
            </p>
          </div>
        ) : (
          <div className="dossier-list">
            {servers.map((srv) => {
              const probe = probes[srv.id];
              const isProbing = probingId === srv.id;
              const isExpanded = expandedId === srv.id;
              return (
                <article key={srv.id} className="dossier-card">
                  <div className="dossier-top">
                    <div style={{ flex: 1 }}>
                      <div className="dossier-title">
                        <Plug size={15} color={srv.enabled ? "var(--seal-red)" : "var(--ink-muted)"} />
                        <span>{srv.name}</span>
                        <span className="pill pill-tag font-mono">
                          {srv.transport === "http" ? "HTTP / SSE" : "STDIO"}
                        </span>
                        <span className="font-mono" style={{ fontSize: 11.5, color: "var(--ink-muted)" }}>
                          #{srv.id}
                        </span>
                        {probe && (
                          <span className={`pill font-mono ${probe.ok ? "pill-sync" : "pill-seal"}`}>
                            {probe.ok ? <CheckCircle2 size={11} /> : <XCircle size={11} />}
                            {probe.ok
                              ? `在线 · ${probe.tools.length} 工具 · ${probe.latency_ms}ms`
                              : "连接失败"}
                          </span>
                        )}
                      </div>

                      {srv.description && (
                        <div style={{ fontSize: 12.5, color: "var(--ink-secondary)", marginTop: 4 }}>
                          {srv.description}
                        </div>
                      )}

                      <div className="dossier-path font-mono" style={{ marginTop: 8 }}>
                        {srv.transport === "http"
                          ? srv.url
                          : `${srv.command} ${(srv.args || []).join(" ")}`.trim()}
                      </div>

                      {probe && !probe.ok && probe.error && (
                        <div style={{ marginTop: 6, fontSize: 12, color: "var(--seal-red)" }}>
                          错误详情：{probe.error}
                        </div>
                      )}
                    </div>

                    <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
                      <label
                        style={{
                          display: "inline-flex",
                          alignItems: "center",
                          gap: 5,
                          fontSize: 12,
                          cursor: "pointer",
                          marginRight: 4,
                        }}
                      >
                        <input
                          type="checkbox"
                          checked={srv.enabled}
                          onChange={() => handleToggleEnabled(srv)}
                        />
                        <span>{srv.enabled ? "启用" : "停用"}</span>
                      </label>
                      <button
                        className="btn btn-sm"
                        onClick={() => handleProbe(srv.id)}
                        disabled={isProbing}
                      >
                        <RefreshCw size={12} />
                        <span>{isProbing ? "检测中..." : "测试并查工具"}</span>
                      </button>
                      <button
                        className="btn btn-ghost btn-sm"
                        onClick={() => openAddModal(srv)}
                        title="编辑配置"
                      >
                        <Edit3 size={13} />
                      </button>
                      <button
                        className="btn btn-ghost btn-sm"
                        onClick={() => handleDelete(srv)}
                        title="删除服务器"
                      >
                        <Trash2 size={13} />
                      </button>
                    </div>
                  </div>

                  {probe?.ok && probe.tools.length > 0 && (
                    <div style={{ marginTop: 10, paddingTop: 10, borderTop: "1px dashed var(--border-hairline)" }}>
                      <button
                        className="btn btn-ghost btn-sm"
                        style={{ paddingLeft: 2, fontWeight: 600 }}
                        onClick={() => setExpandedId(isExpanded ? null : srv.id)}
                      >
                        {isExpanded ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
                        <Wrench size={13} />
                        <span>
                          {isExpanded ? "收起工具清单" : `展开 ${probe.tools.length} 个工具（可单步调试）`}
                        </span>
                      </button>

                      {isExpanded && (
                        <div
                          style={{
                            marginTop: 10,
                            display: "grid",
                            gridTemplateColumns: "repeat(2, minmax(0, 1fr))",
                            gap: 8,
                          }}
                        >
                          {probe.tools.map((tool) => (
                            <div
                              key={tool.name}
                              style={{
                                padding: "9px 11px",
                                borderRadius: 8,
                                background: "var(--bg-inset)",
                                border: "1px solid var(--border-hairline)",
                                display: "flex",
                                alignItems: "flex-start",
                                justifyContent: "space-between",
                                gap: 8,
                              }}
                            >
                              <div style={{ minWidth: 0 }}>
                                <div className="font-mono" style={{ fontSize: 12.5, fontWeight: 600 }}>
                                  {tool.name}
                                </div>
                                <div style={{ fontSize: 11.5, color: "var(--ink-secondary)", marginTop: 2 }}>
                                  {tool.description || "无描述"}
                                </div>
                              </div>
                              <button
                                className="btn btn-sm"
                                style={{ flexShrink: 0 }}
                                onClick={() => openToolRunner(tool)}
                              >
                                <Play size={11} />
                                <span>试跑</span>
                              </button>
                            </div>
                          ))}
                        </div>
                      )}
                    </div>
                  )}
                </article>
              );
            })}
          </div>
        )}
      </section>

      {/* Modal 1: Add / Edit MCP Server */}
      {editOpen && (
        <div className="modal-backdrop" onClick={() => setEditOpen(false)}>
          <div
            className="modal-card"
            style={{ width: 580, maxHeight: "88vh", overflowY: "auto" }}
            onClick={(e) => e.stopPropagation()}
          >
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 14 }}>
              <h3 className="font-serif" style={{ fontSize: 19 }}>
                {draft.id ? "编辑 MCP 服务器" : "添加新 MCP 服务器"}
              </h3>
              <button className="btn btn-ghost btn-sm" onClick={() => setEditOpen(false)}>
                <X size={15} />
              </button>
            </div>

            {!draft.id && (
              <div style={{ display: "flex", gap: 6, flexWrap: "wrap", marginBottom: 14 }}>
                {QUICK_TEMPLATES.map((t) => (
                  <button
                    key={t.label}
                    className="btn btn-sm"
                    onClick={() => openAddModal(t.server)}
                  >
                    + 模板：{t.label}
                  </button>
                ))}
              </div>
            )}

            <div className="grid-2">
              <div className="form-group">
                <label className="form-label">显示名称</label>
                <input
                  className="text-input"
                  placeholder="例如：WinShun 文件检索"
                  value={draft.name}
                  onChange={(e) => setDraft({ ...draft, name: e.target.value })}
                />
              </div>
              <div className="form-group">
                <label className="form-label">唯一标识 ID（英文/短横线）</label>
                <input
                  className="text-input font-mono"
                  placeholder="留空自动生成"
                  value={draft.id}
                  onChange={(e) => setDraft({ ...draft, id: e.target.value })}
                />
              </div>
            </div>

            <div className="form-group">
              <label className="form-label">传输协议类型</label>
              <div style={{ display: "flex", gap: 8 }}>
                <button
                  className={`btn btn-sm ${draft.transport === "stdio" ? "btn-primary" : ""}`}
                  onClick={() => setDraft({ ...draft, transport: "stdio" })}
                >
                  Stdio 本地命令行
                </button>
                <button
                  className={`btn btn-sm ${draft.transport === "http" ? "btn-primary" : ""}`}
                  onClick={() => setDraft({ ...draft, transport: "http" })}
                >
                  Streamable HTTP / SSE 远程服务
                </button>
              </div>
            </div>

            {draft.transport === "stdio" ? (
              <>
                <div className="form-group">
                  <label className="form-label">启动命令 (command)</label>
                  <input
                    className="text-input font-mono"
                    placeholder="例如：npx / uvx / node / 任意 .exe"
                    value={draft.command}
                    onChange={(e) => setDraft({ ...draft, command: e.target.value })}
                  />
                </div>
                <div className="form-group">
                  <label className="form-label">命令参数 args（每行一个参数）</label>
                  <textarea
                    className="rules-textarea"
                    style={{ minHeight: 88, padding: "10px 12px" }}
                    value={argsText}
                    onChange={(e) => setArgsText(e.target.value)}
                  />
                </div>
                <div className="form-group">
                  <label className="form-label">环境变量 env（选填，每行 KEY=VALUE）</label>
                  <textarea
                    className="rules-textarea"
                    style={{ minHeight: 68, padding: "10px 12px" }}
                    value={envText}
                    onChange={(e) => setEnvText(e.target.value)}
                  />
                </div>
              </>
            ) : (
              <>
                <div className="form-group">
                  <label className="form-label">远程端点 URL</label>
                  <input
                    className="text-input font-mono"
                    placeholder="https://your-mcp-server.example.com/mcp"
                    value={draft.url}
                    onChange={(e) => setDraft({ ...draft, url: e.target.value })}
                  />
                </div>
                <div className="form-group">
                  <label className="form-label">HTTP 请求头 Headers（选填，每行 Key: Value）</label>
                  <textarea
                    className="rules-textarea"
                    style={{ minHeight: 74, padding: "10px 12px" }}
                    value={headersText}
                    onChange={(e) => setHeadersText(e.target.value)}
                  />
                </div>
              </>
            )}

            <div className="form-group">
              <label className="form-label">备注描述（选填）</label>
              <input
                className="text-input"
                value={draft.description}
                onChange={(e) => setDraft({ ...draft, description: e.target.value })}
              />
            </div>

            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 14 }}>
              <button className="btn" onClick={() => setEditOpen(false)}>
                取消
              </button>
              <button className="btn btn-primary" onClick={handleSaveServer}>
                保存 MCP 服务器
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Modal 2: Paste standard mcpServers JSON Import */}
      {importOpen && (
        <div className="modal-backdrop" onClick={() => setImportOpen(false)}>
          <div className="modal-card" style={{ width: 580 }} onClick={(e) => e.stopPropagation()}>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 12 }}>
              <h3 className="font-serif" style={{ fontSize: 19, display: "flex", alignItems: "center", gap: 7 }}>
                <Code size={17} color="var(--seal-red)" />
                <span>粘贴标准 MCP JSON 批量导入</span>
              </h3>
              <button className="btn btn-ghost btn-sm" onClick={() => setImportOpen(false)}>
                <X size={15} />
              </button>
            </div>
            <p style={{ fontSize: 12.5, color: "var(--ink-secondary)", marginBottom: 10 }}>
              直接兼容 Claude Desktop / Cursor / Antigravity 的 <span className="font-mono">mcpServers</span> JSON 配置格式。
            </p>
            <textarea
              className="rules-textarea"
              style={{ minHeight: 220, padding: "12px 14px" }}
              value={importJson}
              onChange={(e) => setImportJson(e.target.value)}
              spellCheck={false}
            />
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8, marginTop: 14 }}>
              <button className="btn" onClick={() => setImportOpen(false)}>
                取消
              </button>
              <button className="btn btn-primary" onClick={handleImportJson}>
                一键解析并导入
              </button>
            </div>
          </div>
        </div>
      )}

      {/* Modal 3: Direct MCP Tool Debugger */}
      {activeTool && (
        <div className="modal-backdrop" onClick={() => !toolRunning && setActiveTool(null)}>
          <div
            className="modal-card"
            style={{ width: 620, maxHeight: "88vh", overflowY: "auto" }}
            onClick={(e) => e.stopPropagation()}
          >
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 10 }}>
              <div>
                <span className="pill pill-seal font-mono" style={{ marginBottom: 4 }}>
                  {activeTool.server_name}
                </span>
                <h3 className="font-mono" style={{ fontSize: 16, marginTop: 4 }}>
                  {activeTool.name}
                </h3>
              </div>
              <button className="btn btn-ghost btn-sm" onClick={() => setActiveTool(null)}>
                <X size={15} />
              </button>
            </div>
            {activeTool.description && (
              <p style={{ fontSize: 12.5, color: "var(--ink-secondary)", marginBottom: 12 }}>
                {activeTool.description}
              </p>
            )}
            <div className="form-group">
              <label className="form-label">调用参数 (JSON Object)</label>
              <textarea
                className="rules-textarea"
                style={{ minHeight: 130, padding: "10px 12px" }}
                value={toolArgsJson}
                onChange={(e) => setToolArgsJson(e.target.value)}
                spellCheck={false}
              />
            </div>
            <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
              <button className="btn" onClick={() => setActiveTool(null)} disabled={toolRunning}>
                关闭
              </button>
              <button className="btn btn-primary" onClick={handleRunTool} disabled={toolRunning}>
                <Play size={13} />
                <span>{toolRunning ? "正在调用..." : "运行工具"}</span>
              </button>
            </div>

            {toolResult && (
              <div
                style={{
                  marginTop: 14,
                  padding: "11px 13px",
                  borderRadius: 9,
                  background: "var(--bg-inset)",
                  border: `1px solid ${toolResult.ok ? "var(--sage)" : "var(--seal-red)"}`,
                }}
              >
                <div className="font-mono" style={{ fontSize: 11.5, marginBottom: 6, color: toolResult.ok ? "var(--sage)" : "var(--seal-red)" }}>
                  {toolResult.ok ? "✓ 调用成功" : `✗ 调用失败：${toolResult.error || ""}`} · {toolResult.latency_ms}ms
                </div>
                <pre
                  className="font-mono"
                  style={{
                    fontSize: 12,
                    whiteSpace: "pre-wrap",
                    wordBreak: "break-word",
                    maxHeight: 260,
                    overflow: "auto",
                  }}
                >
                  {toolResult.content_text || JSON.stringify(toolResult.raw, null, 2)}
                </pre>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
};
