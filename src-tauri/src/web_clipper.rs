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
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{OnceLock, RwLock};
use std::time::{Duration, Instant};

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
    #[serde(default)]
    site_positioning: String,
    #[serde(default)]
    core_features: Vec<String>,
    #[serde(default)]
    target_audience: String,
    #[serde(default)]
    pricing_model: String,
    #[serde(default)]
    use_cases: Vec<String>,
}

#[derive(Debug, Clone, Default)]
struct SiteContextProbe {
    homepage_title: String,
    homepage_desc: String,
    homepage_excerpt: String,
    nav_items: Vec<String>,
    schema_types: Vec<String>,
    tech_fingerprints: Vec<String>,
    subpage_label: String,
    subpage_excerpt: String,
    explored_pages: Vec<String>,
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

/// Returns the `<head>...</head>` slice (or first 64 KB) so metadata extraction
/// never scans multi-megabyte HTML bodies.
fn head_slice(html: &str) -> &str {
    static HEAD_END_RE: OnceLock<Regex> = OnceLock::new();
    let re = HEAD_END_RE.get_or_init(|| Regex::new(r"(?i)</head>").unwrap());
    if let Some(m) = re.find(html) {
        return &html[..m.end()];
    }
    if html.len() <= 65_536 {
        return html;
    }
    let mut end = 65_536;
    while end > 0 && !html.is_char_boundary(end) {
        end -= 1;
    }
    &html[..end]
}

/// Single-pass `<meta>` parser using pre-compiled `OnceLock` regexes.
/// Eliminates up to 28 runtime `Regex::new` compilations and full-HTML scans per clip.
fn extract_meta_map(html: &str) -> HashMap<(String, String), String> {
    static META_TAG_RE: OnceLock<Regex> = OnceLock::new();
    static ATTR_RE: OnceLock<Regex> = OnceLock::new();
    let meta_re = META_TAG_RE.get_or_init(|| Regex::new(r"(?is)<meta\b[^>]*>").unwrap());
    let attr_re = ATTR_RE.get_or_init(|| {
        Regex::new(r#"(?is)\b(name|property|content)\s*=\s*(?:"([^"]*)"|'([^']*)')"#).unwrap()
    });

    let head = head_slice(html);
    let mut map: HashMap<(String, String), String> = HashMap::with_capacity(16);
    for m in meta_re.find_iter(head) {
        let tag = m.as_str();
        let mut key_type: Option<String> = None;
        let mut key_val: Option<String> = None;
        let mut content_val: Option<String> = None;
        for caps in attr_re.captures_iter(tag) {
            let k = caps.get(1).map(|x| x.as_str().to_ascii_lowercase()).unwrap_or_default();
            let v = caps
                .get(2)
                .or_else(|| caps.get(3))
                .map(|x| x.as_str())
                .unwrap_or("");
            match k.as_str() {
                "name" | "property" => {
                    key_type = Some(k);
                    key_val = Some(v.trim().to_ascii_lowercase());
                }
                "content" => {
                    content_val = Some(v.to_string());
                }
                _ => {}
            }
        }
        if let (Some(kt), Some(kv), Some(cv)) = (key_type, key_val, content_val) {
            let decoded = decode_html_entities(&cv).trim().to_string();
            if !decoded.is_empty() {
                map.entry((kt, kv)).or_insert(decoded);
            }
        }
    }
    map
}

fn meta_get(map: &HashMap<(String, String), String>, attr_key: &str, attr_val: &str) -> Option<String> {
    map.get(&(attr_key.to_ascii_lowercase(), attr_val.to_ascii_lowercase())).cloned()
}

fn extract_title_text(html: &str) -> Option<String> {
    static TITLE_RE: OnceLock<Regex> = OnceLock::new();
    let re = TITLE_RE.get_or_init(|| Regex::new(r"(?is)<title\b[^>]*>(.*?)</title>").unwrap());
    let caps = re.captures(head_slice(html))?;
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

/// Shared persistent HTTP client for webpage fetching & site probing.
/// Reuses rustls root certificates, TLS sessions, and HTTP/2 keep-alive pools across requests.
fn web_fetch_client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        Client::builder()
            .timeout(Duration::from_secs(20))
            .connect_timeout(Duration::from_secs(8))
            .pool_idle_timeout(Duration::from_secs(90))
            .redirect(reqwest::redirect::Policy::limited(10))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .build()
            .unwrap_or_else(|_| Client::new())
    })
}

