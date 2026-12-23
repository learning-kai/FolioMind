use crate::config;
use crate::dedup::norm_path_key;
use crate::extractor::{self, truncate_chars};
use crate::models::{
    AppConfig, FileSearchHit, FileSearchResponse, FolderDnaReport, FolderFileBrief, KnowledgeEntry,
    VaultIndexResult,
};
use crate::ollama::parse_json_robust;
use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};
use walkdir::WalkDir;

pub const DNA_SIDECAR_FILENAME: &str = "00_目录DNA与文件简述.md";
pub const GLOBAL_DNA_INDEX_FILENAME: &str = "00_全局文件DNA与内容简述索引.md";

const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    "dist",
    "build",
    "target",
    ".obsidian",
    ".agents",
    ".claude",
    ".next",
    "coverage",
    ".cache",
];

const TEXT_READABLE_EXTS: &[&str] = &[
    ".pdf", ".docx", ".doc", ".pptx", ".ppt", ".xlsx", ".xls", ".md", ".txt", ".csv", ".json",
    ".yaml", ".yml", ".toml", ".py", ".rs", ".ts", ".tsx", ".js", ".jsx", ".c", ".cpp", ".h",
    ".java", ".go", ".sql", ".sh", ".ps1", ".html", ".xml", ".zip",
];

#[derive(Debug, Clone, Deserialize)]
struct DocBriefAi {
    #[serde(default)]
    doc_type: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    key_points: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    entities: Vec<String>,
}

pub fn is_sidecar_or_system_file(name: &str) -> bool {
    let low = name.to_lowercase();
    name.starts_with('.')
        || name.starts_with("~$")
        || low == "desktop.ini"
        || low == "thumbs.db"
        || name == DNA_SIDECAR_FILENAME
        || name == GLOBAL_DNA_INDEX_FILENAME
}

pub fn file_mtime_secs(path: &Path) -> i64 {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn format_modified_time(path: &Path) -> String {
    fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .map(|t| {
            let dt: DateTime<Local> = t.into();
            dt.format("%Y-%m-%d %H:%M").to_string()
        })
        .unwrap_or_default()
}

pub fn load_knowledge_map() -> BTreeMap<String, KnowledgeEntry> {
    let p = config::knowledge_index_path();
    fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str::<BTreeMap<String, KnowledgeEntry>>(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

pub fn save_knowledge_map(map: &BTreeMap<String, KnowledgeEntry>) -> Result<()> {
    let p = config::knowledge_index_path();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent).context("create knowledge index parent dir")?;
    }
    let tmp = p.with_extension("json.tmp");
    let body = serde_json::to_string_pretty(map)?;
    fs::write(&tmp, body).context("write temp file_knowledge_index.json")?;
    fs::rename(&tmp, &p).context("replace file_knowledge_index.json")?;
    Ok(())
}

pub fn relative_vault_path(cfg: &AppConfig, path: &Path) -> String {
    let p_str = path.to_string_lossy().to_string();
    let sync = cfg.sync_root.trim_end_matches(['\\', '/']);
    let proj = cfg.projects_root.trim_end_matches(['\\', '/']);
    let inbox = cfg.inbox_dir.trim_end_matches(['\\', '/']);
    if !sync.is_empty() && p_str.to_lowercase().starts_with(&sync.to_lowercase()) {
        let tail = p_str[sync.len()..].trim_start_matches(['\\', '/']);
        return if tail.is_empty() {
            "SYNC".to_string()
        } else {
            format!("SYNC\\{tail}")
        };
    }
    if !proj.is_empty() && p_str.to_lowercase().starts_with(&proj.to_lowercase()) {
        let tail = p_str[proj.len()..].trim_start_matches(['\\', '/']);
        return if tail.is_empty() {
            "PROJECTS".to_string()
        } else {
            format!("PROJECTS\\{tail}")
        };
    }
    if !inbox.is_empty() && p_str.to_lowercase().starts_with(&inbox.to_lowercase()) {
        let tail = p_str[inbox.len()..].trim_start_matches(['\\', '/']);
        return if tail.is_empty() {
            "INBOX".to_string()
        } else {
            format!("INBOX\\{tail}")
        };
    }
    p_str
}

/// Build a concise semantic Folder DNA fingerprint for a file or directory.
pub fn compute_folder_dna_label(cfg: &AppConfig, path: &Path) -> String {
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    let rel = relative_vault_path(cfg, dir);
    let mut ext_counts: HashMap<String, usize> = HashMap::new();
    let mut total_files = 0usize;
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            if !e.file_type().map(|t| t.is_file()).unwrap_or(false) {
                continue;
            }
            let name = e.file_name().to_string_lossy().to_string();
            if is_sidecar_or_system_file(&name) {
                continue;
            }
            total_files += 1;
            let ext = extractor::ext_lower(&e.path())
                .trim_start_matches('.')
                .to_uppercase();
            let label = if ext.is_empty() { "FILE".to_string() } else { ext };
            *ext_counts.entry(label).or_insert(0) += 1;
        }
    }
    if total_files == 0 {
        return rel;
    }
    let mut pairs: Vec<(String, usize)> = ext_counts.into_iter().collect();
    pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let top = pairs
        .into_iter()
        .take(3)
        .map(|(k, v)| format!("{k}×{v}"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("{rel} [共 {total_files} 件 · {top}]")
}

fn infer_fallback_doc_type(path: &Path) -> &'static str {
    let ext = extractor::ext_lower(path);
    match ext.as_str() {
        ".pdf" => "PDF 文档",
        ".docx" | ".doc" => "Word 文档",
        ".pptx" | ".ppt" => "演示文稿",
        ".xlsx" | ".xls" | ".csv" => "数据表格",
        ".md" | ".txt" => "笔记文档",
        ".zip" | ".7z" | ".rar" => "归档压缩包",
        ".png" | ".jpg" | ".jpeg" | ".webp" => "图像资料",
        _ if extractor::CODE_EXTS.contains(&ext.as_str()) => "代码脚本",
        _ => "通用文件",
    }
}

