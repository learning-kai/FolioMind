use crate::atlas;
use crate::config;
use crate::file_intel;
use crate::models::KnowledgeEntry;
use crate::organizer;
use anyhow::{Context, Result};
use chrono::Local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExposedToolSpec {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedMcpClient {
    pub id: String,
    pub label: String,
    pub config_path: String,
    pub exists: bool,
    pub registered: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SelfMcpInfo {
    pub exe_path: String,
    pub args: Vec<String>,
    pub json_snippet: String,
    pub tools: Vec<ExposedToolSpec>,
    pub clients: Vec<DetectedMcpClient>,
}

pub fn exposed_tools() -> Vec<ExposedToolSpec> {
    vec![
        ExposedToolSpec {
            name: "foliomind_status".into(),
            description: "Get FolioMind two-pillar vault stats (Cloud Sync files, Local Projects count, pending Inbox items, AI indexed entries, and active Ollama models).".into(),
            input_schema: json!({"type": "object", "properties": {}}),
        },
        ExposedToolSpec {
            name: "foliomind_list_inbox".into(),
            description: "List all pending files and folders currently waiting inside the FolioMind Inbox drop-zone.".into(),
            input_schema: json!({"type": "object", "properties": {}}),
        },
        ExposedToolSpec {
            name: "foliomind_dispatch_to_inbox".into(),
            description: "Safely send one or more local file/folder paths into the FolioMind Inbox (automatically copies protected WeChat/QQ/Obsidian sources so original links never break).".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "paths": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Absolute local file or folder paths to dispatch into the Inbox"
                    }
                },
                "required": ["paths"]
            }),
        },
        ExposedToolSpec {
            name: "foliomind_organize_now".into(),
            description: "Run FolioMind v3.0 Chief-of-Staff deep-thinking organizer immediately on all pending Inbox items (global SHA-256 dedup + multimodal extraction + local 27B ownership & folder DNA reasoning + Obsidian Atlas sync).".into(),
            input_schema: json!({"type": "object", "properties": {}}),
        },
        ExposedToolSpec {
            name: "foliomind_search_history".into(),
            description: "Search previously archived files by keyword across filenames, destination paths, AI summaries, and tags.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional search keyword (leave empty for most recent records)" },
                    "limit": { "type": "integer", "description": "Maximum number of results to return (default 20)" }
                }
            }),
        },
        ExposedToolSpec {
            name: "foliomind_undo_batch".into(),
            description: "Safely undo the most recent (or specified) organizing batch into the anti-regrab staging folder, and optionally save a permanent correction rule to AI memory.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "batch_id": { "type": "string", "description": "Optional batch_id to revert (defaults to latest batch)" },
                    "reason": { "type": "string", "description": "Optional correction rule to append permanently into 00_整理规则与记忆.md" }
                }
            }),
        },
        ExposedToolSpec {
            name: "foliomind_get_rules".into(),
            description: "Read the user's personal identity profile, classification rules, and permanent AI correction memory (00_整理规则与记忆.md).".into(),
            input_schema: json!({"type": "object", "properties": {}}),
        },
        ExposedToolSpec {
            name: "foliomind_append_rule".into(),
            description: "Append a new permanent classification rule or preference into the user's 00_整理规则与记忆.md file.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "rule": { "type": "string", "description": "Plain-language classification rule to remember permanently" }
                },
                "required": ["rule"]
            }),
        },
        ExposedToolSpec {
            name: "foliomind_sync_obsidian_atlas".into(),
            description: "Rebuild the living Obsidian Personal File Knowledge Atlas notes, AI activity feed, and visual .canvas board immediately.".into(),
            input_schema: json!({"type": "object", "properties": {}}),
        },
        ExposedToolSpec {
            name: "foliomind_sync_bookmarks".into(),
            description: "Sync and deduplicate Edge & Chrome browser bookmarks into the configured Markdown knowledge file.".into(),
            input_schema: json!({"type": "object", "properties": {}}),
        },
        ExposedToolSpec {
            name: "foliomind_smart_find".into(),
            description: "AI-powered semantic & multi-signal search across local files (Cloud Sync, Local Projects, Inbox) and Saved Websites (网页智库). Supports local Ollama intent expansion, synonym recall, semantic reranking with per-hit reasons, synthesized AI answers, Folder DNA, document briefs, and deep text peeking.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Natural-language question, topic, or keywords to search" },
                    "root_dir": { "type": "string", "description": "Optional custom directory to restrict file search" },
                    "use_ai_semantic": { "type": "boolean", "description": "If true (default), uses local Ollama for query intent expansion, semantic reranking, per-hit reasons, and synthesized answer (gracefully degrades if Ollama is offline)" },
                    "include_websites": { "type": "boolean", "description": "If true (default), also searches FolioMind Saved Websites (网页智库) alongside local files" },
                    "deep_content_scan": { "type": "boolean", "description": "If true (default), peeks inside unindexed PDF/Word/PPT/Excel/Markdown/code files when filename/index has no match" },
                    "auto_brief_unindexed": { "type": "boolean", "description": "If true, automatically calls local AI to generate briefs for top unindexed matched files" },
                    "limit": { "type": "integer", "description": "Maximum file results to return (default 20, max 60)" }
                },
                "required": ["query"]
            }),
        },
        ExposedToolSpec {
            name: "foliomind_inspect_file".into(),
            description: "Intelligently read and recognize a local document's content (PDF, Word, PPT, Excel, Markdown, code, ZIP, images), generate a structured Chinese brief, key points, tags, entities, and Folder DNA, save to the knowledge index, and refresh the folder's WinShun-friendly 00_目录DNA与文件简述.md sidecar.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Absolute path of the local file to inspect" },
                    "force_refresh": { "type": "boolean", "description": "Force re-analysis even if cached brief is up-to-date (default false)" },
                    "write_sidecar": { "type": "boolean", "description": "Refresh the folder's 00_目录DNA与文件简述.md sidecar for WinShun/Obsidian search (default true)" }
                },
                "required": ["path"]
            }),
        },
        ExposedToolSpec {
            name: "foliomind_get_folder_dna".into(),
            description: "Inspect any local folder's semantic Folder DNA (relative vault position, file composition, subfolders) along with cached AI briefs and tags for every file inside.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Absolute path of the folder (defaults to sync_root if omitted)" },
                    "max_depth": { "type": "integer", "description": "Directory traversal depth (1-4, default 2)" },
                    "include_briefs": { "type": "boolean", "description": "Include cached AI file briefs and tags (default true)" }
                }
            }),
        },
        ExposedToolSpec {
            name: "foliomind_index_vault_briefs".into(),
            description: "Incrementally scan a directory or both vaults, generate AI content briefs for unindexed/modified documents, and write per-folder 00_目录DNA与文件简述.md sidecars plus global index so WinShun, Everything, Obsidian, and MCP can locate files by content.".into(),
            input_schema: json!({
                "type": "object",
                "properties": {
                    "root_dir": { "type": "string", "description": "Optional specific directory to index (defaults to sync_root + projects_root)" },
                    "max_files": { "type": "integer", "description": "Maximum new/modified files to AI-analyze in this batch (default 25, max 200)" },
                    "write_sidecars": { "type": "boolean", "description": "Write 00_目录DNA与文件简述.md inside each scanned folder (default true)" }
                }
            }),
        },
    ]
}

