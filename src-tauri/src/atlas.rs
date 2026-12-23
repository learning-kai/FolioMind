use crate::config;
use crate::models::{AppConfig, AtlasSyncResult, KnowledgeEntry};
use anyhow::Result;
use chrono::Local;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;
use walkdir::WalkDir;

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
    ".next",
    "coverage",
    ".cache",
];

fn file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let encoded = urlencoding::encode(&raw)
        .replace("%2F", "/")
        .replace("%3A", ":");
    format!("file:///{encoded}")
}

fn count_files(root: &Path) -> usize {
    if !root.exists() {
        return 0;
    }
    WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| {
            if e.file_type().is_dir() {
                let n = e.file_name().to_string_lossy();
                if n.starts_with('.') || SKIP_DIRS.iter().any(|s| *s == n.as_ref()) {
                    return false;
                }
            }
            true
        })
        .flatten()
        .filter(|e| e.file_type().is_file())
        .count()
}

fn load_knowledge_index() -> Vec<KnowledgeEntry> {
    let p = config::knowledge_index_path();
    let Ok(raw) = fs::read_to_string(p) else {
        return Vec::new();
    };
    let Ok(map) = serde_json::from_str::<BTreeMap<String, KnowledgeEntry>>(&raw) else {
        return Vec::new();
    };
    let mut items: Vec<KnowledgeEntry> = map.into_values().collect();
    items.sort_by(|a, b| b.timestamp.cmp(&a.timestamp));
    items
}

fn render_tree_section(root: &Path, max_depth: usize, max_files: usize) -> String {
    if !root.exists() {
        return "_（目录尚未创建）_\n".to_string();
    }
    let mut lines = Vec::new();
    let walker = WalkDir::new(root)
        .min_depth(1)
        .max_depth(max_depth)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy();
            !n.starts_with('.') && !SKIP_DIRS.iter().any(|s| *s == n.as_ref())
        });

    let mut files_in_dir: BTreeMap<PathBuf, usize> = BTreeMap::new();
    for entry in walker.flatten() {
        let depth = entry.depth().saturating_sub(1);
        let indent = "  ".repeat(depth);
        let name = entry.file_name().to_string_lossy().to_string();
        if entry.file_type().is_dir() {
            lines.push(format!(
                "{indent}- 📁 **[{name}]({})**",
                file_url(entry.path())
            ));
        } else {
            let parent = entry.path().parent().unwrap_or(root).to_path_buf();
            let c = files_in_dir.entry(parent).or_insert(0);
            *c += 1;
            if *c <= max_files {
                lines.push(format!(
                    "{indent}- 📄 [{name}]({})",
                    file_url(entry.path())
                ));
            }
        }
        if lines.len() >= 260 {
            lines.push("- _……（完整目录请点击上方文件夹直达）_".to_string());
            break;
        }
    }
    if lines.is_empty() {
        "_（当前为空目录）_\n".to_string()
    } else {
        lines.join("\n") + "\n"
    }
}

/// Sync Edge & Chrome bookmarks into a deduplicated Markdown file.
pub fn sync_browser_bookmarks(cfg: &AppConfig) -> Result<usize> {
    let local_app = dirs::data_local_dir().unwrap_or_else(|| PathBuf::from("."));
    let candidates = [
        ("Edge", local_app.join("Microsoft").join("Edge").join("User Data")),
        ("Chrome", local_app.join("Google").join("Chrome").join("User Data")),
    ];

    let mut grouped: BTreeMap<String, Vec<(String, String, String)>> = BTreeMap::new();
    let mut seen_urls: HashSet<String> = HashSet::new();

    for (browser, base_dir) in candidates {
        if !base_dir.exists() {
            continue;
        }
        let Ok(profiles) = fs::read_dir(&base_dir) else {
            continue;
        };
        for prof in profiles.flatten() {
            if !prof.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            for fname in ["Bookmarks", "AccountBookmarks"] {
                let fp = prof.path().join(fname);
                let Ok(raw) = fs::read_to_string(&fp) else {
                    continue;
                };
                let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                    continue;
                };
                if let Some(roots) = val.get("roots").and_then(|r| r.as_object()) {
                    for root_node in roots.values() {
                        walk_bookmark_node(root_node, &mut Vec::new(), browser, &mut seen_urls, &mut grouped);
                    }
                }
            }
        }
    }

    let count = seen_urls.len();
    let mut lines = vec![
        "# 浏览器网页收藏（FolioMind 自动同步）".to_string(),
        String::new(),
        format!(
            "> 由 **FolioMind（智匣）** 从 Edge / Chrome 书签自动汇总，共 **{count}** 条去重收藏。更新于 `{}`。",
            Local::now().format("%Y-%m-%d %H:%M")
        ),
        String::new(),
    ];
    for (folder, items) in grouped {
        lines.push(format!("## {folder}"));
        lines.push(String::new());
        for (title, url, browser) in items {
            let safe = title.replace('[', "（").replace(']', "）").replace('\n', " ");
            lines.push(format!("- [{safe}]({url}) `{browser}`"));
        }
        lines.push(String::new());
    }

    let out_path = PathBuf::from(&cfg.bookmarks_md_path);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let body = lines.join("\n");
    let tmp = out_path.with_extension("md.tmp");
    fs::write(&tmp, body)?;
    fs::rename(&tmp, &out_path)?;
    Ok(count)
}

