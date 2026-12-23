use crate::models::AppConfig;
use crate::ollama;
use crate::win_utils;
use base64::Engine;
use quick_xml::events::Event;
use quick_xml::Reader;
use regex::Regex;
use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;
use zip::ZipArchive;

pub const CODE_PROJECT_MARKERS: &[&str] = &[
    ".git",
    "package.json",
    "pyproject.toml",
    "requirements.txt",
    "Cargo.toml",
    "go.mod",
    "pom.xml",
    "CMakeLists.txt",
    "Makefile",
    "vite.config.ts",
    "vite.config.js",
    "next.config.js",
    "next.config.ts",
    "wrangler.toml",
    "wrangler.jsonc",
    "tsconfig.json",
];

pub const CODE_EXTS: &[&str] = &[
    ".py", ".js", ".ts", ".tsx", ".jsx", ".vue", ".c", ".cpp", ".cc", ".h", ".hpp", ".v", ".sv",
    ".vhd", ".java", ".go", ".rs", ".cs", ".sh", ".ps1", ".bat", ".cmd", ".sql", ".yaml", ".yml",
    ".toml", ".dockerfile", ".m", ".ipynb",
];

pub const INSTALLER_EXTS: &[&str] = &[".exe", ".msi", ".msix", ".apk", ".dmg", ".deb", ".appimage"];
pub const IMAGE_EXTS: &[&str] = &[".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif"];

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

#[derive(Debug, Clone)]
pub struct ExtractedItem {
    pub path: PathBuf,
    pub sha: Option<String>,
    pub name: String,
    pub is_dir: bool,
    pub is_code_like: bool,
    pub keep_original_name: bool,
    pub preview: String,
}

