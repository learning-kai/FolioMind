use crate::config;
use crate::extractor::truncate_chars;
use crate::models::{AppConfig, SavedWebsite};
use crate::ollama::parse_json_robust;
use crate::organizer::sanitize_name;
use anyhow::{Context, Result};
use chrono::Local;
use regex::Regex;
use reqwest::Client;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const MAX_HTML_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct ExtractedWebpage {
    pub url: String,
    pub final_url: String,
    pub domain: String,
    pub raw_title: String,
    pub site_name: String,
    pub description: String,
    pub keywords: String,
    pub author: String,
    pub cover_image: String,
    pub favicon_url: String,
    pub headings: Vec<String>,
    pub main_text: String,
    pub word_count: usize,
    pub reading_minutes: usize,
}

#[derive(Debug, Clone, Deserialize)]
struct WebAiAnalysis {
    #[serde(default)]
    title: String,
    #[serde(default)]
    site_type: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    key_points: Vec<String>,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    language: String,
}

pub fn normalize_url(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        anyhow::bail!("请输入有效的网站链接");
    }
    let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if trimmed.contains("://") {
        anyhow::bail!("仅支持 http:// 或 https:// 网站链接");
    } else {
        format!("https://{trimmed}")
    };

    let parsed = reqwest::Url::parse(&with_scheme).context("网站链接格式无效")?;
    let _host = parsed
        .host_str()
        .filter(|h| !h.is_empty() && h.contains('.'))
        .ok_or_else(|| anyhow::anyhow!("网站链接缺少有效域名"))?;
    Ok(parsed.to_string())
}

pub fn extract_domain(url: &str) -> String {
    reqwest::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
        .unwrap_or_else(|| "unknown".to_string())
}

fn origin_of(url: &str) -> String {
    if let Ok(u) = reqwest::Url::parse(url) {
        if let Some(host) = u.host_str() {
            return match u.port() {
                Some(p) => format!("{}://{host}:{p}", u.scheme()),
                None => format!("{}://{host}", u.scheme()),
            };
        }
    }
    String::new()
}

pub fn decode_html_entities(input: &str) -> String {
    let mut s = input
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–")
        .replace("&hellip;", "…")
        .replace("&copy;", "©")
        .replace("&middot;", "·")
        .replace("&ldquo;", "“")
        .replace("&rdquo;", "”");

    static RE_DEC: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    static RE_HEX: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re_dec = RE_DEC.get_or_init(|| Regex::new(r"&#(\d{1,7});").unwrap());
    let re_hex = RE_HEX.get_or_init(|| Regex::new(r"(?i)&#x([0-9a-f]{1,6});").unwrap());

    if s.contains("&#") {
        s = re_dec
            .replace_all(&s, |caps: &regex::Captures| {
                caps.get(1)
                    .and_then(|m| m.as_str().parse::<u32>().ok())
                    .and_then(char::from_u32)
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| caps[0].to_string())
            })
            .into_owned();
        s = re_hex
            .replace_all(&s, |caps: &regex::Captures| {
                caps.get(1)
                    .and_then(|m| u32::from_str_radix(m.as_str(), 16).ok())
                    .and_then(char::from_u32)
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| caps[0].to_string())
            })
            .into_owned();
    }
    s
}

fn strip_tags_re() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?is)<[^>]+>").unwrap())
}

fn extract_meta_content(html: &str, attr_key: &str, attr_val: &str) -> Option<String> {
    let escaped = regex::escape(attr_val);
    let pat1 = format!(
        r#"(?is)<meta\b[^>]*\b{attr_key}\s*=\s*["']{escaped}["'][^>]*\bcontent\s*=\s*["']([^"']+)["'][^>]*>"#
    );
    let pat2 = format!(
        r#"(?is)<meta\b[^>]*\bcontent\s*=\s*["']([^"']+)["'][^>]*\b{attr_key}\s*=\s*["']{escaped}["'][^>]*>"#
    );
    for pat in [pat1, pat2] {
        if let Ok(re) = Regex::new(&pat) {
            if let Some(caps) = re.captures(html) {
                if let Some(m) = caps.get(1) {
                    let val = decode_html_entities(m.as_str()).trim().to_string();
                    if !val.is_empty() {
                        return Some(val);
                    }
                }
            }
        }
    }
    None
}

