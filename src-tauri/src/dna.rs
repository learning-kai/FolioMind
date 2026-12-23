use crate::dedup::norm_path_key;
use crate::file_intel::{is_sidecar_or_system_file, load_knowledge_map};
use crate::models::{AppConfig, KnowledgeEntry};
use regex::Regex;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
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
    ".agents",
    ".claude",
    ".next",
    "coverage",
    ".cache",
];

fn sample_files_hint(dir: &Path, knowledge: &BTreeMap<String, KnowledgeEntry>) -> String {
    let Ok(rd) = fs::read_dir(dir) else {
        return String::new();
    };
    let mut files: Vec<(String, std::path::PathBuf)> = rd
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            if is_sidecar_or_system_file(&n) {
                None
            } else {
                Some((n, e.path()))
            }
        })
        .collect();
    files.sort_by(|a, b| a.0.cmp(&b.0));
    if files.is_empty() {
        return String::new();
    }
    let mut brief_tags: Vec<String> = Vec::new();
    for (_, p) in &files {
        if let Some(ent) = knowledge.get(&norm_path_key(p)) {
            for t in &ent.tags {
                if !brief_tags.contains(t) && brief_tags.len() < 3 {
                    brief_tags.push(t.clone());
                }
            }
        }
    }
    let head = files
        .iter()
        .take(2)
        .map(|(n, _)| n.clone())
        .collect::<Vec<_>>()
        .join(", ");
    let more = if files.len() > 2 {
        format!(" 等{}件", files.len())
    } else {
        String::new()
    };
    let tag_hint = if brief_tags.is_empty() {
        String::new()
    } else {
        format!(" | 简述主题: {}", brief_tags.join("/"))
    };
    format!(" [已有: {head}{more}{tag_hint}]")
}

fn walk_dna(
    root: &Path,
    prefix: &str,
    max_depth: usize,
    max_dirs: usize,
    knowledge: &BTreeMap<String, KnowledgeEntry>,
) -> Vec<String> {
    if !root.exists() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let walker = WalkDir::new(root)
        .min_depth(1)
        .max_depth(max_depth)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            if !e.file_type().is_dir() {
                return false;
            }
            let name = e.file_name().to_string_lossy();
            !name.starts_with('.') && !SKIP_DIRS.iter().any(|s| *s == name.as_ref())
        });

    for entry in walker.flatten() {
        if lines.len() >= max_dirs {
            break;
        }
        let rel = entry
            .path()
            .strip_prefix(root)
            .unwrap_or(entry.path())
            .to_string_lossy()
            .replace('/', "\\");
        let full_rel = if prefix.is_empty() {
            rel
        } else {
            format!("{prefix}\\{rel}")
        };
        let hint = sample_files_hint(entry.path(), knowledge);
        lines.push(format!("- {full_rel}{hint}"));
    }
    lines
}

/// Build Dynamic Keyword-Aware Semantic Folder DNA.
/// Always expands active folders with `[已有: ...]` samples, and dynamically expands
/// archive subfolders whose name tokens match words in the current batch!
pub fn build_focused_folder_dna(
    cfg: &AppConfig,
    batch_texts: &[String],
) -> (Vec<String>, Vec<String>) {
    static TOKEN_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let token_re = TOKEN_RE.get_or_init(|| Regex::new(r"[\u4e00-\u9fff]{2,}|[a-z0-9]{3,}").unwrap());
    let batch_blob = batch_texts.join(" ").to_lowercase();
    let knowledge = load_knowledge_map();

    let sync_root = Path::new(&cfg.sync_root);
    let uni_root = sync_root.join(&cfg.university_subdir);
    let daily_root = sync_root.join(&cfg.daily_subdir);
    let proj_root = Path::new(&cfg.projects_root);

    let mut sync_dna: Vec<String> = Vec::new();

    if uni_root.exists() {
        if let Ok(rd) = fs::read_dir(&uni_root) {
            let mut top_dirs: Vec<String> = rd
                .flatten()
                .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| !n.starts_with('.'))
                .collect();
            top_dirs.sort();

            let archive_like = ["大一", "大二", "大三", "Archive", "历史"];
            for sub in top_dirs {
                let sub_path = uni_root.join(&sub);
                let sub_prefix = format!("{}\\{}", cfg.university_subdir, sub);
                if archive_like.iter().any(|a| *a == sub) {
                    sync_dna.push(format!("- {sub_prefix}"));
                    // Dynamically expand matching archive subfolders
                    let mut matched = 0usize;
                    for entry in WalkDir::new(&sub_path)
                        .min_depth(1)
                        .max_depth(2)
                        .sort_by_file_name()
                        .into_iter()
                        .flatten()
                    {
                        if !entry.file_type().is_dir() {
                            continue;
                        }
                        let leaf = entry.file_name().to_string_lossy().to_lowercase();
                        let hit = token_re.find_iter(&leaf).any(|m| {
                            let t = m.as_str();
                            !matches!(t, "大一" | "大二" | "大三" | "课程" | "作业" | "实验")
                                && batch_blob.contains(t)
                        });
                        if hit {
                            let rel = entry
                                .path()
                                .strip_prefix(&sub_path)
                                .unwrap_or(entry.path())
                                .to_string_lossy()
                                .replace('/', "\\");
                            let hint = sample_files_hint(entry.path(), &knowledge);
                            sync_dna.push(format!("- {sub_prefix}\\{rel}{hint}"));
                            matched += 1;
                            if matched >= 8 {
                                break;
                            }
                        }
                    }
                } else {
                    sync_dna.push(format!("- {sub_prefix}{}", sample_files_hint(&sub_path, &knowledge)));
                    sync_dna.extend(walk_dna(&sub_path, &sub_prefix, 2, 25, &knowledge));
                }
            }
        }
    }

    if daily_root.exists() {
        sync_dna.push(format!(
            "- {}{}",
            cfg.daily_subdir,
            sample_files_hint(&daily_root, &knowledge)
        ));
        sync_dna.extend(walk_dna(&daily_root, &cfg.daily_subdir, 2, 25, &knowledge));
    }

    // Cap sync DNA neatly to keep 27B prompt sharp (~1,800-2,400 tokens)
    sync_dna.truncate(95);

    let proj_dna = walk_dna(proj_root, "", 2, 35, &knowledge);
    (sync_dna, proj_dna)
}