async fn analyze_document_with_ollama(
    cfg: &AppConfig,
    name: &str,
    folder_dna: &str,
    preview: &str,
) -> Result<(DocBriefAi, String)> {
    let system_prompt = "你是 FolioMind（智匣）的本地文档内容智能识别与检索建档专家。\
请根据文件名、所在目录 DNA 以及提取的文档正文摘录，生成高信息密度的结构化内容简述与检索关键词，帮助用户在 Win顺/Everything/MCP 中通过内容或主题一秒找到该文件。\
严格输出合法 JSON 对象，不要输出 Markdown 代码块或任何多余文字。";

    let user_prompt = format!(
        "请识别以下文档内容并输出结构化 JSON：\n\
        - 文件名：{name}\n\
        - 所属目录 DNA：{folder_dna}\n\
        - 提取正文摘录：\n{}\n\n\
        请严格按以下 JSON Schema 输出：\n\
        {{\n\
          \"doc_type\": \"2~6字文档类型，如：课程讲义 / 实验报告 / 学术论文 / 合同协议 / 财务票据 / 项目源码 / 个人笔记 / 简历证明 / 参考模板 / 会议纪要 / 图像资料\",\n\
          \"summary\": \"1~2句高信息密度中文内容简述（60~140字），说清楚这份文件具体讲什么、包含哪些关键信息或用途\",\n\
          \"key_points\": [\"核心要点1\", \"核心要点2\", \"核心要点3\"],\n\
          \"tags\": [\"高检索价值标签1\", \"标签2\", \"标签3\", \"标签4\"],\n\
          \"entities\": [\"涉及的课程/项目/人名/机构/时间等关键实体\"]\n\
        }}",
        if preview.trim().is_empty() {
            "（该文件无可提取纯文本，请结合文件名与目录 DNA 给出客观简述）"
        } else {
            preview
        }
    );

    let client = Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .unwrap_or_else(|_| Client::new());
    let endpoint = format!("{}/api/chat", cfg.ollama_url.trim_end_matches('/'));

    let mut models = vec![cfg.brain_model.clone()];
    if !cfg.fallback_model.trim().is_empty() && cfg.fallback_model != cfg.brain_model {
        models.push(cfg.fallback_model.clone());
    }

    let mut last_err = anyhow::anyhow!("Ollama 未返回有效结果");
    for model in models {
        let payload = json!({
            "model": model,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_prompt }
            ],
            "stream": false,
            "think": false,
            "format": "json",
            "keep_alive": "2m",
            "options": {
                "temperature": 0.12,
                "num_ctx": cfg.num_ctx.min(8192)
            }
        });
        match client.post(&endpoint).json(&payload).send().await {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(v) = resp.json::<Value>().await {
                    let content = v
                        .get("message")
                        .and_then(|m| m.get("content"))
                        .and_then(|c| c.as_str())
                        .unwrap_or("");
                    match parse_json_robust::<DocBriefAi>(content) {
                        Ok(parsed) => return Ok((parsed, model)),
                        Err(e) => last_err = e,
                    }
                }
            }
            Ok(resp) => {
                last_err = anyhow::anyhow!("Ollama ({model}) HTTP {}", resp.status());
            }
            Err(e) => {
                last_err = anyhow::anyhow!("Ollama ({model}) 请求失败：{e}");
            }
        }
    }
    Err(last_err)
}

