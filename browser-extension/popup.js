const BRIDGE_HOST = "127.0.0.1";
const BRIDGE_PORT = 41937;
const BRIDGE_BASE = `${"http"}://${BRIDGE_HOST}:${BRIDGE_PORT}`;

let bridgeOnline = false;
let currentTab = null;
let extractedPage = null;
let existingRecord = null;
let isClipping = false;
let vaultCache = null; // Pre-lowercased in-memory search index for 0ms keystroke filtering

const $ = (id) => document.getElementById(id);

function domExtractFunction() {
  const getMeta = (selectors) => {
    for (const sel of selectors) {
      const el = document.querySelector(sel);
      const val = el && (el.getAttribute("content") || el.getAttribute("href"));
      if (val && val.trim()) return val.trim();
    }
    return "";
  };

  const title =
    getMeta(['meta[property="og:title"]', 'meta[name="twitter:title"]']) ||
    document.title ||
    "";

  const description = getMeta([
    'meta[property="og:description"]',
    'meta[name="description"]',
    'meta[name="twitter:description"]',
  ]);

  const site_name = getMeta(['meta[property="og:site_name"]']);
  const author = getMeta(['meta[name="author"]', 'meta[property="article:author"]']);
  const cover_image = getMeta(['meta[property="og:image"]', 'meta[name="twitter:image"]']);

  let favicon_url = getMeta([
    'link[rel="icon"]',
    'link[rel="shortcut icon"]',
    'link[rel="apple-touch-icon"]',
  ]);
  if (favicon_url) {
    try {
      favicon_url = new URL(favicon_url, location.href).href;
    } catch (_) {}
  }

  const headings = [];
  const seenH = new Set();
  document.querySelectorAll("h1, h2, h3").forEach((el) => {
    if (headings.length >= 16) return;
    const t = (el.innerText || "").replace(/\s+/g, " ").trim();
    if (t.length >= 2 && t.length <= 120 && !seenH.has(t)) {
      seenH.add(t);
      headings.push(t);
    }
  });

  const root =
    document.querySelector("article") ||
    document.querySelector("main") ||
    document.querySelector('[role="main"]') ||
    document.querySelector("#js_content") ||
    document.querySelector(".RichContent-inner") ||
    document.body;

  let main_text = "";
  if (root) {
    const clone = root.cloneNode(true);
    clone
      .querySelectorAll(
        "script, style, noscript, svg, iframe, nav, footer, aside, form, button, [aria-hidden='true']"
      )
      .forEach((n) => n.remove());
    const raw = (clone.innerText || clone.textContent || "").replace(/\r/g, "");
    const lines = raw
      .split("\n")
      .map((l) => l.replace(/\s+/g, " ").trim())
      .filter((l) => l.length > 0);
    main_text = lines.join("\n").slice(0, 24000);
  }

  const selected_text = (window.getSelection ? window.getSelection().toString() : "")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 4000);

  return {
    url: location.href,
    title,
    description,
    site_name,
    author,
    cover_image,
    favicon_url,
    headings,
    main_text,
    selected_text,
  };
}

function safeDomain(url) {
  try {
    return new URL(url).hostname.replace(/^www\./, "");
  } catch (_) {
    return "";
  }
}

async function checkBridgeHealth() {
  const pill = $("statusPill");
  const text = $("statusText");
  const offlineBanner = $("offlineBanner");

  pill.className = "status-pill checking";
  text.textContent = "连接中...";

  try {
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), 1400);
    const res = await fetch(`${BRIDGE_BASE}/api/health`, { signal: ctrl.signal });
    clearTimeout(timer);
    const data = await res.json();
    if (res.ok && data.ok) {
      bridgeOnline = true;
      pill.className = "status-pill online";
      text.textContent = `智匣已连接 · ${data.web_count ?? 0} 站`;
      offlineBanner.classList.add("hidden");
      updateClipButtonState();
      return true;
    }
  } catch (_) {}

  bridgeOnline = false;
  pill.className = "status-pill offline";
  text.textContent = "桌面端未启动";
  offlineBanner.classList.remove("hidden");
  updateClipButtonState();
  return false;
}

function updateClipButtonState() {
  const btn = $("clipBtn");
  const label = $("clipBtnText");
  const isHttp = currentTab && /^https?:\/\//i.test(currentTab.url || "");
  btn.disabled = !bridgeOnline || !isHttp || isClipping;
  if (isClipping) {
    label.textContent = $("useAiToggle").checked
      ? "正在 AI 提炼并写入网页智库..."
      : "正在快速写入网页智库...";
  } else if (existingRecord) {
    label.textContent = "更新网页智库中的最新内容";
  } else {
    label.textContent = "一键收藏到网页智库";
  }
}

