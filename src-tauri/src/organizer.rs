use crate::atlas;
use crate::config;
use crate::dedup::{file_sha256, norm_path_key, GlobalDedupIndex};
use crate::dna;
use crate::extractor::{self, ExtractedItem};
use crate::file_intel;
use crate::models::{AppConfig, KnowledgeEntry, MoveRecord, PillarStats, PlanDecision, UndoResult};
use crate::ollama;
use crate::win_utils;
use anyhow::Result;
use chrono::Local;
use regex::Regex;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub const IGNORED_INBOX_NAMES: &[&str] = &[
    "00_使用说明.md",
    "00_使用说明.txt",
    "00_整理规则与记忆.md",
    "_整理记录.md",
    "_已存在重复件_可删",
    "_已撤回_编辑规则后拖出重试",
    "desktop.ini",
    "thumbs.db",
    ".ds_store",
];

pub const TEMP_SUFFIXES: &[&str] = &[
    ".crdownload",
    ".part",
    ".tmp",
    ".tmp1",
    ".downloading",
    ".!ut",
    ".lnk",
    ".url",
    ".ini",
];

const PROJECTS_TOP_CATS: &[&str] = &[
    "01_独立软件与工具",
    "02_考研与学习应用",
    "03_课程与比赛代码",
    "04_脚本与插件",
    "05_服务器与API历史工程",
];

const BATCH_CHUNK_SIZE: usize = 8;

pub fn is_ignored_inbox_name(name: &str) -> bool {
    let low = name.to_lowercase();
    if name.starts_with("~$") {
        return true;
    }
    if IGNORED_INBOX_NAMES.iter().any(|ig| ig.eq_ignore_ascii_case(name) || *ig == name) {
        return true;
    }
    TEMP_SUFFIXES.iter().any(|suf| low.ends_with(suf))
}

pub fn sanitize_name(name: &str, is_filename: bool) -> String {
    static BAD_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    static WS_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let bad_re = BAD_RE.get_or_init(|| Regex::new(r#"[<>:"|?*\r\n\t/\\]+"#).unwrap());
    let ws_re = WS_RE.get_or_init(|| Regex::new(r"\s+").unwrap());
    let cleaned = bad_re.replace_all(name.trim(), "_");
    let cleaned = ws_re.replace_all(&cleaned, " ");
    let mut s = cleaned.trim_matches(|c| c == ' ' || c == '.').to_string();
    if s.is_empty() {
        return "未命名".to_string();
    }
    let limit = if is_filename { 80 } else { 48 };
    if s.chars().count() > limit {
        if is_filename {
            let p = Path::new(&s);
            let ext = p
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default();
            let stem = p
                .file_stem()
                .map(|st| st.to_string_lossy().to_string())
                .unwrap_or_else(|| s.clone());
            let keep = limit.saturating_sub(ext.chars().count());
            let cut: String = stem.chars().take(keep).collect();
            s = format!("{}{}", cut.trim_end_matches(|c| c == ' ' || c == '.' || c == '_'), ext);
        } else {
            s = s.chars().take(limit).collect::<String>().trim_end_matches(|c| c == ' ' || c == '.' || c == '_').to_string();
        }
    }
    s
}

pub fn clean_browser_copy_suffix(name: &str, is_dir: bool) -> String {
    static COPY_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = COPY_RE.get_or_init(|| Regex::new(r"\s*(?:\(\d+\)|（\d+）|-\s*副本|副本)\s*$").unwrap());
    if is_dir {
        let out = re.replace(name, "").trim().to_string();
        return if out.is_empty() { name.to_string() } else { out };
    }
    let p = Path::new(name);
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| name.to_string());
    let cleaned = re.replace(&stem, "").trim().to_string();
    if cleaned.is_empty() {
        name.to_string()
    } else {
        format!("{cleaned}{ext}")
    }
}

pub fn sanitize_rel_folder(rel_path: &str, max_depth: usize) -> String {
    let norm = rel_path.replace('/', "\\");
    let parts: Vec<String> = norm
        .split('\\')
        .map(|p| sanitize_name(p, false))
        .filter(|p| !p.is_empty() && p != "." && p != ".." && p != "未命名")
        .take(max_depth)
        .collect();
    parts.join("\\")
}

/// Cross-drive safe move (fast rename on same volume, copy+remove across drives).
pub fn safe_move(src: &Path, dst: &Path) -> Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    if src.is_dir() {
        copy_dir_recursive(src, dst)?;
        fs::remove_dir_all(src)?;
    } else {
        fs::copy(src, dst)?;
        fs::remove_file(src)?;
    }
    Ok(())
}

