<div align="center">

# 🗂️ FolioMind · 智匣

**Local-First Rust + AI Chief-of-Staff Personal File & Knowledge Archivist**  
**纯 Rust + 本地大模型驱动的「首席个人知识文件总管」桌面软件**

[![Rust](https://img.shields.io/badge/Rust-1.95+-orange?logo=rust)](https://www.rust-lang.org/)
[![Tauri v2](https://img.shields.io/badge/Tauri-v2-24C8D8?logo=tauri)](https://tauri.app/)
[![Ollama](https://img.shields.io/badge/AI-Local%20Ollama-1A1815)](https://ollama.com/)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-0078D6?logo=windows)](https://www.microsoft.com/windows)
[![License: MIT](https://img.shields.io/badge/License-MIT-2D6A4F.svg)](LICENSE)

*100% Local · Zero Cloud Fees · ~25 MB Tray Footprint · Native Rust Extractors · Structured CoT Reasoning · Living Obsidian Atlas*

</div>

---

## ✨ Why FolioMind? / 为什么打造智匣？

Most local "AI file sorters" suffer from four fatal flaws:
1. **Shallow filename guessing** — misfiling external reference templates into your own formal project folders, or failing on scanned PDFs, legacy `.doc` files, and `.zip` bundles.
2. **Electron bloat** — burning 500 MB–1.5 GB RAM and gigabytes of disk space just to watch a folder.
3. **Directory drift** — scattering related files dropped together or dumping code repositories into cloud document sync folders.
4. **Destructive mistakes** — no safe undo loop, and the AI repeats the exact same mistake next time.

**FolioMind（智匣）** solves all four from first principles in **pure Rust + Tauri v2**:

- **🧠 3-Stage Chief-of-Staff Deep Reasoning Pipeline**
  - **Stage 1 (Multimodal Eyes)**: Pure-Rust parsers for PDF (first 5 + last page via `lopdf`), OOXML (`.docx`/`.pptx`/`.xlsx`), legacy OLE2 (`.doc`/`.xls`/`.ppt` via `cfb`), deep ZIP inner-document peeking, recursive folder inspection, plus native Windows WinRT PDF rendering + local Ollama Vision (`keep_alive: 0` to release VRAM immediately).
  - **Stage 2 (Structured CoT-in-JSON Brain)**: Whole-batch holistic planning with local LLMs (e.g., `bonsai-2:27b` / `qwen` / `gemma`), fed with **Dynamic Keyword-Aware Semantic Folder DNA** (`[已有: ...]` real file profiles) and your personal **Identity & Rules Profile**. Forces explicit `ownership_analysis` (Your formal work vs external template vs teammate's doc) and `folder_dna_comparison` *before* emitting the destination path and filename.
  - **Stage 3 (Warm Self-Critic & Two-Pillar Guardrails)**: Automatically runs a warm 5-point audit whenever a new folder is proposed or confidence `< 85%`. Hard-enforces **Two Permanent Vaults** (☁️ Cloud Document Sync Vault vs 💻 Local Code Projects Vault) and routes truly ambiguous files (`< 60%`) honestly to `NeedsReview`.
- **⚡ O(1) Size-First Lazy SHA-256 Global Dedup**: Refreshes 15,000+ file metadata entries in milliseconds and hashes lazily only on exact byte-size collision.
- **🛡️ 5-in-1 Zero-Bloat Native Background Daemon**: Replaces heavy Electron tools with a single native Rust Tokio runtime:
  1. **Inbox Smart Organizer** (supports both files & same-drive folder drags + Windows Right-Click `Send To`)
  2. **WeChat New Docs Safe Copy** (copies new docs into Inbox without ever moving/deleting original chat files)
  3. **Screenshots Vision Auto-Triage** (names & files screenshots via local vision model)
  4. **Scanned PDF Native WinRT OCR** (zero-cost Chinese/English OCR using Windows built-in WinRT OCR)
  5. **Edge / Chrome Bookmarks Auto-Sync** (deduplicated Markdown export)
- **🗺️ Living Obsidian Knowledge Atlas**: Automatically maintains a navigable Overview Note, Visual `.canvas` Board, and AI Activity Feed with inline summaries, `#tags`, and clickable `file:///` links.
- **⏪ Anti-Regrab Safe Undo + Self-Learning Memory**: Restores undone batches to a protected folder (`_已撤回_编辑规则后拖出重试`) so the watcher never re-grabs them immediately, and appends your one-sentence correction directly into your permanent rules memory.
- **🔌 Built-in Native MCP Server (`FolioMind.exe --mcp`)**: Acts as a zero-dependency pure-Rust JSON-RPC 2.0 Stdio MCP server exposing **14 tools** (`foliomind_status`, `foliomind_list_inbox`, `foliomind_dispatch_to_inbox`, `foliomind_organize_now`, `foliomind_search_history`, `foliomind_undo_batch`, `foliomind_get_rules`, `foliomind_append_rule`, `foliomind_sync_obsidian_atlas`, `foliomind_sync_bookmarks`, `foliomind_smart_find`, `foliomind_inspect_file`, `foliomind_get_folder_dna`, `foliomind_index_vault_briefs`) so Antigravity, Claude Desktop, Cursor, or Cherry Studio can search, inspect, and organize your vaults directly.
- **🔎 Multi-Signal Smart File Finder & Folder DNA Sidecars**: Instantly searches across Cloud Sync, Local Projects, and Inbox by filename, Folder DNA, AI document briefs, tags, entities, and optional deep document text peeking — and writes WinShun/Obsidian-friendly `00_目录DNA与文件简述.md` sidecars per folder.
- **🌐 Built-in AI Web Clipper & Companion Browser Extension (`browser-extension/`)**: Clip any webpage, selected text, or batch tabs from **Edge / Chrome** (`Alt+Shift+S` or right-click) via FolioMind's local HTTP bridge — automatically extracting headings, clean text, reading time, AI summary & tags into your searchable local Web Vault and Obsidian.
- **⌨️ Global Command Palette (`Ctrl+K`) & Self-Updater**: Jump to any view or trigger any action via `Ctrl+K`, plus built-in GitHub Release update checking with SHA-256 integrity verification and atomic hot-swap restart.

---

## 🏗️ Architecture / 系统架构

```mermaid
flowchart TB
  subgraph IN["📥 统一输入源 (Zero-Friction Inputs)"]
    A1["整理箱拖拽 (文件 / 同盘文件夹)"]
    A2["Windows 右键「发送到」 (<20ms Rust CLI)"]
    A3["微信新文档安全复制 (保护原件)"]
    A4["桌面截图 / Edge & Chrome 书签"]
  end

  subgraph CORE["🦀 FolioMind Pure Rust Core (Tauri v2 + Tokio)"]
    D["O(1) 懒加载 SHA-256 全局查重"]
    E["Stage 1: 纯 Rust 多模态深度透视\nPDF / DOCX / OLE2 .doc / ZIP内读 / WinRT渲染 + Vision"]
    DNA["动态关键词语义目录 DNA 画像\n+ 个人身份与永久规则记忆"]
    B["Stage 2: 27B 结构化 CoT-in-JSON 统筹规划\n先判归属 (ownership_analysis) → 再比对目录 DNA"]
    C["Stage 3: 暖缓存 5 条红线复核自审 + 双总库硬护栏"]
  end

  subgraph OUT["🏛️ 双总库 + 活的知识图谱"]
    P1["☁️ 云同步文档总库 (学习 / 工作 / 日常 / 模板隔离)"]
    P2["💻 本地代码项目库 (Git / 脚本 / 源码绝不上云)"]
    OBS["🗺️ Obsidian 全景图谱 + 可视化白板 (.canvas)"]
    OCR["📄 Windows 原生 WinRT 扫描件 OCR 全文索引"]
  end

  A1 & A2 & A3 --> D --> E --> B
  DNA --> B --> C
  C --> P1 & P2
  C --> OBS & OCR
  A4 --> CORE
```

---

## 🚀 Quick Start / 快速开始

### Prerequisites / 前置依赖
1. **Windows 10 / 11** (WebView2 Runtime is pre-installed on Windows 11).
2. **[Ollama](https://ollama.com/)** running locally (`http://127.0.0.1:11434`) with your preferred local models, for example:
   ```powershell
   ollama pull mimo-v2.6:9b    # Fast 100%-GPU vision & fallback model
   ollama pull bonsai-2:27b    # Deep-reasoning Chief-of-Staff brain (or qwen3.5 / gemma4)
   ```
3. **Build from source** (Rust 1.80+ & Node.js 18+):
   ```powershell
   git clone https://github.com/learning-kai/FolioMind.git
   cd FolioMind
   npm install
   npx tauri build --no-bundle
   ```
   The standalone optimized executable (with all frontend assets embedded) will be created at:
   ```text
   src-tauri/target/release/foliomind.exe
   ```

### First-Run Setup / 首次配置
- Launch `foliomind.exe` and open **引擎设置 (Settings)** to configure your local Inbox, Cloud Sync Vault, Projects Vault, and Obsidian Vault paths.
- Click **一键安装右键「发送到」** and **开机静默自启（托盘常驻）** for seamless Windows Explorer integration.
- Customize your persona and rules inside **身份与规则 (Persona & Rules)** (see [`rules.example.md`](rules.example.md) and [`config.example.json`](config.example.json)).

---

## 🔒 Privacy-First Guarantee / 隐私与安全设计

- **100% Local Inference**: All document parsing, vision transcription, LLM reasoning, SHA-256 deduplication, and OCR run exclusively on your own machine. No files or filenames are ever sent to third-party cloud APIs.
- **Strict Separation of Code & Personal Config**: Personal paths, rules, undo history, and indexes are stored exclusively under `%APPDATA%\FolioMind\` and your local Inbox directory — never inside the application source tree.
- **Zero Permanent Deletion**: Duplicates are moved safely into `_已存在重复件_可删`; WeChat/QQ/Obsidian files are strictly copied rather than moved; every batch is atomically logged for 1-click rollback.

---

## 🛠️ Tech Stack / 技术栈

| Layer | Technology |
| :--- | :--- |
| **Desktop Runtime & Tray** | [Tauri v2](https://tauri.app/) (`tray-icon`, native Windows drag-drop, single-binary LTO release) |
| **Core Engine** | **100% Pure Rust** (`tokio`, `reqwest`, `sha2`, `walkdir`, `lopdf`, `cfb`, `zip`, `quick-xml`, `image`, `regex`) |
| **Local AI** | Local [Ollama](https://ollama.com/) REST API (Structured CoT-in-JSON + Vision `keep_alive=0` VRAM handoff) |
| **Windows Native APIs** | WinRT `ToastNotificationManager`, `Windows.Data.Pdf`, `Windows.Media.Ocr`, `HKCU\Run`, Explorer `SendTo` |
| **Frontend UI** | React 18 + TypeScript + Vite + Custom Archival Paper & Vermilion Seal CSS Design System |

---

## 📄 License

Released under the [MIT License](LICENSE).