fn extract_tag_text(html: &str, tag: &str) -> Option<String> {
    let pat = format!(r"(?is)<{tag}\b[^>]*>(.*?)</{tag}>");
    let re = Regex::new(&pat).ok()?;
    let caps = re.captures(html)?;
    let inner = caps.get(1)?.as_str();
    let strip = strip_tags_re();
    let clean = decode_html_entities(&strip.replace_all(inner, " "))
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

fn extract_headings(html: &str) -> Vec<String> {
    static HEADINGS_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = HEADINGS_RE.get_or_init(|| Regex::new(r"(?is)<h([1-3])\b[^>]*>(.*?)</h[1-3]>").unwrap());
    let strip = strip_tags_re();
    let mut out = Vec::new();
    for caps in re.captures_iter(html) {
        if out.len() >= 18 {
            break;
        }
        if let Some(inner) = caps.get(2) {
            let txt = decode_html_entities(&strip.replace_all(inner.as_str(), " "))
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let len = txt.chars().count();
            if len >= 2 && len <= 120 && !out.contains(&txt) {
                out.push(txt);
            }
        }
    }
    out
}

pub fn html_to_clean_text(html: &str) -> String {
    static CONTAINER_RES: std::sync::OnceLock<Vec<Regex>> = std::sync::OnceLock::new();
    static NOISE_RES: std::sync::OnceLock<Vec<Regex>> = std::sync::OnceLock::new();
    static CMT_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    static BLOCK_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();

    let containers = CONTAINER_RES.get_or_init(|| {
        ["article", "main"]
            .iter()
            .filter_map(|c| Regex::new(&format!(r"(?is)<{c}\b[^>]*>(.*?)</{c}>")).ok())
            .collect()
    });
    let noises = NOISE_RES.get_or_init(|| {
        [
            "script", "style", "noscript", "svg", "iframe", "canvas", "template", "nav", "footer",
            "aside", "form",
        ]
        .iter()
        .filter_map(|t| Regex::new(&format!(r"(?is)<{t}\b[^>]*>.*?</{t}>")).ok())
        .collect()
    });
    let re_cmt = CMT_RE.get_or_init(|| Regex::new(r"(?is)<!--.*?-->").unwrap());
    let re_block = BLOCK_RE.get_or_init(|| {
        Regex::new(r"(?i)</?(p|div|section|article|br|li|tr|h1|h2|h3|h4|h5|h6|blockquote|pre|hr)\b[^>]*>")
            .unwrap()
    });
    let re_tags = strip_tags_re();

    let mut working = html.to_string();
    for re in containers {
        if let Some(caps) = re.captures(html) {
            if let Some(m) = caps.get(1) {
                if m.as_str().len() > 600 {
                    working = m.as_str().to_string();
                    break;
                }
            }
        }
    }

    for re in noises {
        working = re.replace_all(&working, "\n").into_owned();
    }
    working = re_cmt.replace_all(&working, " ").into_owned();
    working = re_block.replace_all(&working, "\n").into_owned();
    working = re_tags.replace_all(&working, " ").into_owned();

    let decoded = decode_html_entities(&working);

    let mut lines = Vec::new();
    for raw_line in decoded.lines() {
        let clean = raw_line.split_whitespace().collect::<Vec<_>>().join(" ");
        if clean.is_empty() {
            continue;
        }
        if lines.last().map(|l: &String| l == &clean).unwrap_or(false) {
            continue;
        }
        lines.push(clean);
    }
    lines.join("\n")
}

fn estimate_reading(text: &str) -> (usize, usize) {
    let cjk_count = text
        .chars()
        .filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c))
        .count();
    let latin_words = text
        .split_whitespace()
        .filter(|w| w.chars().any(|c| c.is_ascii_alphanumeric()))
        .count();
    let total_units = cjk_count + latin_words;
    let mins = if cjk_count >= latin_words {
        (total_units / 360).max(1)
    } else {
        (total_units / 220).max(1)
    };
    (total_units, mins)
}

pub async fn fetch_and_extract_webpage(url: &str) -> Result<ExtractedWebpage> {
    let norm = normalize_url(url)?;
    let client = Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(10))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .build()
        .context("create HTTP client")?;

    let resp = client
        .get(&norm)
        .header(
            "Accept",
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        )
        .header("Accept-Language", "zh-CN,zh;q=0.9,en-US;q=0.8,en;q=0.7")
        .send()
        .await
        .with_context(|| format!("无法访问该网站：{norm}"))?;

    let status = resp.status();
    let final_url = resp.url().to_string();
    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();

    if !status.is_success() {
        anyhow::bail!("网站返回 HTTP {}（{}）", status.as_u16(), final_url);
    }

    let bytes = resp.bytes().await.context("读取网页响应失败")?;
    let capped = if bytes.len() > MAX_HTML_BYTES {
        &bytes[..MAX_HTML_BYTES]
    } else {
        &bytes[..]
    };
    let html = String::from_utf8_lossy(capped).to_string();
    let domain = extract_domain(&final_url);
    let origin = origin_of(&final_url);

    if content_type.contains("text/plain")
        || content_type.contains("text/markdown")
        || content_type.contains("application/json")
    {
        let (word_count, reading_minutes) = estimate_reading(&html);
        return Ok(ExtractedWebpage {
            url: norm,
            final_url: final_url.clone(),
            domain: domain.clone(),
            raw_title: domain.clone(),
            site_name: domain,
            description: truncate_chars(&html, 240),
            keywords: String::new(),
            author: String::new(),
            cover_image: String::new(),
            favicon_url: format!("{origin}/favicon.ico"),
            headings: Vec::new(),
            main_text: truncate_chars(&html, 8000),
            word_count,
            reading_minutes,
        });
    }

    let og_title = extract_meta_content(&html, "property", "og:title")
        .or_else(|| extract_meta_content(&html, "name", "twitter:title"));
    let html_title = extract_tag_text(&html, "title");
    let raw_title = og_title.or(html_title).unwrap_or_else(|| domain.clone());

    let description = extract_meta_content(&html, "property", "og:description")
        .or_else(|| extract_meta_content(&html, "name", "description"))
        .or_else(|| extract_meta_content(&html, "name", "twitter:description"))
        .unwrap_or_default();

    let site_name = extract_meta_content(&html, "property", "og:site_name")
        .unwrap_or_else(|| domain.clone());
    let keywords = extract_meta_content(&html, "name", "keywords").unwrap_or_default();
    let author = extract_meta_content(&html, "name", "author")
        .or_else(|| extract_meta_content(&html, "property", "article:author"))
        .unwrap_or_default();
    let cover_image = extract_meta_content(&html, "property", "og:image")
        .or_else(|| extract_meta_content(&html, "name", "twitter:image"))
        .unwrap_or_default();
    let favicon_url = if origin.is_empty() {
        String::new()
    } else {
        format!("{origin}/favicon.ico")
    };

    let headings = extract_headings(&html);
    let main_text = html_to_clean_text(&html);
    let (word_count, reading_minutes) = estimate_reading(&main_text);

    Ok(ExtractedWebpage {
        url: norm,
        final_url,
        domain,
        raw_title,
        site_name,
        description,
        keywords,
        author,
        cover_image,
        favicon_url,
        headings,
        main_text: truncate_chars(&main_text, 9000),
        word_count,
        reading_minutes,
    })
}

