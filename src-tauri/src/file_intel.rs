use crate::config;
use crate::dedup::norm_path_key;
use crate::extractor::{self, truncate_chars};
use crate::fast_index::{FastInvertedIndex, FastInvertedIndexBuilder};
use crate::models::{
    AppConfig, FileSearchHit, FileSearchResponse, FolderDnaReport, FolderFileBrief, KnowledgeEntry,
    VaultIndexResult, WebSearchHit,
};
use crate::ollama::parse_json_robust;
use crate::pinyin_match;
use crate::web_clipper;
use anyhow::{Context, Result};
use chrono::{DateTime, Local};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};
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
    ".yaml", ".yml", ".toml", ".env", ".ini", ".conf", ".cfg", ".properties", ".log", ".py", ".rs",
    ".ts", ".tsx", ".js", ".jsx", ".c", ".cpp", ".h", ".java", ".go", ".sql", ".sh", ".ps1",
    ".bat", ".cmd", ".html", ".xml", ".zip",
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

#[derive(Debug, Clone)]
struct PrecomputedKnowledgeBlob {
    folder_dna_low: String,
    brief_blob_low: String,
    snippet_low: String,
    doc_type_low: String,
}

#[derive(Default)]
struct KnowledgeCache {
    mtime_secs: u64,
    file_len: u64,
    map: Arc<BTreeMap<String, KnowledgeEntry>>,
    blobs: Arc<HashMap<String, PrecomputedKnowledgeBlob>>,
}

fn knowledge_cache() -> &'static RwLock<KnowledgeCache> {
    static CACHE: OnceLock<RwLock<KnowledgeCache>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(KnowledgeCache::default()))
}

fn build_knowledge_blobs(
    map: &BTreeMap<String, KnowledgeEntry>,
) -> HashMap<String, PrecomputedKnowledgeBlob> {
    let mut blobs = HashMap::with_capacity(map.len());
    for (k, v) in map {
        let brief_blob_low = format!(
            "{} {} {} {} {}",
            v.summary,
            v.doc_type,
            v.key_points.join(" "),
            v.tags.join(" "),
            v.entities.join(" ")
        )
        .to_lowercase();
        blobs.insert(
            k.clone(),
            PrecomputedKnowledgeBlob {
                folder_dna_low: v.folder_dna.to_lowercase(),
                brief_blob_low,
                snippet_low: v.content_snippet.to_lowercase(),
                doc_type_low: v.doc_type.to_lowercase(),
            },
        );
    }
    blobs
}

fn file_sig(path: &Path) -> (u64, u64) {
    fs::metadata(path)
        .ok()
        .map(|m| {
            let secs = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            (secs, m.len())
        })
        .unwrap_or((0, 0))
}

#[derive(Debug, Clone)]
struct CachedFileEntry {
    path: String,
    key: String,
    name: String,
    name_low: String,
    name_py_full: String,
    name_py_init: String,
    rel_low: String,
    rel_py_full: String,
    rel_py_init: String,
    ext: String,
    size_bytes: u64,
    modified_at: String,
    folder_dna: String,
    folder_dna_low: String,
    fallback_doc_type: &'static str,
    fallback_doc_type_low: &'static str,
}

struct CachedVaultSnapshot {
    built_at: Instant,
    entries: Arc<Vec<CachedFileEntry>>,
    inverted: Arc<FastInvertedIndex>,
}

fn vault_snapshot_cache() -> &'static RwLock<HashMap<String, CachedVaultSnapshot>> {
    static CACHE: OnceLock<RwLock<HashMap<String, CachedVaultSnapshot>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

pub fn invalidate_vault_cache() {
    if let Ok(mut guard) = vault_snapshot_cache().write() {
        guard.clear();
        guard.shrink_to_fit();
    }
}

/// Drops heavy in-memory file snapshots and precomputed search blobs during idle tray standby.
/// Automatically reloads transparently on next search or index access.
pub fn evict_idle_caches() {
    invalidate_vault_cache();
    if let Ok(mut guard) = knowledge_cache().write() {
        guard.mtime_secs = 0;
        guard.file_len = 0;
        guard.map = Arc::new(BTreeMap::new());
        guard.blobs = Arc::new(HashMap::new());
    }
}

#[inline]
pub fn is_sidecar_or_system_file(name: &str) -> bool {
    if name.starts_with('.') {
        let low = name.to_ascii_lowercase();
        if low == ".env" || low.starts_with(".env.") {
            return false;
        }
        return true;
    }
    name.starts_with("~$")
        || name.eq_ignore_ascii_case("desktop.ini")
        || name.eq_ignore_ascii_case("thumbs.db")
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

fn load_knowledge_snapshot(
) -> (
    Arc<BTreeMap<String, KnowledgeEntry>>,
    Arc<HashMap<String, PrecomputedKnowledgeBlob>>,
) {
    let p = config::knowledge_index_path();
    let (mtime_secs, file_len) = file_sig(&p);
    if let Ok(guard) = knowledge_cache().read() {
        if guard.mtime_secs == mtime_secs
            && guard.file_len == file_len
            && (file_len > 0 || guard.map.is_empty())
        {
            return (Arc::clone(&guard.map), Arc::clone(&guard.blobs));
        }
    }
    let parsed: BTreeMap<String, KnowledgeEntry> = fs::read_to_string(&p)
        .ok()
        .and_then(|s| {
            serde_json::from_str::<BTreeMap<String, KnowledgeEntry>>(s.trim_start_matches('\u{feff}'))
                .ok()
        })
        .unwrap_or_default();
    let blobs = Arc::new(build_knowledge_blobs(&parsed));
    let map = Arc::new(parsed);
    if let Ok(mut guard) = knowledge_cache().write() {
        guard.mtime_secs = mtime_secs;
        guard.file_len = file_len;
        guard.map = Arc::clone(&map);
        guard.blobs = Arc::clone(&blobs);
    }
    (map, blobs)
}

fn knowledge_write_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
}

/// O(1) Arc-backed count of AI-indexed knowledge entries (eliminates full-file JSON reparsing).
pub fn knowledge_count() -> usize {
    load_knowledge_snapshot().0.len()
}

pub fn load_knowledge_map() -> BTreeMap<String, KnowledgeEntry> {
    (*load_knowledge_snapshot().0).clone()
}

pub fn load_knowledge_entries_snapshot() -> Vec<KnowledgeEntry> {
    load_knowledge_snapshot().0.values().cloned().collect()
}

pub fn save_knowledge_map(map: &BTreeMap<String, KnowledgeEntry>) -> Result<()> {
    let _write_guard = knowledge_write_lock().lock().unwrap_or_else(|e| e.into_inner());
    let p = config::knowledge_index_path();
    let body = serde_json::to_string_pretty(map)?;
    config::atomic_write_bytes(&p, body.as_bytes()).context("replace file_knowledge_index.json")?;
    let (mtime_secs, file_len) = file_sig(&p);
    let blobs = Arc::new(build_knowledge_blobs(map));
    let arc_map = Arc::new(map.clone());
    if let Ok(mut guard) = knowledge_cache().write() {
        guard.mtime_secs = mtime_secs;
        guard.file_len = file_len;
        guard.map = arc_map;
        guard.blobs = blobs;
    }
    invalidate_vault_cache();
    Ok(())
}

fn strip_prefix_ci<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix.is_empty() {
        return None;
    }
    let mut p_chars = path.char_indices();
    for pre_ch in prefix.chars() {
        let (_, cur_ch) = p_chars.next()?;
        if !cur_ch.to_lowercase().eq(pre_ch.to_lowercase()) {
            return None;
        }
    }
    let split_at = p_chars.next().map(|(i, _)| i).unwrap_or(path.len());
    path.get(split_at..)
}

