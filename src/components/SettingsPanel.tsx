import React, { useEffect, useState } from "react";
import {
  ArrowDownToLine,
  CheckCircle2,
  Cpu,
  ExternalLink,
  FolderSearch,
  Loader2,
  Power,
  RefreshCw,
  Save,
  Send,
  Sparkles,
  XCircle,
} from "lucide-react";
import type {
  AppConfig,
  OllamaStatus,
  UpdateCheckResult,
  UpdateProgressPayload,
  WatcherRuntimeStatus,
} from "../types";
import { api } from "../lib/api";

interface SettingsPanelProps {
  config: AppConfig;
  runtime: WatcherRuntimeStatus | null;
  appVersion: string;
  updateInfo: UpdateCheckResult | null;
  updateProgress: UpdateProgressPayload | null;
  onUpdateInfoChange: (info: UpdateCheckResult | null) => void;
  onSaveConfig: (cfg: AppConfig) => Promise<void>;
  onRefreshRuntime: () => void;
  onNotify: (msg: string) => void;
}

export const SettingsPanel: React.FC<SettingsPanelProps> = ({
  config,
  runtime,
  appVersion,
  updateInfo,
  updateProgress,
  onUpdateInfoChange,
  onSaveConfig,
  onRefreshRuntime,
  onNotify,
}) => {
  const [draft, setDraft] = useState<AppConfig>(config);
  const [ollama, setOllama] = useState<OllamaStatus | null>(null);
  const [checking, setChecking] = useState(false);
  const [saving, setSaving] = useState(false);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [applyingUpdate, setApplyingUpdate] = useState(false);

  useEffect(() => {
    setDraft(config);
  }, [config]);

  const probeOllama = async (override?: Partial<AppConfig>) => {
    const target = { ...draft, ...override };
    setChecking(true);
    try {
      const res = await api.checkOllama(target.ollama_url, {
        aiProvider: target.ai_provider || "ollama",
        openaiBaseUrl: target.openai_base_url,
        openaiApiKey: target.openai_api_key,
        openaiModel: target.openai_model,
      });
      setOllama(res);
    } finally {
      setChecking(false);
    }
  };

  useEffect(() => {
    probeOllama(config);
  }, []);

  const pickDir = async (field: keyof AppConfig) => {
    const picked = await api.pickDirectory(String(draft[field] || ""));
    if (picked) {
      setDraft((prev) => ({ ...prev, [field]: picked }));
    }
  };

  const handleSave = async () => {
    setSaving(true);
    try {
      await onSaveConfig(draft);
      onNotify("全部配置已保存至本机 %APPDATA%\\FolioMind\\config.json");
    } catch (e) {
      onNotify(`保存失败：${String(e)}`);
    } finally {
      setSaving(false);
    }
  };

  const handleAutostart = async () => {
    try {
      const next = !(runtime?.autostart_enabled ?? false);
      const res = await api.setAutostart(next);
      onRefreshRuntime();
      onNotify(res ? "已开启 Windows 开机静默自启（托盘常驻）" : "已关闭开机自启");
    } catch (e) {
      onNotify(`修改开机自启失败：${String(e)}`);
    }
  };

  const handleInstallSendTo = async () => {
    try {
      const p = await api.installSendTo();
      onNotify(`已安装右键「发送到 → FolioMind 智能整理」：${p}`);
    } catch (e) {
      onNotify(`安装失败：${String(e)}`);
    }
  };

  const handleCheckUpdate = async () => {
    setCheckingUpdate(true);
    try {
      if (
        draft.update_repo !== config.update_repo ||
        draft.update_mirror_prefix !== config.update_mirror_prefix ||
        draft.enable_auto_update_check !== config.enable_auto_update_check
      ) {
        await onSaveConfig(draft);
      }
      const res = await api.checkUpdate();
      onUpdateInfoChange(res);
      onNotify(res.message);
    } catch (e) {
      onNotify(`检查更新失败：${String(e)}`);
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleApplyUpdate = async () => {
    if (!updateInfo || applyingUpdate) return;
    setApplyingUpdate(true);
    try {
      const res = await api.downloadAndApplyUpdate(updateInfo);
      onNotify(res.message);
    } catch (e) {
      onNotify(`智能更新失败：${String(e)}`);
      setApplyingUpdate(false);
    }
  };

  const handleSkipVersion = async () => {
    if (!updateInfo?.latest_version) return;
    try {
      const updatedCfg = await api.skipUpdateVersion(updateInfo.latest_version);
      setDraft(updatedCfg);
      onUpdateInfoChange({ ...updateInfo, is_skipped: true });
      onNotify(`已暂时忽略版本 v${updateInfo.latest_version}（后续有更新版本时会自动提醒）`);
    } catch (e) {
      onNotify(`操作失败：${String(e)}`);
    }
  };

  const pathFields: { key: keyof AppConfig; label: string; hint: string }[] = [
    { key: "inbox_dir", label: "📥 智能整理收件箱目录", hint: "平时拖入待整理文件/文件夹的入口" },
    { key: "sync_root", label: "☁️ 云同步文档总库根目录", hint: "存放学习、工作、证书、日常文档（如百度同步盘/OneDrive）" },
    { key: "projects_root", label: "💻 本地代码与项目总库", hint: "存放 Git 仓库、脚本、插件与源码包（绝不上云）" },
    { key: "obsidian_vault", label: "🗺️ Obsidian 知识库目录", hint: "自动生成全景文件图谱、白板与 AI 整理动态流" },
    { key: "wechat_files_dir", label: "💬 微信接收文件目录（可选）", hint: "仅安全复制新收文档，绝不移动或删除微信原文件" },
    { key: "screenshots_dir", label: "🖼️ 截图自动分类目录", hint: "仅监听根目录新截图，自动识图重命名归档" },
    { key: "ocr_output_dir", label: "📄 扫描件 OCR 输出目录", hint: "无文字扫描 PDF 的本地 WinRT 中文全文索引输出位置" },
  ];

  return (
    <div>
      <header className="page-header">
        <div>
          <div className="page-kicker">Local Engine & Windows Integration</div>
          <h1 className="page-title">引擎配置与系统集成</h1>
        </div>
        <div className="page-actions">
          <button className="btn btn-primary" onClick={handleSave} disabled={saving}>
            <Save size={15} />
            <span>{saving ? "保存中..." : "保存全部配置"}</span>
          </button>
        </div>
      </header>

      <div className="grid-2" style={{ marginBottom: 18 }}>
        {/* AI Brain Engine Card (Ollama or OpenAI-Compatible API) */}
        <section className="card">
          <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginBottom: 12 }}>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <Cpu size={17} color="var(--seal-red)" />
              <h2 className="font-serif" style={{ fontSize: 18 }}>
                AI 大脑引擎配置
              </h2>
            </div>
            <button className="btn btn-sm" onClick={() => probeOllama()} disabled={checking}>
              <RefreshCw size={12} />
              <span>{checking ? "检测中..." : "检测连接"}</span>
            </button>
          </div>

          {/* Provider Switcher */}
          <div style={{ display: "flex", gap: 8, marginBottom: 14 }}>
            <button
              type="button"
              className={`btn btn-sm ${(draft.ai_provider || "ollama") !== "openai" ? "btn-primary" : ""}`}
              style={{ flex: 1, justifyContent: "center" }}
              onClick={() => {
                const next = { ...draft, ai_provider: "ollama" };
                setDraft(next);
                probeOllama(next);
              }}
            >
              本地 Ollama
            </button>
            <button
              type="button"
              className={`btn btn-sm ${(draft.ai_provider || "ollama") === "openai" ? "btn-primary" : ""}`}
              style={{ flex: 1, justifyContent: "center" }}
              onClick={() => {
                const next = {
                  ...draft,
                  ai_provider: "openai",
                  openai_base_url: draft.openai_base_url || "https://api.deepseek.com/v1",
                  openai_model: draft.openai_model || "deepseek-chat",
                };
                setDraft(next);
                setOllama(null);
              }}
            >
              OpenAI 兼容 API
            </button>
          </div>

          {ollama && (
            <div
              style={{
                display: "flex",
                alignItems: "center",
                gap: 8,
                padding: "8px 11px",
                borderRadius: 8,
                marginBottom: 14,
                fontSize: 12.5,
                background: ollama.reachable ? "var(--sage-soft)" : "var(--seal-red-soft)",
                color: ollama.reachable ? "var(--sage)" : "var(--seal-red)",
              }}
            >
              {ollama.reachable ? <CheckCircle2 size={15} /> : <XCircle size={15} />}
              <span>
                {ollama.reachable
                  ? (draft.ai_provider || "ollama") === "openai"
                    ? `OpenAI 兼容接口连通正常${ollama.models.length ? ` · 可选 ${ollama.models.length} 个模型` : ""}`
                    : `Ollama 在线 · 已发现 ${ollama.models.length} 个本地模型`
                  : `无法连接：${ollama.error}`}
              </span>
            </div>
          )}

          {(draft.ai_provider || "ollama") === "openai" ? (
            <>
              <div style={{ display: "flex", flexWrap: "wrap", gap: 6, marginBottom: 12 }}>
                {[
                  { label: "DeepSeek", url: "https://api.deepseek.com/v1", model: "deepseek-chat" },
                  { label: "硅基流动", url: "https://api.siliconflow.cn/v1", model: "Qwen/Qwen2.5-72B-Instruct" },
                  { label: "智谱 GLM", url: "https://open.bigmodel.cn/api/paas/v4", model: "glm-4-flash" },
                  { label: "OpenRouter", url: "https://openrouter.ai/api/v1", model: "deepseek/deepseek-chat" },
                ].map((p) => (
                  <button
                    key={p.label}
                    type="button"
                    className="btn btn-sm"
                    style={{ fontSize: 11.5, padding: "3px 8px" }}
                    onClick={() =>
                      setDraft({
                        ...draft,
                        openai_base_url: p.url,
                        openai_model: p.model,
                      })
                    }
                  >
                    {p.label}
                  </button>
                ))}
              </div>

              <div className="form-group">
                <label className="form-label">Base URL（标准 OpenAI 兼容地址）</label>
                <input
                  className="text-input font-mono"
                  placeholder="https://api.deepseek.com/v1"
                  value={draft.openai_base_url || ""}
                  onChange={(e) => setDraft({ ...draft, openai_base_url: e.target.value })}
                />
              </div>

              <div className="form-group">
                <label className="form-label">API Key（仅保存在本机 config.json）</label>
                <input
                  type="password"
                  className="text-input font-mono"
                  placeholder="sk-..."
                  value={draft.openai_api_key || ""}
                  onChange={(e) => setDraft({ ...draft, openai_api_key: e.target.value })}
                />
              </div>

              <div className="form-group">
                <label className="form-label">主推理模型（Model ID）</label>
                <input
                  className="text-input font-mono"
                  list="openai-detected-models"
                  placeholder="deepseek-chat"
                  value={draft.openai_model || ""}
                  onChange={(e) => setDraft({ ...draft, openai_model: e.target.value })}
                />
                {ollama?.reachable && ollama.models.length > 0 && (
                  <datalist id="openai-detected-models">
                    {ollama.models.map((m) => (
                      <option key={m} value={m} />
                    ))}
                  </datalist>
                )}
              </div>

              <div className="form-group">
                <label className="form-label">视觉识图模型（选填，留空则沿用主模型）</label>
                <input
                  className="text-input font-mono"
                  placeholder="如 Qwen/Qwen2.5-VL-72B-Instruct 或留空"
                  value={draft.openai_vision_model || ""}
                  onChange={(e) => setDraft({ ...draft, openai_vision_model: e.target.value })}
                />
              </div>
            </>
          ) : (
            <>
              <div className="form-group">
                <label className="form-label">Ollama API 地址</label>
                <input
                  className="text-input font-mono"
                  value={draft.ollama_url}
                  onChange={(e) => setDraft({ ...draft, ollama_url: e.target.value })}
                />
              </div>

              <div className="form-group">
                <label className="form-label">🧠 深度推理主模型（Stage 2/3）</label>
                {ollama?.models?.length ? (
                  <select
                    className="select-input font-mono"
                    value={draft.brain_model}
                    onChange={(e) => setDraft({ ...draft, brain_model: e.target.value })}
                  >
                    {!ollama.models.includes(draft.brain_model) && (
                      <option value={draft.brain_model}>{draft.brain_model}</option>
                    )}
                    {ollama.models.map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))}
                  </select>
                ) : (
                  <input
                    className="text-input font-mono"
                    value={draft.brain_model}
                    onChange={(e) => setDraft({ ...draft, brain_model: e.target.value })}
                  />
                )}
              </div>

              <div className="form-group">
                <label className="form-label">👁️ 视觉识图模型（Stage 1 · keep_alive=0 秒放显存）</label>
                {ollama?.models?.length ? (
                  <select
                    className="select-input font-mono"
                    value={draft.vision_model}
                    onChange={(e) => setDraft({ ...draft, vision_model: e.target.value })}
                  >
                    {!ollama.models.includes(draft.vision_model) && (
                      <option value={draft.vision_model}>{draft.vision_model}</option>
                    )}
                    {ollama.models.map((m) => (
                      <option key={m} value={m}>
                        {m}
                      </option>
                    ))}
                  </select>
                ) : (
                  <input
                    className="text-input font-mono"
                    value={draft.vision_model}
                    onChange={(e) => setDraft({ ...draft, vision_model: e.target.value })}
                  />
                )}
              </div>
            </>
          )}

          <div className="grid-2">
            <div className="form-group">
              <label className="form-label">上下文长度 (num_ctx)</label>
              <input
                type="number"
                className="text-input font-mono"
                value={draft.num_ctx}
                onChange={(e) =>
                  setDraft({ ...draft, num_ctx: Number(e.target.value) || 12288 })
                }
              />
            </div>
            <div className="form-group">
              <label className="form-label">低置信度兜底阈值</label>
              <input
                type="number"
                step="0.05"
                min="0.1"
                max="0.95"
                className="text-input font-mono"
                value={draft.confidence_threshold}
                onChange={(e) =>
                  setDraft({
                    ...draft,
                    confidence_threshold: Number(e.target.value) || 0.6,
                  })
                }
              />
            </div>
          </div>
        </section>

        {/* Windows Native Integration Card */}
        <section className="card">
          <h2 className="font-serif" style={{ fontSize: 18, marginBottom: 14 }}>
            Windows 原生集成与行为偏好
          </h2>

          <div className="switch-row">
            <div>
              <div style={{ fontWeight: 600, fontSize: 13 }}>开机静默自启（托盘常驻）</div>
              <div className="form-hint">登录 Windows 时自动最小化到托盘，无黑框</div>
            </div>
            <button
              className={`btn btn-sm ${runtime?.autostart_enabled ? "btn-primary" : ""}`}
              onClick={handleAutostart}
            >
              <Power size={13} />
              <span>{runtime?.autostart_enabled ? "已开启" : "开启自启"}</span>
            </button>
          </div>

          <div className="switch-row">
            <div>
              <div style={{ fontWeight: 600, fontSize: 13 }}>右键菜单「发送到 → FolioMind」</div>
              <div className="form-hint">在任意文件夹右键直接投递（纯 Rust &lt;20ms 无窗派发）</div>
            </div>
            <button className="btn btn-sm" onClick={handleInstallSendTo}>
              <Send size={13} />
              <span>一键安装</span>
            </button>
          </div>

          <div className="switch-row">
            <div>
              <div style={{ fontWeight: 600, fontSize: 13 }}>Stage 3 暖缓存复核自审</div>
              <div className="form-hint">新建目录或置信度低于 85% 时自动二次红线复核</div>
            </div>
            <input
              type="checkbox"
              checked={draft.enable_self_critic}
              onChange={(e) => setDraft({ ...draft, enable_self_critic: e.target.checked })}
            />
          </div>

          <div className="switch-row">
            <div>
              <div style={{ fontWeight: 600, fontSize: 13 }}>Windows 11 原生 Toast 弹窗通知</div>
              <div className="form-hint">开始思考与整理完成时在右下角提示归档结果</div>
            </div>
            <input
              type="checkbox"
              checked={draft.enable_toast_notifications}
              onChange={(e) =>
                setDraft({ ...draft, enable_toast_notifications: e.target.checked })
              }
            />
          </div>

          <div className="switch-row">
            <div>
              <div style={{ fontWeight: 600, fontSize: 13 }}>点击关闭按钮时最小化到系统托盘</div>
              <div className="form-hint">保持 5 合 1 后台守护不中断</div>
            </div>
            <input
              type="checkbox"
              checked={draft.minimize_to_tray}
              onChange={(e) => setDraft({ ...draft, minimize_to_tray: e.target.checked })}
            />
          </div>

          <div className="grid-2" style={{ marginTop: 12 }}>
            <div className="form-group">
              <label className="form-label">主学习/工作子目录名</label>
              <input
                className="text-input"
                value={draft.university_subdir}
                onChange={(e) => setDraft({ ...draft, university_subdir: e.target.value })}
              />
            </div>
            <div className="form-group">
              <label className="form-label">日常与生活子目录名</label>
              <input
                className="text-input"
                value={draft.daily_subdir}
                onChange={(e) => setDraft({ ...draft, daily_subdir: e.target.value })}
              />
            </div>
          </div>
        </section>
      </div>

      {/* Smart Software Updater Card */}
      <section className="card" style={{ marginBottom: 18 }}>
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
            marginBottom: 14,
            flexWrap: "wrap",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <Sparkles size={17} color="var(--seal-red)" />
            <h2 className="font-serif" style={{ fontSize: 18 }}>
              智能软件更新
            </h2>
            <span className="pill pill-tag font-mono">当前 v{appVersion}</span>
            {updateInfo?.has_update && (
              <span className="pill pill-seal font-mono">
                发现新版本 v{updateInfo.latest_version}
              </span>
            )}
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
            <button
              className="btn btn-sm"
              onClick={handleCheckUpdate}
              disabled={checkingUpdate || applyingUpdate}
            >
              {checkingUpdate ? (
                <Loader2 size={13} className="spin-icon" />
              ) : (
                <RefreshCw size={13} />
              )}
              <span>{checkingUpdate ? "检查中..." : "立即检查更新"}</span>
            </button>
            {updateInfo?.html_url && (
              <button
                className="btn btn-sm"
                onClick={() => api.openPath(updateInfo.html_url)}
                title="在浏览器查看 GitHub Releases"
              >
                <ExternalLink size={13} />
                <span>发布页</span>
              </button>
            )}
          </div>
        </div>

        {updateInfo && (
          <div
            className={`update-status-banner ${
              updateInfo.has_update
                ? "is-available"
                : updateInfo.status === "error"
                ? "is-error"
                : "is-ok"
            }`}
          >
            <div
              style={{
                display: "flex",
                alignItems: "center",
                justifyContent: "space-between",
                gap: 10,
                flexWrap: "wrap",
              }}
            >
              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                {updateInfo.has_update ? (
                  <ArrowDownToLine size={15} />
                ) : updateInfo.status === "error" ? (
                  <XCircle size={15} />
                ) : (
                  <CheckCircle2 size={15} />
                )}
                <span>{updateInfo.message}</span>
              </div>
              <span className="font-mono" style={{ fontSize: 11.5, opacity: 0.8 }}>
                检查于 {updateInfo.checked_at}
              </span>
            </div>

            {updateInfo.has_update && updateInfo.release_notes && (
              <pre className="update-notes-box">{updateInfo.release_notes}</pre>
            )}

            {updateInfo.has_update && (
              <div
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 8,
                  marginTop: 10,
                  flexWrap: "wrap",
                }}
              >
                {updateInfo.download_url && (
                  <button
                    className="btn btn-primary btn-sm"
                    onClick={handleApplyUpdate}
                    disabled={applyingUpdate}
                  >
                    {applyingUpdate ? (
                      <Loader2 size={13} className="spin-icon" />
                    ) : (
                      <ArrowDownToLine size={13} />
                    )}
                    <span>
                      {applyingUpdate
                        ? "正在下载并热更新..."
                        : `一键下载并智能更新 (${
                            updateInfo.asset_kind === "installer" ? "安装向导" : "无感热替换"
                          })`}
                    </span>
                  </button>
                )}
                {!updateInfo.is_skipped && (
                  <button
                    className="btn btn-sm"
                    onClick={handleSkipVersion}
                    disabled={applyingUpdate}
                  >
                    忽略 v{updateInfo.latest_version}
                  </button>
                )}
              </div>
            )}

            {updateProgress &&
              (applyingUpdate ||
                updateProgress.stage === "ready" ||
                updateProgress.stage === "error") && (
                <div className="update-progress-wrap">
                  <div className="update-progress-meta">
                    <span>{updateProgress.message}</span>
                    <span className="font-mono">{Math.round(updateProgress.percent)}%</span>
                  </div>
                  <div className="update-progress-track">
                    <div
                      className="update-progress-fill"
                      style={{
                        width: `${Math.min(100, Math.max(0, updateProgress.percent))}%`,
                      }}
                    />
                  </div>
                </div>
              )}
          </div>
        )}

        <div className="switch-row" style={{ marginBottom: 12 }}>
          <div>
            <div style={{ fontWeight: 600, fontSize: 13 }}>启动后静默检查新版本</div>
            <div className="form-hint">
              启动 15 秒后及每 6 小时自动检测 GitHub Releases，智能匹配便携版/安装包并校验 SHA-256
            </div>
          </div>
          <input
            type="checkbox"
            checked={draft.enable_auto_update_check}
            onChange={(e) =>
              setDraft({ ...draft, enable_auto_update_check: e.target.checked })
            }
          />
        </div>

        <div className="grid-2">
          <div className="form-group" style={{ marginBottom: 0 }}>
            <label className="form-label">更新源仓库（GitHub owner/repo）</label>
            <input
              className="text-input font-mono"
              value={draft.update_repo}
              onChange={(e) => setDraft({ ...draft, update_repo: e.target.value })}
            />
          </div>
          <div className="form-group" style={{ marginBottom: 0 }}>
            <label className="form-label">下载加速镜像前缀（选填，留空直连）</label>
            <input
              className="text-input font-mono"
              placeholder="可选填自建或常用 GitHub 加速前缀，留空直连"
              value={draft.update_mirror_prefix}
              onChange={(e) =>
                setDraft({ ...draft, update_mirror_prefix: e.target.value })
              }
            />
          </div>
        </div>
      </section>


      {/* Path Settings */}
      <section className="card">
        <h2 className="font-serif" style={{ fontSize: 18, marginBottom: 14 }}>
          双总库与外围目录路径（仅保存在本机，不写入代码仓库）
        </h2>
        <div className="grid-2">
          {pathFields.map((f) => (
            <div key={f.key} className="form-group">
              <label className="form-label">{f.label}</label>
              <div className="input-row">
                <input
                  className="text-input font-mono"
                  value={String(draft[f.key] || "")}
                  onChange={(e) => setDraft({ ...draft, [f.key]: e.target.value })}
                />
                <button
                  className="btn btn-sm"
                  onClick={() => pickDir(f.key)}
                  title="浏览选择文件夹"
                >
                  <FolderSearch size={14} />
                </button>
              </div>
              <div className="form-hint">{f.hint}</div>
            </div>
          ))}
        </div>
      </section>
    </div>
  );
};