fn infer_fallback_type(domain: &str, url: &str) -> (&'static str, &'static str) {
    let d = domain.to_lowercase();
    let u = url.to_lowercase();
    if d.contains("github.com") || d.contains("gitlab.com") || d.contains("gitee.com") {
        ("开源项目", "编程开发")
    } else if d.contains("arxiv.org") || d.contains("scholar.google") || d.contains("ieee.org") {
        ("学术论文", "学术与学习")
    } else if d.contains("docs.") || u.contains("/docs/") || d.contains("developer.") {
        ("技术文档", "编程开发")
    } else if d.contains("bilibili.com") || d.contains("youtube.com") {
        ("视频教程", "学习与影音")
    } else if d.contains("zhihu.com")
        || d.contains("juejin.cn")
        || d.contains("medium.com")
        || d.contains("substack.com")
    {
        ("深度文章", "阅读思考")
    } else {
        ("网页收藏", "未分类")
    }
}

async fn analyze_webpage_with_ollama(
    cfg: &AppConfig,
    page: &ExtractedWebpage,
    user_note: &str,
    existing_categories: &[String],
) -> Result<(WebAiAnalysis, String)> {
    let headings_str = if page.headings.is_empty() {
        "（无明显标题层级）".to_string()
    } else {
        page.headings
            .iter()
            .take(12)
            .map(|h| format!("- {h}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let cats_hint = if existing_categories.is_empty() {
        "AI与大模型、编程开发、考研学习、效率工具、硬件与网络、设计创意、阅读思考、日常生活"
            .to_string()
    } else {
        existing_categories.join("、")
    };

    let body_preview = truncate_chars(&page.main_text, 4800);
    let system_prompt = "你是 FolioMind（智匣）的网页内容智能识别与知识归档专家。\
请仔细阅读抓取到的网页元信息与正文文本，精准识别该网站的性质、核心主题、关键要点，并严格输出合法的 JSON 对象（不要输出任何 Markdown 代码块或额外解释）。";

    let user_prompt = format!(
        "请分析以下网页内容并输出结构化 JSON：\n\
        - 网址：{}\n\
        - 域名：{}\n\
        - 站点名：{}\n\
        - 原始标题：{}\n\
        - 页面简介：{}\n\
        - 关键词：{}\n\
        - 作者：{}\n\
        - 用户备注：{}\n\
        - 已有常用分类参考（优先复用，也可新建更贴切的短分类名）：{}\n\
        - 页面标题结构：\n{}\n\
        - 网页正文摘录：\n{}\n\n\
        请严格按以下 JSON Schema 输出：\n\
        {{\n\
          \"title\": \"提炼后的干净标题（去掉多余网站后缀，保留核心信息）\",\n\
          \"site_type\": \"从以下选一：技术文档 / 开源项目 / 深度文章 / 工具网站 / 学术论文 / 课程教程 / 资讯动态 / 设计灵感 / 生活服务 / 其他\",\n\
          \"category\": \"2~6字中文主分类\",\n\
          \"summary\": \"2~3句高信息密度中文摘要，说明这个网站/页面具体是什么、解决什么问题或讲了什么核心内容\",\n\
          \"key_points\": [\"核心要点1\", \"核心要点2\", \"核心要点3\"],\n\
          \"tags\": [\"标签1\", \"标签2\", \"标签3\", \"标签4\"],\n\
          \"language\": \"zh 或 en 或 mixed\"\n\
        }}",
        page.final_url,
        page.domain,
        page.site_name,
        page.raw_title,
        page.description,
        page.keywords,
        page.author,
        if user_note.trim().is_empty() {
            "无"
        } else {
            user_note.trim()
        },
        cats_hint,
        headings_str,
        if body_preview.trim().is_empty() {
            "（该页面可能依赖前端动态渲染，正文较少，请结合网址、域名、标题与简介进行识别）"
        } else {
            &body_preview
        }
    );

    let client = config::shared_http_client();
    let endpoint = format!("{}/api/chat", cfg.ollama_url.trim_end_matches('/'));

    let mut models_to_try = vec![cfg.brain_model.clone()];
    if !cfg.fallback_model.trim().is_empty() && cfg.fallback_model != cfg.brain_model {
        models_to_try.push(cfg.fallback_model.clone());
    }

    let mut last_err = anyhow::anyhow!("Ollama 未返回结果");
    for model in models_to_try {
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
                "temperature": 0.15,
                "num_ctx": cfg.num_ctx.min(12288)
            }
        });

        match client
            .post(&endpoint)
            .timeout(Duration::from_secs(120))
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
                    match parse_json_robust::<WebAiAnalysis>(content) {
                        Ok(parsed) => return Ok((parsed, model)),
                        Err(e) => last_err = e,
                    }
                }
            }
            Ok(resp) => {
                let code = resp.status();
                last_err = anyhow::anyhow!("Ollama ({model}) HTTP {code}");
            }
            Err(e) => {
                last_err = anyhow::anyhow!("Ollama ({model}) 请求失败：{e}");
            }
        }
    }

    Err(last_err)
}