async function initPopupParallel() {
  // Stage 1: Health check, active tab lookup, and saved preference run in parallel
  const [healthOk, tabs, pref] = await Promise.all([
    checkBridgeHealth(),
    chrome.tabs.query({ active: true, currentWindow: true }),
    chrome.storage.local.get({ useAi: true }).catch(() => ({ useAi: true })),
  ]);

  $("useAiToggle").checked = pref.useAi !== false;
  currentTab = tabs[0] || null;

  const isHttp = currentTab && /^https?:\/\//i.test(currentTab.url || "");
  if (!isHttp) {
    $("unsupportedPage").classList.remove("hidden");
    $("clipFormWrap").classList.add("hidden");
    return;
  }

  $("unsupportedPage").classList.add("hidden");
  $("clipFormWrap").classList.remove("hidden");

  $("pageDomain").textContent = safeDomain(currentTab.url);
  $("pageTitleInput").value = currentTab.title || "";
  if (currentTab.favIconUrl && /^https?:\/\//i.test(currentTab.favIconUrl)) {
    $("pageFavicon").src = currentTab.favIconUrl;
  }

  // Stage 2: DOM extraction + duplicate check + vault cache pre-warm run in parallel
  const domPromise = chrome.scripting
    .executeScript({ target: { tabId: currentTab.id }, func: domExtractFunction })
    .then((r) => (r && r[0] && r[0].result ? r[0].result : null))
    .catch(() => null);

  const dupPromise = healthOk
    ? fetch(`${BRIDGE_BASE}/api/web/check?url=${encodeURIComponent(currentTab.url)}`)
        .then((r) => r.json())
        .catch(() => null)
    : Promise.resolve(null);

  if (healthOk) {
    prefetchVaultCache();
  }

  const [extracted, dupData] = await Promise.all([domPromise, dupPromise]);

  if (extracted) {
    extractedPage = extracted;
    if (extracted.title) {
      $("pageTitleInput").value = extracted.title;
    }
    const len = (extracted.main_text || "").replace(/\s+/g, "").length;
    $("wordCountBadge").textContent = len > 0 ? `已读 ${len} 字` : "链接模式";

    if (extracted.selected_text && extracted.selected_text.length > 0) {
      $("selCount").textContent = String(extracted.selected_text.length);
      $("selectionBanner").classList.remove("hidden");
    }
  } else {
    $("wordCountBadge").textContent = "链接模式";
  }

  if (dupData && dupData.ok && dupData.exists && dupData.item) {
    existingRecord = dupData.item;
    $("dupDate").textContent = (dupData.item.updated_at || dupData.item.saved_at || "").slice(0, 10);
    $("duplicateBanner").classList.remove("hidden");
    if (dupData.item.user_note && !$("noteInput").value) {
      $("noteInput").value = dupData.item.user_note;
    }
  }

  updateClipButtonState();
  // Auto-focus primary CTA so pressing Enter immediately clips with 0 mouse movement
  if (bridgeOnline && !isClipping) {
    $("clipBtn").focus();
  }
}

async function handleClipCurrent() {
  if (!bridgeOnline || !currentTab || isClipping) return;
  isClipping = true;
  $("resultCard").classList.add("hidden");
  updateClipButtonState();

  const useAi = $("useAiToggle").checked;
  const customTitle = $("pageTitleInput").value.trim();
  const userNote = $("noteInput").value.trim();

  const payload = extractedPage
    ? {
        ...extractedPage,
        title: customTitle || extractedPage.title || currentTab.title || "",
        user_note: userNote,
        use_ai: useAi,
      }
    : {
        url: currentTab.url,
        title: customTitle || currentTab.title || "",
        favicon_url: currentTab.favIconUrl || "",
        user_note: userNote,
        use_ai: useAi,
      };

  try {
    const res = await fetch(`${BRIDGE_BASE}/api/web/clip`, {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(payload),
    });
    const data = await res.json();
    if (!res.ok || !data.ok) {
      throw new Error(data.error || `HTTP ${res.status}`);
    }
    const item = data.item;
    existingRecord = item;
    vaultCache = null; // Invalidate local search cache so newly clipped page shows up immediately
    $("dupDate").textContent = (item.updated_at || "刚刚").slice(0, 10);
    $("duplicateBanner").classList.remove("hidden");

    const metaParts = [item.site_type || "网页", item.category || "未分类"];
    if (item.pricing_model) metaParts.push(item.pricing_model);
    $("resultCat").textContent = metaParts.join(" · ");
    const summaryParts = [];
    if (item.site_positioning) summaryParts.push(`【全站定位】${item.site_positioning}`);
    if (item.summary) summaryParts.push(item.summary);
    $("resultSummary").textContent = summaryParts.join(" ") || "已成功保存到本地网页智库。";
    const tagsEl = $("resultTags");
    tagsEl.innerHTML = "";
    (item.tags || []).slice(0, 6).forEach((t) => {
      const span = document.createElement("span");
      span.className = "tag-pill";
      span.textContent = `#${t}`;
      tagsEl.appendChild(span);
    });
    $("resultCard").classList.remove("hidden");
    checkBridgeHealth();
    prefetchVaultCache();
  } catch (err) {
    alert(`收藏失败：${String(err)}`);
  } finally {
    isClipping = false;
    updateClipButtonState();
  }
}

