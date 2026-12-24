use crate::config;
use crate::extractor::truncate_chars;
use crate::fast_index::{FastInvertedIndex, FastInvertedIndexBuilder};
use crate::file_intel;
use crate::models::AppConfig;
use crate::pinyin_match;
use crate::web_clipper;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, Instant};

const INDEX_FILE_NAME: &str = "vector_index.json";
const MAX_CHUNKS_PER_SOURCE: usize = 24;
const MAX_TOTAL_SOURCES: usize = 600;
const CHUNK_TARGET_CHARS: usize = 360;

const EMBED_MODEL_PRIORITY: &[&str] = &[
    "bge-m3",
    "nomic-embed-text",
    "mxbai-embed-large",
    "qwen3-embedding",
    "snowflake-arctic-embed",
    "all-minilm",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParagraphChunk {
    pub chunk_id: String,
    pub source_kind: String, // "file" | "web"
    pub source_id: String,
    pub title: String,
    pub target: String,
    pub badge: String,
    pub para_index: usize,
    #[serde(default)]
    pub heading: String,
    pub snippet: String,
    #[serde(default)]
    pub vector: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VectorIndexFile {
    #[serde(default)]
    pub embedding_model: String,
    #[serde(default)]
    pub source_hashes: HashMap<String, String>,
    #[serde(default)]
    pub chunks: Vec<ParagraphChunk>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ParagraphHit {
    pub source_kind: String,
    pub title: String,
    pub target: String,
    pub badge: String,
    pub para_index: usize,
    pub heading: String,
    pub snippet: String,
    pub score: f32,
    pub matched_terms: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ParagraphSearchResponse {
    pub hits: Vec<ParagraphHit>,
    pub total_chunks: usize,
    pub indexed_sources: usize,
    pub embedding_model: Option<String>,
    pub mode: String, // "semantic+lexical" | "lexical"
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct VectorIndexStats {
    pub total_chunks: usize,
    pub indexed_sources: usize,
    pub newly_indexed_sources: usize,
    pub embedding_model: Option<String>,
    pub elapsed_ms: u64,
}

fn index_path() -> PathBuf {
    config::app_data_dir().join(INDEX_FILE_NAME)
}

struct IndexedVectorStore {
    file: VectorIndexFile,
    inverted: FastInvertedIndex,
    /// Int8 L2-normalized vectors (4x smaller & faster integer dot product than f32).
    q_vecs: Vec<Vec<i8>>,
}

fn quantize_unit_i8(v: &[f32]) -> Vec<i8> {
    if v.is_empty() {
        return Vec::new();
    }
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if norm <= 1e-9 {
        return vec![0; v.len()];
    }
    let scale = 127.0 / norm;
    v.iter()
        .map(|&x| (x * scale).round().clamp(-127.0, 127.0) as i8)
        .collect()
}

#[inline]
fn cosine_i8(a: &[i8], b: &[i8]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot: i32 = 0;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += (x as i32) * (y as i32);
    }
    (dot as f32) / (127.0 * 127.0)
}

fn build_indexed_store(file: VectorIndexFile) -> Arc<IndexedVectorStore> {
    let mut builder = FastInvertedIndexBuilder::with_capacity(file.chunks.len());
    let mut q_vecs = Vec::with_capacity(file.chunks.len());
    for (i, c) in file.chunks.iter().enumerate() {
        if c.heading.is_empty() {
            builder.add_doc(i as u32, &c.title, &c.snippet);
        } else {
            let primary = format!("{} {}", c.title, c.heading);
            builder.add_doc(i as u32, &primary, &c.snippet);
        }
        q_vecs.push(quantize_unit_i8(&c.vector));
    }
    Arc::new(IndexedVectorStore {
        file,
        inverted: builder.build(),
        q_vecs,
    })
}

fn index_cache() -> &'static RwLock<Option<Arc<IndexedVectorStore>>> {
    static CACHE: OnceLock<RwLock<Option<Arc<IndexedVectorStore>>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(None))
}

fn query_vec_cache() -> &'static RwLock<HashMap<String, Vec<i8>>> {
    static CACHE: OnceLock<RwLock<HashMap<String, Vec<i8>>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn index_write_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

/// Evicts the in-memory vector/paragraph & inverted index caches during tray standby so idle RAM stays minimal.
pub fn evict_idle_caches() {
    if let Ok(mut g) = index_cache().write() {
        *g = None;
    }
    if let Ok(mut g) = query_vec_cache().write() {
        g.clear();
        g.shrink_to_fit();
    }
}

/// Zero-copy Arc loader for hot-path paragraph queries (0 bytes cloned per search).
fn load_store() -> Arc<IndexedVectorStore> {
    if let Ok(g) = index_cache().read() {
        if let Some(ref cached) = *g {
            return Arc::clone(cached);
        }
    }
    let path = index_path();
    let loaded = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<VectorIndexFile>(&raw).ok())
        .unwrap_or_default();
    let store = build_indexed_store(loaded);
    if let Ok(mut g) = index_cache().write() {
        *g = Some(Arc::clone(&store));
    }
    store
}

fn load_index() -> VectorIndexFile {
    load_store().file.clone()
}

fn save_index_locked(idx: &VectorIndexFile) -> Result<()> {
    let path = index_path();
    let bytes = serde_json::to_vec(idx)?;
    config::atomic_write_bytes(&path, &bytes)?;
    let store = build_indexed_store(idx.clone());
    if let Ok(mut g) = index_cache().write() {
        *g = Some(store);
    }
    Ok(())
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF)
}