fn check_registered(path: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let clean = raw.trim_start_matches('\u{feff}');
    serde_json::from_str::<Value>(clean)
        .ok()
        .and_then(|v| v.get("mcpServers").and_then(|m| m.get("foliomind")).map(|_| true))
        .unwrap_or(false)
}

pub fn detect_mcp_clients() -> Vec<DetectedMcpClient> {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let appdata = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));

    let specs = [
        (
            "antigravity",
            "Google Antigravity",
            home.join(".gemini").join("config").join("mcp_config.json"),
        ),
        (
            "claude",
            "Claude Desktop",
            appdata.join("Claude").join("claude_desktop_config.json"),
        ),
        (
            "cursor",
            "Cursor IDE",
            home.join(".cursor").join("mcp.json"),
        ),
    ];

    specs
        .into_iter()
        .map(|(id, label, path)| DetectedMcpClient {
            id: id.to_string(),
            label: label.to_string(),
            exists: path.exists(),
            registered: check_registered(&path),
            config_path: path.to_string_lossy().to_string(),
        })
        .collect()
}

pub fn get_self_mcp_info() -> SelfMcpInfo {
    let exe_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "FolioMind.exe".to_string());
    let snippet_val = json!({
        "mcpServers": {
            "foliomind": {
                "command": &exe_path,
                "args": ["--mcp"]
            }
        }
    });
    SelfMcpInfo {
        exe_path,
        args: vec!["--mcp".to_string()],
        json_snippet: serde_json::to_string_pretty(&snippet_val).unwrap_or_default(),
        tools: exposed_tools(),
        clients: detect_mcp_clients(),
    }
}