#[derive(Default)]
struct WebCache {
    mtime_secs: u64,
    file_len: u64,
    items: std::sync::Arc<Vec<SavedWebsite>>,
}

fn web_cache() -> &'static std::sync::RwLock<WebCache> {
    static CACHE: std::sync::OnceLock<std::sync::RwLock<WebCache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::RwLock::new(WebCache::default()))
}

fn file_sig(path: &Path) -> (u64, u64) {
    fs::metadata(path)
        .ok()
        .map(|m| {
            let secs = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            (secs, m.len())
        })
        .unwrap_or((0, 0))
}

/// Zero-copy Arc read of saved websites with mtime+size validation.
pub fn load_websites_arc() -> std::sync::Arc<Vec<SavedWebsite>> {
    let path = config::saved_websites_path();
    let (mtime_secs, file_len) = file_sig(&path);
    if let Ok(guard) = web_cache().read() {
        if guard.mtime_secs == mtime_secs
            && guard.file_len == file_len
            && (file_len > 0 || guard.items.is_empty())
        {
            return std::sync::Arc::clone(&guard.items);
        }
    }
    let parsed: Vec<SavedWebsite> = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| {
            serde_json::from_str::<Vec<SavedWebsite>>(raw.trim_start_matches('\u{feff}')).ok()
        })
        .unwrap_or_default();
    let arc = std::sync::Arc::new(parsed);
    if let Ok(mut guard) = web_cache().write() {
        guard.mtime_secs = mtime_secs;
        guard.file_len = file_len;
        guard.items = std::sync::Arc::clone(&arc);
    }
    arc
}

pub fn load_websites() -> Vec<SavedWebsite> {
    (*load_websites_arc()).clone()
}

pub fn save_websites(items: &[SavedWebsite]) -> Result<()> {
    let dir = config::app_data_dir();
    fs::create_dir_all(&dir).context("create FolioMind data directory")?;
    let path = config::saved_websites_path();
    let tmp = path.with_extension("json.tmp");
    let body = serde_json::to_string_pretty(items)?;
    fs::write(&tmp, body).context("write temp saved_websites.json")?;
    fs::rename(&tmp, &path).context("replace saved_websites.json")?;
    let (mtime_secs, file_len) = file_sig(&path);
    if let Ok(mut guard) = web_cache().write() {
        guard.mtime_secs = mtime_secs;
        guard.file_len = file_len;
        guard.items = std::sync::Arc::new(items.to_vec());
    }
    Ok(())
}