async function prefetchVaultCache() {
  if (!bridgeOnline) return null;
  try {
    const res = await fetch(`${BRIDGE_BASE}/api/web/list?limit=100`);
    const data = await res.json();
    if (res.ok && data.ok && Array.isArray(data.items)) {
      vaultCache = data.items.map((it) => ({
        item: it,
        haystack: [
          it.title,
          it.domain,
          it.summary,
          it.site_positioning,
          it.target_audience,
          it.pricing_model,
          it.category,
          it.user_note,
          ...(it.core_features || []),
          ...(it.use_cases || []),
          ...(it.tags || []),
        ]
          .join("\n")
          .toLowerCase(),
      }));
      return vaultCache;
    }
  } catch (_) {}
  return null;
}

function renderVaultItems(entries, query) {
  const container = $("vaultList");
  const q = query.trim().toLowerCase();
  const matched = q
    ? entries.filter((e) => e.haystack.includes(q)).map((e) => e.item)
    : entries.map((e) => e.item);

  if (matched.length === 0) {
    container.innerHTML = q
      ? '<div class="empty-tip">没有找到匹配的网页收藏，换个关键词试试</div>'
      : '<div class="empty-tip">网页智库还是空的，去「收藏本页」存入第一篇网页吧</div>';
    return;
  }

  const frag = document.createDocumentFragment();
  matched.slice(0, 40).forEach((it) => {
    const card = document.createElement("div");
    card.className = "vault-item";
    card.addEventListener("click", () => {
      chrome.tabs.create({ url: it.final_url || it.url });
    });

    const top = document.createElement("div");
    top.className = "vault-item-top";
    const title = document.createElement("div");
    title.className = "vault-item-title";
    title.textContent = it.title || it.domain;
    const cat = document.createElement("span");
    cat.className = "chip chip-seal";
    cat.textContent = it.category || "网页";
    top.append(title, cat);

    const sum = document.createElement("div");
    sum.className = "vault-item-summary";
    sum.textContent = it.site_positioning || it.summary || it.user_note || it.domain;

    const meta = document.createElement("div");
    meta.className = "vault-item-meta";
    const left = document.createElement("span");
    left.textContent = it.domain || "";
    const right = document.createElement("span");
    right.textContent = (it.updated_at || it.saved_at || "").slice(0, 10);
    meta.append(left, right);

    card.append(top, sum, meta);
    frag.appendChild(card);
  });

  container.innerHTML = "";
  container.appendChild(frag);
}

async function loadVaultList(query = "") {
  const container = $("vaultList");
  if (!bridgeOnline) {
    container.innerHTML = '<div class="empty-tip">请先打开 FolioMind 桌面软件后再搜索网页智库</div>';
    return;
  }
  if (vaultCache) {
    // 0ms client-side pre-lowercased filter (zero HTTP round-trip on keystrokes)
    renderVaultItems(vaultCache, query);
    return;
  }
  container.innerHTML = '<div class="empty-tip">正在检索网页智库...</div>';
  const loaded = await prefetchVaultCache();
  if (loaded) {
    renderVaultItems(loaded, query);
  } else {
    container.innerHTML = '<div class="empty-tip">加载失败，请点击右上角重连智匣</div>';
  }
}