/// Extracts CJK-aware search terms: preserves ASCII words/numbers and decomposes
/// contiguous CJK sequences >= 3 chars into overlapping 2-char bigrams so queries like
/// "B站下载" cleanly match "B站视频下载器" without requiring spaces.
pub fn extract_fuzzy_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    fn push_term(terms: &mut Vec<String>, seen: &mut HashSet<String>, t: String) {
        if !t.is_empty() && seen.insert(t.clone()) {
            terms.push(t);
        }
    }

    let q_low = query.trim().to_lowercase();
    if q_low.is_empty() {
        return terms;
    }

    for raw_tok in q_low.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '，' | ',' | '。' | '.' | '？' | '?' | '！' | '!' | '、' | '/' | '\\' | ':' | '：' | ';' | '；' | '(' | ')' | '（' | '）' | '[' | ']' | '【' | '】'
            )
    }) {
        if raw_tok.is_empty() {
            continue;
        }
        // Split mixed ASCII + CJK runs (e.g. "b站下载" -> "b", "站下载" + combined "b站")
        let chars: Vec<char> = raw_tok.chars().collect();
        let mut i = 0;
        let mut runs: Vec<(bool, String)> = Vec::new();
        while i < chars.len() {
            let cjk = is_cjk(chars[i]);
            let start = i;
            while i < chars.len() && is_cjk(chars[i]) == cjk {
                i += 1;
            }
            let seg: String = chars[start..i].iter().collect();
            runs.push((cjk, seg));
        }

        // Preserve short adjacent ASCII+CJK combos like "b站"
        for w in runs.windows(2) {
            if !w[0].0 && w[1].0 && w[0].1.len() <= 3 {
                let first_cjk = w[1].1.chars().next().unwrap_or_default();
                push_term(&mut terms, &mut seen, format!("{}{}", w[0].1, first_cjk));
            }
        }

        for (cjk, seg) in runs {
            if !cjk {
                if seg.len() >= 2 {
                    push_term(&mut terms, &mut seen, seg);
                }
            } else {
                let c_chars: Vec<char> = seg.chars().collect();
                if c_chars.len() <= 2 {
                    if c_chars.len() == 2 || terms.is_empty() {
                        push_term(&mut terms, &mut seen, seg);
                    }
                } else {
                    for win in c_chars.windows(2) {
                        push_term(&mut terms, &mut seen, win.iter().collect());
                    }
                }
            }
        }
    }

    if terms.is_empty() {
        push_term(&mut terms, &mut seen, q_low);
    }
    terms
}

