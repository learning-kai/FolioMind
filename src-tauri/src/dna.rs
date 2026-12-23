use crate::models::AppConfig;
use regex::Regex;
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

fn sample_files_hint(dir: &Path) -> String {
    let Ok(rd) = fs::read_dir(dir) else {
        return String::new();
    };
    let mut names: Vec<String> = rd
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| {
            let low = n.to_lowercase();
            !n.starts_with('.')
                && !n.starts_with("~$")
                && low != "desktop.ini"
                && low != "thumbs.db"
        })
        .collect();
    names.sort();
    if names.is_empty() {
        return String::new();
    }
    let head = names.iter().take(2).cloned().collect::<Vec<_>>().join(", ");
    let more = if names.len() > 2 {
        format!(" 等{}件", names.len())
    } else {
        String::new()
    };
    format!(" [已有: {head}{more}]")
}

fn walk_dna(root: &Path, prefix: &str, max_depth: usize, max_dirs: usize) -> Vec<String> {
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
        let hint = sample_files_hint(entry.path());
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
    let batch_blob = batch_texts.join(" ").to_lowercase();
    let token_re = Regex::new(r"[\u4e00-\u9fff]{2,}|[a-z0-9]{3,}").unwrap();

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
                            let hint = sample_files_hint(entry.path());
                            sync_dna.push(format!("- {sub_prefix}\\{rel}{hint}"));
                            matched += 1;
                            if matched >= 8 {
                                break;
                            }
                        }
                    }
                } else {
                    sync_dna.push(format!("- {sub_prefix}{}", sample_files_hint(&sub_path)));
                    sync_dna.extend(walk_dna(&sub_path, &sub_prefix, 2, 25));
                }
            }
        }
    }

    if daily_root.exists() {
        sync_dna.push(format!(
            "- {}{}",
            cfg.daily_subdir,
            sample_files_hint(&daily_root)
        ));
        sync_dna.extend(walk_dna(&daily_root, &cfg.daily_subdir, 2, 25));
    }

    // Cap sync DNA neatly to keep 27B prompt sharp (~1,800-2,400 tokens)
    sync_dna.truncate(95);

    let proj_dna = walk_dna(proj_root, "", 2, 35);
    (sync_dna, proj_dna)
}