fn walk_bookmark_node(
    node: &Value,
    folder_parts: &mut Vec<String>,
    browser: &str,
    seen_urls: &mut HashSet<String>,
    grouped: &mut BTreeMap<String, Vec<(String, String, String)>>,
) {
    let node_type = node.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let name = node.get("name").and_then(|v| v.as_str()).unwrap_or("").trim();
    if node_type == "url" {
        if let Some(url) = node.get("url").and_then(|v| v.as_str()) {
            let u = url.trim();
            if !u.is_empty() && !u.starts_with("javascript:") && seen_urls.insert(u.to_string()) {
                let folder = if folder_parts.is_empty() {
                    "未分类书签".to_string()
                } else {
                    folder_parts.join(" / ")
                };
                let title = if name.is_empty() { u } else { name };
                grouped
                    .entry(folder)
                    .or_default()
                    .push((title.to_string(), u.to_string(), browser.to_string()));
            }
        }
        return;
    }
    if let Some(children) = node.get("children").and_then(|v| v.as_array()) {
        if !name.is_empty() {
            folder_parts.push(name.to_string());
        }
        for ch in children {
            walk_bookmark_node(ch, folder_parts, browser, seen_urls, grouped);
        }
        if !name.is_empty() {
            folder_parts.pop();
        }
    }
}