/// Computes a 0.0..=1.0 CJK-aware fuzzy lexical match score and returns matched terms.
pub fn fuzzy_lexical_score(query: &str, haystack: &str) -> (f32, Vec<String>) {
    let q_low = query.trim().to_lowercase();
    if q_low.is_empty() || haystack.is_empty() {
        return (0.0, Vec::new());
    }
    let hay_low = haystack.to_lowercase();
    if hay_low.contains(&q_low) {
        return (1.0, vec![query.trim().to_string()]);
    }
    let terms = extract_fuzzy_terms(&q_low);
    if terms.is_empty() {
        return (0.0, Vec::new());
    }
    let mut matched = Vec::new();
    for t in &terms {
        if hay_low.contains(t.as_str()) {
            matched.push(t.clone());
        }
    }
    if matched.is_empty() {
        // 1. Pinyin full/initials/homophone fallback (covers both ASCII pinyin & CJK homophones like 保销->报销)
        if pinyin_match::has_pinyin_candidate(&q_low) || pinyin_match::has_cjk(&q_low) {
            let (py_full, py_init) = pinyin_match::to_pinyin_keys(haystack);
            let py_score = pinyin_match::pinyin_match_score(&q_low, &py_full, &py_init) as f32;
            if py_score > 0.0 {
                return ((py_score * 0.90).min(0.90), vec![q_low]);
            }
        }
        // 2. 0ms fleeting-thought concept synset fallback (e.g. 抓视频 -> 下载器 / cobalt)
        for sibling in pinyin_match::expand_fleeting_thought(&q_low) {
            if hay_low.contains(sibling) {
                return (0.72, vec![sibling.to_string()]);
            }
        }
        return (0.0, matched);
    }
    let coverage = (matched.len() as f32) / (terms.len() as f32);
    // Boost when multiple distinct terms match in the same passage
    let bonus = if matched.len() >= 2 { 0.13 } else { 0.0 };
    ((coverage * 0.88 + bonus).min(0.96), matched)
}

/// Splits long text into numbered paragraph chunks (~220–420 chars) preserving heading context.
pub fn chunk_text_paragraphs(text: &str) -> Vec<(usize, String, String)> {
    let mut results: Vec<(usize, String, String)> = Vec::new();
    let mut current_heading = String::new();
    let mut buf = String::new();
    let mut para_idx: usize = 0;

    let flush = |buf: &mut String,
                 heading: &str,
                 para_idx: &mut usize,
                 results: &mut Vec<(usize, String, String)>| {
        let trimmed = buf.trim();
        if trimmed.chars().count() >= 18 {
            *para_idx += 1;
            results.push((
                *para_idx,
                heading.to_string(),
                truncate_chars(trimmed, 480),
            ));
        }
        buf.clear();
    };

    for raw_line in text.replace('\r', "").lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            if buf.chars().count() >= 120 {
                flush(&mut buf, &current_heading, &mut para_idx, &mut results);
                if results.len() >= MAX_CHUNKS_PER_SOURCE {
                    break;
                }
            }
            continue;
        }
        if line.starts_with('#') {
            if !buf.is_empty() {
                flush(&mut buf, &current_heading, &mut para_idx, &mut results);
                if results.len() >= MAX_CHUNKS_PER_SOURCE {
                    break;
                }
            }
            current_heading = line.trim_start_matches('#').trim().to_string();
            continue;
        }
        if !buf.is_empty() {
            buf.push('\n');
        }
        buf.push_str(line);
        if buf.chars().count() >= CHUNK_TARGET_CHARS {
            flush(&mut buf, &current_heading, &mut para_idx, &mut results);
            if results.len() >= MAX_CHUNKS_PER_SOURCE {
                break;
            }
        }
    }
    if !buf.is_empty() && results.len() < MAX_CHUNKS_PER_SOURCE {
        flush(&mut buf, &current_heading, &mut para_idx, &mut results);
    }
    results
}

fn quick_hash(s: &str) -> String {
    // Fast FNV-1a 64-bit hash for incremental change detection (zero extra crate)
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}:{}", s.len())
}

fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom <= 1e-8 {
        0.0
    } else {
        (dot / denom).clamp(0.0, 1.0)
    }
}

/// Auto-detects the best locally installed Ollama embedding model (if any).
pub async fn detect_embedding_model(ollama_url: &str) -> Option<String> {
    let status = crate::ollama::check_status(ollama_url).await;
    if !status.reachable || status.models.is_empty() {
        return None;
    }
    for pref in EMBED_MODEL_PRIORITY {
        if let Some(found) = status
            .models
            .iter()
            .find(|m| m.to_lowercase().contains(pref))
        {
            return Some(found.clone());
        }
    }
    status
        .models
        .iter()
        .find(|m| m.to_lowercase().contains("embed"))
        .cloned()
}