pub fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    fs::create_dir_all(dst)?;
    for entry in WalkDir::new(src).into_iter().flatten() {
        let rel = entry.path().strip_prefix(src)?;
        let target = dst.join(rel);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&target)?;
        } else {
            if let Some(p) = target.parent() {
                fs::create_dir_all(p)?;
            }
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

fn create_dirs_tracking(target_dir: &Path) -> Result<Vec<String>> {
    let mut to_create = Vec::new();
    let mut cur = target_dir;
    while !cur.exists() {
        to_create.push(cur.to_path_buf());
        match cur.parent() {
            Some(p) if p != cur => cur = p,
            _ => break,
        }
    }
    to_create.reverse();
    let mut created = Vec::new();
    for d in to_create {
        fs::create_dir_all(&d)?;
        created.push(d.to_string_lossy().to_string());
    }
    Ok(created)
}

fn unique_dest_path(dest_dir: &Path, filename: &str, src_path: &Path) -> (PathBuf, bool) {
    let cand = dest_dir.join(filename);
    if !cand.exists() {
        return (cand, false);
    }
    if src_path.is_file() && cand.is_file() {
        if let (Ok(m1), Ok(m2)) = (fs::metadata(src_path), fs::metadata(&cand)) {
            if m1.len() == m2.len() {
                if let (Ok(h1), Ok(h2)) = (file_sha256(src_path), file_sha256(&cand)) {
                    if h1 == h2 {
                        return (cand, true);
                    }
                }
            }
        }
    }
    let (stem, ext) = if src_path.is_dir() {
        (filename.to_string(), String::new())
    } else {
        let p = Path::new(filename);
        let e = p
            .extension()
            .map(|x| format!(".{}", x.to_string_lossy()))
            .unwrap_or_default();
        let s = p
            .file_stem()
            .map(|x| x.to_string_lossy().to_string())
            .unwrap_or_else(|| filename.to_string());
        (s, e)
    };
    let mut i = 2usize;
    loop {
        let alt = dest_dir.join(format!("{stem}_{i}{ext}"));
        if !alt.exists() {
            return (alt, false);
        }
        i += 1;
    }
}

pub fn load_undo_history() -> Vec<MoveRecord> {
    let p = config::undo_log_path();
    let Ok(raw) = fs::read_to_string(p) else {
        return Vec::new();
    };
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<MoveRecord>(l).ok())
        .collect()
}

fn save_undo_history(records: &[MoveRecord]) -> Result<()> {
    let p = config::undo_log_path();
    if let Some(parent) = p.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = records
        .iter()
        .filter_map(|r| serde_json::to_string(r).ok())
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(p, if body.is_empty() { String::new() } else { format!("{body}\n") })?;
    Ok(())
}