/// Inspect a single document, extract its content, generate AI brief + Folder DNA,
/// persist to `file_knowledge_index.json`, and optionally update the folder's WinShun-friendly sidecar.
pub async fn inspect_and_brief_file(
    cfg: &AppConfig,
    path: &Path,
    force_refresh: bool,
    write_sidecar: bool,
) -> Result<KnowledgeEntry> {
    if !path.exists() {
        anyhow::bail!("文件不存在：{}", path.display());
    }
    let key = norm_path_key(path);
    let mtime = file_mtime_secs(path);
    let size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mut map = load_knowledge_map();

    if !force_refresh {
        if let Some(existing) = map.get(&key) {
            if existing.ai_analyzed
                && existing.mtime_secs == mtime
                && !existing.summary.trim().is_empty()
            {
                return Ok(existing.clone());
            }
        }
    }

    let extracted = extractor::extract_item_preview(cfg, path, None, true).await;
    let folder_dna = compute_folder_dna_label(cfg, path);
    let snippet = truncate_chars(&extracted.preview, 1800);

    let (doc_type, summary, key_points, tags, entities, ai_analyzed) =
        match analyze_document_with_ollama(cfg, &extracted.name, &folder_dna, &snippet).await {
            Ok((ai, _model)) => {
                let dt = if ai.doc_type.trim().is_empty() {
                    infer_fallback_doc_type(path).to_string()
                } else {
                    ai.doc_type.trim().to_string()
                };
                let sum = if ai.summary.trim().is_empty() {
                    truncate_chars(&snippet, 140)
                } else {
                    ai.summary.trim().to_string()
                };
                let kp: Vec<String> = ai
                    .key_points
                    .into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .take(5)
                    .collect();
                let tg: Vec<String> = ai
                    .tags
                    .into_iter()
                    .map(|s| s.trim().trim_start_matches('#').to_string())
                    .filter(|s| !s.is_empty())
                    .take(6)
                    .collect();
                let ent: Vec<String> = ai
                    .entities
                    .into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .take(6)
                    .collect();
                (dt, sum, kp, tg, ent, true)
            }
            Err(_) => {
                let dt = infer_fallback_doc_type(path).to_string();
                let fallback_sum = if !snippet.trim().is_empty() {
                    truncate_chars(&snippet.replace('\n', " "), 160)
                } else {
                    format!("位于 {folder_dna} 的 {dt}（离线模式，可稍后点击 AI 重新识别）")
                };
                (dt, fallback_sum, Vec::new(), Vec::new(), Vec::new(), false)
            }
        };

    let target_root = if relative_vault_path(cfg, path).starts_with("PROJECTS") {
        "PROJECTS".to_string()
    } else {
        "SYNC".to_string()
    };

    let entry = KnowledgeEntry {
        path: path.to_string_lossy().to_string(),
        src_name: extracted.name,
        summary,
        tags,
        reason: if ai_analyzed {
            "本地 AI 内容智能识别".to_string()
        } else {
            "本地正文提取（离线降级）".to_string()
        },
        confidence: if ai_analyzed { 0.92 } else { 0.6 },
        timestamp: Local::now().format("%Y-%m-%d %H:%M:%S").to_string(),
        target_root,
        doc_type,
        key_points,
        entities,
        folder_dna,
        content_snippet: truncate_chars(&snippet, 900),
        file_size: size,
        mtime_secs: mtime,
        ai_analyzed,
    };

    map.insert(key, entry.clone());
    save_knowledge_map(&map)?;

    if write_sidecar {
        if let Some(parent) = path.parent() {
            let _ = write_folder_dna_sidecar(cfg, parent, &map);
        }
    }

    Ok(entry)
}

