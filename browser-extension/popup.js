const BRIDGE_PORT = 41937;
const BRIDGE_CANDIDATES = [
  `${"http"}://127.0.0.1:${BRIDGE_PORT}`,
  `${"http"}://localhost:${BRIDGE_PORT}`,
];
let BRIDGE_BASE = BRIDGE_CANDIDATES[0];
let reconnectTimer = null;

async function fetchBridge(path, init = {}, timeoutMs = 1800) {
  const order = [BRIDGE_BASE, ...BRIDGE_CANDIDATES.filter((b) => b !== BRIDGE_BASE)];
  let lastErr = null;
  for (const base of order) {
    const ctrl = new AbortController();
    const timer = setTimeout(() => ctrl.abort(), timeoutMs);
    try {
      const res = await fetch(`${base}${path}`, { ...init, signal: ctrl.signal, cache: "no-store" });
      clearTimeout(timer);
      if (res.ok) {
        BRIDGE_BASE = base;
        return res;
      }
      lastErr = new Error(`HTTP ${res.status}`);
    } catch (err) {
      clearTimeout(timer);
      lastErr = err;
    }
  }
  throw lastErr || new Error("bridge unreachable");
}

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

  const nav_items = [];
  const seenNav = new Set();
  document.querySelectorAll('nav a, header a, [role="navigation"] a, aside a').forEach((el) => {
    if (nav_items.length >= 20) return;
    const t = (el.innerText || el.textContent || "").replace(/\s+/g, " ").trim();
    if (t.length >= 2 && t.length <= 24 && !seenNav.has(t)) {
      seenNav.add(t);
      nav_items.push(t);
    }
  });

  const ui_signals = [];
  const seenSig = new Set();
  document.querySelectorAll('button, [role="button"], [class*="plan"], [class*="price"], [class*="card"] h2, [class*="card"] h3').forEach((el) => {
    if (ui_signals.length >= 16) return;
    const t = (el.innerText || "").replace(/\s+/g, " ").trim();
    if (t.length >= 2 && t.length <= 36 && !seenSig.has(t)) {
      seenSig.add(t);
      ui_signals.push(t);
    }
  });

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
    nav_items,
    ui_signals,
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

const OFFLINE_QUEUE_KEY = "offlineClipQueue";
const EXT_SIG_KEY = "lastLoadedExtSig";
let pendingRemoteSig = "";
let pendingRemoteVer = "";

async function getOfflineQueue() {
  try {
    const data = await chrome.storage.local.get({ [OFFLINE_QUEUE_KEY]: [] });
    return Array.isArray(data[OFFLINE_QUEUE_KEY]) ? data[OFFLINE_QUEUE_KEY] : [];
  } catch (_) {
    return [];
  }
}

async function enqueueOfflineClip(payload) {
  const list = await getOfflineQueue();
  const filtered = list.filter((x) => x.url !== payload.url);
  filtered.unshift({ ...payload, queued_at: Date.now() });
  await chrome.storage.local.set({ [OFFLINE_QUEUE_KEY]: filtered.slice(0, 50) });
  return filtered.length;
}

async function flushOfflineQueueInPopup() {
  const list = await getOfflineQueue();
  if (list.length === 0) return 0;
  const remaining = [];
  let synced = 0;
  for (const item of list) {
    try {
      const res = await fetch(`${BRIDGE_BASE}/api/web/clip`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(item),
      });
      const d = await res.json();
      if (res.ok && d.ok) synced += 1;
      else remaining.push(item);
    } catch (_) {
      remaining.push(item);
    }
  }
  await chrome.storage.local.set({ [OFFLINE_QUEUE_KEY]: remaining });
  return synced;
}

async function refreshOfflineQueueBadge() {
  const hint = $("offlineQueueHint");
  if (!hint) return;
  const list = await getOfflineQueue();
  if (list.length > 0) {
    hint.textContent = `待同步 ${list.length} 篇`;
    hint.classList.remove("hidden");
  } else {
    hint.classList.add("hidden");
  }
}

