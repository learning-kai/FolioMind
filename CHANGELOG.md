# Changelog

All notable changes to **FolioMind (智匣)** are documented in this file.

## 1.4.1 - 2026-12-24

### Features
- **「问智库」跨库 AI 问答** (`ask_vault_cmd`, `CommandPalette.tsx`): Retrieves Top-5 local files and Top-5 saved websites, then synthesizes a cited answer via local Ollama.
- **Pinyin / Fuzzy / Paragraph-Level Search** (`pinyin_match.rs`, `fast_index.rs`, `vector_index.rs`, `fuzzy.ts`, `HighlightText.tsx`): Full-pinyin, initials, 1-swap typos, and homophone correction (e.g. `bzzx` → B站视频下载器, `保销` → 报销), CJK bigram fuzzy matching, passage-level pinpoint hits, and inline query highlighting.
- **Fast Inverted Index** (`fast_index.rs`): Zero-copy multi-channel inverted index for sub-millisecond retrieval across 10,000+ files.
- **Mobile Clip Relay** (`vps-clip-relay/`, `remote_clip_*` config): Docker Compose + Caddy relay for iOS Shortcuts / Android share-sheet clipping, pulled periodically into the local Web Vault.
- **Zero-WebView Tray Standby** (`tauri.conf.json` `create: false`, `lib.rs`): Main window is created on demand; `--minimized` boot skips WebView2 pre-creation, and native close destroys the WebView while the Rust tray daemon stays alive.

### Fixes
- Fixed borrow conflict in `vector_index.rs` and `FileSearchHit` field migration errors in `lib.rs`.
- Fixed pinyin subsequence typo matching and fuzzy lexical multi-term weighting; 22/22 unit tests passing.

## 1.3.0 - 2026-12-23

### Features
- **Edge / Chrome Companion Browser Extension (`browser-extension/`) + Local HTTP Bridge (`browser_bridge.rs`)**: Clip the current webpage, highlighted snippets, or multiple open tabs with one click (`Alt+Shift+S`, context menu, or popup) straight into FolioMind's local AI Web Vault & Obsidian sync.
- **Enhanced File Intelligence & Semantic Query Expansion (`file_intel.rs`, `FileSearchPanel.tsx`, `CommandPalette.tsx`)**: Smarter multi-term deduplication & expansion, deeper Folder DNA + AI brief ranking, and richer inline search results.
- **Upgraded AI Web Clipper (`web_clipper.rs`, `WebVaultPanel.tsx`)**: Improved webpage content extraction, duplicate URL detection, and direct extension-folder launcher in the UI.
- **10-Frame Supersampled Icon Generator (`scripts/generate_icons.py`)**: Crisp 10-resolution `icon.ico` (`16`–`256px`) plus matching browser-extension icons (`16/32/48/128px`).
- **Frontend Lazy Code-Splitting (`App.tsx`)**: Route-level lazy chunks for faster startup and lighter memory footprint.

### Fixes
- Fix Rust compiler and borrow-checker issues across `extractor.rs`, `browser_bridge.rs`, `file_intel.rs`, and `lib.rs` (zero warnings, 14/14 unit tests passing).
- Ignore auto-generated `00_目录DNA与文件简述.md` sidecars in `.gitignore`.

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
