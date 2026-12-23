# Changelog

All notable changes to **FolioMind (智匣)** are documented in this file.

## 1.2.0 - 2026-12-23

### Features
- **Smart File Finder & Folder DNA Sidecar Indexing** (`file_intel.rs`, `FileSearchPanel.tsx`): Multi-signal Chinese/English search across Cloud Sync, Local Projects, and Inbox (filenames, Folder DNA paths, AI briefs, tags, entities, and deep document text peeking), plus automatic `00_目录DNA与文件简述.md` sidecars and global index generation for WinShun/Obsidian search.
- **AI Web Clipper & Local Web Vault** (`web_clipper.rs`, `WebVaultPanel.tsx`): Fetch any webpage URL, extract clean main content, headings, metadata, and reading time, and summarize/categorize with local Ollama into a searchable local web knowledge vault.
- **Built-in GitHub Release Auto-Updater** (`updater.rs`): Check GitHub Releases via SemVer comparison, verify downloads against `.sha256` checksums, and perform safe Windows `.bak` hot-swap restarts with live progress events.
- **Global Command Palette** (`CommandPalette.tsx`): Fast `Ctrl+K` keyboard launcher for switching panels and running core actions.
- **Expanded Native MCP Server (10 → 14 Tools)**: Added `foliomind_smart_find`, `foliomind_inspect_file`, `foliomind_get_folder_dna`, and `foliomind_index_vault_briefs` to `FolioMind.exe --mcp`.

### Fixes
- Clean unused `BTreeMap` import warning in `organizer.rs` for zero-warning compilation.

## 1.1.0 - 2026-12-23

### Features
- Add native pure-Rust JSON-RPC 2.0 Stdio MCP Server (`FolioMind.exe --mcp`) exposing 10 core FolioMind tools.
- Add MCP Hub & 1-click client registration UI for Antigravity, Claude Desktop, and Cursor, plus external MCP registry & debugger.
- Redraw 1024px archival folder + vermilion seal artwork and pack lossless multi-resolution PNG-in-ICO icons (`256/128/64/48/32/24/16px`).

## 1.0.0 - 2026-12-23

### Features
- Initial release of FolioMind (Pure Rust + Tauri v2 local-first AI file & knowledge archivist, 5-in-1 background daemon, O(1) lazy SHA-256 deduplication, 3-stage local Ollama 27B Structured CoT + Vision + Self-Critic pipeline, and Living Obsidian Knowledge Atlas).