/// One-click register FolioMind (`--mcp`) into an external AI client's `mcpServers` config file!
pub fn register_into_client(client_id: &str) -> Result<String> {
    let clients = detect_mcp_clients();
    let target = clients
        .into_iter()
        .find(|c| c.id == client_id)
        .context("未知的客户端类型")?;

    let path = PathBuf::from(&target.config_path);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }

    let mut root: Value = if path.exists() {
        let raw = fs::read_to_string(&path)?;
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_else(|_| json!({}))
    } else {
        json!({})
    };

    if !root.is_object() {
        root = json!({});
    }
    let map = root.as_object_mut().unwrap();
    if !map.get("mcpServers").map(|v| v.is_object()).unwrap_or(false) {
        map.insert("mcpServers".to_string(), json!({}));
    }

    let exe_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|_| "FolioMind.exe".to_string());

    map.get_mut("mcpServers")
        .and_then(|v| v.as_object_mut())
        .unwrap()
        .insert(
            "foliomind".to_string(),
            json!({
                "command": exe_path,
                "args": ["--mcp"]
            }),
        );

    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(&root)? + "\n")?;
    fs::rename(&tmp, &path)?;
    Ok(target.config_path)
}

async fn dispatch_tool_call(name: &str, args: &Value) -> Result<String> {
    let cfg = config::load_config();
    match name {
        "foliomind_status" => {
            let stats = organizer::compute_pillar_stats(&cfg);
            Ok(serde_json::to_string_pretty(&json!({
                "stats": stats,
                "inbox_dir": cfg.inbox_dir,
                "sync_root": cfg.sync_root,
                "projects_root": cfg.projects_root,
                "obsidian_vault": cfg.obsidian_vault,
                "brain_model": cfg.brain_model,
                "vision_model": cfg.vision_model
            }))?)
        }
        "foliomind_list_inbox" => {
            let paths = organizer::list_pending_inbox_paths(&cfg);
            let items: Vec<Value> = paths
                .into_iter()
                .map(|p| {
                    let is_dir = p.is_dir();
                    let size = fs::metadata(&p).map(|m| m.len()).unwrap_or(0);
                    json!({
                        "name": p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(),
                        "path": p.to_string_lossy().to_string(),
                        "is_dir": is_dir,
                        "size_bytes": size
                    })
                })
                .collect();
            Ok(serde_json::to_string_pretty(&json!({
                "inbox_dir": cfg.inbox_dir,
                "count": items.len(),
                "items": items
            }))?)
        }
        "foliomind_dispatch_to_inbox" => {
            let paths: Vec<String> = args
                .get("paths")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            if paths.is_empty() {
                anyhow::bail!("paths array must not be empty");
            }
            let (moved, copied) = organizer::dispatch_into_inbox(&cfg, &paths)?;
            Ok(serde_json::to_string_pretty(&json!({
                "ok": true,
                "moved": moved,
                "copied": copied,
                "inbox_dir": cfg.inbox_dir
            }))?)
        }
        "foliomind_organize_now" => {
            let recs = organizer::process_inbox(&cfg, |_| {}).await?;
            Ok(serde_json::to_string_pretty(&json!({
                "processed": recs.len(),
                "records": recs
            }))?)
        }
        "foliomind_search_history" => {
            let q = args
                .get("query")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_lowercase();
            let limit = args
                .get("limit")
                .and_then(|v| v.as_u64())
                .unwrap_or(20)
                .min(100) as usize;

            let mut hist = organizer::load_undo_history();
            hist.reverse();
            let filtered: Vec<_> = hist
                .into_iter()
                .filter(|r| {
                    q.is_empty()
                        || r.src_name.to_lowercase().contains(&q)
                        || r.dst.to_lowercase().contains(&q)
                        || r.summary.to_lowercase().contains(&q)
                        || r.tags.iter().any(|t| t.to_lowercase().contains(&q))
                })
                .take(limit)
                .collect();

            let ki_count = fs::read_to_string(config::knowledge_index_path())
                .ok()
                .and_then(|s| serde_json::from_str::<HashMap<String, KnowledgeEntry>>(&s).ok())
                .map(|m| m.len())
                .unwrap_or(0);

            Ok(serde_json::to_string_pretty(&json!({
                "query": q,
                "total_indexed": ki_count,
                "returned": filtered.len(),
                "records": filtered
            }))?)
        }
        "foliomind_undo_batch" => {
            let batch_id = args.get("batch_id").and_then(|v| v.as_str());
            let reason = args.get("reason").and_then(|v| v.as_str());
            let res = organizer::undo_batch(&cfg, batch_id, reason)?;
            Ok(serde_json::to_string_pretty(&res)?)
        }
        "foliomind_get_rules" => Ok(config::read_rules_text(&cfg)),
        "foliomind_append_rule" => {
            let rule = args
                .get("rule")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if rule.is_empty() {
                anyhow::bail!("rule must not be empty");
            }
            let rp = config::ensure_rules_file(&cfg);
            let now = Local::now().format("%Y-%m-%d %H:%M").to_string();
            let line = format!("\n- [{now} MCP 规则追加] {rule}\n");
            let mut f = OpenOptions::new().create(true).append(true).open(&rp)?;
            f.write_all(line.as_bytes())?;
            Ok(serde_json::to_string_pretty(&json!({
                "ok": true,
                "rules_file": rp.to_string_lossy().to_string(),
                "appended": rule
            }))?)
        }
        "foliomind_sync_obsidian_atlas" => {
            let res = atlas::sync_obsidian_atlas(&cfg)?;
            Ok(serde_json::to_string_pretty(&res)?)
        }
        "foliomind_sync_bookmarks" => {
            let count = atlas::sync_browser_bookmarks(&cfg)?;
            Ok(serde_json::to_string_pretty(&json!({
                "ok": true,
                "bookmarks_count": count,
                "output_path": cfg.bookmarks_md_path
            }))?)
        }
        "foliomind_smart_find" => {
            let query = args.get("query").and_then(|v| v.as_str()).unwrap_or("");
            let root_dir = args.get("root_dir").and_then(|v| v.as_str());
            let use_ai = args
                .get("use_ai_semantic")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let include_websites = args
                .get("include_websites")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let deep = args
                .get("deep_content_scan")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let auto_brief = args
                .get("auto_brief_unindexed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let limit = args.get("limit").and_then(|v| v.as_u64()).unwrap_or(20) as usize;
            let res = file_intel::smart_find_files_ex(
                &cfg,
                query,
                root_dir,
                deep,
                auto_brief,
                use_ai,
                include_websites,
                limit,
                |_| {},
            )
            .await?;
            Ok(serde_json::to_string_pretty(&res)?)
        }
        "foliomind_inspect_file" => {
            let path = args
                .get("path")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            if path.is_empty() {
                anyhow::bail!("path must not be empty");
            }
            let force = args
                .get("force_refresh")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let write_sidecar = args
                .get("write_sidecar")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let entry = file_intel::inspect_and_brief_file(&cfg, Path::new(path), force, write_sidecar).await?;
            Ok(serde_json::to_string_pretty(&entry)?)
        }
        "foliomind_get_folder_dna" => {
            let dir_str = args
                .get("path")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&cfg.sync_root);
            let max_depth = args.get("max_depth").and_then(|v| v.as_u64()).unwrap_or(2) as usize;
            let include_briefs = args
                .get("include_briefs")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let report = file_intel::get_folder_dna_report(&cfg, Path::new(dir_str), max_depth, include_briefs)?;
            Ok(serde_json::to_string_pretty(&report)?)
        }
        "foliomind_index_vault_briefs" => {
            let root_dir = args.get("root_dir").and_then(|v| v.as_str());
            let max_files = args.get("max_files").and_then(|v| v.as_u64()).unwrap_or(25) as usize;
            let write_sidecars = args
                .get("write_sidecars")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let res = file_intel::batch_index_vault_briefs(&cfg, root_dir, max_files, write_sidecars, |_| {}).await?;
            Ok(serde_json::to_string_pretty(&res)?)
        }
        other => anyhow::bail!("Unknown FolioMind MCP tool: {other}"),
    }
}