fn export_website_to_obsidian(cfg: &AppConfig, item: &SavedWebsite) -> Option<String> {
    if cfg.obsidian_vault.trim().is_empty() {
        return None;
    }
    let vault = Path::new(&cfg.obsidian_vault);
    if !vault.exists() {
        return None;
    }
    let clip_dir = vault.join("00_个人文件全景知识图谱").join("网页收藏");
    if fs::create_dir_all(&clip_dir).is_err() {
        return None;
    }
    let safe_title = sanitize_name(&item.title, false);
    let fname = format!("{}.md", truncate_chars(&safe_title, 72));
    let note_path: PathBuf = clip_dir.join(fname);

    let tags_yaml = item
        .tags
        .iter()
        .map(|t| format!("  - {}", t.trim().trim_start_matches('#')))
        .collect::<Vec<_>>()
        .join("\n");

    let key_points_md = if item.key_points.is_empty() {
        "- _（暂无提炼要点）_".to_string()
    } else {
        item.key_points
            .iter()
            .map(|p| format!("- {p}"))
            .collect::<Vec<_>>()
            .join("\n")
    };

    let note_section = if item.user_note.trim().is_empty() {
        String::new()
    } else {
        format!("\n## 个人备注\n\n{}\n", item.user_note.trim())
    };

    let md = format!(
        "---\n\
title: \"{}\"\n\
url: \"{}\"\n\
domain: \"{}\"\n\
site_type: \"{}\"\n\
category: \"{}\"\n\
reading_minutes: {}\n\
ai_analyzed: {}\n\
saved_at: \"{}\"\n\
tags:\n{}\n\
---\n\n\
# {}\n\n\
> 原文链接：[{}]({})  \n\
> 站点类型：`{}` · 分类：`{}` · 预计阅读 `{} 分钟` · 收藏于 `{}`\n\n\
## AI 内容识别摘要\n\n\
{}\n\n\
## 核心要点\n\n\
{}\n\
{}\n\
## 网页正文摘录\n\n\
{}\n",
        item.title.replace('"', "'"),
        item.final_url,
        item.domain,
        item.site_type,
        item.category,
        item.reading_minutes,
        item.ai_analyzed,
        item.saved_at,
        if tags_yaml.is_empty() {
            "  - 网页收藏".to_string()
        } else {
            tags_yaml
        },
        item.title,
        item.domain,
        item.final_url,
        item.site_type,
        item.category,
        item.reading_minutes,
        item.saved_at,
        item.summary,
        key_points_md,
        note_section,
        if item.content_excerpt.trim().is_empty() {
            "_（该页面未提取到静态正文文本）_"
        } else {
            &item.content_excerpt
        }
    );

    if fs::write(&note_path, md).is_ok() {
        Some(note_path.to_string_lossy().to_string())
    } else {
        None
    }
}

fn sync_web_vault_index(cfg: &AppConfig, items: &[SavedWebsite]) {
    if cfg.obsidian_vault.trim().is_empty() {
        return;
    }
    let vault = Path::new(&cfg.obsidian_vault);
    if !vault.exists() {
        return;
    }
    let atlas_dir = vault.join("00_个人文件全景知识图谱");
    if fs::create_dir_all(&atlas_dir).is_err() {
        return;
    }
    let index_path = atlas_dir.join("00_网页智库收藏索引.md");
    let mut lines = vec![
        "# 网页智库收藏索引（FolioMind 智能识别）".to_string(),
        String::new(),
        format!(
            "> 共收录 **{}** 个网站，由 FolioMind 本地大模型自动抓取并识别内容。更新于 `{}`。",
            items.len(),
            Local::now().format("%Y-%m-%d %H:%M")
        ),
        String::new(),
    ];

    let mut cats: BTreeSet<String> = BTreeSet::new();
    for it in items {
        cats.insert(it.category.clone());
    }
    for cat in cats {
        lines.push(format!("## {cat}"));
        lines.push(String::new());
        for it in items.iter().filter(|x| x.category == cat) {
            let tags_s = it
                .tags
                .iter()
                .map(|t| format!("#{t}"))
                .collect::<Vec<_>>()
                .join(" ");
            lines.push(format!(
                "- **[{}]({})** (`{}` · `{}`) — {} {}",
                it.title, it.final_url, it.site_type, it.domain, it.summary, tags_s
            ));
        }
        lines.push(String::new());
    }
    let _ = fs::write(index_path, lines.join("\n"));
}