fn load_precedents(cfg: &AppConfig, limit: usize) -> String {
    let p = config::knowledge_index_path();
    let Ok(raw) = fs::read_to_string(p) else {
        return String::new();
    };
    let Ok(map) = serde_json::from_str::<HashMap<String, KnowledgeEntry>>(&raw) else {
        return String::new();
    };
    let mut items: Vec<KnowledgeEntry> = map.into_values().collect();
    items.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    items
        .into_iter()
        .take(limit)
        .map(|it| {
            let clean = it
                .path
                .replace(&format!("{}\\", cfg.sync_root), "SYNC\\")
                .replace(&format!("{}\\", cfg.projects_root), "PROJECTS\\");
            format!("- `{}` → `{clean}`（{}）", it.src_name, it.summary)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn update_knowledge_index(cfg: &AppConfig, records: &[MoveRecord]) {
    let mut map = crate::file_intel::load_knowledge_map();
    let mut touched_dirs: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    for r in records {
        if r.action == "moved" {
            let dst_path = Path::new(&r.dst);
            let key = norm_path_key(dst_path);
            let folder_dna = crate::file_intel::compute_folder_dna_label(cfg, dst_path);
            let file_size = fs::metadata(dst_path).map(|m| m.len()).unwrap_or(0);
            let mtime_secs = crate::file_intel::file_mtime_secs(dst_path);
            if let Some(parent) = dst_path.parent() {
                touched_dirs.insert(parent.to_path_buf());
            }
            map.insert(
                key,
                KnowledgeEntry {
                    path: r.dst.clone(),
                    src_name: r.src_name.clone(),
                    summary: r.summary.clone(),
                    tags: r.tags.clone(),
                    reason: r.reason.clone(),
                    confidence: r.confidence,
                    timestamp: r.timestamp.clone(),
                    target_root: r.target_root.clone(),
                    doc_type: String::new(),
                    key_points: Vec::new(),
                    entities: Vec::new(),
                    folder_dna,
                    content_snippet: String::new(),
                    file_size,
                    mtime_secs,
                    ai_analyzed: !r.summary.trim().is_empty(),
                },
            );
        }
    }
    if crate::file_intel::save_knowledge_map(&map).is_ok() {
        for dir in touched_dirs {
            let _ = crate::file_intel::write_folder_dna_sidecar(cfg, &dir, &map);
        }
        let _ = crate::file_intel::write_global_dna_index(cfg, &map);
    }
}

fn append_logs(cfg: &AppConfig, batch_id: &str, records: &[MoveRecord], strategy: &str) {
    if records.is_empty() {
        return;
    }
    // 1. Append to JSONL undo log
    let undo_p = config::undo_log_path();
    if let Some(parent) = undo_p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&undo_p) {
        for r in records {
            if let Ok(line) = serde_json::to_string(r) {
                let _ = writeln!(f, "{line}");
            }
        }
    }

    // 2. Append human-readable Markdown log inside inbox
    let log_md = config::markdown_log_path(cfg);
    if !log_md.exists() {
        let _ = fs::write(
            &log_md,
            "# 📥 FolioMind 智能整理记录（Rust + 27B 深度思考总脑）\n\n",
        );
    }
    let now_str = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let mut out = format!("## {now_str}（批次 `{batch_id}`）\n");
    if !strategy.is_empty() {
        out.push_str(&format!("> 🧠 **总管统筹思路**：{strategy}\n\n"));
    }
    for r in records {
        let badge = if r.action == "duplicate_skipped" {
            "♻️ 全局查重已跳过"
        } else if !r.created_dirs.is_empty() {
            "🆕 新建文件夹"
        } else {
            "📂 归入已有目录"
        };
        let conf_str = if r.action == "moved" {
            format!("（置信度 `{}%`）", (r.confidence * 100.0).round() as i32)
        } else {
            String::new()
        };
        let tags_str = r
            .tags
            .iter()
            .map(|t| format!("`#{t}`"))
            .collect::<Vec<_>>()
            .join(" ");
        out.push_str(&format!(
            "- **{badge}**{conf_str} `{}` → `{}` {tags_str}\n  - 摘要：{}\n",
            r.src_name, r.dst, r.summary
        ));
        if !r.ownership_analysis.is_empty() {
            out.push_str(&format!("  - 归属判断：{}\n", r.ownership_analysis));
        }
        out.push_str(&format!("  - 理由：{}\n", r.reason));
    }
    out.push('\n');
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&log_md) {
        let _ = f.write_all(out.as_bytes());
    }
}

/// Apply strict Two-Pillar guardrails (prevents `D:\Projects\大学\...` and enforces `<threshold` NeedsReview).
pub fn normalize_decision(cfg: &AppConfig, it: &ExtractedItem, raw: PlanDecision, model: &str) -> PlanDecision {
    let mut d = raw;
    let ext = extractor::ext_lower(&it.path);

    if it.is_code_like {
        d.target_root = "PROJECTS".to_string();
    }
    if d.target_root != "SYNC" && d.target_root != "PROJECTS" {
        d.target_root = "SYNC".to_string();
    }

    d.confidence = (d.confidence.clamp(0.0, 1.0) * 100.0).round() / 100.0;

    if it.keep_original_name {
        if it.is_dir && !it.is_code_like {
            d.new_name = clean_browser_copy_suffix(&it.name, true);
        } else {
            d.new_name = it.name.clone();
        }
    } else {
        let candidate = if d.new_name.trim().is_empty() {
            it.name.clone()
        } else {
            d.new_name.clone()
        };
        let mut nn = clean_browser_copy_suffix(&sanitize_name(&candidate, true), false);
        if !ext.is_empty() && !nn.to_lowercase().ends_with(&ext) {
            let stem = Path::new(&nn)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or(nn);
            nn = format!("{stem}{ext}");
        }
        d.new_name = nn;
    }

    let mut rel = sanitize_rel_folder(&d.rel_folder, 4);
    if d.confidence < cfg.confidence_threshold && !it.is_code_like {
        d.target_root = "SYNC".to_string();
        rel = format!("{}\\待人工确认", cfg.daily_subdir);
    } else if rel.is_empty() {
        rel = if d.target_root == "PROJECTS" {
            "04_脚本与插件".to_string()
        } else {
            format!("{}\\合同与日常文档", cfg.daily_subdir)
        };
    } else if d.target_root == "SYNC" {
        let top = rel.split('\\').next().unwrap_or("");
        if top != cfg.university_subdir && top != cfg.daily_subdir {
            rel = format!("{}\\{rel}", cfg.daily_subdir);
        }
    } else if d.target_root == "PROJECTS" {
        let top = rel.split('\\').next().unwrap_or("");
        if !PROJECTS_TOP_CATS.iter().any(|c| *c == top) {
            let low = rel.to_lowercase();
            if ["毕业设计", "毕设", "stm32", "课程", "比赛", "实验", "嵌入式"]
                .iter()
                .any(|k| low.contains(k))
            {
                rel = "03_课程与比赛代码".to_string();
            } else if ["考研", "学习", "数学", "信号"].iter().any(|k| low.contains(k)) {
                rel = "02_考研与学习应用".to_string();
            } else {
                rel = "04_脚本与插件".to_string();
            }
        }
    }
    d.rel_folder = rel;
    d.tags = d
        .tags
        .into_iter()
        .map(|t| t.trim().trim_start_matches('#').to_string())
        .filter(|t| !t.is_empty())
        .take(5)
        .collect();
    d.brain_model = model.to_string();
    d
}

pub fn list_pending_inbox_paths(cfg: &AppConfig) -> Vec<PathBuf> {
    let inbox = Path::new(&cfg.inbox_dir);
    if !inbox.exists() {
        return Vec::new();
    }
    let mut items: Vec<PathBuf> = fs::read_dir(inbox)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .map(|n| !is_ignored_inbox_name(&n.to_string_lossy()))
                        .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    items.sort();
    items
}

/// Execute a full v3.0 Chief-of-Staff organizing pass over `cfg.inbox_dir`.
pub async fn process_inbox<F>(cfg: &AppConfig, mut on_stage: F) -> Result<Vec<MoveRecord>>
where
    F: FnMut(&str),
{
    config::ensure_base_dirs(cfg);
    let candidates = list_pending_inbox_paths(cfg);
    if candidates.is_empty() {
        return Ok(Vec::new());
    }

    let t_start = std::time::Instant::now();
    let batch_id = Local::now().format("%Y%m%d_%H%M%S").to_string();
    let mut records: Vec<MoveRecord> = Vec::new();
    let mut strategies: Vec<String> = Vec::new();

    on_stage(&format!(
        "发现 {} 项待整理文件，启动全局 SHA-256 查重与内容透视...",
        candidates.len()
    ));
    if cfg.enable_toast_notifications {
        win_utils::notify_toast(
            &format!("🧠 FolioMind 正在深度思考（{} 项）", candidates.len()),
            &format!("使用 {} 归属推理 + 目录 DNA 画像", cfg.brain_model),
            "整理完成后将立刻弹窗汇报并同步 Obsidian",
        );
    }

    // 1. O(1) Size-First Lazy SHA-256 Global Dedup
    let mut dedup = GlobalDedupIndex::load();
    dedup.refresh_root(Path::new(&cfg.sync_root));

    let mut to_analyze: Vec<(PathBuf, Option<String>)> = Vec::new();
    for item in candidates {
        let (sha, existing) = dedup.find_duplicate(&item);
        if let Some(cloud_path) = existing {
            let dup_dir = Path::new(&cfg.inbox_dir).join("_已存在重复件_可删");
            let _ = fs::create_dir_all(&dup_dir);
            let fname = item
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "dup".to_string());
            let (dup_dst, _) = unique_dest_path(&dup_dir, &fname, &item);
            if safe_move(&item, &dup_dst).is_ok() {
                records.push(MoveRecord {
                    batch_id: batch_id.clone(),
                    timestamp: Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
                    action: "duplicate_skipped".to_string(),
                    src: item.to_string_lossy().to_string(),
                    src_name: fname,
                    dst: cloud_path.clone(),
                    moved_dup_to: Some(dup_dst.to_string_lossy().to_string()),
                    target_root: "SYNC".to_string(),
                    created_dirs: vec![],
                    confidence: 1.0,
                    summary: "与同步盘已有文件 SHA-256 完全一致".to_string(),
                    tags: vec!["全局查重".to_string()],
                    reason: format!("云盘已存在完全相同原件：{cloud_path}"),
                    ownership_analysis: String::new(),
                    folder_dna_comparison: String::new(),
                    batch_strategy: String::new(),
                    brain_model: "sha256-dedup".to_string(),
                });
            }
        } else {
            to_analyze.push((item, sha));
        }
    }

    // 2. Stage 1 Deep Multimodal Extraction
    if !to_analyze.is_empty() {
        let mut extracted: Vec<ExtractedItem> = Vec::with_capacity(to_analyze.len());
        for (idx, (item, sha)) in to_analyze.into_iter().enumerate() {
            on_stage(&format!(
                "Stage 1 深度读透内容 ({}/{})：{}",
                idx + 1,
                idx + 1,
                item.file_name().unwrap_or_default().to_string_lossy()
            ));
            extracted.push(extractor::extract_item_preview(cfg, &item, sha, true).await);
        }

        let rules_md = config::read_rules_text(cfg);
        let precedents = load_precedents(cfg, 8);

        // 3. Stage 2 + 3 Whole-Batch Holistic 27B Planning + Warm Self-Critic
        for chunk in extracted.chunks(BATCH_CHUNK_SIZE) {
            let preview_texts: Vec<String> = chunk
                .iter()
                .map(|it| format!("{} {}", it.name, extractor::truncate_chars(&it.preview, 500)))
                .collect();
            let (sync_dna, proj_dna) = dna::build_focused_folder_dna(cfg, &preview_texts);

            on_stage(&format!(
                "Stage 2/3 调用 {} 深度归属推理与目录 DNA 对比（{} 项）...",
                cfg.brain_model,
                chunk.len()
            ));

            let (plan, used_model) = ollama::plan_batch_chief_of_staff(
                cfg,
                chunk,
                &sync_dna,
                &proj_dna,
                &rules_md,
                &precedents,
            )
            .await?;

            if !plan.batch_strategy.is_empty() {
                strategies.push(plan.batch_strategy.clone());
            }

            let by_idx: HashMap<usize, PlanDecision> = plan
                .decisions
                .into_iter()
                .enumerate()
                .map(|(pos, d)| (if d.index < chunk.len() { d.index } else { pos }, d))
                .collect();

            for (i, it) in chunk.iter().enumerate() {
                let raw_dec = by_idx.get(&i).cloned().unwrap_or(PlanDecision {
                    index: i,
                    ownership_analysis: String::new(),
                    folder_dna_comparison: String::new(),
                    target_root: if it.is_code_like { "PROJECTS".into() } else { "SYNC".into() },
                    rel_folder: String::new(),
                    create_new_folder: false,
                    new_name: it.name.clone(),
                    confidence: 0.5,
                    summary: "模型未返回该项决策，转入待人工确认".into(),
                    tags: vec!["待确认".into()],
                    reason: "兜底安全规则".into(),
                    brain_model: used_model.clone(),
                });
                let dec = normalize_decision(cfg, it, raw_dec, &used_model);
                let base_root = if dec.target_root == "PROJECTS" {
                    Path::new(&cfg.projects_root)
                } else {
                    Path::new(&cfg.sync_root)
                };
                let dest_dir = base_root.join(&dec.rel_folder);
                let created_dirs = create_dirs_tracking(&dest_dir)?;
                let (dest_path, is_dup) = unique_dest_path(&dest_dir, &dec.new_name, &it.path);

                if is_dup {
                    let dup_dir = Path::new(&cfg.inbox_dir).join("_已存在重复件_可删");
                    let _ = fs::create_dir_all(&dup_dir);
                    let (dup_dst, _) = unique_dest_path(&dup_dir, &it.name, &it.path);
                    safe_move(&it.path, &dup_dst)?;
                    records.push(MoveRecord {
                        batch_id: batch_id.clone(),
                        timestamp: Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
                        action: "duplicate_skipped".to_string(),
                        src: it.path.to_string_lossy().to_string(),
                        src_name: it.name.clone(),
                        dst: dest_path.to_string_lossy().to_string(),
                        moved_dup_to: Some(dup_dst.to_string_lossy().to_string()),
                        target_root: dec.target_root,
                        created_dirs: vec![],
                        confidence: dec.confidence,
                        summary: dec.summary,
                        tags: dec.tags,
                        reason: "目标目录已存在完全相同文件（SHA-256 一致）".to_string(),
                        ownership_analysis: dec.ownership_analysis,
                        folder_dna_comparison: dec.folder_dna_comparison,
                        batch_strategy: plan.batch_strategy.clone(),
                        brain_model: dec.brain_model,
                    });
                    continue;
                }

                safe_move(&it.path, &dest_path)?;
                if dec.target_root == "SYNC" {
                    dedup.register(&dest_path, it.sha.clone());
                }
                records.push(MoveRecord {
                    batch_id: batch_id.clone(),
                    timestamp: Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
                    action: "moved".to_string(),
                    src: it.path.to_string_lossy().to_string(),
                    src_name: it.name.clone(),
                    dst: dest_path.to_string_lossy().to_string(),
                    moved_dup_to: None,
                    target_root: dec.target_root,
                    created_dirs,
                    confidence: dec.confidence,
                    summary: dec.summary,
                    tags: dec.tags,
                    reason: dec.reason,
                    ownership_analysis: dec.ownership_analysis,
                    folder_dna_comparison: dec.folder_dna_comparison,
                    batch_strategy: plan.batch_strategy.clone(),
                    brain_model: dec.brain_model,
                });
            }
        }
        dedup.save();
    }

    if !records.is_empty() {
        let combined_strategy = strategies.join("；");
        append_logs(cfg, &batch_id, &records, &combined_strategy);
        update_knowledge_index(cfg, &records);
        let elapsed = t_start.elapsed().as_secs_f64();

        on_stage("同步 Obsidian 全景知识图谱...");
        let _ = atlas::sync_obsidian_atlas(cfg);

        if cfg.enable_toast_notifications {
            if records.len() == 1 {
                let r0 = &records[0];
                if r0.action == "duplicate_skipped" {
                    win_utils::notify_toast(
                        &format!("♻️ 全局查重跳过（{elapsed:.1}s）"),
                        &format!("{} 云盘已存在相同原件", r0.src_name),
                        &r0.dst,
                    );
                } else {
                    let conf = (r0.confidence * 100.0).round() as i32;
                    win_utils::notify_toast(
                        &format!("✅ FolioMind 整理完成（{conf}% 把握 · {elapsed:.1}s）"),
                        &format!("{} → {}", r0.src_name, r0.dst),
                        &r0.summary,
                    );
                }
            } else {
                win_utils::notify_toast(
                    &format!("✅ FolioMind 批量整理完成：{} 项（{elapsed:.1}s）", records.len()),
                    if combined_strategy.is_empty() {
                        "已按双总库规则归档并刷新 Obsidian 图谱"
                    } else {
                        &combined_strategy
                    },
                    "点击主窗口查看每项的 27B 归属分析与一键撤回",
                );
            }
        }
    }

    on_stage("待命中 · 正在静默守护");
    Ok(records)
}