/// Write a WinShun / Everything / Obsidian / Explorer friendly `00_目录DNA与文件简述.md`
/// inside `dir` summarizing its Directory DNA and every contained file's AI brief & tags.
pub fn write_folder_dna_sidecar(
    cfg: &AppConfig,
    dir: &Path,
    map: &BTreeMap<String, KnowledgeEntry>,
) -> Option<String> {
    if !dir.is_dir() {
        return None;
    }
    if let Some(name) = dir.file_name().and_then(|s| s.to_str()) {
        if name.starts_with('.') || SKIP_DIRS.contains(&name) {
            return None;
        }
    }

    let mut subdirs: Vec<String> = Vec::new();
    let mut files: Vec<PathBuf> = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return None;
    };
    for e in rd.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_str()) {
                subdirs.push(name);
            }
        } else if p.is_file() && !is_sidecar_or_system_file(&name) {
            files.push(p);
        }
    }
    subdirs.sort();
    files.sort();

    if files.is_empty() && subdirs.is_empty() {
        return None;
    }

    let dna_label = compute_folder_dna_label(cfg, dir);
    let mut all_tags: BTreeSet<String> = BTreeSet::new();
    let mut file_sections: Vec<String> = Vec::new();

    for f in &files {
        let fname = f
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let key = norm_path_key(f);
        let size_kb = fs::metadata(f).map(|m| m.len() / 1024).unwrap_or(0);
        let mtime_s = format_modified_time(f);

        if let Some(ent) = map.get(&key) {
            for t in &ent.tags {
                all_tags.insert(t.clone());
            }
            let dt = if ent.doc_type.is_empty() {
                infer_fallback_doc_type(f).to_string()
            } else {
                ent.doc_type.clone()
            };
            let tags_s = ent
                .tags
                .iter()
                .map(|t| format!("#{t}"))
                .collect::<Vec<_>>()
                .join(" ");
            let ent_s = if ent.entities.is_empty() {
                String::new()
            } else {
                format!(" | 实体：{}", ent.entities.join("、"))
            };
            let kp_s = if ent.key_points.is_empty() {
                String::new()
            } else {
                format!(
                    "\n  - 要点：{}",
                    ent.key_points.join("；")
                )
            };
            file_sections.push(format!(
                "- **{fname}** (`{dt}` · {size_kb} KB · {mtime_s})\n  - 简述：{}\n  - 关键词：{}{}{}",
                ent.summary,
                if tags_s.is_empty() { "无" } else { &tags_s },
                ent_s,
                kp_s
            ));
        } else {
            let dt = infer_fallback_doc_type(f);
            file_sections.push(format!(
                "- **{fname}** (`{dt}` · {size_kb} KB · {mtime_s}) — _尚未生成 AI 简述_"
            ));
        }
    }

    let tags_line = if all_tags.is_empty() {
        "暂无".to_string()
    } else {
        all_tags
            .into_iter()
            .take(16)
            .map(|t| format!("#{t}"))
            .collect::<Vec<_>>()
            .join(" ")
    };

    let subdirs_line = if subdirs.is_empty() {
        "无".to_string()
    } else {
        subdirs.join("、")
    };

    let content = format!(
        "# 目录 DNA 与文件简述\n\n\
        > **目录 DNA**：`{dna_label}`  \n\
        > **绝对路径**：`{}`  \n\
        > **子目录**：{subdirs_line}  \n\
        > **主题关键词**：{tags_line}  \n\
        > **更新时间**：`{}`（由 FolioMind 自动维护，支持 Win顺 / Everything / Obsidian / MCP 秒搜）\n\n\
        ## 文件内容简述清单（共 {} 项）\n\n\
        {}\n",
        dir.display(),
        Local::now().format("%Y-%m-%d %H:%M"),
        files.len(),
        if file_sections.is_empty() {
            "_（当前层级无直接文件，请查看子目录）_".to_string()
        } else {
            file_sections.join("\n")
        }
    );

    let sidecar_path = dir.join(DNA_SIDECAR_FILENAME);
    if fs::write(&sidecar_path, content).is_ok() {
        Some(sidecar_path.to_string_lossy().to_string())
    } else {
        None
    }
}

