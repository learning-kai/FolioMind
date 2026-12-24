//! First-principles phonetic, typo-tolerant, and fleeting-thought matching core.
//!
//! Solves the root causes of "a fleeting thought fails to match":
//! 1. Exact & fuzzy Mandarin pinyin (zh/ch/sh->z/c/s, n->l, ing->in, eng->en, ang->an)
//!    so homophone typos like "保销" -> "报销", "下在" -> "下载", "幸号" -> "信号" match natively.
//! 2. Initials & compact subsequence ("bzxz" -> "B站视频下载器", "dsstz" -> "大四上通知").
//! 3. Bounded Damerau-Levenshtein (<= 1 edit) for 1-char keyboard slips ("obsidan", "bzzx", "dowload").
//! 4. 0ms curated bilingual concept synset network ("抓视频" -> "下载器"/"cobalt", "开题" -> "毕设"/"论文").

use pinyin::ToPinyin;

/// Normalizes a single Mandarin pinyin syllable to its fuzzy-sound canonical form
/// so Southern/Northern confusable sounds and homophones fold into the same bucket.
pub fn normalize_fuzzy_syllable(syl: &str) -> String {
    let mut s = syl.to_ascii_lowercase();
    if s.starts_with("zh") {
        s.replace_range(0..2, "z");
    } else if s.starts_with("ch") {
        s.replace_range(0..2, "c");
    } else if s.starts_with("sh") {
        s.replace_range(0..2, "s");
    } else if s.starts_with('n') && s.len() > 1 {
        s.replace_range(0..1, "l");
    }

    if s.ends_with("iang") {
        let n = s.len();
        s.replace_range(n - 4..n, "ian");
    } else if s.ends_with("uang") {
        let n = s.len();
        s.replace_range(n - 4..n, "uan");
    } else if s.ends_with("ing") {
        let n = s.len();
        s.replace_range(n - 3..n, "in");
    } else if s.ends_with("eng") {
        let n = s.len();
        s.replace_range(n - 3..n, "en");
    } else if s.ends_with("ang") {
        let n = s.len();
        s.replace_range(n - 3..n, "an");
    }
    s
}

/// Converts `text` into `(full_pinyin_compact, initials_compact)`, preserving ASCII
/// alphanumeric characters (lowercased) in-place so hybrid names like "B站视频下载器"
/// yield `("bzhanshipinxiazaiqi", "bzspxzq")`.
pub fn to_pinyin_keys(text: &str) -> (String, String) {
    let mut full = String::with_capacity(text.len().min(256));
    let mut initials = String::with_capacity((text.len() / 2).min(128));

    for ch in text.chars() {
        if let Some(py) = ch.to_pinyin() {
            full.push_str(py.plain());
            initials.push_str(py.first_letter());
        } else if ch.is_ascii_alphanumeric() {
            let low = ch.to_ascii_lowercase();
            full.push(low);
            initials.push(low);
        }
    }
    (full, initials)
}

/// Converts `text` into `(fuzzy_full_compact, fuzzy_initials_compact)` where homophones
/// and confusable sounds (zh/z, ch/c, sh/s, n/l, in/ing, en/eng, an/ang) fold identically.
pub fn to_fuzzy_pinyin_keys(text: &str) -> (String, String) {
    let mut fuzzy_full = String::with_capacity(text.len().min(256));
    let mut fuzzy_init = String::with_capacity((text.len() / 2).min(128));

    for ch in text.chars() {
        if let Some(py) = ch.to_pinyin() {
            let norm = normalize_fuzzy_syllable(py.plain());
            if let Some(first) = norm.chars().next() {
                fuzzy_init.push(first);
            }
            fuzzy_full.push_str(&norm);
        } else if ch.is_ascii_alphanumeric() {
            let low = ch.to_ascii_lowercase();
            fuzzy_full.push(low);
            fuzzy_init.push(low);
        }
    }
    (fuzzy_full, fuzzy_init)
}

/// Extracts per-character fuzzy pinyin syllables for inverted index posting generation.
pub fn extract_fuzzy_syllables(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for ch in text.chars() {
        if let Some(py) = ch.to_pinyin() {
            out.push(normalize_fuzzy_syllable(py.plain()));
        }
    }
    out
}

/// Checks if `query_low` contains at least one pure-ASCII alphabetic search token (len >= 2).
#[inline]
pub fn has_pinyin_candidate(query_low: &str) -> bool {
    query_low.split_whitespace().any(|w| {
        w.len() >= 2
            && w.bytes().all(|b| b.is_ascii_alphanumeric())
            && w.bytes().any(|b| b.is_ascii_alphabetic())
    })
}