/// Safe Self-Learning Undo: restores a batch into `_已撤回_编辑规则后拖出重试` (prevents immediate re-grab!)
/// and optionally appends a permanent correction rule into `00_整理规则与记忆.md`.
pub fn undo_batch(cfg: &AppConfig, batch_id: Option<&str>, reason: Option<&str>) -> Result<UndoResult> {
    let entries = load_undo_history();
    if entries.is_empty() {
        anyhow::bail!("暂无可撤回的整理记录");
    }
    let target_batch = batch_id
        .map(String::from)
        .unwrap_or_else(|| entries.last().unwrap().batch_id.clone());

    let (to_revert, remaining): (Vec<MoveRecord>, Vec<MoveRecord>) = entries
        .into_iter()
        .partition(|e| e.batch_id == target_batch);
    if to_revert.is_empty() {
        anyhow::bail!("未找到批次 {target_batch}");
    }

    let restored_dir = Path::new(&cfg.inbox_dir).join("_已撤回_编辑规则后拖出重试");
    fs::create_dir_all(&restored_dir)?;
    let mut restored_names = Vec::new();

    for rec in to_revert.iter().rev() {
        let cur_path = PathBuf::from(rec.moved_dup_to.as_deref().unwrap_or(&rec.dst));
        if cur_path.exists() {
            let (dst_restore, _) = unique_dest_path(&restored_dir, &rec.src_name, &cur_path);
            if safe_move(&cur_path, &dst_restore).is_ok() {
                restored_names.push(rec.src_name.clone());
            }
        }
        // Remove empty newly created directories
        for d in rec.created_dirs.iter().rev() {
            let dp = Path::new(d);
            if dp.is_dir() && fs::read_dir(dp).map(|mut it| it.next().is_none()).unwrap_or(false) {
                let _ = fs::remove_dir(dp);
            }
        }
    }

    save_undo_history(&remaining)?;

    let mut rule_learned = false;
    if let Some(r_txt) = reason {
        let trimmed = r_txt.trim();
        if !trimmed.is_empty() {
            let rp = config::ensure_rules_file(cfg);
            let now = Local::now().format("%Y-%m-%d %H:%M").to_string();
            let hint = restored_names.iter().take(3).cloned().collect::<Vec<_>>().join("、");
            let line = format!("\n- [{now} 纠偏记忆]（涉及 `{hint}`）{trimmed}\n");
            if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&rp) {
                let _ = f.write_all(line.as_bytes());
                rule_learned = true;
            }
        }
    }

    let _ = atlas::sync_obsidian_atlas(cfg);

    if cfg.enable_toast_notifications {
        win_utils::notify_toast(
            &format!("⏪ 已安全撤回 {} 项（批次 {target_batch}）", restored_names.len()),
            "已放回 _已撤回_编辑规则后拖出重试（防自动重抓）",
            if rule_learned {
                "已将你的纠偏偏好永久写入规则记忆！"
            } else {
                "修改规则后拖回整理箱即可按新规则整理"
            },
        );
    }

    Ok(UndoResult {
        batch_id: target_batch,
        restored_count: restored_names.len(),
        restored_names,
        restored_dir: restored_dir.to_string_lossy().to_string(),
        rule_learned,
    })
}