/// Write a unified global DNA + brief index file into both `sync_root` and `obsidian_vault`
/// so WinShun and Obsidian can search every indexed file's brief in one place.
pub fn write_global_dna_index(
    cfg: &AppConfig,
    map: &BTreeMap<String, KnowledgeEntry>,
) -> Option<String> {
    if map.is_empty() {
        return None;
    }
    let mut by_dir: BTreeMap<String, Vec<&KnowledgeEntry>> = BTreeMap::new();
    for entry in map.values() {
        let p = Path::new(&entry.path);
        if !p.exists() {
            continue;
        }
        let dir_label = if !entry.folder_dna.is_empty() {
            entry.folder_dna.clone()
        } else {
            compute_folder_dna_label(cfg, p)
        };
        by_dir.entry(dir_label).or_default().push(entry);
    }

    let total_live: usize = by_dir.values().map(|v| v.len()).sum();
    let mut lines = vec![
        "# 全局文件目录 DNA 与内容简述索引（FolioMind）".to_string(),
        String::new(),
        format!(
            "> 共收录 **{total_live}** 份有效文件的 AI 内容简述与目录 DNA，更新于 `{}`。可直接用 **Win顺 / Obsidian / Everything** 检索关键词、简述或实体直达原文件。",
            Local::now().format("%Y-%m-%d %H:%M")
        ),
        String::new(),
    ];

    for (dir_dna, mut entries) in by_dir {
        entries.sort_by(|a, b| a.src_name.cmp(&b.src_name));
        lines.push(format!("## {dir_dna}"));
        lines.push(String::new());
        for ent in entries {
            let fname = Path::new(&ent.path)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| ent.src_name.clone());
            let dt = if ent.doc_type.is_empty() {
                "文档"
            } else {
                &ent.doc_type
            };
            let tags_s = ent
                .tags
                .iter()
                .map(|t| format!("#{t}"))
                .collect::<Vec<_>>()
                .join(" ");
            lines.push(format!(
                "- **{fname}** (`{dt}`) — {} {}  \n  路径：`{}`",
                ent.summary, tags_s, ent.path
            ));
        }
        lines.push(String::new());
    }

    let body = lines.join("\n");
    let mut written_path: Option<String> = None;

    if !cfg.sync_root.trim().is_empty() && Path::new(&cfg.sync_root).exists() {
        let p = Path::new(&cfg.sync_root).join(GLOBAL_DNA_INDEX_FILENAME);
        if fs::write(&p, &body).is_ok() {
            written_path = Some(p.to_string_lossy().to_string());
        }
    }

    if !cfg.obsidian_vault.trim().is_empty() && Path::new(&cfg.obsidian_vault).exists() {
        let atlas_dir = Path::new(&cfg.obsidian_vault).join("00_个人文件全景知识图谱");
        if fs::create_dir_all(&atlas_dir).is_ok() {
            let p = atlas_dir.join(GLOBAL_DNA_INDEX_FILENAME);
            if fs::write(&p, &body).is_ok() && written_path.is_none() {
                written_path = Some(p.to_string_lossy().to_string());
            }
        }
    }

    written_path
}

/// Build a structured Folder DNA + file briefs report for any directory (used by MCP & GUI).
pub fn get_folder_dna_report(
    cfg: &AppConfig,
    dir: &Path,
    max_depth: usize,
    include_briefs: bool,
) -> Result<FolderDnaReport> {
    if !dir.is_dir() {
        anyhow::bail!("目录不存在：{}", dir.display());
    }
    let map = load_knowledge_map();
    let rel_path = relative_vault_path(cfg, dir);
    let dna_summary = compute_folder_dna_label(cfg, dir);

    let mut subfolders = Vec::new();
    let mut files = Vec::new();

    for entry in WalkDir::new(dir)
        .min_depth(1)
        .max_depth(max_depth.clamp(1, 4))
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            if e.file_type().is_dir() {
                !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_ref())
            } else {
                !is_sidecar_or_system_file(&name)
            }
        })
        .flatten()
    {
        let p = entry.path();
        if entry.file_type().is_dir() {
            let r = p
                .strip_prefix(dir)
                .unwrap_or(p)
                .to_string_lossy()
                .replace('/', "\\");
            subfolders.push(r);
        } else if entry.file_type().is_file() {
            let name = entry.file_name().to_string_lossy().to_string();
            let ext = extractor::ext_lower(p);
            let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let modified_at = format_modified_time(p);
            let key = norm_path_key(p);

            let (doc_type, brief, tags, ai_analyzed) = if include_briefs {
                if let Some(ent) = map.get(&key) {
                    (
                        if ent.doc_type.is_empty() {
                            infer_fallback_doc_type(p).to_string()
                        } else {
                            ent.doc_type.clone()
                        },
                        ent.summary.clone(),
                        ent.tags.clone(),
                        ent.ai_analyzed,
                    )
                } else {
                    (infer_fallback_doc_type(p).to_string(), String::new(), Vec::new(), false)
                }
            } else {
                (infer_fallback_doc_type(p).to_string(), String::new(), Vec::new(), false)
            };

            files.push(FolderFileBrief {
                name,
                path: p.to_string_lossy().to_string(),
                ext,
                size_bytes,
                modified_at,
                doc_type,
                brief,
                tags,
                ai_analyzed,
            });
            if files.len() >= 150 {
                break;
            }
        }
    }

    let sidecar = dir.join(DNA_SIDECAR_FILENAME);
    Ok(FolderDnaReport {
        dir_path: dir.to_string_lossy().to_string(),
        rel_path,
        dna_summary,
        file_count: files.len(),
        subdir_count: subfolders.len(),
        subfolders,
        files,
        sidecar_path: sidecar.exists().then(|| sidecar.to_string_lossy().to_string()),
    })
}