async fn embed_batch_ollama(
    ollama_url: &str,
    model: &str,
    inputs: &[String],
) -> Option<Vec<Vec<f32>>> {
    if inputs.is_empty() {
        return Some(Vec::new());
    }
    let client = config::shared_http_client();
    let base = ollama_url.trim_end_matches('/');

    // 1. Try modern Ollama batch `/api/embed`
    let url = format!("{base}/api/embed");
    if let Ok(resp) = client
        .post(&url)
        .timeout(Duration::from_secs(25))
        .json(&json!({ "model": model, "input": inputs }))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(val) = resp.json::<serde_json::Value>().await {
                if let Some(arr) = val.get("embeddings").and_then(|v| v.as_array()) {
                    let mut out = Vec::with_capacity(arr.len());
                    for row in arr {
                        let vec_f32: Vec<f32> = row
                            .as_array()
                            .map(|nums| {
                                nums.iter()
                                    .filter_map(|n| n.as_f64().map(|x| x as f32))
                                    .collect()
                            })
                            .unwrap_or_default();
                        out.push(vec_f32);
                    }
                    if out.len() == inputs.len() && out.iter().all(|v| !v.is_empty()) {
                        return Some(out);
                    }
                }
            }
        }
    }

    // 2. Fallback to legacy single-prompt `/api/embeddings`
    let legacy_url = format!("{base}/api/embeddings");
    let mut out = Vec::with_capacity(inputs.len());
    for text in inputs {
        let resp = client
            .post(&legacy_url)
            .timeout(Duration::from_secs(12))
            .json(&json!({ "model": model, "prompt": text }))
            .send()
            .await
            .ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let val = resp.json::<serde_json::Value>().await.ok()?;
        let vec_f32: Vec<f32> = val
            .get("embedding")
            .and_then(|v| v.as_array())
            .map(|nums| {
                nums.iter()
                    .filter_map(|n| n.as_f64().map(|x| x as f32))
                    .collect()
            })
            .unwrap_or_default();
        if vec_f32.is_empty() {
            return None;
        }
        out.push(vec_f32);
    }
    Some(out)
}

struct PendingSource {
    source_kind: String,
    source_id: String,
    title: String,
    target: String,
    badge: String,
    full_text: String,
    hash: String,
}

fn collect_indexable_sources(cfg: &AppConfig) -> Vec<PendingSource> {
    let mut sources = Vec::new();

    // 1. All saved websites (summaries + key points + extracted full excerpts + user notes)
    let sites = web_clipper::load_websites_arc();
    for s in sites.iter().take(MAX_TOTAL_SOURCES / 2) {
        let mut body = String::new();
        if !s.site_positioning.trim().is_empty() {
            body.push_str(&format!("定位：{}\n\n", s.site_positioning.trim()));
        }
        if !s.summary.trim().is_empty() {
            body.push_str(&format!("摘要：{}\n\n", s.summary.trim()));
        }
        if !s.key_points.is_empty() {
            body.push_str(&format!("核心要点：{}\n\n", s.key_points.join("；")));
        }
        if !s.core_features.is_empty() {
            body.push_str(&format!("核心功能：{}\n\n", s.core_features.join("；")));
        }
        if !s.user_note.trim().is_empty() {
            body.push_str(&format!("个人备注：{}\n\n", s.user_note.trim()));
        }
        if !s.content_excerpt.trim().is_empty() {
            body.push_str(&s.content_excerpt);
        }
        if body.trim().is_empty() {
            continue;
        }
        let target = if !s.final_url.is_empty() {
            s.final_url.clone()
        } else {
            s.url.clone()
        };
        let hash = quick_hash(&format!("{}\n{}", s.title, body));
        sources.push(PendingSource {
            source_kind: "web".to_string(),
            source_id: format!("web:{}", s.id),
            title: s.title.clone(),
            target,
            badge: if !s.category.is_empty() {
                s.category.clone()
            } else {
                "网页智库".to_string()
            },
            full_text: body,
            hash,
        });
    }

    // 2. Indexed local files (read full text for Markdown/TXT or use AI summary + key_points + content_snippet)
    let kb_entries = file_intel::load_knowledge_entries_snapshot();
    for entry in kb_entries.into_iter().take(MAX_TOTAL_SOURCES / 2) {
        let p = Path::new(&entry.path);
        let file_name = p
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| entry.src_name.clone());
        let mut body = String::new();
        if !entry.summary.trim().is_empty() {
            body.push_str(&format!("文档简述：{}\n\n", entry.summary.trim()));
        }
        if !entry.key_points.is_empty() {
            body.push_str(&format!("核心要点：{}\n\n", entry.key_points.join("；")));
        }
        if !entry.tags.is_empty() {
            body.push_str(&format!("关键词：{}\n\n", entry.tags.join("、")));
        }
        let mut loaded_full = false;
        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
            let ext_l = ext.to_lowercase();
            if matches!(ext_l.as_str(), "md" | "txt" | "markdown" | "rst") {
                if let Ok(raw) = fs::read_to_string(p) {
                    body.push_str(&truncate_chars(&raw, 12000));
                    loaded_full = true;
                }
            }
        }
        if !loaded_full && !entry.content_snippet.trim().is_empty() {
            body.push_str(&entry.content_snippet);
        }
        if body.trim().is_empty() {
            continue;
        }
        let hash = quick_hash(&format!("{}\n{}", file_name, body));
        sources.push(PendingSource {
            source_kind: "file".to_string(),
            source_id: format!("file:{}", entry.path),
            title: file_name,
            target: entry.path,
            badge: if !entry.doc_type.is_empty() {
                entry.doc_type
            } else {
                "本地文档".to_string()
            },
            full_text: body,
            hash,
        });
    }

    let _ = cfg;
    sources
}