/// Dispatch files/folders dragged onto the FolioMind UI or sent via Windows Right-Click `Send To`.
/// Automatically COPIES if the source lives in WeChat/QQ/Obsidian so chat/vault links never break!
pub fn dispatch_into_inbox(cfg: &AppConfig, paths: &[String]) -> Result<(usize, usize)> {
    let inbox = Path::new(&cfg.inbox_dir);
    fs::create_dir_all(inbox)?;
    let inbox_norm = norm_path_key(inbox);

    let mut protected_roots: Vec<String> = vec![norm_path_key(Path::new(&cfg.obsidian_vault))];
    if !cfg.wechat_files_dir.trim().is_empty() {
        protected_roots.push(norm_path_key(Path::new(&cfg.wechat_files_dir)));
    }

    let mut moved = 0usize;
    let mut copied = 0usize;
    for raw in paths {
        let src = Path::new(raw);
        if !src.exists() {
            continue;
        }
        if src.parent().map(norm_path_key).as_deref() == Some(inbox_norm.as_str()) {
            continue;
        }
        let fname = src
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "item".to_string());
        let (dst, _) = unique_dest_path(inbox, &fname, src);
        let src_norm = norm_path_key(src);
        let is_protected = protected_roots
            .iter()
            .any(|r| !r.is_empty() && src_norm.starts_with(r))
            || src_norm.contains("xwechat_files")
            || src_norm.contains("tencent files");

        if is_protected {
            if src.is_dir() {
                copy_dir_recursive(src, &dst)?;
            } else {
                fs::copy(src, &dst)?;
            }
            copied += 1;
        } else {
            safe_move(src, &dst)?;
            moved += 1;
        }
    }

    if (moved + copied) > 0 && cfg.enable_toast_notifications {
        win_utils::notify_toast(
            &format!("📥 已送入 FolioMind 整理箱（{} 项）", moved + copied),
            &format!("移入 {moved} 项 · 安全复制 {copied} 项"),
            "本地 AI 引擎将在数秒内开始深度分类",
        );
    }
    invalidate_pillar_stats_cache();
    Ok((moved, copied))
}