async function checkBridgeHealth() {
  const pill = $("statusPill");
  const text = $("statusText");
  const offlineBanner = $("offlineBanner");
  const updateBanner = $("updateBanner");

  pill.className = "status-pill checking";
  text.textContent = "连接中...";

  try {
    const res = await fetchBridge("/api/health", {}, 1600);
    const data = await res.json();
    if (res.ok && data.ok) {
      if (reconnectTimer) {
        clearTimeout(reconnectTimer);
        reconnectTimer = null;
      }
      bridgeOnline = true;
      pill.className = "status-pill online";
      text.textContent = `智匣已连接 · ${data.web_count ?? 0} 站`;
      offlineBanner.classList.add("hidden");

      // Check if local browser-extension files on disk are newer than loaded extension
      const localVer = chrome.runtime.getManifest().version || "";
      const remoteVer = data.extension_version || "";
      const remoteSig = data.extension_build_sig || "";
      const stored = await chrome.storage.local.get({ [EXT_SIG_KEY]: "" });
      const curSig = stored[EXT_SIG_KEY] || "";
      if (!curSig && remoteSig) {
        await chrome.storage.local.set({ [EXT_SIG_KEY]: remoteSig });
      }
      const verMismatch = Boolean(remoteVer && localVer && remoteVer !== localVer);
      const isOutdated = verMismatch || (remoteSig && curSig && remoteSig !== curSig);
      if (isOutdated && updateBanner) {
        pendingRemoteSig = remoteSig;
        pendingRemoteVer = remoteVer;
        const titleEl = $("updateBannerTitle");
        const descEl = $("updateBannerDesc");
        const reloadBtn = $("reloadExtBtn");
        const openPageBtn = $("openExtPageBtn");
        if (titleEl) {
          titleEl.textContent = verMismatch
            ? `有新版插件 v${remoteVer} 可用（当前 v${localVer}）`
            : `插件有新优化（v${localVer}）`;
        }
        if (verMismatch) {
          if (descEl) {
            descEl.textContent =
              "浏览器限制插件自行升级版本号：点下方按钮直达扩展页，点一下「重新加载」按钮即可完成升级（无需卸载重装）。";
          }
          if (reloadBtn) reloadBtn.classList.add("hidden");
          if (openPageBtn) {
            openPageBtn.classList.remove("hidden");
            openPageBtn.textContent = "去扩展页点「重新加载」→";
          }
        } else {
          if (descEl) {
            descEl.textContent = "检测到插件脚本已更新，点下方按钮立即刷新生效。";
          }
          if (reloadBtn) {
            reloadBtn.classList.remove("hidden");
            reloadBtn.textContent = "一键刷新生效";
          }
          if (openPageBtn) openPageBtn.classList.add("hidden");
        }
        updateBanner.classList.remove("hidden");
      } else if (updateBanner) {
        updateBanner.classList.add("hidden");
      }

      // Auto-flush offline clips once desktop app is reachable
      flushOfflineQueueInPopup().then((synced) => {
        if (synced > 0) {
          vaultCache = null;
          prefetchVaultCache();
          text.textContent = `智匣已连接 · 已补传 ${synced} 篇`;
        }
      });

      updateClipButtonState();
      return true;
    }
  } catch (_) {}

  bridgeOnline = false;
  pill.className = "status-pill offline";
  text.textContent = "离线暂存模式（自动重连中）";
  offlineBanner.classList.remove("hidden");
  refreshOfflineQueueBadge();
  updateClipButtonState();
  if (reconnectTimer) clearTimeout(reconnectTimer);
  reconnectTimer = setTimeout(() => {
    checkBridgeHealth().then((online) => {
      if (online) {
        vaultCache = null;
        prefetchVaultCache();
        checkCurrentUrlInVault();
      }
    });
  }, 2500);
  return false;
}