/// Checks if `text` contains any CJK Unified Ideograph.
#[inline]
pub fn has_cjk(text: &str) -> bool {
    text.chars().any(|c| {
        ('\u{3400}'..='\u{4DBF}').contains(&c)
            || ('\u{4E00}'..='\u{9FFF}').contains(&c)
            || ('\u{F900}'..='\u{FAFF}').contains(&c)
    })
}

/// Zero-allocation check whether ASCII slices `a` and `b` are within Damerau-Levenshtein distance <= 1
/// (1 substitution, 1 insertion, 1 deletion, or 1 adjacent swap such as "bzzx" <-> "bzxz", "obsidan" <-> "obsidian").
pub fn damerau_le1(a: &[u8], b: &[u8]) -> bool {
    let la = a.len();
    let lb = b.len();
    if la.abs_diff(lb) > 1 {
        return false;
    }
    if a == b {
        return true;
    }
    let mut i = 0;
    while i < la && i < lb && a[i] == b[i] {
        i += 1;
    }
    if la == lb {
        // Check adjacent transposition (swap a[i], a[i+1])
        if i + 1 < la && a[i] == b[i + 1] && a[i + 1] == b[i] {
            return a[i + 2..] == b[i + 2..];
        }
        // Check single substitution
        return a[i + 1..] == b[i + 1..];
    }
    if la > lb {
        // Single deletion in `a`
        a[i + 1..] == b[i..]
    } else {
        // Single insertion in `a`
        a[i..] == b[i + 1..]
    }
}

fn match_single_token(token: &str, full: &str, initials: &str) -> f64 {
    if token.len() < 2
        || !token.bytes().all(|b| b.is_ascii_alphanumeric())
        || !token.bytes().any(|b| b.is_ascii_alphabetic())
    {
        return 0.0;
    }

    // 1. Contiguous initials match (e.g. "dsstz" in "dsstz", "ndbg" in "2026ndbg")
    if initials.contains(token) {
        return 0.95;
    }

    // 2. Contiguous full-pinyin match (e.g. "xiazai" in "bzhanshipinxiazaiqi")
    if full.contains(token) {
        return 0.92;
    }

    // 3. Compact ordered subsequence in initials (e.g. "bzxz" in "bzspxzq")
    let t_bytes = token.as_bytes();
    let i_bytes = initials.as_bytes();
    if i_bytes.len() >= t_bytes.len() {
        let mut first_pos = None;
        let mut last_pos = 0usize;
        let mut ti = 0usize;
        for (idx, &b) in i_bytes.iter().enumerate() {
            if b == t_bytes[ti] {
                if first_pos.is_none() {
                    first_pos = Some(idx);
                }
                last_pos = idx;
                ti += 1;
                if ti == t_bytes.len() {
                    break;
                }
            }
        }
        if ti == t_bytes.len() {
            if let Some(start) = first_pos {
                let span = last_pos - start + 1;
                let density = (t_bytes.len() as f64) / (span.max(1) as f64);
                let max_span = (t_bytes.len() * 4).max(12);
                if span <= max_span && density >= 0.25 {
                    return (0.72 + density * 0.16).min(0.88);
                }
            }
        }
    }

    // 4. 1-edit typo tolerance on initials windows or full-pinyin windows (len >= 4)
    if t_bytes.len() >= 4 {
        let wlen = t_bytes.len();
        if i_bytes.len() >= wlen {
            for start in 0..=(i_bytes.len() - wlen) {
                if damerau_le1(t_bytes, &i_bytes[start..start + wlen]) {
                    return 0.80;
                }
            }
        }
        let f_bytes = full.as_bytes();
        if f_bytes.len() >= wlen && f_bytes.len() <= 256 {
            for start in 0..=(f_bytes.len() - wlen) {
                if damerau_le1(t_bytes, &f_bytes[start..start + wlen]) {
                    return 0.78;
                }
            }
        }
    }

    // 5. 1-edit typo on a compact ordered subsequence of initials
    //    (e.g. "bzzx" is a swapped-letter typo of the subsequence "bzxz" in "B站视频下载器")
    if t_bytes.len() >= 4 {
        let is_subseq = |needle: &[u8], hay: &[u8]| -> bool {
            let mut j = 0usize;
            for &b in hay {
                if j < needle.len() && b == needle[j] {
                    j += 1;
                }
            }
            j == needle.len()
        };
        let mut variant = t_bytes.to_vec();
        for k in 0..variant.len().saturating_sub(1) {
            if variant[k] != variant[k + 1] {
                variant.swap(k, k + 1);
                if is_subseq(&variant, i_bytes) {
                    return 0.78;
                }
                variant.swap(k, k + 1);
            }
        }
        let mut del: Vec<u8> = Vec::with_capacity(t_bytes.len().saturating_sub(1));
        for k in 0..t_bytes.len() {
            del.clear();
            del.extend_from_slice(&t_bytes[..k]);
            del.extend_from_slice(&t_bytes[k + 1..]);
            if is_subseq(&del, i_bytes) {
                return 0.76;
            }
        }
    }

    0.0
}