pub fn tokenize_query(query: &str) -> Vec<String> {
    query
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | '、' | ';' | '；' | '/' | '\\'))
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn quick_peek_text(path: &Path) -> String {
    let ext = extractor::ext_lower(path);
    match ext.as_str() {
        ".pdf" => extractor::extract_pdf_text(path, 1600).1,
        ".docx" => {
            if let Ok(file) = fs::File::open(path) {
                if let Ok(mut zip) = zip::ZipArchive::new(file) {
                    if let Ok(mut f) = zip.by_name("word/document.xml") {
                        let mut buf = Vec::new();
                        if std::io::Read::read_to_end(&mut f, &mut buf).is_ok() {
                            let raw = String::from_utf8_lossy(&buf);
                            let re = regex::Regex::new(r"<[^>]+>").ok();
                            if let Some(re) = re {
                                return truncate_chars(&re.replace_all(&raw, " "), 1600);
                            }
                        }
                    }
                }
            }
            String::new()
        }
        ".doc" | ".xls" | ".ppt" => extractor::extract_legacy_ole(path, 1600),
        ".md" | ".txt" | ".csv" | ".json" | ".yaml" | ".yml" | ".toml" | ".py" | ".rs" | ".ts"
        | ".tsx" | ".js" | ".jsx" | ".c" | ".cpp" | ".h" | ".java" | ".go" | ".sql" | ".sh"
        | ".ps1" => fs::read_to_string(path)
            .map(|s| truncate_chars(&s, 1600))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

/// Smart multi-signal file search combining filename, Folder DNA, AI content briefs,
/// tags/entities, and optional on-demand deep document content scanning + auto-briefing.
pub async fn smart_find_files(
    cfg: &AppConfig,
    query: &str,
    root_dir: Option<&str>,
    deep_content_scan: bool,
    auto_brief_unindexed: bool,
    limit: usize,
) -> Result<FileSearchResponse> {
    let t0 = Instant::now();
    let tokens = tokenize_query(query);
    let q_low = query.trim().to_lowercase();
    let cap = limit.clamp(1, 60);

    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(custom) = root_dir.filter(|s| !s.trim().is_empty()) {
        roots.push(PathBuf::from(custom));
    } else {
        if !cfg.sync_root.trim().is_empty() && Path::new(&cfg.sync_root).exists() {
            roots.push(PathBuf::from(&cfg.sync_root));
        }
        if !cfg.projects_root.trim().is_empty() && Path::new(&cfg.projects_root).exists() {
            roots.push(PathBuf::from(&cfg.projects_root));
        }
        if !cfg.inbox_dir.trim().is_empty() && Path::new(&cfg.inbox_dir).exists() {
            roots.push(PathBuf::from(&cfg.inbox_dir));
        }
    }

    let map = load_knowledge_map();
    let mut total_scanned = 0usize;
    let mut deep_peeks_used = 0usize;
    let mut hits: Vec<FileSearchHit> = Vec::new();
    let mut seen_keys: BTreeSet<String> = BTreeSet::new();

    for root in roots {
        if !root.exists() {
            continue;
        }
        let walker = WalkDir::new(&root)
            .max_depth(8)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                if e.file_type().is_dir() {
                    !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_ref())
                } else {
                    !is_sidecar_or_system_file(&name)
                }
            });

        for entry in walker.flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            let key = norm_path_key(p);
            if !seen_keys.insert(key.clone()) {
                continue;
            }
            total_scanned += 1;

            let name = entry.file_name().to_string_lossy().to_string();
            let name_low = name.to_lowercase();
            let rel_path = relative_vault_path(cfg, p);
            let rel_low = rel_path.to_lowercase();
            let ext = extractor::ext_lower(p);
            let known = map.get(&key);

            let mut score = 0.0f64;
            let mut matched_in: Vec<String> = Vec::new();

            if tokens.is_empty() {
                // Empty query: return recently indexed files first
                if let Some(k) = known {
                    score = if k.ai_analyzed { 10.0 } else { 5.0 };
                    matched_in.push("已建档".to_string());
                } else {
                    continue;
                }
            } else {
                // 1. Filename match
                let mut fn_hits = 0usize;
                for tok in &tokens {
                    if name_low.contains(tok) {
                        fn_hits += 1;
                    }
                }
                if fn_hits > 0 {
                    score += 30.0 * (fn_hits as f64 / tokens.len() as f64);
                    if name_low.contains(&q_low) {
                        score += 18.0;
                    }
                    matched_in.push("文件名".to_string());
                }

                // 2. Folder DNA / relative path match
                let folder_dna_low = known
                    .map(|k| k.folder_dna.to_lowercase())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| rel_low.clone());
                let mut dna_hits = 0usize;
                for tok in &tokens {
                    if rel_low.contains(tok) || folder_dna_low.contains(tok) {
                        dna_hits += 1;
                    }
                }
                if dna_hits > 0 {
                    score += 22.0 * (dna_hits as f64 / tokens.len() as f64);
                    matched_in.push("目录DNA".to_string());
                }

                // 3. AI Content Brief / Tags / Key Points / Entities / Cached Snippet
                if let Some(k) = known {
                    let brief_blob = format!(
                        "{} {} {} {} {}",
                        k.summary,
                        k.doc_type,
                        k.key_points.join(" "),
                        k.tags.join(" "),
                        k.entities.join(" ")
                    )
                    .to_lowercase();
                    let mut brief_hits = 0usize;
                    for tok in &tokens {
                        if brief_blob.contains(tok) {
                            brief_hits += 1;
                        }
                    }
                    if brief_hits > 0 {
                        score += 42.0 * (brief_hits as f64 / tokens.len() as f64);
                        if brief_blob.contains(&q_low) {
                            score += 15.0;
                        }
                        matched_in.push("内容简述".to_string());
                    } else if !k.content_snippet.is_empty() {
                        let snip_low = k.content_snippet.to_lowercase();
                        let snip_hits = tokens.iter().filter(|t| snip_low.contains(t.as_str())).count();
                        if snip_hits > 0 {
                            score += 26.0 * (snip_hits as f64 / tokens.len() as f64);
                            matched_in.push("缓存正文".to_string());
                        }
                    }
                } else if deep_content_scan
                    && score == 0.0
                    && deep_peeks_used < 80
                    && TEXT_READABLE_EXTS.contains(&ext.as_str())
                {
                    let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
                    if size > 0 && size <= 15 * 1024 * 1024 {
                        deep_peeks_used += 1;
                        let peek = quick_peek_text(p).to_lowercase();
                        let peek_hits = tokens.iter().filter(|t| peek.contains(t.as_str())).count();
                        if peek_hits > 0 {
                            score += 28.0 * (peek_hits as f64 / tokens.len() as f64);
                            matched_in.push("正文全文".to_string());
                        }
                    }
                }
            }

            if score <= 0.0 {
                continue;
            }

            let size_bytes = entry.metadata().map(|m| m.len()).unwrap_or(0);
            let modified_at = format_modified_time(p);
            let folder_dna = known
                .map(|k| k.folder_dna.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| compute_folder_dna_label(cfg, p));

            hits.push(FileSearchHit {
                path: p.to_string_lossy().to_string(),
                name,
                ext,
                folder_dna,
                brief: known.map(|k| k.summary.clone()).unwrap_or_default(),
                doc_type: known
                    .map(|k| k.doc_type.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| infer_fallback_doc_type(p).to_string()),
                key_points: known.map(|k| k.key_points.clone()).unwrap_or_default(),
                tags: known.map(|k| k.tags.clone()).unwrap_or_default(),
                entities: known.map(|k| k.entities.clone()).unwrap_or_default(),
                matched_in,
                score: (score * 10.0).round() / 10.0,
                size_bytes,
                modified_at,
                ai_analyzed: known.map(|k| k.ai_analyzed).unwrap_or(false),
            });
        }
    }

    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.ai_analyzed.cmp(&a.ai_analyzed))
            .then_with(|| b.modified_at.cmp(&a.modified_at))
    });
    hits.truncate(cap);

    // Optional: auto-generate AI content briefs for top unindexed hits (up to 3 per call)
    if auto_brief_unindexed {
        let mut briefed = 0usize;
        for hit in &mut hits {
            if briefed >= 3 {
                break;
            }
            if !hit.ai_analyzed && hit.brief.is_empty() {
                if let Ok(ent) = inspect_and_brief_file(cfg, Path::new(&hit.path), false, true).await {
                    hit.brief = ent.summary;
                    hit.doc_type = ent.doc_type;
                    hit.key_points = ent.key_points;
                    hit.tags = ent.tags;
                    hit.entities = ent.entities;
                    hit.folder_dna = ent.folder_dna;
                    hit.ai_analyzed = ent.ai_analyzed;
                    briefed += 1;
                }
            }
        }
    }

    Ok(FileSearchResponse {
        query: query.to_string(),
        total_scanned,
        indexed_count: map.len(),
        hits,
        elapsed_ms: t0.elapsed().as_millis(),
    })
}