struct CachedPillarStats {
    built_at: std::time::Instant,
    key: String,
    university_files: usize,
    daily_files: usize,
    project_repos: usize,
    total_batches: usize,
}

fn pillar_stats_cache() -> &'static std::sync::RwLock<Option<CachedPillarStats>> {
    static CACHE: std::sync::OnceLock<std::sync::RwLock<Option<CachedPillarStats>>> =
        std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(None))
}

pub fn invalidate_pillar_stats_cache() {
    if let Ok(mut g) = pillar_stats_cache().write() {
        *g = None;
    }
}

pub fn compute_pillar_stats(cfg: &AppConfig) -> PillarStats {
    const STATS_TTL: std::time::Duration = std::time::Duration::from_secs(15);
    let inbox_pending = list_pending_inbox_paths(cfg).len();
    let ai_indexed_items = file_intel::knowledge_count();
    let cache_key = format!(
        "{}|{}|{}|{}",
        cfg.sync_root, cfg.university_subdir, cfg.daily_subdir, cfg.projects_root
    );

    if let Ok(g) = pillar_stats_cache().read() {
        if let Some(ref c) = *g {
            if c.key == cache_key && c.built_at.elapsed() < STATS_TTL {
                return PillarStats {
                    inbox_pending,
                    sync_files: c.university_files + c.daily_files,
                    university_files: c.university_files,
                    daily_files: c.daily_files,
                    project_repos: c.project_repos,
                    ai_indexed_items,
                    total_batches: c.total_batches,
                };
            }
        }
    }

    let sync_root = Path::new(&cfg.sync_root);
    let uni_root = sync_root.join(&cfg.university_subdir);
    let daily_root = sync_root.join(&cfg.daily_subdir);
    let proj_root = Path::new(&cfg.projects_root);

    let count_quick = |root: &Path| -> usize {
        if !root.exists() {
            return 0;
        }
        WalkDir::new(root)
            .max_depth(6)
            .into_iter()
            .filter_entry(|e| {
                if e.file_type().is_dir() {
                    let n = e.file_name().to_string_lossy();
                    if n.starts_with('.') || matches!(n.as_ref(), "node_modules" | ".git" | "target" | ".venv") {
                        return false;
                    }
                }
                true
            })
            .flatten()
            .filter(|e| e.file_type().is_file())
            .count()
    };

    let university_files = count_quick(&uni_root);
    let daily_files = count_quick(&daily_root);
    let project_repos = fs::read_dir(proj_root)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .map(|cat| {
                    fs::read_dir(cat.path())
                        .map(|s| {
                            s.flatten()
                                .filter(|x| x.file_type().map(|t| t.is_dir()).unwrap_or(false))
                                .count()
                        })
                        .unwrap_or(0)
                })
                .sum()
        })
        .unwrap_or(0);

    let hist = load_undo_history();
    let total_batches = hist
        .iter()
        .map(|r| r.batch_id.as_str())
        .collect::<std::collections::HashSet<_>>()
        .len();

    if let Ok(mut g) = pillar_stats_cache().write() {
        *g = Some(CachedPillarStats {
            built_at: std::time::Instant::now(),
            key: cache_key,
            university_files,
            daily_files,
            project_repos,
            total_batches,
        });
    }

    PillarStats {
        inbox_pending,
        sync_files: university_files + daily_files,
        university_files,
        daily_files,
        project_repos,
        ai_indexed_items,
        total_batches,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_guardrail_blocks_sync_prefix() {
        let cfg = AppConfig {
            university_subdir: "大学".into(),
            daily_subdir: "日常与生活".into(),
            ..AppConfig::default()
        };
        let it = ExtractedItem {
            path: PathBuf::from("demo.py"),
            sha: None,
            name: "demo.py".into(),
            is_dir: false,
            is_code_like: true,
            keep_original_name: true,
            preview: String::new(),
        };
        let bad = PlanDecision {
            index: 0,
            ownership_analysis: String::new(),
            folder_dna_comparison: String::new(),
            target_root: "SYNC".into(),
            rel_folder: "大学\\大四\\毕业设计\\03_源代码".into(),
            create_new_folder: false,
            new_name: "changed.txt".into(),
            confidence: 0.95,
            summary: String::new(),
            tags: vec![],
            reason: String::new(),
            brain_model: String::new(),
        };
        let fixed = normalize_decision(&cfg, &it, bad, "bonsai-2:27b");
        assert_eq!(fixed.target_root, "PROJECTS");
        assert_eq!(fixed.rel_folder, "03_课程与比赛代码");
        assert_eq!(fixed.new_name, "demo.py");
    }

    #[test]
    fn low_confidence_routes_to_needs_review() {
        let cfg = AppConfig {
            daily_subdir: "日常与生活".into(),
            confidence_threshold: 0.60,
            ..AppConfig::default()
        };
        let it = ExtractedItem {
            path: PathBuf::from("xxx_note.txt"),
            sha: None,
            name: "xxx_note.txt".into(),
            is_dir: false,
            is_code_like: false,
            keep_original_name: false,
            preview: String::new(),
        };
        let dec = PlanDecision {
            index: 0,
            ownership_analysis: String::new(),
            folder_dna_comparison: String::new(),
            target_root: "SYNC".into(),
            rel_folder: "大学\\大四".into(),
            create_new_folder: false,
            new_name: "xxx_note.txt".into(),
            confidence: 0.45,
            summary: String::new(),
            tags: vec![],
            reason: String::new(),
            brain_model: String::new(),
        };
        let fixed = normalize_decision(&cfg, &it, dec, "bonsai-2:27b");
        assert_eq!(fixed.rel_folder, "日常与生活\\待人工确认");
    }
}