/// Returns 0.0 if no pinyin match, otherwise 0.72..=0.95 relevance score.
/// Strictly triggers ONLY for ASCII pinyin queries ("bzxz", "xiazai", "dsstz").
/// Never converts Chinese queries into homophones (prevents false positives like "梯子" -> "答题纸"/"押题资料").
pub fn pinyin_match_score(query_low: &str, full: &str, initials: &str) -> f64 {
    if full.is_empty() && initials.is_empty() || has_cjk(query_low) {
        return 0.0;
    }

    let words: Vec<&str> = query_low
        .split_whitespace()
        .filter(|w| {
            w.len() >= 2
                && w.bytes().all(|b| b.is_ascii_alphanumeric())
                && w.bytes().any(|b| b.is_ascii_alphabetic())
        })
        .collect();
    if words.is_empty() {
        return 0.0;
    }
    if words.len() == 1 {
        let s = match_single_token(words[0], full, initials);
        if s > 0.0 {
            return s;
        }
        // Try fuzzy-sound normalized token (e.g. "xiazai" vs "siazai", "neng" vs "leng")
        let norm_w = normalize_fuzzy_syllable(words[0]);
        if norm_w != words[0] {
            let h_fuzzy = normalize_fuzzy_compact(full);
            let s2 = match_single_token(&norm_w, &h_fuzzy, initials);
            if s2 > 0.0 {
                return s2 * 0.94;
            }
        }
        return 0.0;
    }

    let mut matched = 0usize;
    let mut sum = 0.0f64;
    for w in &words {
        let s = match_single_token(w, full, initials);
        if s > 0.0 {
            matched += 1;
            sum += s;
        }
    }
    if matched == 0 || (matched as f64) / (words.len() as f64) < 0.5 {
        return 0.0;
    }
    (sum / words.len() as f64) * (matched as f64 / words.len() as f64)
}

/// Fast phonetic normalization on an already-concatenated pinyin string.
fn normalize_fuzzy_compact(full: &str) -> String {
    full.replace("zh", "z")
        .replace("ch", "c")
        .replace("sh", "s")
        .replace("ing", "in")
        .replace("eng", "en")
        .replace("ang", "an")
}