/// Incrementally scan vault directories, generate AI content briefs for unindexed/modified files,
/// and write `00_目录DNA与文件简述.md` sidecars + global index for WinShun / Obsidian / MCP.
pub async fn batch_index_vault_briefs<F>(
    cfg: &AppConfig,
    root_dir: Option<&str>,
    max_files: usize,
    write_sidecars: bool,
    on_stage: F,
) -> Result<VaultIndexResult>
where
    F: Fn(&str),
{
    let t0 = Instant::now();
    let limit = max_files.clamp(1, 200);
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(custom) = root_dir.filter(|s| !s.trim().is_empty()) {
        roots.push(PathBuf::from(custom));
    } else {
        if !cfg.sync_root.trim().is_empty() && Path::new(&cfg.sync_root).exists() {
            roots.push(PathBuf::from(&cfg.sync_root));
        }
        if !cfg.projects_root.trim().is_empty() && Path::new(&cfg.projects_root).exists() {
            roots.push(PathBuf::from(&cfg.projects_root));
        }
    }

    let existing_map = load_knowledge_map();
    let mut scanned_files = 0usize;
    let mut skipped_unchanged = 0usize;
    let mut to_analyze: Vec<PathBuf> = Vec::new();
    let mut touched_dirs: BTreeSet<PathBuf> = BTreeSet::new();

    on_stage("正在扫描目录结构与增量变更文件...");
    for root in &roots {
        let walker = WalkDir::new(root)
            .max_depth(6)
            .sort_by_file_name()
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name().to_string_lossy();
                if e.file_type().is_dir() {
                    !name.starts_with('.') && !SKIP_DIRS.contains(&name.as_ref())
                } else {
                    !is_sidecar_or_system_file(&name)
                }
            });

        for entry in walker.flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let p = entry.path();
            let ext = extractor::ext_lower(p);
            if !TEXT_READABLE_EXTS.contains(&ext.as_str()) {
                continue;
            }
            scanned_files += 1;
            if let Some(parent) = p.parent() {
                touched_dirs.insert(parent.to_path_buf());
            }
            let key = norm_path_key(p);
            let mtime = file_mtime_secs(p);
            if let Some(ent) = existing_map.get(&key) {
                if ent.ai_analyzed && ent.mtime_secs == mtime && !ent.summary.trim().is_empty() {
                    skipped_unchanged += 1;
                    continue;
                }
            }
            if to_analyze.len() < limit {
                to_analyze.push(p.to_path_buf());
            }
        }
    }

    let mut newly_analyzed = 0usize;
    let mut failed = 0usize;
    let total_batch = to_analyze.len();

    for (idx, file_path) in to_analyze.iter().enumerate() {
        let fname = file_path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        on_stage(&format!(
            "正在智能识别文档简述 ({}/{})：{fname}",
            idx + 1,
            total_batch
        ));
        match inspect_and_brief_file(cfg, file_path, false, false).await {
            Ok(_) => newly_analyzed += 1,
            Err(_) => failed += 1,
        }
    }

    let latest_map = load_knowledge_map();
    let mut sidecars_written = 0usize;
    if write_sidecars {
        on_stage("正在写入各目录 00_目录DNA与文件简述.md（赋能 Win顺 检索）...");
        for dir in touched_dirs {
            if write_folder_dna_sidecar(cfg, &dir, &latest_map).is_some() {
                sidecars_written += 1;
            }
        }
    }

    on_stage("正在刷新全局目录 DNA 与内容简述总索引...");
    let global_index_path = write_global_dna_index(cfg, &latest_map);

    Ok(VaultIndexResult {
        scanned_files,
        newly_analyzed,
        skipped_unchanged,
        failed,
        sidecars_written,
        global_index_path,
        elapsed_ms: t0.elapsed().as_millis(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tokenize_query_chinese_and_english() {
        let toks = tokenize_query("信号与系统 作业, FFT/报告");
        assert_eq!(toks, vec!["信号与系统", "作业", "fft", "报告"]);
    }

    #[test]
    fn test_sidecar_skip_rule() {
        assert!(is_sidecar_or_system_file(DNA_SIDECAR_FILENAME));
        assert!(is_sidecar_or_system_file(GLOBAL_DNA_INDEX_FILENAME));
        assert!(is_sidecar_or_system_file("desktop.ini"));
        assert!(!is_sidecar_or_system_file("实验报告.pdf"));
    }
}