/// Incrementally builds/updates the paragraph-level vector & lexical index.
/// Automatically uses local Ollama embedding model if available, otherwise builds
/// zero-dependency paragraph chunks so pinpoint search works immediately.
pub async fn rebuild_incremental_index(cfg: &AppConfig) -> Result<VectorIndexStats> {
    let t0 = Instant::now();
    let embed_model = detect_embedding_model(&cfg.ollama_url).await;
    let model_name = embed_model.clone().unwrap_or_default();

    let sources = {
        let cfg_c = cfg.clone();
        tokio::task::spawn_blocking(move || collect_indexable_sources(&cfg_c))
            .await
            .unwrap_or_default()
    };

    let mut current = load_index();
    let model_changed = current.embedding_model != model_name && !model_name.is_empty();
    if model_changed {
        current.chunks.clear();
        current.source_hashes.clear();
        current.embedding_model = model_name.clone();
    }

    let active_ids: HashSet<String> = sources.iter().map(|s| s.source_id.clone()).collect();
    current.chunks.retain(|c| active_ids.contains(&c.source_id));
    current.source_hashes.retain(|k, _| active_ids.contains(k));

    let mut newly_indexed_sources = 0usize;
    let mut new_chunks_all: Vec<ParagraphChunk> = Vec::new();
    let mut updated_hashes: Vec<(String, String)> = Vec::new();
    let mut dirty_source_ids: HashSet<String> = HashSet::new();

    for src in sources {
        let unchanged = current
            .source_hashes
            .get(&src.source_id)
            .map(|h| h == &src.hash)
            .unwrap_or(false);
        if unchanged {
            continue;
        }
        newly_indexed_sources += 1;
        dirty_source_ids.insert(src.source_id.clone());
        let paras = chunk_text_paragraphs(&src.full_text);
        if paras.is_empty() {
            // Keep at least 1 chunk for short notes/cards
            new_chunks_all.push(ParagraphChunk {
                chunk_id: format!("{}#1", src.source_id),
                source_kind: src.source_kind,
                source_id: src.source_id.clone(),
                title: src.title,
                target: src.target,
                badge: src.badge,
                para_index: 1,
                heading: String::new(),
                snippet: truncate_chars(&src.full_text, 480),
                vector: Vec::new(),
            });
        } else {
            for (para_idx, heading, snippet) in paras {
                new_chunks_all.push(ParagraphChunk {
                    chunk_id: format!("{}#{para_idx}", src.source_id),
                    source_kind: src.source_kind.clone(),
                    source_id: src.source_id.clone(),
                    title: src.title.clone(),
                    target: src.target.clone(),
                    badge: src.badge.clone(),
                    para_index: para_idx,
                    heading,
                    snippet,
                    vector: Vec::new(),
                });
            }
        }
        updated_hashes.push((src.source_id, src.hash));
    }

    // Batch-embed new chunks in groups of 16 if a local Ollama embedding model is installed
    if let Some(ref em) = embed_model {
        for batch in new_chunks_all.chunks_mut(16) {
            let texts: Vec<String> = batch
                .iter()
                .map(|c| {
                    if c.heading.is_empty() {
                        format!("{}：{}", c.title, c.snippet)
                    } else {
                        format!("{} - {}：{}", c.title, c.heading, c.snippet)
                    }
                })
                .collect();
            if let Some(vecs) = embed_batch_ollama(&cfg.ollama_url, em, &texts).await {
                for (chunk, vec) in batch.iter_mut().zip(vecs.into_iter()) {
                    chunk.vector = vec;
                }
            }
        }
    }

    {
        let _guard = index_write_lock().lock().unwrap_or_else(|e| e.into_inner());
        current.chunks.retain(|c| !dirty_source_ids.contains(&c.source_id));
        current.chunks.extend(new_chunks_all);
        for (sid, h) in updated_hashes {
            current.source_hashes.insert(sid, h);
        }
        current.embedding_model = model_name;
        save_index_locked(&current)?;
    }

    Ok(VectorIndexStats {
        total_chunks: current.chunks.len(),
        indexed_sources: current.source_hashes.len(),
        newly_indexed_sources,
        embedding_model: embed_model,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    })
}