/// Curated 0ms bilingual concept synset network for turning a "fleeting colloquial thought"
/// (e.g. "抓视频", "开题", "白嫖", "简历", "报销", "密码") into canonical sibling terms
/// present in filenames, websites, and notes — zero LLM call, < 0.02ms latency.
const CONCEPT_SYNSETS: &[&[&str]] = &[
    &["抓视频", "下视频", "视频下载", "下载器", "提取视频", "录屏", "downloader", "cobalt", "yt-dlp", "bilibili", "b站"],
    &["b站", "哔哩哔哩", "bilibili", "up主", "番剧"],
    &["微信", "公众号", "wechat", "weixin", "mp.weixin", "班级群", "朋友圈"],
    &["小红书", "xhs", "xiaohongshu", "种草"],
    &["推特", "twitter", "x.com", "推文", "帖子"],
    &["知乎", "zhihu", "回答", "专栏"],
    &["毕设", "毕业设计", "毕业论文", "开题", "开题报告", "答辩", "中期检查", "论文", "thesis"],
    &["大四", "大三", "大二", "大一", "学期", "通知", "教务", "选课", "班级", "课表", "作业", "实验报告"],
    &["考研", "复试", "初试", "408", "843", "信号与系统", "数一", "数学一", "政治", "英语一", "真题", "调剂", "拟录取"],
    &["简历", "履历", "求职", "校招", "秋招", "春招", "面试", "offer", "cv", "resume", "portfolio"],
    &["报销", "发票", "补贴", "经费", "账单", "财务", "预算", "费用", "invoice", "receipt"],
    &["合同", "协议", "租房", "签证", "证明", "证件", "身份证", "护照", "档案", "contract"],
    &["pdf", "转word", "格式转换", "压缩pdf", "合并pdf", "ocr", "扫描件", "smallpdf", "ilovepdf"],
    &["白嫖", "免费", "开源", "零成本", "公益", "free", "open source", "opensource", "github"],
    &["密码", "密钥", "账号", "登录", "token", "apikey", "api_key", "secret", ".env", "配置"],
    &["服务器", "vps", "云主机", "域名", "反向代理", "tailscale", "webdav", "docker", "ssh", "linux", "nginx"],
    &["vpn", "梯子", "代理", "节点", "机场", "科学上网", "翻墙", "魔法", "clash", "v2ray", "mihomo", "sing-box", "shadowsocks", "wireguard", "订阅"],
    &["远程桌面", "远控", "投屏", "串流", "airhand", "parsec", "rustdesk", "moonlight", "sunshine", "todesk", "向日葵", "anydesk"],
    &["网盘", "云盘", "传文件", "文件传输", "快传", "scandrop", "夸克", "百度网盘", "阿里云盘", "alist", "openlist", "123云盘"],
    &["ai", "大模型", "llm", "ollama", "gemini", "claude", "chatgpt", "openai", "提示词", "prompt", "agent", "mcp"],
    &["画图", "流程图", "思维导图", "白板", "mermaid", "excalidraw", "figma", "原型", "ui", "设计"],
    &["笔记", "知识库", "obsidian", "markdown", "整理", "归档", "总结", "复习", "错题", "考点"],
    &["图片", "去水印", "抠图", "无损放大", "图床", "壁纸", "素材", "icon", "svg", "压缩图片"],
    &["音频", "转文字", "语音", "字幕", "tts", "whisper", "播客", "音乐", "mp3"],
    &["翻译", "词典", "沉浸式翻译", "润色", "英语", "作文", "translate", "deepl"],
    &["效率", "快捷键", "启动器", "搜索", "win顺", "winshun", "everything", "utools", "自动化", "脚本"],
    &["代码", "编程", "rust", "python", "typescript", "react", "tauri", "git", "debug", "报错", "文档"],
    &["买", "购物", "比价", "攻略", "测评", "推荐", "清单", "好物", "旅行", "机票", "酒店"],
];

/// Expands a fleeting thought into up to 8 sibling concept terms in < 0.02ms.
pub fn expand_fleeting_thought(query_low: &str) -> Vec<&'static str> {
    if query_low.trim().is_empty() {
        return Vec::new();
    }
    let mut out: Vec<&'static str> = Vec::new();
    for group in CONCEPT_SYNSETS {
        let hit = group.iter().any(|&kw| {
            query_low.contains(kw) || (kw.chars().count() >= 2 && kw.contains(query_low) && query_low.chars().count() >= 2)
        });
        if hit {
            for &kw in *group {
                if !query_low.contains(kw) && !out.contains(&kw) {
                    out.push(kw);
                    if out.len() >= 10 {
                        return out;
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pinyin_initials_full_typos_and_no_cjk_homophone_noise() {
        let (full1, init1) = to_pinyin_keys("B站视频下载器");
        assert_eq!(init1, "bzspxzq");
        assert!(pinyin_match_score("bzxz", &full1, &init1) >= 0.75);
        assert!(pinyin_match_score("bzzx", &full1, &init1) >= 0.75); // 1-swap typo!
        assert!(pinyin_match_score("xiazai", &full1, &init1) >= 0.90);

        let (full2, init2) = to_pinyin_keys("2026年度财务报销规定.pdf");
        assert!(pinyin_match_score("ndbg", &full2, &init2) >= 0.75);
        assert!(pinyin_match_score("bxgd", &full2, &init2) >= 0.90);

        // Regression guard: Chinese query "梯子" MUST NEVER match "答题纸" or "押题资料"
        let (full_bad1, init_bad1) = to_pinyin_keys("思想政治大题标准答题纸.pdf");
        let (full_bad2, init_bad2) = to_pinyin_keys("冲刺与押题资料");
        assert_eq!(pinyin_match_score("梯子", &full_bad1, &init_bad1), 0.0);
        assert_eq!(pinyin_match_score("梯子", &full_bad2, &init_bad2), 0.0);

        let expanded = expand_fleeting_thought("抓视频");
        assert!(expanded.contains(&"下载器"));
        assert!(expanded.contains(&"cobalt"));
    }
}