pub async fn clip_and_save_website<F>(
    cfg: &AppConfig,
    raw_url: &str,
    user_note: &str,
    on_stage: F,
) -> Result<SavedWebsite>
where
    F: Fn(&str),
{
    on_stage("正在抓取网页并解析正文内容...");
    let page = fetch_and_extract_webpage(raw_url).await?;

    let mut items = load_websites();
    let existing_cats: Vec<String> = items
        .iter()
        .map(|i| i.category.clone())
        .filter(|c| !c.trim().is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    on_stage(&format!(
        "已提取 {} 字正文，正在调用本地 AI 智能识别内容...",
        page.word_count
    ));

    let (
        title,
        site_type,
        category,
        summary,
        key_points,
        tags,
        language,
        ai_analyzed,
        ai_model,
        ai_error,
    ) = match analyze_webpage_with_ollama(cfg, &page, user_note, &existing_cats).await {
        Ok((ai, model_used)) => {
            let (fb_type, fb_cat) = infer_fallback_type(&page.domain, &page.final_url);
            let title = if ai.title.trim().is_empty() {
                page.raw_title.clone()
            } else {
                ai.title.trim().to_string()
            };
            let site_type = if ai.site_type.trim().is_empty() {
                fb_type.to_string()
            } else {
                ai.site_type.trim().to_string()
            };
            let category = if ai.category.trim().is_empty() {
                fb_cat.to_string()
            } else {
                ai.category.trim().to_string()
            };
            let summary = if ai.summary.trim().is_empty() {
                if !page.description.is_empty() {
                    page.description.clone()
                } else {
                    truncate_chars(&page.main_text, 180)
                }
            } else {
                ai.summary.trim().to_string()
            };
            let key_points: Vec<String> = ai
                .key_points
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .take(6)
                .collect();
            let tags: Vec<String> = ai
                .tags
                .into_iter()
                .map(|s| s.trim().trim_start_matches('#').to_string())
                .filter(|s| !s.is_empty())
                .take(8)
                .collect();
            let language = if ai.language.trim().is_empty() {
                "zh".to_string()
            } else {
                ai.language.trim().to_string()
            };
            (
                title,
                site_type,
                category,
                summary,
                key_points,
                tags,
                language,
                true,
                model_used,
                None,
            )
        }
        Err(e) => {
            let (fb_type, fb_cat) = infer_fallback_type(&page.domain, &page.final_url);
            let fallback_summary = if !page.description.is_empty() {
                page.description.clone()
            } else if !page.main_text.is_empty() {
                truncate_chars(&page.main_text, 200)
            } else {
                format!("来自 {} 的网页收藏（离线模式，可稍后点击重新识别）", page.domain)
            };
            (
                page.raw_title.clone(),
                fb_type.to_string(),
                fb_cat.to_string(),
                fallback_summary,
                page.headings.iter().take(4).cloned().collect(),
                vec![page.domain.clone()],
                "zh".to_string(),
                false,
                String::new(),
                Some(e.to_string()),
            )
        }
    };

    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let existing_idx = items
        .iter()
        .position(|i| i.url == page.url || i.final_url == page.final_url);

    let id = existing_idx
        .map(|idx| items[idx].id.clone())
        .unwrap_or_else(|| format!("web_{}", Local::now().timestamp_millis()));
    let saved_at = existing_idx
        .map(|idx| items[idx].saved_at.clone())
        .unwrap_or_else(|| now.clone());

    let mut item = SavedWebsite {
        id,
        url: page.url,
        final_url: page.final_url,
        domain: page.domain,
        title,
        raw_title: page.raw_title,
        site_name: page.site_name,
        site_type,
        category,
        summary,
        key_points,
        tags,
        user_note: user_note.trim().to_string(),
        language,
        reading_minutes: page.reading_minutes,
        word_count: page.word_count,
        content_excerpt: truncate_chars(&page.main_text, 3500),
        headings: page.headings,
        favicon_url: page.favicon_url,
        cover_image: page.cover_image,
        ai_analyzed,
        ai_model,
        ai_error,
        markdown_path: None,
        saved_at,
        updated_at: now,
    };

    on_stage("正在写入本地智库与 Obsidian 笔记...");
    item.markdown_path = export_website_to_obsidian(cfg, &item);

    if let Some(idx) = existing_idx {
        items[idx] = item.clone();
    } else {
        items.insert(0, item.clone());
    }

    save_websites(&items)?;
    sync_web_vault_index(cfg, &items);
    Ok(item)
}

pub async fn reanalyze_website<F>(cfg: &AppConfig, id: &str, on_stage: F) -> Result<SavedWebsite>
where
    F: Fn(&str),
{
    let items = load_websites();
    let existing = items
        .into_iter()
        .find(|i| i.id == id)
        .ok_or_else(|| anyhow::anyhow!("未找到指定的网页收藏记录"))?;
    clip_and_save_website(cfg, &existing.url, &existing.user_note, on_stage).await
}

pub fn update_website_metadata(
    cfg: &AppConfig,
    id: &str,
    user_note: String,
    category: String,
    tags: Vec<String>,
) -> Result<SavedWebsite> {
    let mut items = load_websites();
    let idx = items
        .iter()
        .position(|i| i.id == id)
        .ok_or_else(|| anyhow::anyhow!("未找到指定的网页收藏记录"))?;

    items[idx].user_note = user_note.trim().to_string();
    if !category.trim().is_empty() {
        items[idx].category = category.trim().to_string();
    }
    items[idx].tags = tags
        .into_iter()
        .map(|t| t.trim().trim_start_matches('#').to_string())
        .filter(|t| !t.is_empty())
        .collect();
    items[idx].updated_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    items[idx].markdown_path = export_website_to_obsidian(cfg, &items[idx]);

    let updated = items[idx].clone();
    save_websites(&items)?;
    sync_web_vault_index(cfg, &items);
    Ok(updated)
}

pub fn delete_website(cfg: &AppConfig, id: &str) -> Result<Vec<SavedWebsite>> {
    let mut items = load_websites();
    items.retain(|i| i.id != id);
    save_websites(&items)?;
    sync_web_vault_index(cfg, &items);
    Ok(items)
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
pub struct BrowserClipInput {
    pub url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub site_name: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub favicon_url: String,
    #[serde(default)]
    pub cover_image: String,
    #[serde(default)]
    pub headings: Vec<String>,
    #[serde(default)]
    pub main_text: String,
    #[serde(default)]
    pub selected_text: String,
    #[serde(default)]
    pub user_note: String,
    #[serde(default = "default_true")]
    pub use_ai: bool,
}

pub fn find_existing_website(raw_url: &str) -> Option<SavedWebsite> {
    let norm = normalize_url(raw_url).ok()?;
    let items = load_websites_arc();
    items
        .iter()
        .find(|i| i.url == norm || i.final_url == norm)
        .cloned()
}

pub async fn clip_website_from_browser(
    cfg: &AppConfig,
    input: BrowserClipInput,
) -> Result<SavedWebsite> {
    let norm_url = normalize_url(&input.url)?;
    let domain = extract_domain(&norm_url);
    let origin = origin_of(&norm_url);

    let trimmed_main = input.main_text.trim().to_string();
    let trimmed_sel = input.selected_text.trim().to_string();

    // Combine user note and highlighted selection if provided
    let effective_note = match (input.user_note.trim(), trimmed_sel.as_str()) {
        ("", "") => String::new(),
        (note, "") => note.to_string(),
        ("", sel) => format!("【网页摘录】{}", truncate_chars(sel, 500)),
        (note, sel) => format!("{note}\n\n【网页摘录】{}", truncate_chars(sel, 500)),
    };

    // Prefer live rendered DOM text from Edge/Chrome (supports login-walled & SPA pages);
    // fall back to backend HTTP fetch when browser sent no body (e.g. right-click link).
    let page = if trimmed_main.chars().count() >= 80 || trimmed_sel.chars().count() >= 40 {
        let combined_body = if !trimmed_sel.is_empty() && !trimmed_main.contains(&trimmed_sel) {
            format!("【精选摘录】\n{trimmed_sel}\n\n{trimmed_main}")
        } else if !trimmed_main.is_empty() {
            trimmed_main
        } else {
            trimmed_sel
        };
        let word_count = combined_body.chars().filter(|c| !c.is_whitespace()).count();
        let reading_minutes = ((word_count as f64) / 360.0).ceil().max(1.0) as usize;
        let raw_title = if input.title.trim().is_empty() {
            domain.clone()
        } else {
            input.title.trim().to_string()
        };
        let favicon_url = if !input.favicon_url.trim().is_empty() {
            input.favicon_url.trim().to_string()
        } else if !origin.is_empty() {
            format!("{origin}/favicon.ico")
        } else {
            String::new()
        };
        let headings: Vec<String> = input
            .headings
            .into_iter()
            .map(|h| h.trim().to_string())
            .filter(|h| !h.is_empty())
            .take(18)
            .collect();

        ExtractedWebpage {
            url: norm_url.clone(),
            final_url: norm_url,
            domain: domain.clone(),
            raw_title,
            site_name: if input.site_name.trim().is_empty() {
                domain
            } else {
                input.site_name.trim().to_string()
            },
            description: input.description.trim().to_string(),
            keywords: String::new(),
            author: input.author.trim().to_string(),
            cover_image: input.cover_image.trim().to_string(),
            favicon_url,
            headings,
            main_text: combined_body,
            word_count,
            reading_minutes,
        }
    } else {
        match fetch_and_extract_webpage(&norm_url).await {
            Ok(mut fetched) => {
                if !input.title.trim().is_empty()
                    && (fetched.raw_title.is_empty() || fetched.raw_title == fetched.domain)
                {
                    fetched.raw_title = input.title.trim().to_string();
                }
                if !trimmed_sel.is_empty() {
                    fetched.main_text = format!("【精选摘录】\n{trimmed_sel}\n\n{}", fetched.main_text);
                }
                fetched
            }
            Err(_) => {
                let raw_title = if input.title.trim().is_empty() {
                    domain.clone()
                } else {
                    input.title.trim().to_string()
                };
                let body = if !trimmed_sel.is_empty() {
                    trimmed_sel
                } else {
                    input.description.trim().to_string()
                };
                let word_count = body.chars().filter(|c| !c.is_whitespace()).count();
                ExtractedWebpage {
                    url: norm_url.clone(),
                    final_url: norm_url,
                    domain: domain.clone(),
                    raw_title,
                    site_name: domain,
                    description: input.description.trim().to_string(),
                    keywords: String::new(),
                    author: input.author.trim().to_string(),
                    cover_image: input.cover_image.trim().to_string(),
                    favicon_url: if !input.favicon_url.trim().is_empty() {
                        input.favicon_url.trim().to_string()
                    } else if !origin.is_empty() {
                        format!("{origin}/favicon.ico")
                    } else {
                        String::new()
                    },
                    headings: input.headings,
                    main_text: body,
                    word_count,
                    reading_minutes: 1,
                }
            }
        }
    };

    let mut items = load_websites();
    let existing_cats: Vec<String> = items
        .iter()
        .map(|i| i.category.clone())
        .filter(|c| !c.trim().is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    let (
        title,
        site_type,
        category,
        summary,
        key_points,
        tags,
        language,
        ai_analyzed,
        ai_model,
        ai_error,
    ) = if input.use_ai {
        match analyze_webpage_with_ollama(cfg, &page, &effective_note, &existing_cats).await {
            Ok((ai, model_used)) => {
                let (fb_type, fb_cat) = infer_fallback_type(&page.domain, &page.final_url);
                let title = if ai.title.trim().is_empty() {
                    page.raw_title.clone()
                } else {
                    ai.title.trim().to_string()
                };
                let site_type = if ai.site_type.trim().is_empty() {
                    fb_type.to_string()
                } else {
                    ai.site_type.trim().to_string()
                };
                let category = if ai.category.trim().is_empty() {
                    fb_cat.to_string()
                } else {
                    ai.category.trim().to_string()
                };
                let summary = if ai.summary.trim().is_empty() {
                    if !page.description.is_empty() {
                        page.description.clone()
                    } else {
                        truncate_chars(&page.main_text, 180)
                    }
                } else {
                    ai.summary.trim().to_string()
                };
                let key_points: Vec<String> = ai
                    .key_points
                    .into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .take(6)
                    .collect();
                let tags: Vec<String> = ai
                    .tags
                    .into_iter()
                    .map(|s| s.trim().trim_start_matches('#').to_string())
                    .filter(|s| !s.is_empty())
                    .take(8)
                    .collect();
                let language = if ai.language.trim().is_empty() {
                    "zh".to_string()
                } else {
                    ai.language.trim().to_string()
                };
                (
                    title,
                    site_type,
                    category,
                    summary,
                    key_points,
                    tags,
                    language,
                    true,
                    model_used,
                    None,
                )
            }
            Err(e) => {
                let (fb_type, fb_cat) = infer_fallback_type(&page.domain, &page.final_url);
                let fallback_summary = if !page.description.is_empty() {
                    page.description.clone()
                } else if !page.main_text.is_empty() {
                    truncate_chars(&page.main_text, 200)
                } else {
                    format!("来自 {} 的网页收藏（离线模式，可稍后点击重新识别）", page.domain)
                };
                (
                    page.raw_title.clone(),
                    fb_type.to_string(),
                    fb_cat.to_string(),
                    fallback_summary,
                    page.headings.iter().take(4).cloned().collect(),
                    vec![page.domain.clone()],
                    "zh".to_string(),
                    false,
                    String::new(),
                    Some(e.to_string()),
                )
            }
        }
    } else {
        let (fb_type, fb_cat) = infer_fallback_type(&page.domain, &page.final_url);
        let quick_summary = if !page.description.is_empty() {
            page.description.clone()
        } else if !page.main_text.is_empty() {
            truncate_chars(&page.main_text, 200)
        } else {
            format!("来自 {} 的快速收藏", page.domain)
        };
        (
            page.raw_title.clone(),
            fb_type.to_string(),
            fb_cat.to_string(),
            quick_summary,
            page.headings.iter().take(4).cloned().collect(),
            vec![page.domain.clone()],
            "zh".to_string(),
            false,
            String::new(),
            None,
        )
    };

    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let existing_idx = items
        .iter()
        .position(|i| i.url == page.url || i.final_url == page.final_url);

    let id = existing_idx
        .map(|idx| items[idx].id.clone())
        .unwrap_or_else(|| format!("web_{}", Local::now().timestamp_millis()));
    let saved_at = existing_idx
        .map(|idx| items[idx].saved_at.clone())
        .unwrap_or_else(|| now.clone());

    let mut item = SavedWebsite {
        id,
        url: page.url,
        final_url: page.final_url,
        domain: page.domain,
        title,
        raw_title: page.raw_title,
        site_name: page.site_name,
        site_type,
        category,
        summary,
        key_points,
        tags,
        user_note: effective_note,
        language,
        reading_minutes: page.reading_minutes,
        word_count: page.word_count,
        content_excerpt: truncate_chars(&page.main_text, 3500),
        headings: page.headings,
        favicon_url: page.favicon_url,
        cover_image: page.cover_image,
        ai_analyzed,
        ai_model,
        ai_error,
        markdown_path: None,
        saved_at,
        updated_at: now,
    };

    item.markdown_path = export_website_to_obsidian(cfg, &item);

    if let Some(idx) = existing_idx {
        items[idx] = item.clone();
    } else {
        items.insert(0, item.clone());
    }

    save_websites(&items)?;
    let cfg_bg = cfg.clone();
    let items_bg = items;
    tokio::task::spawn_blocking(move || {
        sync_web_vault_index(&cfg_bg, &items_bg);
    });
    Ok(item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_url() {
        let norm = normalize_url("github.com/learning-kai/FolioMind").unwrap();
        assert!(norm.starts_with("https://github.com/learning-kai/FolioMind"));
        assert!(normalize_url("ftp://local.test").is_err());
        assert!(normalize_url("not_a_domain").is_err());
    }

    #[test]
    fn test_html_extraction_and_entities() {
        let html = r#"
        <html><head><title>Rust &amp; Tauri &#x2014; Guide</title></head>
        <body>
            <nav>Menu Home About</nav>
            <article>
                <h1>Main Title</h1>
                <p>Hello &lt;world&gt; &#65;!</p>
                <script>console.log("ignore me")</script>
            </article>
            <footer>Copyright 2026</footer>
        </body></html>"#;
        let text = html_to_clean_text(html);
        assert!(text.contains("Main Title"));
        assert!(text.contains("Hello <world> A!"));
        assert!(!text.contains("ignore me"));
        assert!(!text.contains("Copyright 2026"));
    }
}