function updateClipButtonState() {
  const btn = $("clipBtn");
  const label = $("clipBtnText");
  const isHttp = currentTab && /^https?:\/\//i.test(currentTab.url || "");
  btn.disabled = !isHttp || isClipping;
  if (isClipping) {
    label.textContent = bridgeOnline ? "正在投递到后台队列..." : "正在离线暂存...";
  } else if (!bridgeOnline) {
    label.textContent = "离线暂存本页（桌面端启动后自动同步）";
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
  if (!currentTab || isClipping) return;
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

  if (!bridgeOnline) {
    try {
      const qLen = await enqueueOfflineClip(payload);
      $("resultCat").textContent = `离线暂存 · 待同步 ${qLen} 篇`;
      $("resultSummary").textContent = "已安全暂存在浏览器本地，下次打开 FolioMind 桌面软件时会自动补传并完成 AI 深度识别。";
      $("resultTags").innerHTML = "";
      $("resultCard").classList.remove("hidden");
      refreshOfflineQueueBadge();
    } finally {
      isClipping = false;
      updateClipButtonState();
    }
    return;
  }

  try {
    // Delegate to the persistent background service worker so closing the popup immediately
    // after clicking never cancels the clip request.
    const data = await chrome.runtime.sendMessage({
      type: "CLIP_IN_BACKGROUND",
      payload,
    });
    if (!data || !data.ok) {
      throw new Error((data && data.error) || "提交到桌面端失败");
    }
    if (data.offline) {
      $("resultCat").textContent = `离线暂存 · 待同步 ${data.queueLen ?? 1} 篇`;
      $("resultSummary").textContent = "桌面端连接中断，已安全暂存在浏览器本地，下次启动 FolioMind 后自动补传并识别。";
      $("resultTags").innerHTML = "";
      $("resultCard").classList.remove("hidden");
      refreshOfflineQueueBadge();
      return;
    }
    const item = data.item || {};
    existingRecord = item;
    vaultCache = null; // Invalidate local search cache so newly clipped page shows up immediately
    $("dupDate").textContent = (item.updated_at || "刚刚").slice(0, 10);
    $("duplicateBanner").classList.remove("hidden");

    if (data.queued) {
      $("resultCat").textContent = useAi ? "已秒存 · 后台 AI 提炼队列中" : "已快速写入网页智库";
      $("resultSummary").textContent = useAi
        ? "已写入占位卡片并加入桌面端后台 AI 提炼队列，现在可直接关闭弹窗或切走标签页，提炼完成后卡片会自动更新。"
        : "已快速写入本地网页智库，现在可直接关闭弹窗。";
    } else {
      const metaParts = [item.site_type || "网页", item.category || "未分类"];
      if (item.pricing_model) metaParts.push(item.pricing_model);
      $("resultCat").textContent = metaParts.join(" · ");
      const summaryParts = [];
      if (item.site_positioning) summaryParts.push(`【全站定位】${item.site_positioning}`);
      if (item.summary) summaryParts.push(item.summary);
      $("resultSummary").textContent = summaryParts.join(" ") || "已成功保存到本地网页智库。";
    }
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
  const tokens = query.trim().toLowerCase().split(/\s+/).filter(Boolean);
  const matched = tokens.length > 0
    ? entries.filter((e) => tokens.every((tk) => e.haystack.includes(tk))).map((e) => e.item)
    : entries.map((e) => e.item);

  if (matched.length === 0) {
    container.innerHTML = query.trim()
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
  const verEl = $("extVersionText");
  if (verEl) {
    verEl.textContent = `v${chrome.runtime.getManifest().version || "1.4.0"}`;
  }

  $("useAiToggle").addEventListener("change", (e) => {
    chrome.storage.local.set({ useAi: e.target.checked });
  });

  $("statusPill").addEventListener("click", checkBridgeHealth);
  $("retryBtn").addEventListener("click", initPopupParallel);
  const openExtensionsPage = () => {
    const isEdge = /Edg\//i.test(navigator.userAgent || "");
    const scheme = isEdge ? "edge" : "chrome";
    const extId = chrome.runtime.id;
    chrome.tabs.create({ url: `${scheme}://extensions/?id=${extId}` });
  };

  const reloadBtn = $("reloadExtBtn");
  if (reloadBtn) {
    reloadBtn.addEventListener("click", async () => {
      reloadBtn.disabled = true;
      reloadBtn.textContent = "正在重载...";
      try {
        await chrome.runtime.sendMessage({
          type: "RELOAD_EXTENSION",
          remoteSig: pendingRemoteSig,
          remoteVer: pendingRemoteVer,
        });
      } catch (_) {
        if (pendingRemoteSig) {
          await chrome.storage.local.set({ [EXT_SIG_KEY]: pendingRemoteSig });
        }
        try {
          chrome.runtime.reload();
        } catch (__) {
          openExtensionsPage();
        }
      }
    });
  }
  const openExtPageBtn = $("openExtPageBtn");
  if (openExtPageBtn) {
    openExtPageBtn.addEventListener("click", openExtensionsPage);
  }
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