pub fn ext_lower(path: &Path) -> String {
    path.extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

pub fn truncate_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

/// Extract text nodes from any OOXML XML payload (`word/document.xml`, `ppt/slides/slide*.xml`, etc.).
fn extract_xml_text(xml_bytes: &[u8], max_chars: usize) -> String {
    let mut reader = Reader::from_reader(xml_bytes);
    reader.config_mut().trim_text(true);
    let mut out = String::new();
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Text(e)) => {
                if let Ok(t) = e.unescape() {
                    let s = t.trim();
                    if !s.is_empty() {
                        if !out.is_empty() {
                            out.push(' ');
                        }
                        out.push_str(s);
                        if out.chars().count() >= max_chars {
                            break;
                        }
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    truncate_chars(&out, max_chars)
}

fn extract_docx_bytes(bytes: &[u8], max_chars: usize) -> String {
    let Ok(mut zip) = ZipArchive::new(Cursor::new(bytes)) else {
        return String::new();
    };
    let Ok(mut f) = zip.by_name("word/document.xml") else {
        return String::new();
    };
    let mut xml = Vec::new();
    if f.read_to_end(&mut xml).is_err() {
        return String::new();
    }
    extract_xml_text(&xml, max_chars)
}

fn extract_pptx(path: &Path, max_chars: usize) -> String {
    let Ok(file) = File::open(path) else {
        return String::new();
    };
    let Ok(mut zip) = ZipArchive::new(file) else {
        return String::new();
    };
    let mut slide_names: Vec<String> = (0..zip.len())
        .filter_map(|i| zip.by_index(i).ok().map(|f| f.name().to_string()))
        .filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
        .collect();
    slide_names.sort_by_key(|n| {
        n.trim_start_matches("ppt/slides/slide")
            .trim_end_matches(".xml")
            .parse::<usize>()
            .unwrap_or(9999)
    });
    let total = slide_names.len();
    let mut out = vec![format!("PPT 页数: {total}")];
    for (idx, name) in slide_names.into_iter().take(12).enumerate() {
        if let Ok(mut f) = zip.by_name(&name) {
            let mut xml = Vec::new();
            if f.read_to_end(&mut xml).is_ok() {
                let txt = extract_xml_text(&xml, 280);
                if !txt.is_empty() {
                    out.push(format!("[P{}] {}", idx + 1, txt));
                }
            }
        }
    }
    truncate_chars(&out.join("\n"), max_chars)
}

fn extract_xlsx(path: &Path, max_chars: usize) -> String {
    let Ok(file) = File::open(path) else {
        return String::new();
    };
    let Ok(mut zip) = ZipArchive::new(file) else {
        return String::new();
    };
    let mut out = String::new();
    for cand in ["xl/sharedStrings.xml", "xl/worksheets/sheet1.xml"] {
        if let Ok(mut f) = zip.by_name(cand) {
            let mut xml = Vec::new();
            if f.read_to_end(&mut xml).is_ok() {
                let txt = extract_xml_text(&xml, max_chars);
                if !txt.is_empty() {
                    out.push_str(&txt);
                    out.push('\n');
                }
            }
        }
    }
    truncate_chars(&out, max_chars)
}

/// Pure-Rust OLE2 Compound File Binary (.doc / .xls / .ppt) UTF-16LE text extractor!
pub fn extract_legacy_ole(path: &Path, max_chars: usize) -> String {
    let Ok(mut comp) = cfb::open(path) else {
        return String::new();
    };
    let preferred = ["WordDocument", "Workbook", "Book", "PowerPoint Document"];
    let mut stream_paths: Vec<String> = Vec::new();
    for p in preferred {
        let full = format!("/{p}");
        if comp.exists(&full) {
            stream_paths.push(full);
        }
    }
    if stream_paths.is_empty() {
        for entry in comp.walk().take(6) {
            if entry.is_stream() {
                stream_paths.push(entry.path().to_string_lossy().to_string());
            }
        }
    }

    static RUN_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let run_re = RUN_RE.get_or_init(|| {
        Regex::new(r"[\u4e00-\u9fffA-Za-z0-9，。、；：（）()《》【】\-_ \t]{8,}").unwrap()
    });

    let mut candidates: Vec<String> = Vec::new();
    for sp in stream_paths {
        let Ok(mut s) = comp.open_stream(&sp) else {
            continue;
        };
        let mut data = Vec::new();
        if s.read_to_end(&mut data).is_err() || data.len() < 4 {
            continue;
        }
        // Cap stream read at 4 MB for speed
        if data.len() > 4 * 1024 * 1024 {
            data.truncate(4 * 1024 * 1024);
        }
        for offset in [0usize, 1usize] {
            let slice = &data[offset..];
            let u16s: Vec<u16> = slice
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let decoded = String::from_utf16_lossy(&u16s);
            let mut good = Vec::new();
            for m in run_re.find_iter(&decoded) {
                let r = m.as_str().trim();
                let (mut cjk, mut asc) = (0usize, 0usize);
                for ch in r.chars() {
                    if ('\u{4e00}'..='\u{9fff}').contains(&ch) {
                        cjk += 1;
                    } else if ch.is_ascii_alphanumeric() {
                        asc += 1;
                    }
                    if cjk >= 3 || asc >= 12 {
                        break;
                    }
                }
                if cjk >= 3 || asc >= 12 {
                    good.push(r.to_string());
                }
            }
            if !good.is_empty() {
                candidates.push(good.join("\n"));
            }
        }
    }

    candidates
        .into_iter()
        .max_by_key(|s| {
            s.chars()
                .filter(|ch| ('\u{4e00}'..='\u{9fff}').contains(ch))
                .count()
                * 3
                + s.len().min(2000)
        })
        .map(|s| truncate_chars(&s, max_chars))
        .unwrap_or_default()
}

/// Pure-Rust PDF text extractor (first 5 pages + last page for signatures/stamps/dates).
pub fn extract_pdf_text(path: &Path, max_chars: usize) -> (usize, String) {
    let Ok(doc) = lopdf::Document::load(path) else {
        return (0, String::new());
    };
    let pages = doc.get_pages();
    let num_pages = pages.len();
    if num_pages == 0 {
        return (0, String::new());
    }
    let mut indices: Vec<u32> = (1..=(num_pages.min(5) as u32)).collect();
    if num_pages > 5 {
        indices.push(num_pages as u32);
    }
    let mut parts = Vec::new();
    for pno in indices {
        if let Ok(txt) = doc.extract_text(&[pno]) {
            let cleaned = txt.split_whitespace().collect::<Vec<_>>().join(" ");
            if !cleaned.is_empty() {
                parts.push(format!("[第{pno}页] {cleaned}"));
            }
        }
    }
    (num_pages, truncate_chars(&parts.join("\n"), max_chars))
}

fn peek_zip_archive(path: &Path, max_chars: usize) -> (bool, String) {
    let Ok(file) = File::open(path) else {
        return (false, "ZIP 打开失败".to_string());
    };
    let Ok(mut zip) = ZipArchive::new(file) else {
        return (false, "ZIP 解析失败".to_string());
    };
    let mut names: Vec<String> = Vec::new();
    let mut code_hits = 0usize;
    for i in 0..zip.len() {
        if let Ok(f) = zip.by_index(i) {
            let n = f.name().to_string();
            let low = n.to_lowercase();
            let base = Path::new(&n)
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            if CODE_EXTS.iter().any(|e| low.ends_with(e))
                || CODE_PROJECT_MARKERS.iter().any(|m| *m == base)
            {
                code_hits += 1;
            }
            names.push(n);
        }
    }

    // Prioritize README / 说明 / .md / .txt / .docx for inner content peeking
    let mut ranked: Vec<String> = names.iter().filter(|n| !n.ends_with('/')).cloned().collect();
    ranked.sort_by_key(|n| {
        let low = n.to_lowercase();
        let p0 = if low.contains("readme") || low.contains("说明") || low.contains("使用") || low.contains("指南") {
            0
        } else {
            1
        };
        let p1 = if low.ends_with(".md") || low.ends_with(".txt") {
            0
        } else if low.ends_with(".docx") {
            1
        } else {
            2
        };
        (p0, p1, n.len())
    });

    let mut peeks = Vec::new();
    for member in ranked {
        if peeks.len() >= 2 {
            break;
        }
        let low = member.to_lowercase();
        let Ok(mut f) = zip.by_name(&member) else {
            continue;
        };
        if f.size() == 0 || f.size() > 2 * 1024 * 1024 {
            continue;
        }
        if low.ends_with(".md")
            || low.ends_with(".txt")
            || low.ends_with(".json")
            || low.ends_with(".yaml")
            || low.ends_with(".yml")
            || low.ends_with(".py")
            || low.ends_with(".rs")
        {
            let mut raw = Vec::new();
            if f.read_to_end(&mut raw).is_ok() {
                let s = String::from_utf8_lossy(&raw)
                    .replace('\n', " ")
                    .trim()
                    .to_string();
                if !s.is_empty() {
                    peeks.push(format!("  [ZIP内 {member}] {}", truncate_chars(&s, 500)));
                }
            }
        } else if low.ends_with(".docx") {
            let mut raw = Vec::new();
            if f.read_to_end(&mut raw).is_ok() {
                let s = extract_docx_bytes(&raw, 500);
                if !s.is_empty() {
                    peeks.push(format!("  [ZIP内 {member}] {s}"));
                }
            }
        }
    }

    let sample_list = names
        .iter()
        .take(35)
        .map(|n| format!("  - {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut body = format!(
        "压缩包内共 {} 项（代码文件数={}），清单:\n{}",
        names.len(),
        code_hits,
        sample_list
    );
    if !peeks.is_empty() {
        body.push_str("\nZIP 内部关键文档正文摘录:\n");
        body.push_str(&peeks.join("\n"));
    }
    (code_hits >= 3, truncate_chars(&body, max_chars))
}

fn inspect_folder_sync(folder: &Path) -> (bool, String) {
    let mut markers: BTreeSet<String> = BTreeSet::new();
    let mut code_count = 0usize;
    let mut doc_count = 0usize;
    let mut total_files = 0usize;
    let mut sample_files: Vec<String> = Vec::new();
    let mut doc_cands: Vec<PathBuf> = Vec::new();

    let walker = WalkDir::new(folder)
        .max_depth(3)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|e| {
            let name = e.file_name().to_string_lossy();
            if e.file_type().is_dir() && name == ".git" {
                return false;
            }
            !(e.file_type().is_dir() && SKIP_DIRS.iter().any(|s| *s == name.as_ref()))
        });

    if folder.join(".git").exists() {
        markers.insert(".git".to_string());
    }

    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().to_string();
        if CODE_PROJECT_MARKERS.iter().any(|m| *m == fname) {
            markers.insert(fname.clone());
        }
        let ext = ext_lower(entry.path());
        if CODE_EXTS.iter().any(|e| *e == ext) {
            code_count += 1;
        } else if matches!(
            ext.as_str(),
            ".pdf" | ".doc" | ".docx" | ".ppt" | ".pptx" | ".xls" | ".xlsx" | ".md" | ".txt"
        ) {
            doc_count += 1;
            if doc_cands.len() < 3 {
                doc_cands.push(entry.path().to_path_buf());
            }
        }
        total_files += 1;
        if sample_files.len() < 28 {
            let rel = entry
                .path()
                .strip_prefix(folder)
                .unwrap_or(entry.path())
                .to_string_lossy()
                .to_string();
            sample_files.push(rel);
        }
    }

    let is_code = !markers.is_empty() || (code_count >= 3 && code_count > doc_count);
    let mut peeks = Vec::new();
    for cand in doc_cands.into_iter().take(3) {
        let ext = ext_lower(&cand);
        let snippet = match ext.as_str() {
            ".pdf" => extract_pdf_text(&cand, 350).1,
            ".docx" => fs::read(&cand).map(|b| extract_docx_bytes(&b, 350)).unwrap_or_default(),
            ".doc" | ".xls" | ".ppt" => extract_legacy_ole(&cand, 350),
            ".pptx" => extract_pptx(&cand, 350),
            ".xlsx" => extract_xlsx(&cand, 350),
            ".md" | ".txt" => fs::read_to_string(&cand)
                .map(|s| truncate_chars(&s, 350))
                .unwrap_or_default(),
            _ => String::new(),
        };
        if !snippet.is_empty() {
            let cname = cand.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            peeks.push(format!("  [{cname}] {}", snippet.replace('\n', " ")));
        }
    }

    let folder_name = folder
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut out = format!(
        "类型: 文件夹（原名={folder_name}，共 {total_files} 个文件；代码标记={:?}，代码文件={code_count}，文档文件={doc_count}）\n内部文件清单:\n{}",
        markers.into_iter().collect::<Vec<_>>(),
        sample_files
            .into_iter()
            .map(|s| format!("  - {s}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
    if !peeks.is_empty() {
        out.push_str("\n内部关键文档内容摘录:\n");
        out.push_str(&peeks.join("\n"));
    }
    (is_code, truncate_chars(&out, 1600))
}

/// Deep multimodal preview extractor (text + OLE2 + OOXML + ZIP peek + Vision for images & scanned PDFs).
pub async fn extract_item_preview(
    cfg: &AppConfig,
    path: &Path,
    sha: Option<String>,
    allow_vision: bool,
) -> ExtractedItem {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "unnamed".to_string());
    let is_dir = path.is_dir();
    if is_dir {
        let (is_code, preview) = inspect_folder_sync(path);
        return ExtractedItem {
            path: path.to_path_buf(),
            sha,
            name,
            is_dir: true,
            is_code_like: is_code,
            keep_original_name: true,
            preview,
        };
    }

    let ext = ext_lower(path);
    let size_kb = fs::metadata(path).map(|m| m.len() as f64 / 1024.0).unwrap_or(0.0);
    let header = format!("原文件名: {name}\n扩展名: {ext}\n大小: {size_kb:.1} KB\n");
    let mut is_code_like = CODE_EXTS.iter().any(|e| *e == ext);
    let is_installer = INSTALLER_EXTS.iter().any(|e| *e == ext);

    let preview = if is_installer {
        format!("{header}类型: 软件安装包（保留原文件名，归入日常软件安装包目录）")
    } else if IMAGE_EXTS.iter().any(|e| *e == ext) {
        if allow_vision {
            if let Ok(img) = image::open(path) {
                let (w, h) = (img.width(), img.height());
                let thumb = img.thumbnail(1024, 1024);
                let mut cur = Cursor::new(Vec::new());
                if thumb.write_to(&mut cur, image::ImageFormat::Jpeg).is_ok() {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(cur.into_inner());
                    let vis_txt = ollama::transcribe_vision(
                        cfg,
                        &name,
                        &[b64],
                        &format!("（分辨率 {w}x{h}）"),
                    )
                    .await;
                    format!("{header}类型: 图片 ({w}x{h})\n视觉识图详细转写:\n{vis_txt}")
                } else {
                    format!("{header}类型: 图片 ({w}x{h})")
                }
            } else {
                format!("{header}类型: 图片文件")
            }
        } else {
            format!("{header}类型: 图片文件")
        }
    } else if ext == ".pdf" {
        let (num_pages, txt) = extract_pdf_text(path, 1500);
        if txt.chars().count() >= 60 {
            format!("{header}页数: {num_pages}\n正文摘录:\n{txt}")
        } else if allow_vision {
            // Scanned/textless PDF -> Native Windows WinRT PDF renderer -> Ollama Vision (keep_alive=0)
            let p_clone = path.to_path_buf();
            let page1_b64 = tokio::task::spawn_blocking(move || win_utils::render_pdf_page_winrt(&p_clone, 0))
                .await
                .ok()
                .flatten();
            if let Some(b64) = page1_b64 {
                let vis_txt = ollama::transcribe_vision(
                    cfg,
                    &name,
                    &[b64],
                    &format!("（共 {num_pages} 页扫描版 PDF 第 1 页）"),
                )
                .await;
                format!(
                    "{header}页数: {num_pages}\n类型: 扫描版 PDF（无内嵌文字，已通过 WinRT 渲染 + 视觉识图）\n视觉识图详细转写:\n{vis_txt}"
                )
            } else {
                format!("{header}页数: {num_pages}\n正文摘录: （扫描版 PDF，未能提取内嵌文本）")
            }
        } else {
            format!("{header}页数: {num_pages}\n正文摘录: （扫描版 PDF）")
        }
    } else if matches!(ext.as_str(), ".doc" | ".xls" | ".ppt") {
        let txt = extract_legacy_ole(path, 1500);
        if txt.is_empty() {
            format!("{header}老版 Office ({ext})（未能提取文本）")
        } else {
            format!("{header}老版 Office ({ext}) 正文摘录:\n{txt}")
        }
    } else if ext == ".docx" {
        let txt = fs::read(path)
            .map(|b| extract_docx_bytes(&b, 1500))
            .unwrap_or_default();
        format!("{header}Word 正文摘录:\n{txt}")
    } else if ext == ".pptx" {
        format!("{header}{}", extract_pptx(path, 1500))
    } else if ext == ".xlsx" {
        format!("{header}Excel 正文摘录:\n{}", extract_xlsx(path, 1500))
    } else if ext == ".zip" {
        let (zip_code, body) = peek_zip_archive(path, 1500);
        is_code_like = zip_code;
        format!("{header}{body}")
    } else if matches!(ext.as_str(), ".txt" | ".md" | ".csv" | ".json" | ".xml" | ".log")
        || is_code_like
    {
        let raw = fs::read(path).unwrap_or_default();
        let txt = truncate_chars(&String::from_utf8_lossy(&raw), 1500);
        format!("{header}文本正文摘录:\n{txt}")
    } else {
        format!("{header}类型: 其他二进制文件")
    };

    ExtractedItem {
        path: path.to_path_buf(),
        sha,
        name,
        is_dir: false,
        is_code_like,
        keep_original_name: is_code_like || is_installer,
        preview,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_extractor_reads_nested_text() {
        let xml = b"<w:document><w:body><w:p><w:r><w:t>FolioMind</w:t></w:r><w:r><w:t>Archivist</w:t></w:r></w:p></w:body></w:document>";
        let txt = extract_xml_text(xml, 100);
        assert_eq!(txt, "FolioMind Archivist");
    }
}