/// Hybrid Paragraph Search: combines local Ollama semantic embeddings (when available)
/// with CJK bigram fuzzy matching to pinpoint the exact matching passage inside long articles/files.
pub async fn search_paragraphs(
    cfg: &AppConfig,
    query: &str,
    limit: usize,
) -> Result<ParagraphSearchResponse> {
    let t0 = Instant::now();
    let q = query.trim();
    if q.is_empty() {
        return Ok(ParagraphSearchResponse {
            hits: Vec::new(),
            total_chunks: 0,
            indexed_sources: 0,
            embedding_model: None,
            mode: "lexical".to_string(),
            elapsed_ms: 0,
        });
    }

    let mut store = load_store();
    // Auto-bootstrap lightweight paragraph index on first query if empty
    if store.file.chunks.is_empty() {
        let _ = rebuild_incremental_index(cfg).await;
        store = load_store();
    }
    let idx = &store.file;

    let has_vectors =
        !idx.embedding_model.is_empty() && store.q_vecs.iter().any(|v| !v.is_empty());
    let query_qvec: Option<Vec<i8>> = if has_vectors {
        let cache_key = format!("{}::{}", idx.embedding_model, q.to_lowercase());
        let cached = query_vec_cache()
            .read()
            .ok()
            .and_then(|g| g.get(&cache_key).cloned());
        if let Some(v) = cached {
            Some(v)
        } else {
            let fetched = embed_batch_ollama(&cfg.ollama_url, &idx.embedding_model, &[q.to_string()])
                .await
                .and_then(|mut v| v.pop())
                .map(|v| quantize_unit_i8(&v));
            if let Some(ref qv) = fetched {
                if let Ok(mut g) = query_vec_cache().write() {
                    if g.len() >= 64 {
                        g.clear();
                    }
                    g.insert(cache_key, qv.clone());
                }
            }
            fetched
        }
    } else {
        None
    };

    // Stage 1: O(Q * avg_posting) Inverted Index candidate pruning (< 0.5ms even on 10k+ chunks)
    let mut candidate_ids: Vec<usize> = if idx.chunks.len() > 80 {
        let mut set: HashSet<usize> = store
            .inverted
            .query_candidates(q, 80)
            .into_iter()
            .map(|(id, _)| id as usize)
            .collect();
        // When semantic vectors are active, also fuse top-40 Int8 cosine candidates
        if let Some(ref qv) = query_qvec {
            let mut sem_top: Vec<(usize, f32)> = store
                .q_vecs
                .iter()
                .enumerate()
                .filter(|(_, cv)| !cv.is_empty())
                .map(|(i, cv)| (i, cosine_i8(qv, cv)))
                .filter(|(_, s)| *s >= 0.34)
                .collect();
            if sem_top.len() > 40 {
                sem_top.select_nth_unstable_by(40, |a, b| {
                    b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal)
                });
                sem_top.truncate(40);
            }
            for (i, _) in sem_top {
                set.insert(i);
            }
        }
        set.into_iter().collect()
    } else {
        (0..idx.chunks.len()).collect()
    };
    candidate_ids.sort_unstable();

    // Stage 2: Exact precision scoring ONLY on the pruned candidates
    let mut scored: Vec<(f32, ParagraphHit)> = Vec::with_capacity(candidate_ids.len());
    for i in candidate_ids {
        let c = &idx.chunks[i];
        let hay = format!("{} {} {}", c.title, c.heading, c.snippet);
        let (lex_score, matched_terms) = fuzzy_lexical_score(q, &hay);
        let sem_score = match (&query_qvec, store.q_vecs.get(i)) {
            (Some(qv), Some(cv)) if !cv.is_empty() => cosine_i8(qv, cv),
            _ => 0.0,
        };

        let final_score = if query_qvec.is_some() && !c.vector.is_empty() {
            (sem_score * 0.65 + lex_score * 0.35).max(lex_score * 0.92)
        } else {
            lex_score
        };

        let threshold = if query_qvec.is_some() { 0.36 } else { 0.28 };
        if final_score >= threshold {
            scored.push((
                final_score,
                ParagraphHit {
                    source_kind: c.source_kind.clone(),
                    title: c.title.clone(),
                    target: c.target.clone(),
                    badge: c.badge.clone(),
                    para_index: c.para_index,
                    heading: c.heading.clone(),
                    snippet: c.snippet.clone(),
                    score: (final_score * 100.0).round() / 100.0,
                    matched_terms,
                },
            ));
        }
    }

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let hits: Vec<ParagraphHit> = scored.into_iter().take(limit.max(1)).map(|(_, h)| h).collect();

    Ok(ParagraphSearchResponse {
        hits,
        total_chunks: idx.chunks.len(),
        indexed_sources: idx.source_hashes.len(),
        embedding_model: if idx.embedding_model.is_empty() {
            None
        } else {
            Some(idx.embedding_model.clone())
        },
        mode: if query_qvec.is_some() {
            "semantic+lexical".to_string()
        } else {
            "lexical".to_string()
        },
        elapsed_ms: t0.elapsed().as_millis() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cjk_fuzzy_matcher_finds_bili_downloader_without_spaces() {
        let (score, terms) = fuzzy_lexical_score("B站下载", "Cobalt · 免费无广告 B站视频下载器与音频提取工具");
        assert!(score >= 0.7, "expected high fuzzy score, got {score} ({terms:?})");

        let (score2, _) = fuzzy_lexical_score("大四上通知", "大四上学期班级毕业设计开题通知.docx");
        assert!(score2 >= 0.55, "expected semester notice match, got {score2}");

        let (unrelated, _) = fuzzy_lexical_score("B站下载", "考研数学一高等数学积分公式手册");
        assert!(unrelated < 0.2, "unrelated should score near 0, got {unrelated}");
    }

    #[test]
    fn test_paragraph_chunking_and_pinpoint_match() {
        let doc = "# 缓存架构\n\n第一段介绍系统整体拓扑与微服务拆分原则，包含网关路由和负载均衡的基本配置方法。\n\n## 缓存击穿与互斥锁\n\n当某个热点 Key 在高并发场景下突然过期，大量请求会瞬间打到数据库。常见解法是使用 Redis 分布式互斥锁（SET NX EX）配合双重检查，只放行一个线程回源重建缓存。\n\n## 监控告警\n\n最后一段说明 Prometheus 指标采集与 Grafana 面板配置流程。";
        let chunks = chunk_text_paragraphs(doc);
        assert!(chunks.len() >= 2);
        let best = chunks
            .iter()
            .max_by(|a, b| {
                let sa = fuzzy_lexical_score("缓存击穿互斥锁", &format!("{} {}", a.1, a.2)).0;
                let sb = fuzzy_lexical_score("缓存击穿互斥锁", &format!("{} {}", b.1, b.2)).0;
                sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap();
        assert!(best.2.contains("互斥锁"));
        assert_eq!(best.1, "缓存击穿与互斥锁");
    }
}