/// Run FolioMind as a standard JSON-RPC 2.0 Stdio MCP Server (`FolioMind.exe --mcp`).
pub fn run_stdio_server() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("create tokio runtime for FolioMind MCP server");

    let stdin = io::stdin();
    let mut stdout = io::stdout();

    for line_res in stdin.lock().lines() {
        let Ok(line) = line_res else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(req) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        let id = req.get("id").cloned();
        let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no id and expect no response
        if id.is_none() {
            continue;
        }
        let req_id = id.unwrap();

        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": {}
                    },
                    "serverInfo": {
                        "name": "FolioMind",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }),
            "ping" => json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {}
            }),
            "tools/list" => {
                let list: Vec<Value> = exposed_tools()
                    .into_iter()
                    .map(|t| {
                        json!({
                            "name": t.name,
                            "description": t.description,
                            "inputSchema": t.input_schema
                        })
                    })
                    .collect();
                json!({
                    "jsonrpc": "2.0",
                    "id": req_id,
                    "result": { "tools": list }
                })
            }
            "tools/call" => {
                let tool_name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
                let arguments = params
                    .get("arguments")
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                match rt.block_on(dispatch_tool_call(tool_name, &arguments)) {
                    Ok(text) => json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": {
                            "content": [{ "type": "text", "text": text }],
                            "isError": false
                        }
                    }),
                    Err(e) => json!({
                        "jsonrpc": "2.0",
                        "id": req_id,
                        "result": {
                            "content": [{ "type": "text", "text": format!("Error: {e}") }],
                            "isError": true
                        }
                    }),
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "error": {
                    "code": -32601,
                    "message": format!("Method not found: {method}")
                }
            }),
        };

        if let Ok(out_str) = serde_json::to_string(&response) {
            let _ = writeln!(stdout, "{out_str}");
            let _ = stdout.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exposes_fourteen_well_formed_mcp_tools() {
        let tools = exposed_tools();
        assert_eq!(tools.len(), 14);
        assert!(tools.iter().any(|t| t.name == "foliomind_organize_now"));
        assert!(tools.iter().any(|t| t.name == "foliomind_smart_find"));
        assert!(tools.iter().any(|t| t.name == "foliomind_inspect_file"));
        assert!(tools.iter().any(|t| t.name == "foliomind_get_folder_dna"));
        assert!(tools.iter().any(|t| t.name == "foliomind_index_vault_briefs"));
    }
}