pub async fn fetch_and_extract_webpage(url: &str) -> Result<ExtractedWebpage> {
    let norm = normalize_url(url)?;
    let client = web_fetch_client();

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

    let meta = extract_meta_map(&html);
    let og_title = meta_get(&meta, "property", "og:title")
        .or_else(|| meta_get(&meta, "name", "twitter:title"));
    let html_title = extract_title_text(&html);
    let raw_title = og_title.or(html_title).unwrap_or_else(|| domain.clone());

    let description = meta_get(&meta, "property", "og:description")
        .or_else(|| meta_get(&meta, "name", "description"))
        .or_else(|| meta_get(&meta, "name", "twitter:description"))
        .unwrap_or_default();

    let site_name = meta_get(&meta, "property", "og:site_name")
        .unwrap_or_else(|| domain.clone());
    let keywords = meta_get(&meta, "name", "keywords").unwrap_or_default();
    let author = meta_get(&meta, "name", "author")
        .or_else(|| meta_get(&meta, "property", "article:author"))
        .unwrap_or_default();
    let cover_image = meta_get(&meta, "property", "og:image")
        .or_else(|| meta_get(&meta, "name", "twitter:image"))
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

async fn fetch_probe_html(url: &str) -> Option<String> {
    let client = web_fetch_client();
    let resp = client
        .get(url)
        .header("Accept", "text/html,application/xhtml+xml;q=0.9,*/*;q=0.8")
        .header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
        .timeout(Duration::from_secs(4))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_lowercase();
    if !ct.is_empty() && !ct.contains("html") && !ct.contains("text/") {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    let slice = if bytes.len() > 260_000 {
        &bytes[..260_000]
    } else {
        &bytes[..]
    };
    Some(String::from_utf8_lossy(slice).into_owned())
}

/// Extracts high-signal product/stack/domain fingerprints from raw HTML (including `<script>`
/// bundle paths, inline `window.settings` configs, and SPA hash routes) BEFORE scripts are stripped.
fn extract_site_fingerprints(raw_html: &str, url: &str) -> Vec<String> {
    let mut hints: Vec<String> = Vec::new();
    let lower_html = raw_html.to_lowercase();
    let lower_url = url.to_lowercase();
    let combined = format!("{lower_url}\n{lower_html}");

    let push_unique = |list: &mut Vec<String>, msg: String| {
        if !list.contains(&msg) {
            list.push(msg);
        }
    };

    // 1. Proxy / VPN / Airport panel fingerprints (V2Board, XBoard, SSPanel, Clash, etc.)
    let vpn_markers = [
        "v2board", "xboard", "sspanel", "air-universe", "shadowrocket", "clash", "sing-box",
        "v2ray", "vmess", "vless", "hysteria", "trojan", "shadowsocks", "wireguard", "openvpn",
        "iplc", "iepl", "subconverter", "科学上网", "魔法上网", "翻墙", "梯子", "机场", "节点订阅",
        "代理节点", "跨境专线", "国际专线", "网络代理", "全球节点", "解锁流媒体", "chatgpt解锁",
        "/#/plan", "/#/subscribe", "/#/knowledge", "/api/v1/guest/comm/config",
    ];
    let matched_vpn: Vec<&str> = vpn_markers
        .iter()
        .copied()
        .filter(|m| combined.contains(m))
        .take(6)
        .collect();
    if !matched_vpn.is_empty() {
        push_unique(
            &mut hints,
            format!(
                "强信号：检测到代理/VPN/机场订阅服务特征（命中：{}）",
                matched_vpn.join(", ")
            ),
        );
    } else if (combined.contains("vpn") || combined.contains("proxy")) && (combined.contains("pricing") || combined.contains("plan") || combined.contains("价目表") || combined.contains("套餐")) {
        push_unique(
            &mut hints,
            "强信号：检测到 VPN / 代理订阅类服务特征（含 vpn/proxy 与套餐/价目表）".to_string(),
        );
    } else if (lower_url.contains("/#/") || combined.contains("window.settings")) && (combined.contains("价目表") || combined.contains("订阅") || combined.contains("节点")) && (combined.contains("network") || combined.contains("cloud") || combined.contains("云端网络") || combined.contains("加速")) {
        push_unique(
            &mut hints,
            "疑似代理/VPN/机场面板（SPA 前端 + window.settings/价目表/网络加速特征）".to_string(),
        );
    }

    // 2. AI / LLM API Gateway & Chat UI fingerprints
    let ai_markers = ["one-api", "new-api", "lobechat", "open-webui", "fastgpt", "dify"];
    let matched_ai: Vec<&str> = ai_markers.iter().copied().filter(|m| combined.contains(m)).take(4).collect();
    if !matched_ai.is_empty() {
        push_unique(&mut hints, format!("检测到 AI 聊天/API 中转平台特征（{}）", matched_ai.join(", ")));
    }

    // 3. Docs / Self-hosted Cloud / E-commerce / Forum / Blog fingerprints
    let stack_rules: &[(&[&str], &str)] = &[
        (&["docusaurus", "vitepress", "vuepress", "mintlify", "gitbook", "readthedocs", "mkdocs"], "技术文档站点框架"),
        (&["alist", "nextcloud", "owncloud", "cloudreve"], "网盘/云存储与文件挂载服务"),
        (&["shopify", "woocommerce", "dujiaoka", "独角数卡"], "电商/在线商店或数字商品发卡站"),
        (&["discourse", "flarum", "nodebb", "discuz"], "在线社区/讨论论坛"),
        (&["hexo", "hugo", "typecho", "wordpress", "ghost"], "个人博客或内容发布站"),
    ];
    for (keys, label) in stack_rules {
        if keys.iter().any(|k| combined.contains(k)) {
            push_unique(&mut hints, format!("站点形态指纹：{label}"));
        }
    }

    // 4. Extract inline window.settings / app_description / slogan from SPA scripts
    static CFG_DESC_RE: OnceLock<Regex> = OnceLock::new();
    let cfg_re = CFG_DESC_RE.get_or_init(|| {
        Regex::new(r#"(?is)(?:app_description|description|slogan|title)\s*[:=]\s*["']([^"'<>\n]{4,140})["']"#).unwrap()
    });
    let mut inline_snips: Vec<String> = Vec::new();
    for caps in cfg_re.captures_iter(raw_html) {
        if inline_snips.len() >= 3 {
            break;
        }
        if let Some(m) = caps.get(1) {
            let txt = decode_html_entities(m.as_str()).trim().to_string();
            if !txt.is_empty() && !txt.starts_with("http") && !inline_snips.contains(&txt) {
                inline_snips.push(txt);
            }
        }
    }
    if !inline_snips.is_empty() {
        push_unique(&mut hints, format!("SPA 内联配置文案：{}", inline_snips.join(" | ")));
    }

    hints
}

fn extract_nav_and_schema(
    html: &str,
    base_url: &str,
) -> (Vec<String>, Vec<String>, Option<(String, String)>) {
    static A_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    static SCHEMA_RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let a_re = A_RE.get_or_init(|| {
        Regex::new(r#"(?is)<a\b[^>]*\bhref\s*=\s*["']([^"'#]+)["'][^>]*>(.*?)</a>"#).unwrap()
    });
    let schema_re = SCHEMA_RE.get_or_init(|| {
        Regex::new(r#"(?is)"@type"\s*:\s*"([A-Za-z0-9_]+)""#).unwrap()
    });
    let strip = strip_tags_re();

    let mut schema_types = Vec::new();
    for caps in schema_re.captures_iter(html) {
        if schema_types.len() >= 6 {
            break;
        }
        if let Some(m) = caps.get(1) {
            let t = m.as_str().to_string();
            if !schema_types.contains(&t) {
                schema_types.push(t);
            }
        }
    }

    let base = reqwest::Url::parse(base_url).ok();
    let base_host = base.as_ref().and_then(|u| u.host_str()).unwrap_or("");
    let mut nav_items = Vec::new();
    let mut best_subpage: Option<(i32, String, String)> = None;

    for caps in a_re.captures_iter(html) {
        let href = caps.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        let inner = caps.get(2).map(|m| m.as_str()).unwrap_or("");
        let label = decode_html_entities(&strip.replace_all(inner, " "))
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let chars = label.chars().count();
        if chars >= 2 && chars <= 22 && nav_items.len() < 18 && !nav_items.contains(&label) {
            nav_items.push(label.clone());
        }

        if let Some(ref b) = base {
            if let Ok(resolved) = b.join(href) {
                if resolved.host_str().unwrap_or("") == base_host
                    && (resolved.scheme() == "http" || resolved.scheme() == "https")
                {
                    let path_l = resolved.path().to_lowercase();
                    let label_l = label.to_lowercase();
                    let mut score = 0;
                    if path_l.contains("about") || label_l.contains("关于") || label_l == "about" {
                        score = 100;
                    } else if path_l.contains("feature")
                        || path_l.contains("product")
                        || label_l.contains("功能")
                        || label_l.contains("产品")
                    {
                        score = 90;
                    } else if path_l.contains("pricing")
                        || path_l.contains("plans")
                        || label_l.contains("定价")
                        || label_l.contains("价格")
                    {
                        score = 80;
                    } else if path_l.contains("docs")
                        || path_l.contains("guide")
                        || label_l.contains("文档")
                        || label_l.contains("指南")
                    {
                        score = 70;
                    }
                    if score > 0 && resolved.as_str() != base_url {
                        if best_subpage.as_ref().map(|x| score > x.0).unwrap_or(true) {
                            best_subpage = Some((score, label, resolved.to_string()));
                        }
                    }
                }
            }
        }
    }

    let picked = best_subpage.map(|(_, label, url)| (label, url));
    (nav_items, schema_types, picked)
}

const SITE_PROBE_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const SITE_PROBE_CACHE_MAX: usize = 256;

fn site_probe_cache() -> &'static RwLock<HashMap<String, (Instant, SiteContextProbe)>> {
    static CACHE: OnceLock<RwLock<HashMap<String, (Instant, SiteContextProbe)>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Multi-page site context probe: explores homepage / GitHub repo root + 1 key overview page
/// (strict 4s timeout, cached 30 min per site/repo) so local AI understands what the entire website/product actually does.
async fn probe_site_context(target_url: &str, domain: &str) -> SiteContextProbe {
    let mut probe = SiteContextProbe::default();
    probe.explored_pages.push("当前收藏页".to_string());

    let parsed = match reqwest::Url::parse(target_url) {
        Ok(u) => u,
        Err(_) => return probe,
    };
    let origin = origin_of(target_url);
    if origin.is_empty() {
        return probe;
    }

    let d_low = domain.to_lowercase();
    let gh_segs: Vec<&str> = if d_low == "github.com" {
        parsed.path().split('/').filter(|s| !s.is_empty()).collect()
    } else {
        Vec::new()
    };
    let cache_key = if d_low == "github.com" && gh_segs.len() >= 2 {
        format!("{origin}/{}/{}", gh_segs[0], gh_segs[1])
    } else {
        origin.clone()
    };

    // Fast path: 30-min per-site/repo cache avoids re-fetching homepage & subpages on multi-tab clips
    if let Ok(guard) = site_probe_cache().read() {
        if let Some((ts, cached)) = guard.get(&cache_key) {
            if ts.elapsed() < SITE_PROBE_CACHE_TTL {
                return cached.clone();
            }
        }
    }

    let root_url = if d_low == "github.com" {
        if gh_segs.len() > 2 {
            Some((
                format!("{origin}/{}/{}", gh_segs[0], gh_segs[1]),
                "仓库主页".to_string(),
            ))
        } else {
            None
        }
    } else if parsed.path() != "/" && !parsed.path().is_empty() {
        Some((format!("{origin}/"), "站点首页".to_string()))
    } else {
        None
    };

    let mut candidate_subpage: Option<(String, String)> = None;

    if let Some((r_url, r_label)) = root_url {
        if let Some(html) = fetch_probe_html(&r_url).await {
            probe.explored_pages.push(r_label);
            let hmeta = extract_meta_map(&html);
            probe.homepage_title = meta_get(&hmeta, "property", "og:title")
                .or_else(|| extract_title_text(&html))
                .unwrap_or_default();
            probe.homepage_desc = meta_get(&hmeta, "property", "og:description")
                .or_else(|| meta_get(&hmeta, "name", "description"))
                .unwrap_or_default();
            probe.homepage_excerpt = truncate_chars(&html_to_clean_text(&html), 1400);
            let (nav, schemas, picked) = extract_nav_and_schema(&html, &r_url);
            probe.nav_items = nav;
            probe.schema_types = schemas;
            for fp in extract_site_fingerprints(&html, &r_url) {
                if !probe.tech_fingerprints.contains(&fp) {
                    probe.tech_fingerprints.push(fp);
                }
            }
            candidate_subpage = picked;
        }
    } else {
        // Saved URL IS already the homepage; probe /about and /pricing concurrently
        let about_url = format!("{origin}/about");
        let pricing_url = format!("{origin}/pricing");
        let (a_html, p_html) = tokio::join!(
            fetch_probe_html(&about_url),
            fetch_probe_html(&pricing_url)
        );
        if let Some(h) = a_html {
            let txt = truncate_chars(&html_to_clean_text(&h), 1000);
            if txt.chars().count() >= 60 {
                probe.subpage_label = "关于页 (/about)".to_string();
                probe.subpage_excerpt = txt;
                probe.explored_pages.push("关于页".to_string());
            }
        }
        if probe.subpage_excerpt.is_empty() {
            if let Some(h) = p_html {
                let txt = truncate_chars(&html_to_clean_text(&h), 1000);
                if txt.chars().count() >= 60 {
                    probe.subpage_label = "定价/方案页 (/pricing)".to_string();
                    probe.subpage_excerpt = txt;
                    probe.explored_pages.push("定价页".to_string());
                }
            }
        }
    }

    if let Some((label, sub_url)) = candidate_subpage {
        if sub_url != target_url {
            if let Some(h) = fetch_probe_html(&sub_url).await {
                for fp in extract_site_fingerprints(&h, &sub_url) {
                    if !probe.tech_fingerprints.contains(&fp) {
                        probe.tech_fingerprints.push(fp);
                    }
                }
                let txt = truncate_chars(&html_to_clean_text(&h), 1000);
                if txt.chars().count() >= 60 {
                    probe.subpage_label = format!("站内关键页（{label}）");
                    probe.subpage_excerpt = txt;
                    probe.explored_pages.push(format!("站内页:{label}"));
                }
            }
        }
    }

    if let Ok(mut guard) = site_probe_cache().write() {
        if guard.len() >= SITE_PROBE_CACHE_MAX {
            guard.retain(|_, (ts, _)| ts.elapsed() < SITE_PROBE_CACHE_TTL);
            if guard.len() >= SITE_PROBE_CACHE_MAX {
                guard.clear();
            }
        }
        guard.insert(cache_key, (Instant::now(), probe.clone()));
    }

    probe
}

async fn analyze_webpage_with_ollama(
    cfg: &AppConfig,
    page: &ExtractedWebpage,
    site_ctx: &SiteContextProbe,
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

    let mut site_context_block = String::new();
    if !site_ctx.homepage_title.is_empty()
        || !site_ctx.homepage_desc.is_empty()
        || !site_ctx.homepage_excerpt.is_empty()
    {
        site_context_block.push_str(&format!(
            "- 所属网站主页标题：{}\n- 所属网站主页简介：{}\n- 所属网站主页摘录：{}\n",
            site_ctx.homepage_title,
            site_ctx.homepage_desc,
            truncate_chars(&site_ctx.homepage_excerpt, 900)
        ));
    }
    if !site_ctx.nav_items.is_empty() {
        site_context_block.push_str(&format!(
            "- 网站导航栏目：{}\n",
            site_ctx.nav_items.join(" / ")
        ));
    }
    if !site_ctx.schema_types.is_empty() {
        site_context_block.push_str(&format!(
            "- 结构化 Schema 类型：{}\n",
            site_ctx.schema_types.join(", ")
        ));
    }
    if !site_ctx.tech_fingerprints.is_empty() {
        site_context_block.push_str(&format!(
            "- 技术与产品指纹侦察：{}\n",
            site_ctx.tech_fingerprints.join("；")
        ));
    }
    if !site_ctx.subpage_excerpt.is_empty() {
        site_context_block.push_str(&format!(
            "- {} 摘录：{}\n",
            site_ctx.subpage_label,
            truncate_chars(&site_ctx.subpage_excerpt, 800)
        ));
    }

    let body_preview = truncate_chars(&page.main_text, 4000);
    let system_prompt = "你是 FolioMind（智匣）的全站多维网页认知与知识归档专家。\
你的核心任务是一针见血地看穿『这个网站/产品本质上到底是干嘛的』，而不是复述表面文案。\
【铁律】：\
1. 严禁废话：绝对禁止把『用户注册与登录、价目表展示、仪表盘入口、首页导航、品牌口号/诗句』写成核心功能(core_features)或适用场景(use_cases)！必须说清用户打开它真正为了解决什么实际问题。\
2. 穿透营销委婉语：若网站命中代理/VPN/机场/节点/订阅/V2Board/XBoard/Clash/Shadowrocket/专线加速特征，或名字含 Network/Cloud 且导航主要是注册/登录/价目表/仪表盘/订阅套餐，必须直白指出它是『VPN / 代理加速服务（俗称机场/梯子）』，分类用『网络代理』或『硬件与网络』，绝不能敷衍成『云端网络服务平台』或照抄品牌口号！\
3. SPA 弱正文穿透：当静态正文很少时，必须重点结合【技术与产品指纹侦察】、域名/品牌名、导航结构与你的常识知识做出精准判断。\
严格输出合法的 JSON 对象，不要输出 Markdown 代码块或任何额外解释。";

    let user_prompt = format!(
        "请结合【当前收藏页】与【全站多维侦察信息】一针见血地识别这个网站的真实用途，并输出结构化 JSON：\n\
        【当前收藏页信息】\n\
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
        - 当前页正文摘录：\n{}\n\n\
        【全站多维侦察信息（主页/导航/技术指纹/关于页）】\n\
        {}\n\n\
        请严格按以下 JSON Schema 输出（禁止出现『注册登录』『价目表展示』『品牌理念』等空洞凑字废话）：\n\
        {{\n\
          \"title\": \"提炼后的干净标题（去掉多余网站后缀，保留核心信息）\",\n\
          \"site_type\": \"从以下选一：技术文档 / 开源项目 / 深度文章 / 工具网站 / 学术论文 / 课程教程 / 资讯动态 / 设计灵感 / 生活服务 / 其他\",\n\
          \"category\": \"2~6字中文主分类（VPN/机场类请用『网络代理』或『硬件与网络』）\",\n\
          \"site_positioning\": \"一句话直白说透『整个网站/产品本质上到底是干嘛的』（如实穿透营销委婉语，不要复述品牌口号）\",\n\
          \"core_features\": [\"真实核心业务功能1（禁止写注册/登录/价目表）\", \"真实核心业务功能2\", \"真实核心业务功能3\"],\n\
          \"target_audience\": \"具体适合谁用（如：需要跨境访问/科学上网的用户、Rust/前端开发者、考研学生等）\",\n\
          \"pricing_model\": \"收费或开源模式（如：付费订阅/按流量计费 / 免费开源 / 免费增值含付费Pro / 纯免费内容站 / 未明确）\",\n\
          \"use_cases\": [\"真实使用场景1（什么具体需求下会打开它）\", \"真实使用场景2\"],\n\
          \"summary\": \"2~3句高信息密度中文摘要，直接点明网站真实业务本质与当前页价值\",\n\
          \"key_points\": [\"有实际信息量的核心要点1\", \"核心要点2\", \"核心要点3\"],\n\
          \"tags\": [\"标签1\", \"标签2\", \"标签3\", \"标签4\", \"标签5\"],\n\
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
            "（该页面可能依赖前端动态渲染，正文较少，请结合网址、域名、标题、简介与全站侦察信息进行综合判断）"
        } else {
            &body_preview
        },
        if site_context_block.trim().is_empty() {
            "（本次仅获取了当前页，请结合域名、标题结构与正文推断其全站定位）"
        } else {
            site_context_block.trim()
        }
    );

    let client = config::shared_http_client();
    let endpoint = format!("{}/api/chat", cfg.ollama_url.trim_end_matches('/'));

    let mut models_to_try = vec![cfg.brain_model.clone()];
    if !cfg.fallback_model.trim().is_empty() && cfg.fallback_model != cfg.brain_model {
        models_to_try.push(cfg.fallback_model.clone());
    }

    // Dynamically size num_ctx to prompt length (4096 / 6144 / 8192) to cut VRAM ~40-60% and speed up inference
    let prompt_chars = user_prompt.chars().count();
    let desired_ctx = if prompt_chars <= 2400 {
        4096
    } else if prompt_chars <= 4800 {
        6144
    } else {
        8192
    };
    let effective_ctx = cfg.num_ctx.min(desired_ctx).max(2048);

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
            "keep_alive": "10m",
            "options": {
                "temperature": 0.15,
                "num_ctx": effective_ctx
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

/// Rotates up to 3 lightweight local backup snapshots of `saved_websites.json` before overwriting.
fn rotate_website_backups(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() < 10 {
            return;
        }
    } else {
        return;
    }
    let bak1 = path.with_extension("bak.1.json");
    let bak2 = path.with_extension("bak.2.json");
    let bak3 = path.with_extension("bak.3.json");
    if bak2.exists() {
        let _ = fs::rename(&bak2, &bak3);
    }
    if bak1.exists() {
        let _ = fs::rename(&bak1, &bak2);
    }
    let _ = fs::copy(path, &bak1);
}

pub fn save_websites(items: &[SavedWebsite]) -> Result<()> {
    let dir = config::app_data_dir();
    fs::create_dir_all(&dir).context("create FolioMind data directory")?;
    let path = config::saved_websites_path();
    rotate_website_backups(&path);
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

static INDEX_SYNC_GEN: AtomicU64 = AtomicU64::new(0);

/// Debounced (2s) background Obsidian index writer: coalesces rapid batch clips/reanalyses
/// from N disk writes down to 1.
pub(crate) fn schedule_web_vault_index_sync(cfg: &AppConfig) {
    if cfg.obsidian_vault.trim().is_empty() {
        return;
    }
    let my_gen = INDEX_SYNC_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let cfg_clone = cfg.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(2));
        if INDEX_SYNC_GEN.load(Ordering::SeqCst) != my_gen {
            return;
        }
        let items = load_websites_arc();
        sync_web_vault_index(&cfg_clone, &items);
    });
}

/// Two-phase instant placeholder: persists a lightweight card in <10ms so the user sees
/// immediate confirmation while full HTML probing + local AI cognition runs in the background.
pub fn upsert_placeholder_website(raw_url: &str, user_note: &str) -> Result<SavedWebsite> {
    let norm_url = normalize_url(raw_url)?;
    let domain = extract_domain(&norm_url);
    let origin = origin_of(&norm_url);
    let mut items = load_websites();
    if let Some(existing) = items.iter().find(|i| i.url == norm_url || i.final_url == norm_url) {
        return Ok(existing.clone());
    }
    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let (fb_type, fb_cat) = infer_fallback_type(&domain, &norm_url);
    let placeholder = SavedWebsite {
        id: format!("web_{}", Local::now().timestamp_millis()),
        url: norm_url.clone(),
        final_url: norm_url,
        domain: domain.clone(),
        title: domain.clone(),
        raw_title: domain.clone(),
        site_name: domain.clone(),
        site_type: fb_type.to_string(),
        category: fb_cat.to_string(),
        summary: "已秒存，后台正在抓取全站信息并调用本地 AI 深度认知...".to_string(),
        key_points: Vec::new(),
        tags: vec![domain],
        language: "zh".to_string(),
        user_note: user_note.trim().to_string(),
        favicon_url: if origin.is_empty() { String::new() } else { format!("{origin}/favicon.ico") },
        cover_image: String::new(),
        headings: Vec::new(),
        word_count: 0,
        reading_minutes: 1,
        content_excerpt: String::new(),
        markdown_path: None,
        ai_analyzed: false,
        ai_model: String::new(),
        ai_error: None,
        saved_at: now.clone(),
        updated_at: now,
        site_positioning: String::new(),
        core_features: Vec::new(),
        target_audience: String::new(),
        pricing_model: String::new(),
        use_cases: Vec::new(),
        explored_pages: Vec::new(),
    };
    items.insert(0, placeholder.clone());
    crate::webdav_sync::clear_tombstone(&placeholder.id);
    save_websites(&items)?;
    Ok(placeholder)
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

    let mut intel_lines = Vec::new();
    if !item.site_positioning.trim().is_empty() {
        intel_lines.push(format!("- **这是干嘛的**：{}", item.site_positioning.trim()));
    }
    if !item.target_audience.trim().is_empty() {
        intel_lines.push(format!("- **适合谁用**：{}", item.target_audience.trim()));
    }
    if !item.pricing_model.trim().is_empty() {
        intel_lines.push(format!("- **收费/开源模式**：{}", item.pricing_model.trim()));
    }
    if !item.core_features.is_empty() {
        intel_lines.push(format!("- **核心功能**：{}", item.core_features.join("；")));
    }
    if !item.use_cases.is_empty() {
        intel_lines.push(format!("- **典型使用场景**：{}", item.use_cases.join("；")));
    }
    if !item.explored_pages.is_empty() {
        intel_lines.push(format!("- **多维侦察参考**：{}", item.explored_pages.join(" + ")));
    }
    let intel_section = if intel_lines.is_empty() {
        String::new()
    } else {
        format!("\n## 全站多维认知\n\n{}\n", intel_lines.join("\n"))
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
> 站点类型：`{}` · 分类：`{}` · 预计阅读 `{} 分钟` · 收藏于 `{}`\n\
{}\n\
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
        intel_section,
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

pub(crate) fn sync_web_vault_index(cfg: &AppConfig, items: &[SavedWebsite]) {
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
    let norm_url = normalize_url(raw_url)?;
    let pre_domain = extract_domain(&norm_url);
    on_stage("正在并发抓取当前页与所属网站主页/导航...");
    let (page_res, mut site_ctx) = tokio::join!(
        fetch_and_extract_webpage(&norm_url),
        probe_site_context(&norm_url, &pre_domain)
    );
    let mut page = page_res?;

    let mut items = load_websites();
    // Preserve richer browser-extracted DOM excerpt if static HTTP re-fetch hit an empty SPA shell
    if page.main_text.chars().count() < 120 {
        if let Some(prev) = items
            .iter()
            .find(|i| i.url == page.url || i.final_url == page.final_url)
        {
            if prev.content_excerpt.chars().count() > page.main_text.chars().count() + 40 {
                page.main_text = prev.content_excerpt.clone();
                let (wc, rm) = estimate_reading(&page.main_text);
                page.word_count = wc;
                page.reading_minutes = rm;
            }
        }
    }
    // Merge fingerprints detected from current page URL / title / description / text
    let page_blob = format!(
        "{}\n{}\n{}\n{}",
        page.raw_title, page.description, page.keywords, page.main_text
    );
    for fp in extract_site_fingerprints(&page_blob, &page.final_url) {
        if !site_ctx.tech_fingerprints.contains(&fp) {
            site_ctx.tech_fingerprints.push(fp);
        }
    }
    let existing_cats: Vec<String> = items
        .iter()
        .map(|i| i.category.clone())
        .filter(|c| !c.trim().is_empty())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();

    on_stage(&format!(
        "已提取 {} 字正文并侦察 {}，正在调用本地 AI 深度认知网站...",
        page.word_count,
        site_ctx.explored_pages.join("+")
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
        site_positioning,
        core_features,
        target_audience,
        pricing_model,
        use_cases,
    ) = match analyze_webpage_with_ollama(cfg, &page, &site_ctx, user_note, &existing_cats).await {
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
            let core_features: Vec<String> = ai
                .core_features
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .take(5)
                .collect();
            let use_cases: Vec<String> = ai
                .use_cases
                .into_iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .take(4)
                .collect();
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
                ai.site_positioning.trim().to_string(),
                core_features,
                ai.target_audience.trim().to_string(),
                ai.pricing_model.trim().to_string(),
                use_cases,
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
                site_ctx.homepage_desc.clone(),
                Vec::new(),
                String::new(),
                String::new(),
                Vec::new(),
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
        site_positioning,
        core_features,
        target_audience,
        pricing_model,
        use_cases,
        explored_pages: site_ctx.explored_pages,
    };

    on_stage("正在写入本地智库与 Obsidian 笔记...");
    item.markdown_path = export_website_to_obsidian(cfg, &item);

    if let Some(idx) = existing_idx {
        items[idx] = item.clone();
    } else {
        items.insert(0, item.clone());
    }

    crate::webdav_sync::clear_tombstone(&item.id);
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
    // Evict cached site probe for this origin so explicit re-analysis always re-scans fresh
    let origin = origin_of(&existing.url);
    if !origin.is_empty() {
        if let Ok(mut guard) = site_probe_cache().write() {
            guard.retain(|k, _| !k.starts_with(&origin));
        }
    }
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
    schedule_web_vault_index_sync(cfg);
    Ok(updated)
}

pub fn delete_website(cfg: &AppConfig, id: &str) -> Result<Vec<SavedWebsite>> {
    let mut items = load_websites();
    items.retain(|i| i.id != id);
    crate::webdav_sync::record_tombstone(id);
    save_websites(&items)?;
    schedule_web_vault_index_sync(cfg);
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
    pub nav_items: Vec<String>,
    #[serde(default)]
    pub ui_signals: Vec<String>,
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

    let mut site_ctx = if input.use_ai {
        probe_site_context(&page.final_url, &page.domain).await
    } else {
        SiteContextProbe {
            explored_pages: vec!["当前收藏页".to_string()],
            ..Default::default()
        }
    };
    // Merge live SPA-rendered navigation items & UI signals captured by the browser extension
    for nav in &input.nav_items {
        let t = nav.trim();
        if !t.is_empty() && site_ctx.nav_items.len() < 24 && !site_ctx.nav_items.iter().any(|x| x == t) {
            site_ctx.nav_items.push(t.to_string());
        }
    }
    if !input.ui_signals.is_empty() {
        let sig_line = format!("浏览器渲染界面关键元素：{}", input.ui_signals.join(" / "));
        if !site_ctx.tech_fingerprints.contains(&sig_line) {
            site_ctx.tech_fingerprints.push(sig_line);
        }
    }
    let browser_blob = format!(
        "{}\n{}\n{}\n{}\n{}",
        page.raw_title,
        page.description,
        input.nav_items.join(" "),
        input.ui_signals.join(" "),
        page.main_text
    );
    for fp in extract_site_fingerprints(&browser_blob, &page.final_url) {
        if !site_ctx.tech_fingerprints.contains(&fp) {
            site_ctx.tech_fingerprints.push(fp);
        }
    }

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
        site_positioning,
        core_features,
        target_audience,
        pricing_model,
        use_cases,
    ) = if input.use_ai {
        match analyze_webpage_with_ollama(cfg, &page, &site_ctx, &effective_note, &existing_cats).await {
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
                let core_features: Vec<String> = ai
                    .core_features
                    .into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .take(5)
                    .collect();
                let use_cases: Vec<String> = ai
                    .use_cases
                    .into_iter()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .take(4)
                    .collect();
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
                    ai.site_positioning.trim().to_string(),
                    core_features,
                    ai.target_audience.trim().to_string(),
                    ai.pricing_model.trim().to_string(),
                    use_cases,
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
                    site_ctx.homepage_desc.clone(),
                    Vec::new(),
                    String::new(),
                    String::new(),
                    Vec::new(),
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
            String::new(),
            Vec::new(),
            String::new(),
            String::new(),
            Vec::new(),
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
        site_positioning,
        core_features,
        target_audience,
        pricing_model,
        use_cases,
        explored_pages: site_ctx.explored_pages,
    };

    item.markdown_path = export_website_to_obsidian(cfg, &item);

    if let Some(idx) = existing_idx {
        items[idx] = item.clone();
    } else {
        items.insert(0, item.clone());
    }

    crate::webdav_sync::clear_tombstone(&item.id);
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