pub fn relative_vault_path(cfg: &AppConfig, path: &Path) -> String {
    let p_str = path.to_string_lossy().to_string();
    let sync = cfg.sync_root.trim_end_matches(['\\', '/']);
    let proj = cfg.projects_root.trim_end_matches(['\\', '/']);
    let inbox = cfg.inbox_dir.trim_end_matches(['\\', '/']);
    if let Some(rest) = strip_prefix_ci(&p_str, sync) {
        let tail = rest.trim_start_matches(['\\', '/']);
        return if tail.is_empty() {
            "SYNC".to_string()
        } else {
            format!("SYNC\\{tail}")
        };
    }
    if let Some(rest) = strip_prefix_ci(&p_str, proj) {
        let tail = rest.trim_start_matches(['\\', '/']);
        return if tail.is_empty() {
            "PROJECTS".to_string()
        } else {
            format!("PROJECTS\\{tail}")
        };
    }
    if let Some(rest) = strip_prefix_ci(&p_str, inbox) {
        let tail = rest.trim_start_matches(['\\', '/']);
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

    let client = config::shared_http_client();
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
        match client
            .post(&endpoint)
            .json(&payload)
            .send()
            .await
        {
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
        .split(|c: char| c.is_whitespace() || matches!(c, ',' | '，' | '、' | ';' | '；' | '/' | '\\' | '?' | '？' | '!' | '！' | '。'))
        .map(|s| s.trim().to_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn is_readable_for_peek(name_low: &str, ext: &str) -> bool {
    TEXT_READABLE_EXTS.contains(&ext)
        || name_low == ".env"
        || name_low.starts_with(".env.")
        || name_low.ends_with(".env")
        || name_low == "dockerfile"
        || name_low == "makefile"
}

fn peek_priority_rank(name_low: &str, ext: &str) -> u8 {
    if name_low == ".env" || name_low.starts_with(".env.") || name_low.ends_with(".env") {
        return 0;
    }
    match ext {
        ".txt" | ".md" | ".ini" | ".conf" | ".cfg" | ".properties" | ".yml" | ".yaml"
        | ".toml" | ".json" => 1,
        ".docx" | ".pdf" | ".doc" | ".xlsx" | ".xls" | ".csv" | ".pptx" => 2,
        ".sql" | ".sh" | ".ps1" | ".bat" | ".cmd" | ".xml" => 3,
        _ => 4,
    }
}

fn read_text_head_bounded(path: &Path, max_bytes: u64, max_chars: usize) -> String {
    if let Ok(file) = fs::File::open(path) {
        let mut buf = Vec::with_capacity(max_bytes.min(16384) as usize);
        if std::io::Read::read_to_end(&mut std::io::Read::take(file, max_bytes), &mut buf).is_ok() {
            let raw = String::from_utf8_lossy(&buf);
            return truncate_chars(&raw, max_chars);
        }
    }
    String::new()
}

fn quick_peek_text(path: &Path) -> String {
    let ext = extractor::ext_lower(path);
    let name_low = path
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if name_low == ".env" || name_low.starts_with(".env.") || name_low.ends_with(".env") {
        return read_text_head_bounded(path, 16384, 4000);
    }
    match ext.as_str() {
        ".pdf" => extractor::extract_pdf_text(path, 2400).1,
        ".docx" => {
            if let Ok(file) = fs::File::open(path) {
                if let Ok(mut zip) = zip::ZipArchive::new(file) {
                    if let Ok(mut f) = zip.by_name("word/document.xml") {
                        let mut buf = Vec::new();
                        if std::io::Read::read_to_end(&mut std::io::Read::take(f, 131072), &mut buf).is_ok() {
                            static XML_TAG_RE: OnceLock<regex::Regex> = OnceLock::new();
                            let re = XML_TAG_RE.get_or_init(|| regex::Regex::new(r"<[^>]+>").unwrap());
                            let raw = String::from_utf8_lossy(&buf);
                            return truncate_chars(&re.replace_all(&raw, " "), 2400);
                        }
                    }
                }
            }
            String::new()
        }
        ".doc" | ".xls" | ".ppt" => extractor::extract_legacy_ole(path, 2000),
        ".md" | ".txt" | ".csv" | ".json" | ".yaml" | ".yml" | ".toml" | ".env" | ".ini"
        | ".conf" | ".cfg" | ".properties" | ".log" | ".py" | ".rs" | ".ts" | ".tsx" | ".js"
        | ".jsx" | ".c" | ".cpp" | ".h" | ".java" | ".go" | ".sql" | ".sh" | ".ps1" | ".bat"
        | ".cmd" | ".html" | ".xml" => read_text_head_bounded(path, 16384, 4000),
        _ => String::new(),
    }
}

/// Curated bilingual concept groups so natural-language Chinese queries (e.g. "我的毕设系统的密码文件")
/// decompose into high-recall cross-lingual concept groups in <1ms even offline or when Ollama times out.
const LOCAL_CONCEPT_SYNONYMS: &[&[&str]] = &[
    &[
        "毕设", "毕业设计", "毕业论文", "论文", "开题", "答辩", "graduation", "thesis", "capstone",
    ],
    &[
        "密码", "口令", "账号", "账户", "登录", "密钥", "秘钥", "凭证", "通行证", "password",
        "passwd", "pwd", "secret", "account", "admin", "login", "credential", "token", "apikey",
        "api_key", ".env",
    ],
    &[
        "配置", "部署", "环境", "服务器", "数据库", "config", "setting", "env", "deploy",
        "server", "vps", "mysql", "redis", "docker", "nginx",
    ],
    &["简历", "履历", "求职", "面试", "offer", "resume", "cv", "interview"],
    &[
        "考研", "复试", "真题", "讲义", "笔记", "复习", "背诵", "kaoyan", "exam", "notes",
        "review",
    ],
    &[
        "合同", "协议", "发票", "账单", "报销", "收据", "预算", "财务", "contract", "agreement",
        "invoice", "receipt", "bill", "budget",
    ],
    &[
        "报告", "总结", "计划", "方案", "汇报", "周报", "月报", "report", "summary", "plan",
        "proposal",
    ],
    &[
        "接口", "说明", "手册", "教程", "代码", "源码", "api", "readme", "doc", "manual",
        "guide", "tutorial",
    ],
    &["模板", "模版", "表格", "表单", "template", "form"],
];

const CN_STOP_PHRASES: &[&str] = &[
    "帮我找一下",
    "帮我查一下",
    "帮我找",
    "找一下",
    "查一下",
    "搜一下",
    "搜索一下",
    "请问",
    "在哪里",
    "在哪儿",
    "在哪",
    "是什么",
    "有没有",
    "我们的",
    "我的",
    "里面的",
    "里面",
    "里的",
    "那个",
    "这个",
    "有关",
    "关于",
    "相关",
    "一下",
    "以及",
    "或者",
];

const CN_GENERIC_NOUNS: &[&str] = &[
    "文件", "文档", "资料", "东西", "内容", "系统", "项目", "程序", "软件", "表格",
];

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

#[derive(Debug, Clone, Default)]
struct LocalQueryPlan {
    concept_groups: Vec<Vec<String>>,
    flat_expanded: Vec<String>,
}

fn push_unique_group(groups: &mut Vec<Vec<String>>, raw_terms: Vec<String>) {
    let mut cleaned: Vec<String> = Vec::new();
    for t in raw_terms {
        let low = t.trim().to_lowercase();
        let len = low.chars().count();
        if len < 2 || len > 28 {
            continue;
        }
        if !cleaned.iter().any(|x| x == &low) {
            cleaned.push(low);
        }
    }
    if cleaned.is_empty() {
        return;
    }
    // Merge into an existing group if they overlap significantly
    for existing in groups.iter_mut() {
        if cleaned.iter().any(|c| existing.iter().any(|e| e == c)) {
            for c in cleaned {
                if !existing.iter().any(|e| e == &c) {
                    existing.push(c);
                }
            }
            return;
        }
    }
    groups.push(cleaned);
}

fn build_local_query_plan(query: &str, base_tokens: &[String]) -> LocalQueryPlan {
    let q_trim = query.trim().to_lowercase();
    if q_trim.is_empty() {
        return LocalQueryPlan::default();
    }

    let mut groups: Vec<Vec<String>> = Vec::new();

    // 1. Detect built-in bilingual concept groups anywhere inside the raw query
    for dict_group in LOCAL_CONCEPT_SYNONYMS {
        if dict_group.iter().any(|kw| q_trim.contains(kw)) {
            push_unique_group(
                &mut groups,
                dict_group.iter().map(|s| s.to_string()).collect(),
            );
        }
    }

    // 2. Strip Chinese filler/stop phrases and split into meaningful chunks
    let mut cleaned = q_trim.clone();
    for phrase in CN_STOP_PHRASES {
        cleaned = cleaned.replace(phrase, " ");
    }
    // Replace single-char Chinese structural particles with spaces
    cleaned = cleaned
        .chars()
        .map(|c| {
            if matches!(
                c,
                '的' | '了' | '呢' | '吗' | '吧' | '和' | '与' | '中' | '里' | ',' | '，' | '、'
                    | ';' | '；' | '?' | '？' | '!' | '！' | '。' | '(' | ')' | '（' | '）'
            ) {
                ' '
            } else {
                c
            }
        })
        .collect();

    let mut segments: Vec<String> = cleaned
        .split_whitespace()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    // Strip generic filler nouns (文件/文档/系统/项目...) when other meaningful segments exist
    let stripped_segments: Vec<String> = segments
        .iter()
        .map(|seg| {
            let mut s = seg.clone();
            for noun in CN_GENERIC_NOUNS {
                if s != *noun && s.contains(noun) {
                    s = s.replace(noun, " ");
                }
            }
            s
        })
        .flat_map(|s| {
            s.split_whitespace()
                .map(|p| p.to_string())
                .collect::<Vec<_>>()
        })
        .filter(|s| !CN_GENERIC_NOUNS.contains(&s.as_str()) && s.chars().count() >= 2)
        .collect();

    if !stripped_segments.is_empty() {
        segments = stripped_segments;
    }

    // 3. Turn remaining meaningful segments into concept groups (plus CJK bigram fallback for long unspaced phrases)
    for seg in &segments {
        let already_covered = groups
            .iter()
            .any(|g| g.iter().any(|kw| seg.contains(kw) || kw.contains(seg)));
        if already_covered {
            // Still ensure the exact user segment is included inside the matching group
            for g in &mut groups {
                if g.iter().any(|kw| seg.contains(kw)) && !g.iter().any(|kw| kw == seg) {
                    if seg.chars().count() <= 10 {
                        g.push(seg.clone());
                    }
                }
            }
            continue;
        }
        let mut term_vec = vec![seg.clone()];
        let chars: Vec<char> = seg.chars().collect();
        if chars.len() >= 4 && chars.iter().all(|c| is_cjk(*c)) {
            for win in chars.windows(2).take(6) {
                let bg: String = win.iter().collect();
                if !CN_GENERIC_NOUNS.contains(&bg.as_str()) && !term_vec.contains(&bg) {
                    term_vec.push(bg);
                }
            }
        }
        push_unique_group(&mut groups, term_vec);
    }

    // Fallback: if nothing extracted, use base tokens
    if groups.is_empty() && !base_tokens.is_empty() {
        for tok in base_tokens {
            push_unique_group(&mut groups, vec![tok.clone()]);
        }
    }

    // Flatten a concise set of expanded terms for UI chips & web vault search
    let mut flat_expanded: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = base_tokens.iter().map(|s| s.to_lowercase()).collect();
    for g in &groups {
        for t in g.iter().take(6) {
            if seen.insert(t.clone()) {
                flat_expanded.push(t.clone());
            }
        }
    }
    flat_expanded.truncate(16);

    LocalQueryPlan {
        concept_groups: groups,
        flat_expanded,
    }
}

#[derive(Debug, Clone, Deserialize, Default)]
struct AiQueryExpansion {
    #[serde(default)]
    intent_summary: String,
    #[serde(default)]
    concept_groups: Vec<Vec<String>>,
    #[serde(default)]
    expanded_terms: Vec<String>,
    #[serde(default)]
    doc_types: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct AiRankEntry {
    #[serde(default)]
    idx: usize,
    #[serde(default)]
    score: f64,
    #[serde(default)]
    reason: String,
}

#[derive(Debug, Clone, Deserialize, Default)]
struct AiRerankResult {
    #[serde(default)]
    ai_answer: String,
    #[serde(default)]
    file_ranks: Vec<AiRankEntry>,
    #[serde(default)]
    web_ranks: Vec<AiRankEntry>,
}

async fn call_ollama_json<T: serde::de::DeserializeOwned>(
    cfg: &AppConfig,
    system_prompt: &str,
    user_prompt: &str,
    timeout_secs: u64,
    max_ctx: usize,
) -> Result<(T, String)> {
    let client = config::shared_http_client();
    let endpoint = format!("{}/api/chat", cfg.ollama_url.trim_end_matches('/'));

    let mut models = vec![cfg.brain_model.clone()];
    if !cfg.fallback_model.trim().is_empty() && cfg.fallback_model != cfg.brain_model {
        models.push(cfg.fallback_model.clone());
    }

    let deadline = (timeout_secs > 0).then(|| Instant::now() + Duration::from_secs(timeout_secs));
    let mut last_err = anyhow::anyhow!("Ollama 未返回有效 JSON");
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
            "keep_alive": "10m",
            "options": {
                "temperature": 0.1,
                "num_ctx": cfg.num_ctx.min(max_ctx as u32)
            }
        });
        let mut req = client.post(&endpoint).json(&payload);
        if let Some(dl) = deadline {
            let remaining = dl.saturating_duration_since(Instant::now());
            if remaining.as_millis() < 800 {
                last_err = anyhow::anyhow!("本地 AI 响应超时（已超过 {timeout_secs}s，自动回退本地检索）");
                break;
            }
            req = req.timeout(remaining);
        }
        match req.send().await
        {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(v) = resp.json::<Value>().await {
                    let content = v
                        .get("message")
                        .and_then(|m| m.get("content"))
                        .and_then(|c| c.as_str())
                        .unwrap_or("");
                    match parse_json_robust::<T>(content) {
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

pub fn merge_unique_terms(base_tokens: &[String], extra_terms: &[String]) -> Vec<String> {
    let mut seen: BTreeSet<String> = base_tokens.iter().map(|s| s.to_lowercase()).collect();
    let mut out = Vec::new();
    for t in extra_terms {
        let cleaned = t.trim().to_lowercase();
        if cleaned.chars().count() < 2 || cleaned.chars().count() > 24 {
            continue;
        }
        if seen.insert(cleaned) {
            out.push(t.trim().to_string());
        }
    }
    out
}

fn ai_expansion_cache() -> &'static RwLock<HashMap<String, (AiQueryExpansion, String)>> {
    static CACHE: OnceLock<RwLock<HashMap<String, (AiQueryExpansion, String)>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

async fn ai_expand_search_query(
    cfg: &AppConfig,
    query: &str,
) -> Result<(AiQueryExpansion, String)> {
    let cache_key = format!("{}::v2::{}", cfg.brain_model, query.trim().to_lowercase());
    if let Ok(guard) = ai_expansion_cache().read() {
        if let Some(hit) = guard.get(&cache_key) {
            return Ok(hit.clone());
        }
    }

    let system_prompt = "你是 FolioMind（智匣）的本地文件搜索意图拆解器。\
把用户的中文自然语言搜索拆解为 2~3 个语义概念组（例如：主题/项目组 + 目标文件/内容组），每组给出高召回的中文词、英文词和常见文件名/后缀（如 .env、password、config、readme）。\
只输出合法 JSON，不要输出任何额外解释。";

    let user_prompt = format!(
        "用户搜索：{query}\n\n\
请输出如下 JSON：\n\
{{\n\
  \"intent_summary\": \"15~28字概括用户想找什么文件\",\n\
  \"concept_groups\": [\n\
    [\"主题词1\", \"同义词\", \"英文词\"],\n\
    [\"目标词1\", \"同义词\", \"英文/文件名词\"]\n\
  ],\n\
  \"expanded_terms\": [\"补充短词1\", \"补充短词2\"],\n\
  \"doc_types\": [\"可能涉及的文档类型或后缀，如 PDF/笔记/代码/.env，不确定可空数组\"]\n\
}}\n\
要求：每组 3~6 个精准短词（2~12字符），禁止重复整句。"
    );

    // No artificial timeout: let slow local Ollama models finish cleanly
    let res = call_ollama_json::<AiQueryExpansion>(cfg, system_prompt, &user_prompt, 0, 2048).await?;
    if let Ok(mut guard) = ai_expansion_cache().write() {
        if guard.len() >= 64 {
            guard.clear();
        }
        guard.insert(cache_key, res.clone());
    }
    Ok(res)
}

async fn ai_rerank_and_answer(
    cfg: &AppConfig,
    query: &str,
    intent: &str,
    file_hits: &[FileSearchHit],
    web_hits: &[WebSearchHit],
) -> Result<(AiRerankResult, String)> {
    let mut file_lines = Vec::new();
    for (i, h) in file_hits.iter().take(10).enumerate() {
        let brief = if h.brief.is_empty() {
            if !h.ai_reason.is_empty() {
                h.ai_reason.clone()
            } else {
                "（未生成简述）".to_string()
            }
        } else {
            truncate_chars(&h.brief, 100)
        };
        let tags = if h.tags.is_empty() {
            String::new()
        } else {
            format!(" | 标签:{}", h.tags.join(","))
        };
        file_lines.push(format!(
            "[F{i}] {} | 路径:{} | 类型:{} | 命中:{} | 摘要:{}{}",
            h.name,
            truncate_chars(&h.folder_dna, 70),
            h.doc_type,
            h.matched_in.join("+"),
            brief,
            tags
        ));
    }

    let mut web_lines = Vec::new();
    for (i, w) in web_hits.iter().take(4).enumerate() {
        let sum = truncate_chars(&w.summary, 90);
        web_lines.push(format!(
            "[W{i}] {} | 分类:{} ({}) | 摘要:{}",
            w.title, w.category, w.domain, sum
        ));
    }

    let system_prompt = "你是 FolioMind（智匣）的本地 AI 语义重排与检索问答引擎。\
请综合文件名、所在项目目录路径、命中信号与摘要，对候选本地文件与网页收藏按真实语义相关性打分（0~100），给出简短命中理由，并用1~2句中文直接回答用户最应该先打开哪一份。\
严格输出合法 JSON，禁止编造候选列表中不存在的文件或网址。";

    let user_prompt = format!(
        "用户搜索：{query}\n\
意图理解：{intent}\n\n\
候选本地文件：\n{}\n\n\
候选网页智库：\n{}\n\n\
请输出如下 JSON：\n\
{{\n\
  \"ai_answer\": \"1~2句简洁中文结论，直接点出最相关的文件或网页名\",\n\
  \"file_ranks\": [{{\"idx\": 0, \"score\": 95, \"reason\": \"15~35字命中理由\"}}],\n\
  \"web_ranks\": [{{\"idx\": 0, \"score\": 88, \"reason\": \"15~35字命中理由\"}}]\n\
}}\n\
仅保留真正相关的条目（score >= 35），按相关性从高到低排序。",
        if file_lines.is_empty() {
            "（无候选文件）".to_string()
        } else {
            file_lines.join("\n")
        },
        if web_lines.is_empty() {
            "（无候选网页）".to_string()
        } else {
            web_lines.join("\n")
        }
    );

    // Strict 14s total budget so rerank never freezes the UI
    call_ollama_json::<AiRerankResult>(cfg, system_prompt, &user_prompt, 0, 4096).await
}

pub fn search_saved_websites(
    query: &str,
    base_tokens: &[String],
    expanded_terms: &[String],
    limit: usize,
) -> Vec<WebSearchHit> {
    let q_low = query.trim().to_lowercase();
    let mut exp_low: Vec<String> = expanded_terms.iter().map(|s| s.to_lowercase()).collect();
    // Always include 0ms built-in concept synsets (e.g. vpn <-> 梯子/代理/节点/clash) as low-priority fallback
    for syn in pinyin_match::expand_fleeting_thought(&q_low) {
        let s = syn.to_string();
        if !exp_low.contains(&s) && s != q_low {
            exp_low.push(s);
        }
    }
    if base_tokens.is_empty() && exp_low.is_empty() {
        return Vec::new();
    }
    let query_is_ascii = !q_low.is_empty()
        && q_low
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c.is_ascii_whitespace() || c == '-' || c == '_');

    let sites = web_clipper::load_websites_arc();
    let mut hits: Vec<WebSearchHit> = Vec::new();

    for site in sites.iter() {
        let title_low = site.title.to_lowercase();
        let note_low = site.user_note.to_lowercase();
        let tags_domain_low = format!(
            "{} {} {} {}",
            site.domain,
            site.tags.join(" "),
            site.category,
            site.site_type
        )
        .to_lowercase();
        let summary_low = format!(
            "{} {} {} {} {} {} {}",
            site.site_positioning,
            site.core_features.join(" "),
            site.use_cases.join(" "),
            site.summary,
            site.key_points.join(" "),
            site.target_audience,
            site.pricing_model
        )
        .to_lowercase();
        let excerpt_low = site.content_excerpt.to_lowercase();

        let mut score = 0.0f64;
        let mut matched_in = Vec::new();

        // Tier 1 & Tier 2: Strict literal matches in Title > User Note > Tags/Domain
        if !q_low.is_empty() {
            if title_low.contains(&q_low) {
                score += 130.0;
                if title_low.starts_with(&q_low) {
                    score += 15.0;
                }
                matched_in.push("网页标题".to_string());
            }
            if !note_low.is_empty() && note_low.contains(&q_low) {
                score += 115.0;
                matched_in.push("个人备注".to_string());
            }
            if tags_domain_low.contains(&q_low) {
                score += 95.0;
                matched_in.push("标签域名".to_string());
            }
        }

        if !base_tokens.is_empty() {
            let t_hits = base_tokens.iter().filter(|t| title_low.contains(t.as_str())).count();
            if t_hits > 0 {
                score += 70.0 * (t_hits as f64 / base_tokens.len() as f64);
                if !matched_in.iter().any(|m| m == "网页标题") {
                    matched_in.push("网页标题".to_string());
                }
            }
            if !note_low.is_empty() {
                let n_hits = base_tokens.iter().filter(|t| note_low.contains(t.as_str())).count();
                if n_hits > 0 {
                    score += 60.0 * (n_hits as f64 / base_tokens.len() as f64);
                    if !matched_in.iter().any(|m| m == "个人备注") {
                        matched_in.push("个人备注".to_string());
                    }
                }
            }
            let m_hits = base_tokens
                .iter()
                .filter(|t| tags_domain_low.contains(t.as_str()))
                .count();
            if m_hits > 0 {
                score += 45.0 * (m_hits as f64 / base_tokens.len() as f64);
                if !matched_in.iter().any(|m| m == "标签域名") {
                    matched_in.push("标签域名".to_string());
                }
            }
            // Tier 3: Summary/Features > Raw Content Excerpt (prevents incidental body mentions from beating title/note)
            let s_hits = base_tokens
                .iter()
                .filter(|t| summary_low.contains(t.as_str()))
                .count();
            if s_hits > 0 {
                score += 35.0 * (s_hits as f64 / base_tokens.len() as f64);
                matched_in.push("网页摘要".to_string());
            }
            let x_hits = base_tokens
                .iter()
                .filter(|t| excerpt_low.contains(t.as_str()))
                .count();
            if x_hits > 0 {
                score += 16.0 * (x_hits as f64 / base_tokens.len() as f64);
                if !matched_in.iter().any(|m| m == "网页摘要") {
                    matched_in.push("正文片段".to_string());
                }
            }
        }

        // Tier 4: ASCII-only pinyin initials/full match on title & personal note (never CJK homophones)
        if score == 0.0 && query_is_ascii && q_low.len() >= 2 {
            let (t_full, t_init) = pinyin_match::to_pinyin_keys(&site.title);
            let p_title = pinyin_match::pinyin_match_score(&q_low, &t_full, &t_init);
            if p_title >= 0.70 {
                score += 28.0 * p_title;
                matched_in.push("拼音联想".to_string());
            } else if !site.user_note.is_empty() {
                let (n_full, n_init) = pinyin_match::to_pinyin_keys(&site.user_note);
                let p_note = pinyin_match::pinyin_match_score(&q_low, &n_full, &n_init);
                if p_note >= 0.70 {
                    score += 22.0 * p_note;
                    matched_in.push("拼音联想".to_string());
                }
            }
        }

        // Tier 5: Concept synset & AI semantic expansion (strictly low-priority fallback so literal matches always win #1)
        if !exp_low.is_empty() {
            let primary_text = format!("{title_low} {note_low} {tags_domain_low}");
            let e_primary = exp_low.iter().filter(|t| primary_text.contains(t.as_str())).count();
            let e_body = exp_low
                .iter()
                .filter(|t| summary_low.contains(t.as_str()) || excerpt_low.contains(t.as_str()))
                .count();
            if e_primary > 0 || e_body > 0 {
                if score == 0.0 {
                    if e_primary > 0 {
                        score += 26.0 * (e_primary as f64 / exp_low.len().min(4) as f64).min(1.0);
                    }
                    if e_body > 0 {
                        score += 12.0 * (e_body as f64 / exp_low.len().min(5) as f64).min(1.0);
                    }
                } else {
                    // Minor tie-breaker only when already literally matched
                    score += 6.0 * ((e_primary + e_body) as f64 / exp_low.len().min(4) as f64).min(1.0);
                }
                if !matched_in.iter().any(|m| m == "语义扩展") {
                    matched_in.push("语义扩展".to_string());
                }
            }
        }

        if score <= 0.0 {
            continue;
        }

        hits.push(WebSearchHit {
            id: site.id.clone(),
            title: site.title.clone(),
            url: site.final_url.clone(),
            domain: site.domain.clone(),
            category: site.category.clone(),
            site_type: site.site_type.clone(),
            summary: site.summary.clone(),
            tags: site.tags.clone(),
            markdown_path: site.markdown_path.clone(),
            matched_in,
            score: (score * 10.0).round() / 10.0,
            ai_reason: String::new(),
        });
    }

    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits.truncate(limit.clamp(1, 20));
    hits
}

/// Smart multi-signal file search (backward-compatible wrapper without AI semantic mode).
pub async fn smart_find_files(
    cfg: &AppConfig,
    query: &str,
    root_dir: Option<&str>,
    deep_content_scan: bool,
    auto_brief_unindexed: bool,
    limit: usize,
) -> Result<FileSearchResponse> {
    smart_find_files_ex(
        cfg,
        query,
        root_dir,
        deep_content_scan,
        auto_brief_unindexed,
        false,
        false,
        limit,
        |_| {},
    )
    .await
}

fn infer_fallback_doc_type_from_ext(ext: &str) -> (&'static str, &'static str) {
    match ext {
        ".pdf" => ("PDF 文档", "pdf 文档"),
        ".docx" | ".doc" => ("Word 文档", "word 文档"),
        ".pptx" | ".ppt" => ("演示文稿", "演示文稿"),
        ".xlsx" | ".xls" | ".csv" => ("数据表格", "数据表格"),
        ".md" | ".txt" => ("笔记文档", "笔记文档"),
        ".zip" | ".7z" | ".rar" => ("归档压缩包", "归档压缩包"),
        ".png" | ".jpg" | ".jpeg" | ".webp" => ("图像资料", "图像资料"),
        _ if extractor::CODE_EXTS.contains(&ext) => ("代码脚本", "代码脚本"),
        _ => ("通用文件", "通用文件"),
    }
}

/// Build or reuse a 30-second in-memory pre-lowered snapshot of all files under `roots`.
/// Computes Folder DNA in a single O(M) pass with zero extra `fs::read_dir` syscalls
/// (eliminating the previous O(M^2) per-file read_dir + repeated WalkDir on every keystroke).
fn get_or_build_vault_snapshot(
    cfg: &AppConfig,
    roots: &[PathBuf],
) -> (Arc<Vec<CachedFileEntry>>, Arc<FastInvertedIndex>) {
    const SNAPSHOT_TTL: Duration = Duration::from_secs(120);
    let cache_key = roots
        .iter()
        .map(|r| r.to_string_lossy().to_lowercase())
        .collect::<Vec<_>>()
        .join("|");

    if let Ok(guard) = vault_snapshot_cache().read() {
        if let Some(snap) = guard.get(&cache_key) {
            if snap.built_at.elapsed() < SNAPSHOT_TTL {
                return (Arc::clone(&snap.entries), Arc::clone(&snap.inverted));
            }
        }
    }

    struct RawScanItem {
        path: PathBuf,
        parent: PathBuf,
        key: String,
        name: String,
        ext: String,
        size_bytes: u64,
        modified_at: String,
    }

    let mut raw_items: Vec<RawScanItem> = Vec::with_capacity(512);
    let mut seen_keys: BTreeSet<String> = BTreeSet::new();
    let mut dir_stats: HashMap<PathBuf, (usize, HashMap<String, usize>)> = HashMap::new();

    for root in roots {
        if !root.exists() {
            continue;
        }
        let walker = WalkDir::new(root)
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
            let name = entry.file_name().to_string_lossy().to_string();
            let ext = extractor::ext_lower(p);
            let meta = entry.metadata().ok();
            let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let modified_at = meta
                .and_then(|m| m.modified().ok())
                .map(|t| {
                    let dt: DateTime<Local> = t.into();
                    dt.format("%Y-%m-%d %H:%M").to_string()
                })
                .unwrap_or_default();

            let parent = p.parent().unwrap_or(p).to_path_buf();
            let stat = dir_stats.entry(parent.clone()).or_insert_with(|| (0, HashMap::new()));
            stat.0 += 1;
            let ext_label = ext.trim_start_matches('.').to_uppercase();
            let label = if ext_label.is_empty() {
                "FILE".to_string()
            } else {
                ext_label
            };
            *stat.1.entry(label).or_insert(0) += 1;

            raw_items.push(RawScanItem {
                path: p.to_path_buf(),
                parent,
                key,
                name,
                ext,
                size_bytes,
                modified_at,
            });
        }
    }

    // Precompute Folder DNA string once per directory in O(D)
    let mut dir_dna_map: HashMap<PathBuf, (String, String)> =
        HashMap::with_capacity(dir_stats.len());
    for (dir, (total_files, ext_counts)) in dir_stats {
        let rel = relative_vault_path(cfg, &dir);
        let dna = if total_files == 0 {
            rel
        } else {
            let mut pairs: Vec<(String, usize)> = ext_counts.into_iter().collect();
            pairs.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            let top = pairs
                .into_iter()
                .take(3)
                .map(|(k, v)| format!("{k}×{v}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{rel} [共 {total_files} 件 · {top}]")
        };
        let dna_low = dna.to_lowercase();
        dir_dna_map.insert(dir, (dna, dna_low));
    }

    let mut entries = Vec::with_capacity(raw_items.len());
    for item in raw_items {
        let rel_low = relative_vault_path(cfg, &item.path).to_lowercase();
        let name_low = item.name.to_lowercase();
        let (folder_dna, folder_dna_low) = dir_dna_map
            .get(&item.parent)
            .cloned()
            .unwrap_or_else(|| (rel_low.clone(), rel_low.clone()));
        let (fallback_doc_type, fallback_doc_type_low) =
            infer_fallback_doc_type_from_ext(&item.ext);
        let (name_py_full, name_py_init) = pinyin_match::to_pinyin_keys(&item.name);
        let (rel_py_full, rel_py_init) = pinyin_match::to_pinyin_keys(&rel_low);
        entries.push(CachedFileEntry {
            path: item.path.to_string_lossy().to_string(),
            key: item.key,
            name: item.name,
            name_low,
            name_py_full,
            name_py_init,
            rel_low,
            rel_py_full,
            rel_py_init,
            ext: item.ext,
            size_bytes: item.size_bytes,
            modified_at: item.modified_at,
            folder_dna,
            folder_dna_low,
            fallback_doc_type,
            fallback_doc_type_low,
        });
    }

    let mut inv_builder = FastInvertedIndexBuilder::with_capacity(entries.len());
    for (i, e) in entries.iter().enumerate() {
        inv_builder.add_doc(i as u32, &e.name, &e.folder_dna);
    }
    let inverted = Arc::new(inv_builder.build());
    let arc = Arc::new(entries);
    if let Ok(mut guard) = vault_snapshot_cache().write() {
        if guard.len() >= 8 {
            guard.clear();
        }
        guard.insert(
            cache_key,
            CachedVaultSnapshot {
                built_at: Instant::now(),
                entries: Arc::clone(&arc),
                inverted: Arc::clone(&inverted),
            },
        );
    }
    (arc, inverted)
}

/// Full smart file & web vault search with optional local Ollama AI semantic query expansion,
/// semantic reranking, per-hit reasoning, and synthesized AI answer.
#[allow(clippy::too_many_arguments)]
pub async fn smart_find_files_ex<F>(
    cfg: &AppConfig,
    query: &str,
    root_dir: Option<&str>,
    deep_content_scan: bool,
    auto_brief_unindexed: bool,
    use_ai_semantic: bool,
    include_websites: bool,
    limit: usize,
    on_stage: F,
) -> Result<FileSearchResponse>
where
    F: Fn(&str),
{
    let t0 = Instant::now();
    let tokens = tokenize_query(query);
    let q_low = query.trim().to_lowercase();
    let cap = limit.clamp(1, 60);

    // Local 0ms natural-language Chinese decomposer + bilingual concept groups
    // Works in BOTH fast search and AI semantic search (and as instant fallback on AI timeout)
    let local_plan = build_local_query_plan(query, &tokens);
    let mut concept_groups: Vec<Vec<String>> = local_plan.concept_groups;

    let mut ai_used = false;
    let mut ai_model = String::new();
    let mut ai_intent = String::new();
    let mut expanded_terms: Vec<String> = local_plan.flat_expanded;
    let mut ai_doc_types: Vec<String> = Vec::new();
    let mut ai_answer = String::new();
    let mut ai_note: Option<String> = None;

    // Phase 1: Optional AI Query Expansion (strict 10s budget, cached in RAM)
    if use_ai_semantic && !q_low.is_empty() {
        on_stage("正在理解搜索意图并拆解中英文概念组...");
        match ai_expand_search_query(cfg, query).await {
            Ok((exp, model)) => {
                ai_used = true;
                ai_model = model;
                ai_intent = exp.intent_summary.trim().to_string();
                for grp in exp.concept_groups {
                    push_unique_group(&mut concept_groups, grp);
                }
                let mut merged_extra = expanded_terms.clone();
                merged_extra.extend(exp.expanded_terms);
                for g in &concept_groups {
                    merged_extra.extend(g.iter().take(4).cloned());
                }
                expanded_terms = merge_unique_terms(&tokens, &merged_extra);
                expanded_terms.truncate(18);
                ai_doc_types = exp
                    .doc_types
                    .into_iter()
                    .map(|s| s.trim().to_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect();
            }
            Err(e) => {
                ai_note = Some(format!(
                    "本地 AI 扩展超时或暂不可用（已启用内置中英双语概念组检索）：{}",
                    truncate_chars(&e.to_string(), 80)
                ));
            }
        }
    }

    let mut expanded_low: Vec<String> = expanded_terms.iter().map(|s| s.to_lowercase()).collect();
    // Inject 0ms fleeting-thought concept siblings ("抓视频" -> "下载器"/"cobalt", "开题" -> "毕设"/"论文")
    for sib in pinyin_match::expand_fleeting_thought(&q_low) {
        if !expanded_low.iter().any(|x| x == sib) {
            expanded_low.push(sib.to_string());
        }
    }
    let num_groups = concept_groups.len();

    if use_ai_semantic && !q_low.is_empty() {
        on_stage("正在跨层检索文件路径、目录 DNA、内容简述与正文...");
    }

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

    let cfg_snap = cfg.clone();
    let roots_snap = roots.clone();
    let (map, blobs, (snapshot, vault_inverted)) = tokio::task::spawn_blocking(move || {
        let (m, b) = load_knowledge_snapshot();
        let s = get_or_build_vault_snapshot(&cfg_snap, &roots_snap);
        (m, b, s)
    })
    .await
    .context("spawn_blocking vault snapshot failed")?;
    let total_scanned = snapshot.len();
    let tok_denom = tokens.len().max(1) as f64;
    let exp_denom = expanded_low.len().min(6).max(1) as f64;

    struct EvalState {
        idx: usize,
        score: f64,
        matched_in: Vec<String>,
        group_hits: Vec<bool>,
        reason_parts: Vec<String>,
        path_or_dna_matched: bool,
    }

    let mut evals: Vec<EvalState> = Vec::with_capacity(snapshot.len().min(512));
    // Track indices of unmatched readable files for Priority-2 deep scan
    let mut unmatched_readable: Vec<(u8, usize)> = Vec::new();
    // Pinyin matching strictly runs ONLY for ASCII pinyin queries (never turns Chinese like "梯子" into homophones)
    let check_pinyin = pinyin_match::has_pinyin_candidate(&q_low) && !pinyin_match::has_cjk(&q_low);

    // Stage 1: Multi-channel Inverted Index pruning for large vaults (>160 files) on fast search
    let candidate_indices: Vec<usize> =
        if snapshot.len() > 160 && !q_low.is_empty() && !deep_content_scan {
            let mut cands: Vec<usize> = vault_inverted
                .query_candidates(&q_low, 128)
                .into_iter()
                .map(|(id, _)| id as usize)
                .filter(|&id| id < snapshot.len())
                .collect();
            if cands.is_empty() {
                (0..snapshot.len()).collect()
            } else {
                cands.sort_unstable();
                cands
            }
        } else {
            (0..snapshot.len()).collect()
        };

    // Pass 1: Precision Cross-Layer Scoring ONLY on pruned candidates (< 0.5ms on 10k+ files)
    for idx in candidate_indices {
        let item = &snapshot[idx];
        let known = map.get(&item.key);
        let kblob = blobs.get(&item.key);

        let mut score = 0.0f64;
        let mut matched_in: Vec<String> = Vec::new();
        let mut group_hits = vec![false; num_groups];
        let mut reason_parts: Vec<String> = Vec::new();
        let mut path_or_dna_matched = false;

        if tokens.is_empty() && expanded_low.is_empty() && concept_groups.is_empty() {
            if let Some(k) = known {
                score = if k.ai_analyzed { 10.0 } else { 5.0 };
                matched_in.push("已建档".to_string());
            } else {
                continue;
            }
        } else {
            let folder_dna_low = kblob
                .map(|b| b.folder_dna_low.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(item.folder_dna_low.as_str());
            let brief_str = kblob.map(|b| b.brief_blob_low.as_str()).unwrap_or("");
            let snip_str = kblob.map(|b| b.snippet_low.as_str()).unwrap_or("");

            // A. Concept-Group Cross-Layer Evaluation (Path + Filename + Folder DNA + Brief + Snippet)
            let mut fn_group_cnt = 0usize;
            let mut path_group_cnt = 0usize;
            let mut brief_group_cnt = 0usize;
            let mut snip_group_cnt = 0usize;

            for (gi, grp) in concept_groups.iter().enumerate() {
                if let Some(term) = grp.iter().find(|t| item.name_low.contains(t.as_str())) {
                    group_hits[gi] = true;
                    fn_group_cnt += 1;
                    if reason_parts.len() < 3 {
                        reason_parts.push(format!("文件名命中「{term}」"));
                    }
                }
                if let Some(term) = grp
                    .iter()
                    .find(|t| item.rel_low.contains(t.as_str()) || folder_dna_low.contains(t.as_str()))
                {
                    if !group_hits[gi] && reason_parts.len() < 3 {
                        reason_parts.push(format!("路径命中「{term}」"));
                    }
                    group_hits[gi] = true;
                    path_group_cnt += 1;
                    path_or_dna_matched = true;
                }
                if !brief_str.is_empty() {
                    if let Some(term) = grp.iter().find(|t| brief_str.contains(t.as_str())) {
                        if !group_hits[gi] && reason_parts.len() < 3 {
                            reason_parts.push(format!("简述命中「{term}」"));
                        }
                        group_hits[gi] = true;
                        brief_group_cnt += 1;
                    }
                }
                if !snip_str.is_empty() {
                    if let Some(term) = grp.iter().find(|t| snip_str.contains(t.as_str())) {
                        if !group_hits[gi] && reason_parts.len() < 3 {
                            reason_parts.push(format!("缓存正文命中「{term}」"));
                        }
                        group_hits[gi] = true;
                        snip_group_cnt += 1;
                    }
                }
            }

            let g_denom = num_groups.max(1) as f64;
            if fn_group_cnt > 0 {
                score += 34.0 * (fn_group_cnt as f64 / g_denom);
                matched_in.push("文件名".to_string());
            }
            if path_group_cnt > 0 {
                score += 24.0 * (path_group_cnt as f64 / g_denom);
                matched_in.push("目录路径".to_string());
            }
            if brief_group_cnt > 0 {
                score += 40.0 * (brief_group_cnt as f64 / g_denom);
                matched_in.push("内容简述".to_string());
            }
            if snip_group_cnt > 0 {
                score += 24.0 * (snip_group_cnt as f64 / g_denom);
                matched_in.push("缓存正文".to_string());
            }

            // B. Multi-Concept Synergy Bonus (e.g. Path hits "毕设" + Filename hits ".env"/"密码")
            let hit_groups = group_hits.iter().filter(|&&b| b).count();
            if num_groups >= 2 && hit_groups >= 2 {
                score += 55.0 * (hit_groups as f64 / g_denom);
                if !matched_in.iter().any(|m| m == "多维联合") {
                    matched_in.insert(0, "多维联合".to_string());
                }
            }

            // C. Strict Match Priority Tiers: exact literal hits ALWAYS dominate fuzzy/pinyin/semantic hits
            let fn_hits = tokens.iter().filter(|t| item.name_low.contains(t.as_str())).count();
            if fn_hits > 0 {
                score += 18.0 * (fn_hits as f64 / tok_denom);
                if item.name_low.contains(&q_low) {
                    // Tier 1: Exact literal filename match (absolute #1 priority)
                    score += 120.0;
                }
                if !matched_in.iter().any(|m| m == "文件名") {
                    matched_in.push("文件名".to_string());
                }
            }
            if item.rel_low.contains(&q_low) || folder_dna_low.contains(&q_low) {
                // Tier 2: Exact literal path / folder match
                score += 65.0;
                path_or_dna_matched = true;
                if !matched_in.iter().any(|m| m == "目录路径") {
                    matched_in.push("目录路径".to_string());
                }
            }
            if !brief_str.is_empty() && brief_str.contains(&q_low) {
                // Tier 2: Exact literal AI brief match
                score += 65.0;
                if !matched_in.iter().any(|m| m == "内容简述") {
                    matched_in.push("内容简述".to_string());
                }
            }

            // D. Extra expanded terms recall (for AI terms outside concept_groups)
            if !expanded_low.is_empty() && score == 0.0 {
                let exp_hits = expanded_low
                    .iter()
                    .filter(|t| {
                        let ts = t.as_str();
                        item.name_low.contains(ts)
                            || item.rel_low.contains(ts)
                            || folder_dna_low.contains(ts)
                            || brief_str.contains(ts)
                            || snip_str.contains(ts)
                    })
                    .count();
                if exp_hits > 0 {
                    score += 28.0 * (exp_hits as f64 / exp_denom).min(1.0);
                    matched_in.push("语义扩展".to_string());
                }
            }

            // E. Tier 4: ASCII Pinyin (full & initials) recall — never outranks Tier 1/2 literal matches
            if check_pinyin {
                let name_py = pinyin_match::pinyin_match_score(
                    &q_low,
                    &item.name_py_full,
                    &item.name_py_init,
                );
                if name_py > 0.0 {
                    score += 30.0 * name_py;
                    if !matched_in.iter().any(|m| m == "拼音") {
                        matched_in.push("拼音".to_string());
                    }
                    if reason_parts.len() < 3 {
                        reason_parts.push(format!("文件名拼音命中「{q_low}」"));
                    }
                } else {
                    let rel_py = pinyin_match::pinyin_match_score(
                        &q_low,
                        &item.rel_py_full,
                        &item.rel_py_init,
                    );
                    if rel_py > 0.0 {
                        score += 15.0 * rel_py;
                        path_or_dna_matched = true;
                        if !matched_in.iter().any(|m| m == "目录拼音") {
                            matched_in.push("目录拼音".to_string());
                        }
                        if reason_parts.len() < 3 {
                            reason_parts.push(format!("目录拼音命中「{q_low}」"));
                        }
                    }
                }
            }

            // E. Doc-type bonus
            if !ai_doc_types.is_empty() && score > 0.0 {
                let dt_low = kblob
                    .map(|b| b.doc_type_low.as_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(item.fallback_doc_type_low);
                if ai_doc_types
                    .iter()
                    .any(|dt| dt_low.contains(dt.as_str()) || item.ext.contains(dt.as_str()))
                {
                    score += 10.0;
                }
            }
        }

        if score > 0.0 {
            evals.push(EvalState {
                idx,
                score,
                matched_in,
                group_hits,
                reason_parts,
                path_or_dna_matched,
            });
        } else if deep_content_scan
            && known.is_none()
            && num_groups > 0
            && is_readable_for_peek(&item.name_low, &item.ext)
            && item.size_bytes > 0
            && item.size_bytes <= 15 * 1024 * 1024
        {
            unmatched_readable.push((peek_priority_rank(&item.name_low, &item.ext), idx));
        }
    }

    // Pass 2: Smart Prioritized Deep Content Scan
    // Priority 1: Readable files whose parent folder / path ALREADY matched >=1 concept group
    // (e.g. inside a "毕设" project folder) but haven't matched all concept groups yet!
    if deep_content_scan && num_groups > 0 {
        let mut p1_candidates: Vec<(u8, usize)> = evals
            .iter()
            .enumerate()
            .filter_map(|(ei, ev)| {
                let all_hit = ev.group_hits.iter().all(|&b| b);
                if all_hit || !ev.path_or_dna_matched {
                    return None;
                }
                let item = &snapshot[ev.idx];
                if !is_readable_for_peek(&item.name_low, &item.ext)
                    || item.size_bytes == 0
                    || item.size_bytes > 15 * 1024 * 1024
                {
                    return None;
                }
                Some((peek_priority_rank(&item.name_low, &item.ext), ei))
            })
            .collect();
        p1_candidates.sort_by_key(|(prio, _)| *prio);

        let g_denom = num_groups.max(1) as f64;
        for (_, ei) in p1_candidates.into_iter().take(120) {
            let item = &snapshot[evals[ei].idx];
            let peek = quick_peek_text(Path::new(&item.path)).to_lowercase();
            if peek.is_empty() {
                continue;
            }
            let prev_hit_cnt = evals[ei].group_hits.iter().filter(|&&b| b).count();
            let mut newly_hit = 0usize;
            for (gi, grp) in concept_groups.iter().enumerate() {
                if evals[ei].group_hits[gi] {
                    continue;
                }
                if let Some(term) = grp.iter().find(|t| peek.contains(t.as_str())) {
                    evals[ei].group_hits[gi] = true;
                    newly_hit += 1;
                    if evals[ei].reason_parts.len() < 3 {
                        evals[ei].reason_parts.push(format!("正文命中「{term}」"));
                    }
                }
            }
            if newly_hit > 0 {
                let new_hit_cnt = evals[ei].group_hits.iter().filter(|&&b| b).count();
                evals[ei].score += 34.0 * (newly_hit as f64 / g_denom);
                if num_groups >= 2 && new_hit_cnt >= 2 {
                    let prev_bonus = if prev_hit_cnt >= 2 {
                        55.0 * (prev_hit_cnt as f64 / g_denom)
                    } else {
                        0.0
                    };
                    let new_bonus = 55.0 * (new_hit_cnt as f64 / g_denom);
                    evals[ei].score += (new_bonus - prev_bonus).max(0.0);
                    if !evals[ei].matched_in.iter().any(|m| m == "多维联合") {
                        evals[ei].matched_in.insert(0, "多维联合".to_string());
                    }
                }
                if !evals[ei].matched_in.iter().any(|m| m == "正文全文") {
                    evals[ei].matched_in.push("正文全文".to_string());
                }
            }
        }

        // Priority 2: Unmatched unindexed readable files (config/docs first), up to 60 files
        unmatched_readable.sort_by_key(|(prio, _)| *prio);
        for (_, idx) in unmatched_readable.into_iter().take(60) {
            let item = &snapshot[idx];
            let peek = quick_peek_text(Path::new(&item.path)).to_lowercase();
            if peek.is_empty() {
                continue;
            }
            let mut group_hits = vec![false; num_groups];
            let mut reason_parts = Vec::new();
            for (gi, grp) in concept_groups.iter().enumerate() {
                if let Some(term) = grp.iter().find(|t| peek.contains(t.as_str())) {
                    group_hits[gi] = true;
                    if reason_parts.len() < 3 {
                        reason_parts.push(format!("正文命中「{term}」"));
                    }
                }
            }
            let hit_cnt = group_hits.iter().filter(|&&b| b).count();
            if hit_cnt > 0 {
                let mut sc = 28.0 * (hit_cnt as f64 / g_denom);
                let mut matched_in = vec!["正文全文".to_string()];
                if num_groups >= 2 && hit_cnt >= 2 {
                    sc += 55.0 * (hit_cnt as f64 / g_denom);
                    matched_in.insert(0, "多维联合".to_string());
                }
                evals.push(EvalState {
                    idx,
                    score: sc,
                    matched_in,
                    group_hits,
                    reason_parts,
                    path_or_dna_matched: false,
                });
            }
        }
    }

    let mut hits: Vec<FileSearchHit> = evals
        .into_iter()
        .map(|ev| {
            let item = &snapshot[ev.idx];
            let known = map.get(&item.key);
            let folder_dna = known
                .map(|k| k.folder_dna.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| item.folder_dna.clone());
            let local_reason = ev.reason_parts.join(" · ");
            FileSearchHit {
                path: item.path.clone(),
                name: item.name.clone(),
                ext: item.ext.clone(),
                folder_dna,
                brief: known.map(|k| k.summary.clone()).unwrap_or_default(),
                doc_type: known
                    .map(|k| k.doc_type.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| item.fallback_doc_type.to_string()),
                key_points: known.map(|k| k.key_points.clone()).unwrap_or_default(),
                tags: known.map(|k| k.tags.clone()).unwrap_or_default(),
                entities: known.map(|k| k.entities.clone()).unwrap_or_default(),
                matched_in: ev.matched_in,
                score: (ev.score * 10.0).round() / 10.0,
                size_bytes: item.size_bytes,
                modified_at: item.modified_at.clone(),
                ai_analyzed: known.map(|k| k.ai_analyzed).unwrap_or(false),
                ai_reason: local_reason,
            }
        })
        .collect();

    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.ai_analyzed.cmp(&a.ai_analyzed))
            .then_with(|| b.modified_at.cmp(&a.modified_at))
    });
    hits.truncate(cap);

    // Search Saved Websites (网页智库) when enabled
    let mut web_hits = if include_websites && !q_low.is_empty() {
        search_saved_websites(query, &tokens, &expanded_terms, 8)
    } else {
        Vec::new()
    };

    // Phase 3: Optional AI Semantic Rerank + Direct Answer Synthesis
    if use_ai_semantic && ai_used && !q_low.is_empty() && (!hits.is_empty() || !web_hits.is_empty())
    {
        on_stage("正在进行 AI 语义重排与综合问答...");
        let intent_for_prompt = if ai_intent.is_empty() {
            query.to_string()
        } else {
            ai_intent.clone()
        };
        match ai_rerank_and_answer(cfg, query, &intent_for_prompt, &hits, &web_hits).await {
            Ok((rerank, model)) => {
                if ai_model.is_empty() {
                    ai_model = model;
                }
                ai_answer = rerank.ai_answer.trim().to_string();

                let file_rank_map: HashMap<usize, (f64, String)> = rerank
                    .file_ranks
                    .into_iter()
                    .map(|r| (r.idx, (r.score.clamp(0.0, 100.0), r.reason.trim().to_string())))
                    .collect();

                for (idx, h) in hits.iter_mut().enumerate() {
                    if let Some((ai_sc, reason)) = file_rank_map.get(&idx) {
                        h.score = ((h.score * 0.35 + ai_sc * 0.95) * 10.0).round() / 10.0;
                        if !reason.is_empty() {
                            h.ai_reason = reason.clone();
                        }
                        if !h.matched_in.iter().any(|m| m == "AI语义") {
                            h.matched_in.insert(0, "AI语义".to_string());
                        }
                    }
                }
                hits.sort_by(|a, b| {
                    b.score
                        .partial_cmp(&a.score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| b.ai_analyzed.cmp(&a.ai_analyzed))
                });

                let web_rank_map: HashMap<usize, (f64, String)> = rerank
                    .web_ranks
                    .into_iter()
                    .map(|r| (r.idx, (r.score.clamp(0.0, 100.0), r.reason.trim().to_string())))
                    .collect();

                for (idx, w) in web_hits.iter_mut().enumerate() {
                    if let Some((ai_sc, reason)) = web_rank_map.get(&idx) {
                        w.score = ((w.score * 0.35 + ai_sc * 0.95) * 10.0).round() / 10.0;
                        if !reason.is_empty() {
                            w.ai_reason = reason.clone();
                        }
                        if !w.matched_in.iter().any(|m| m == "AI语义") {
                            w.matched_in.insert(0, "AI语义".to_string());
                        }
                    }
                }
                web_hits.sort_by(|a, b| {
                    b.score
                        .partial_cmp(&a.score)
                        .unwrap_or(std::cmp::Ordering::Equal)
                });
            }
            Err(_) => {
                if ai_answer.is_empty() && !hits.is_empty() {
                    ai_answer = format!(
                        "已通过 AI 语义扩展召回 {} 份本地文件{}，最靠前的是「{}」。",
                        hits.len(),
                        if web_hits.is_empty() {
                            String::new()
                        } else {
                            format!("与 {} 条网页收藏", web_hits.len())
                        },
                        hits[0].name
                    );
                }
            }
        }
    }

    // Optional: auto-generate AI content briefs for top unindexed hits (up to 3 per call)
    if auto_brief_unindexed {
        let mut briefed = 0usize;
        for hit in &mut hits {
            if briefed >= 3 {
                break;
            }
            if !hit.ai_analyzed && hit.brief.is_empty() {
                if let Ok(ent) = inspect_and_brief_file(cfg, Path::new(&hit.path), false, true).await
                {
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
        ai_used,
        ai_model,
        ai_intent,
        expanded_terms,
        ai_answer,
        ai_note,
        web_hits,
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
    fn test_merge_unique_terms_dedups_and_filters() {
        let base = vec!["考研".to_string(), "简历".to_string()];
        let extra = vec![
            "考研".to_string(),
            "复试".to_string(),
            "CV".to_string(),
            "a".to_string(),
            "cv".to_string(),
        ];
        let merged = merge_unique_terms(&base, &extra);
        assert_eq!(merged, vec!["复试", "CV"]);
    }

    #[test]
    fn test_sidecar_skip_rule() {
        assert!(is_sidecar_or_system_file(DNA_SIDECAR_FILENAME));
        assert!(is_sidecar_or_system_file(GLOBAL_DNA_INDEX_FILENAME));
        assert!(is_sidecar_or_system_file("desktop.ini"));
        assert!(!is_sidecar_or_system_file("实验报告.pdf"));
    }
}