async function loadBatchTabs() {
  const list = $("batchTabList");
  const tabs = await chrome.tabs.query({ currentWindow: true });
  const webTabs = tabs.filter((t) => /^https?:\/\//i.test(t.url || ""));
  list.innerHTML = "";

  if (webTabs.length === 0) {
    list.innerHTML = '<div class="empty-tip">当前窗口没有可收藏的普通网页标签</div>';
    $("batchSaveBtn").disabled = true;
    return;
  }

  $("batchSaveBtn").disabled = !bridgeOnline;
  const frag = document.createDocumentFragment();
  webTabs.forEach((t) => {
    const row = document.createElement("label");
    row.className = "batch-row";

    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = true;
    cb.dataset.tabId = String(t.id);
    cb.dataset.url = t.url;
    cb.dataset.title = t.title || "";
    cb.dataset.favicon = t.favIconUrl || "";

    const title = document.createElement("span");
    title.className = "batch-row-title";
    title.textContent = t.title || t.url;

    const dom = document.createElement("span");
    dom.className = "batch-row-domain";
    dom.textContent = safeDomain(t.url);

    row.append(cb, title, dom);
    frag.appendChild(row);
  });
  list.appendChild(frag);
}

async function handleBatchSave() {
  if (!bridgeOnline) return;
  const boxes = Array.from(
    $("batchTabList").querySelectorAll('input[type="checkbox"]:checked')
  );
  if (boxes.length === 0) return;

  const btn = $("batchSaveBtn");
  const prog = $("batchProgress");
  btn.disabled = true;
  prog.classList.remove("hidden");

  const useAi = $("useAiToggle").checked;
  prog.textContent = `正在并行提取 ${boxes.length} 个标签页正文...`;

  // Phase 1: Parallel DOM extraction across all selected tabs (Nx faster than serial)
  const payloads = await Promise.all(
    boxes.map(async (cb) => {
      const tabId = Number(cb.dataset.tabId);
      const fallback = {
        url: cb.dataset.url,
        title: cb.dataset.title,
        favicon_url: cb.dataset.favicon,
        user_note: "",
        use_ai: useAi,
      };
      try {
        const res = await chrome.scripting.executeScript({
          target: { tabId },
          func: domExtractFunction,
        });
        if (res && res[0] && res[0].result) {
          return { ...res[0].result, user_note: "", use_ai: useAi };
        }
      } catch (_) {}
      return fallback;
    })
  );

  // Phase 2: 3-way concurrent worker pool for backend clipping (3x throughput)
  const CONCURRENCY = 3;
  let nextIdx = 0;
  let doneCount = 0;
  let okCount = 0;

  async function worker() {
    while (nextIdx < payloads.length) {
      const i = nextIdx++;
      const payload = payloads[i];
      try {
        const r = await fetch(`${BRIDGE_BASE}/api/web/clip`, {
          method: "POST",
          headers: { "Content-Type": "application/json" },
          body: JSON.stringify(payload),
        });
        const d = await r.json();
        if (r.ok && d.ok) okCount++;
      } catch (_) {}
      doneCount++;
      prog.textContent = `并发收拢中 (${doneCount}/${payloads.length}) · 已成功 ${okCount} 个`;
    }
  }

  await Promise.all(
    Array.from({ length: Math.min(CONCURRENCY, payloads.length) }, () => worker())
  );

  vaultCache = null;
  prog.textContent = `✓ 收拢完成：成功存入 ${okCount}/${payloads.length} 个网页到智库！`;
  btn.disabled = false;
  checkBridgeHealth();
  prefetchVaultCache();
}

function setupTabs() {
  const tabs = document.querySelectorAll(".tab");
  tabs.forEach((btn) => {
    btn.addEventListener("click", () => {
      tabs.forEach((b) => b.classList.remove("active"));
      btn.classList.add("active");
      const target = btn.dataset.tab;
      $("panel-clip").classList.toggle("hidden", target !== "clip");
      $("panel-search").classList.toggle("hidden", target !== "search");
      $("panel-batch").classList.toggle("hidden", target !== "batch");

      if (target === "search") {
        loadVaultList($("vaultSearchInput").value);
        $("vaultSearchInput").focus();
      } else if (target === "batch") {
        loadBatchTabs();
      }
    });
  });
}

document.addEventListener("DOMContentLoaded", async () => {
  setupTabs();

  $("useAiToggle").addEventListener("change", (e) => {
    chrome.storage.local.set({ useAi: e.target.checked });
  });

  $("statusPill").addEventListener("click", checkBridgeHealth);
  $("retryBtn").addEventListener("click", initPopupParallel);
  $("clipBtn").addEventListener("click", handleClipCurrent);
  $("openAppBtn").addEventListener("click", () => {
    fetch(`${BRIDGE_BASE}/api/open-app`, { method: "POST" }).catch(() => {});
  });

  // Zero-mouse keyboard shortcuts: Enter on title or Ctrl+Enter on note clips immediately
  $("pageTitleInput").addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      e.preventDefault();
      handleClipCurrent();
    }
  });
  $("noteInput").addEventListener("keydown", (e) => {
    if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
      e.preventDefault();
      handleClipCurrent();
    }
  });

  // 0ms client-side search (no 200ms debounce, no HTTP per keystroke)
  $("vaultSearchInput").addEventListener("input", (e) => {
    loadVaultList(e.target.value);
  });

  $("batchSelectAll").addEventListener("change", (e) => {
    $("batchTabList")
      .querySelectorAll('input[type="checkbox"]')
      .forEach((cb) => {
        cb.checked = e.target.checked;
      });
  });
  $("batchSaveBtn").addEventListener("click", handleBatchSave);

  await initPopupParallel();
});