/// Regenerate the Living Obsidian Knowledge Atlas + Visual Canvas (.canvas JSON) + AI Activity Feed.
pub fn sync_obsidian_atlas(cfg: &AppConfig) -> Result<AtlasSyncResult> {
    let t0 = Instant::now();
    let vault = Path::new(&cfg.obsidian_vault);
    if !vault.exists() {
        fs::create_dir_all(vault)?;
    }
    let atlas_dir = vault.join("00_个人文件全景知识图谱");
    fs::create_dir_all(&atlas_dir)?;

    let sync_root = Path::new(&cfg.sync_root);
    let uni_root = sync_root.join(&cfg.university_subdir);
    let daily_root = sync_root.join(&cfg.daily_subdir);
    let proj_root = Path::new(&cfg.projects_root);
    let inbox_root = Path::new(&cfg.inbox_dir);

    let uni_cnt = count_files(&uni_root);
    let daily_cnt = count_files(&daily_root);
    let proj_cnt = fs::read_dir(proj_root)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .map(|cat| {
                    fs::read_dir(cat.path())
                        .map(|sub| {
                            sub.flatten()
                                .filter(|s| s.file_type().map(|t| t.is_dir()).unwrap_or(false))
                                .count()
                        })
                        .unwrap_or(0)
                })
                .sum::<usize>()
        })
        .unwrap_or(0);

    let feed = load_knowledge_index();
    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let mut notes_written = 0usize;

    // 1. Recent AI Auto-Organize Activity Feed
    let mut feed_md = vec![
        "# 📥 最近自动整理动态（FolioMind AI 知识流）".to_string(),
        String::new(),
        format!("> 自动更新于 `{now}` · 共记录 **{}** 条智能归档知识条目。", feed.len()),
        String::new(),
        "| 时间 | 归档文件 | AI 摘要 | 标签 | 置信度 |".to_string(),
        "| :--- | :--- | :--- | :--- | ---: |".to_string(),
    ];
    for item in feed.iter().take(60) {
        let p = Path::new(&item.path);
        let fname = p
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| item.src_name.clone());
        let tags = item
            .tags
            .iter()
            .map(|t| format!("`#{t}`"))
            .collect::<Vec<_>>()
            .join(" ");
        let conf = (item.confidence * 100.0).round() as i32;
        let summary = item.summary.replace('|', "｜");
        feed_md.push(format!(
            "| `{}` | [{}]({}) | {} | {} | `{}%` |",
            item.timestamp,
            fname.replace('|', "｜"),
            file_url(p),
            summary,
            tags,
            conf
        ));
    }
    fs::write(atlas_dir.join("00_最近自动整理动态.md"), feed_md.join("\n") + "\n")?;
    notes_written += 1;

    // 2. Local Projects Vault Map
    let proj_md = format!(
        "# 💻 本地代码与项目总库（不上云同步）\n\n\
         > 根目录：[{}]({}) · 共 **{proj_cnt}** 个独立项目 · 更新于 `{now}`\n\n\
         {}\n",
        proj_root.display(),
        file_url(proj_root),
        render_tree_section(proj_root, 2, 12)
    );
    fs::write(atlas_dir.join("07_图谱_本地代码项目库.md"), proj_md)?;
    notes_written += 1;

    // 3. Daily & Inbox Map
    let daily_md = format!(
        "# 🏠 日常与生活同步库\n\n\
         > 同步目录：[{}]({})（共 **{daily_cnt}** 份文件） · 整理收件箱：[{}]({})\n\n\
         {}\n",
        daily_root.display(),
        file_url(&daily_root),
        inbox_root.display(),
        file_url(inbox_root),
        render_tree_section(&daily_root, 3, 25)
    );
    fs::write(atlas_dir.join("08_图谱_日常与生活同步库.md"), daily_md)?;
    notes_written += 1;

    // 4. Master Overview Note
    let master_md = format!(
        "# 🗺️ 个人资产全景总图（FolioMind 实时驱动）\n\n\
         > 自动更新于 `{now}` · 双总库架构：**☁️ 云同步文档库** + **💻 本地代码项目库**\n\n\
         ## 一、核心资产总览\n\n\
         | 资产支柱 | 物理目录 | 当前规模 | Obsidian 直达 |\n\
         | :--- | :--- | ---: | :--- |\n\
         | **📥 智能整理箱** | [打开整理箱]({}) | 实时自动归档 | [[00_最近自动整理动态]]（{} 条） |\n\
         | **☁️ 学术/学习主库** | [打开目录]({}) | **{uni_cnt}** 份文件 | [[00_个人资产全景白板.canvas\\|打开全景白板]] |\n\
         | **☁️ 日常与生活库** | [打开目录]({}) | **{daily_cnt}** 份文件 | [[08_图谱_日常与生活同步库]] |\n\
         | **💻 本地项目代码库** | [打开目录]({}) | **{proj_cnt}** 个项目 | [[07_图谱_本地代码项目库]] |\n\n\
         ## 二、架构脉络\n\n\
         ```mermaid\n\
         flowchart LR\n\
           INBOX[\"📥 整理箱 / 微信复制\"] --> AI[\"🧠 FolioMind Rust + Ollama 27B\"]\n\
           AI --> SYNC[\"☁️ 云同步文档总库\"]\n\
           AI --> PROJ[\"💻 本地项目代码库\"]\n\
           AI --> OBS[\"🗺️ Obsidian 全景知识图谱\"]\n\
         ```\n",
        file_url(inbox_root),
        feed.len(),
        file_url(&uni_root),
        file_url(&daily_root),
        file_url(proj_root)
    );
    fs::write(atlas_dir.join("00_个人资产全景总图.md"), master_md)?;
    notes_written += 1;

    // 5. Visual Obsidian Canvas (.canvas JSON)
    let canvas_path = atlas_dir.join("00_个人资产全景白板.canvas");
    let canvas_json = json!({
        "nodes": [
            {
                "id": "hub",
                "type": "file",
                "file": "00_个人文件全景知识图谱/00_个人资产全景总图.md",
                "x": 0, "y": 0, "width": 380, "height": 220, "color": "1"
            },
            {
                "id": "feed",
                "type": "file",
                "file": "00_个人文件全景知识图谱/00_最近自动整理动态.md",
                "x": -460, "y": 0, "width": 360, "height": 240, "color": "2"
            },
            {
                "id": "projects",
                "type": "file",
                "file": "00_个人文件全景知识图谱/07_图谱_本地代码项目库.md",
                "x": 480, "y": -140, "width": 360, "height": 220, "color": "5"
            },
            {
                "id": "daily",
                "type": "file",
                "file": "00_个人文件全景知识图谱/08_图谱_日常与生活同步库.md",
                "x": 480, "y": 140, "width": 360, "height": 220, "color": "4"
            }
        ],
        "edges": [
            {"id": "e1", "fromNode": "feed", "fromSide": "right", "toNode": "hub", "toSide": "left", "label": "实时归档流"},
            {"id": "e2", "fromNode": "hub", "fromSide": "right", "toNode": "projects", "toSide": "left", "label": "代码项目"},
            {"id": "e3", "fromNode": "hub", "fromSide": "right", "toNode": "daily", "toSide": "left", "label": "日常同步"}
        ]
    });
    fs::write(&canvas_path, serde_json::to_string_pretty(&canvas_json)?)?;

    let bookmarks_count = if cfg.enable_bookmarks_sync {
        sync_browser_bookmarks(cfg).unwrap_or(0)
    } else {
        0
    };

    Ok(AtlasSyncResult {
        notes_written,
        canvas_path: canvas_path.to_string_lossy().to_string(),
        atlas_dir: atlas_dir.to_string_lossy().to_string(),
        bookmarks_count,
        elapsed_ms: t0.elapsed().as_millis(),
    })
}
