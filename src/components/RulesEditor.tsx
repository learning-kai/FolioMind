import React, { useEffect, useState } from "react";
import { Check, FileText, Plus, Save } from "lucide-react";
import { api } from "../lib/api";

interface RulesEditorProps {
  onNotify: (msg: string) => void;
}

const QUICK_RULES = [
  {
    label: "区分本人正式稿与外部模板",
    snippet:
      "\n- 凡是外部参考范例、通用模板或提示词包，统一放进独立的 `写作模板与参考范例` 目录，绝不与本人正式提交稿混放。",
  },
  {
    label: "同批成套资料内聚",
    snippet:
      "\n- 同一批次拖入的多份关联资料保持内聚，放进同一个清晰中文专题目录，不要拆散。",
  },
  {
    label: "代码与文档双库严分",
    snippet:
      "\n- 所有源码、Git 仓库、脚本与插件一律进本地 Projects 代码库；所有日常/学习文档进云同步文档库。",
  },
  {
    label: "低置信度进待人工确认",
    snippet:
      "\n- 信息残缺无法判断归属的文件，宁可放入 `待人工确认` 目录，绝不瞎猜乱放。",
  },
];

export const RulesEditor: React.FC<RulesEditorProps> = ({ onNotify }) => {
  const [text, setText] = useState("");
  const [savedText, setSavedText] = useState("");
  const [saving, setSaving] = useState(false);

  useEffect(() => {
    api.getRules().then((r) => {
      setText(r);
      setSavedText(r);
    });
  }, []);

  const dirty = text !== savedText;

  const handleSave = async () => {
    setSaving(true);
    try {
      await api.saveRules(text);
      setSavedText(text);
      onNotify("规则与个人身份档案已保存，下次整理立即生效");
    } catch (e) {
      onNotify(`保存失败：${String(e)}`);
    } finally {
      setSaving(false);
    }
  };

  const appendSnippet = (snippet: string) => {
    setText((prev) => prev.trimEnd() + snippet + "\n");
  };

  return (
    <div>
      <header className="page-header">
        <div>
          <div className="page-kicker">Persona & Permanent Memory</div>
          <h1 className="page-title">个人身份档案与分类铁律</h1>
        </div>
        <div className="page-actions">
          <button
            className="btn btn-primary"
            onClick={handleSave}
            disabled={!dirty || saving}
          >
            {dirty ? <Save size={15} /> : <Check size={15} />}
            <span>{saving ? "保存中..." : dirty ? "保存规则（实时生效）" : "已同步最新"}</span>
          </button>
        </div>
      </header>

      <div className="card" style={{ marginBottom: 16 }}>
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            flexWrap: "wrap",
            gap: 10,
            marginBottom: 12,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 8, fontSize: 13, color: "var(--ink-secondary)" }}>
            <FileText size={15} color="var(--seal-red)" />
            <span>
              本文件存在你的本地整理箱 <span className="font-mono">00_整理规则与记忆.md</span>，绝不会上传到 GitHub，每次整理前由 27B 模型以最高优先级读取。
            </span>
          </div>
        </div>

        <div style={{ display: "flex", gap: 8, flexWrap: "wrap", marginBottom: 14 }}>
          {QUICK_RULES.map((q) => (
            <button
              key={q.label}
              className="btn btn-sm"
              onClick={() => appendSnippet(q.snippet)}
            >
              <Plus size={12} />
              <span>{q.label}</span>
            </button>
          ))}
        </div>

        <textarea
          className="rules-textarea"
          value={text}
          onChange={(e) => setText(e.target.value)}
          spellCheck={false}
          placeholder="用大白话写下你的专业、项目主线和分类偏好..."
        />
      </div>
    </div>
  );
};
