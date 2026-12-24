const BRIDGE_PORT = 41937;
const BRIDGE_CANDIDATES = [
  `${"http"}://127.0.0.1:${BRIDGE_PORT}`,
  `${"http"}://localhost:${BRIDGE_PORT}`,
];
let BRIDGE_BASE = BRIDGE_CANDIDATES[0];
const HEARTBEAT_ALARM = "foliomind-bridge-heartbeat";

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

const MENU_CLIP_PAGE = "foliomind-clip-page";
const MENU_CLIP_SELECTION = "foliomind-clip-selection";
const MENU_CLIP_LINK = "foliomind-clip-link";

function setupContextMenus() {
  chrome.contextMenus.removeAll(() => {
    chrome.contextMenus.create({
      id: MENU_CLIP_PAGE,
      title: "📌 收藏当前网页到 FolioMind 网页智库",
      contexts: ["page"],
    });
    chrome.contextMenus.create({
      id: MENU_CLIP_SELECTION,
      title: "✨ 收藏选中片段到 FolioMind 网页智库",
      contexts: ["selection"],
    });
    chrome.contextMenus.create({
      id: MENU_CLIP_LINK,
      title: "🔗 收藏此链接到 FolioMind 网页智库",
      contexts: ["link"],
    });
  });
}

const OFFLINE_QUEUE_KEY = "offlineClipQueue";
const EXT_SIG_KEY = "lastLoadedExtSig";
const EXT_RELOAD_GUARD_KEY = "lastAutoReloadedSig";

async function enqueueOfflineClip(payload) {
  try {
    const data = await chrome.storage.local.get({ [OFFLINE_QUEUE_KEY]: [] });
    const list = Array.isArray(data[OFFLINE_QUEUE_KEY]) ? data[OFFLINE_QUEUE_KEY] : [];
    const filtered = list.filter((x) => x.url !== payload.url);
    filtered.unshift({ ...payload, queued_at: Date.now() });
    await chrome.storage.local.set({ [OFFLINE_QUEUE_KEY]: filtered.slice(0, 50) });
    return filtered.length;
  } catch (_) {
    return 0;
  }
}

async function flushOfflineQueue() {
  try {
    const data = await chrome.storage.local.get({ [OFFLINE_QUEUE_KEY]: [] });
    const list = Array.isArray(data[OFFLINE_QUEUE_KEY]) ? data[OFFLINE_QUEUE_KEY] : [];
    if (list.length === 0) return 0;
    const remaining = [];
    let synced = 0;
    for (const item of list) {
      try {
        await sendClipToDesktop(item);
        synced += 1;
      } catch (_) {
        remaining.push(item);
      }
    }
    await chrome.storage.local.set({ [OFFLINE_QUEUE_KEY]: remaining });
    if (synced > 0) {
      setBadge("✓", "#2E7D4F", 3500);
      notify("离线暂存已自动同步", `已将 ${synced} 篇离线收藏自动写入 FolioMind 网页智库。`);
    }
    return synced;
  } catch (_) {
    return 0;
  }
}

async function checkDesktopHealthAndAutoUpdate() {
  try {
    const res = await fetchBridge("/api/health", {}, 1600);
    const data = await res.json();
    if (!data || !data.ok) return;

    // Keep toolbar icon quietly synced (clear offline dot if previously shown)
    chrome.action.setBadgeText({ text: "" });

    // 1. Flush any offline-queued clips now that desktop app is online
    await flushOfflineQueue();

    // 2. Auto-detect extension disk updates & hot-reload unpacked extension in place
    const localVer = chrome.runtime.getManifest().version || "";
    const remoteVer = data.extension_version || "";
    const remoteSig = data.extension_build_sig || "";
    const stored = await chrome.storage.local.get({
      [EXT_SIG_KEY]: "",
      [EXT_RELOAD_GUARD_KEY]: "",
    });
    const curSig = stored[EXT_SIG_KEY] || "";
    if (!curSig && remoteSig) {
      await chrome.storage.local.set({ [EXT_SIG_KEY]: remoteSig });
      if (remoteVer && remoteVer !== localVer && stored[EXT_RELOAD_GUARD_KEY] !== `${remoteVer}:${remoteSig}`) {
        await chrome.storage.local.set({ [EXT_RELOAD_GUARD_KEY]: `${remoteVer}:${remoteSig}` });
        chrome.runtime.reload();
      }
      return;
    }
    const sigChanged = remoteSig && curSig && remoteSig !== curSig;
    const verChanged = remoteVer && localVer && remoteVer !== localVer;
    const guardToken = `${remoteVer}:${remoteSig}`;
    if ((verChanged || sigChanged) && stored[EXT_RELOAD_GUARD_KEY] !== guardToken) {
      await chrome.storage.local.set({
        [EXT_SIG_KEY]: remoteSig,
        [EXT_RELOAD_GUARD_KEY]: guardToken,
      });
      chrome.runtime.reload();
    }
  } catch (_) {
    chrome.action.setBadgeText({ text: "·" });
    chrome.action.setBadgeBackgroundColor({ color: "#8c7a6b" });
  }
}

function ensureHeartbeatAlarm() {
  try {
    chrome.alarms.create(HEARTBEAT_ALARM, { periodInMinutes: 0.5 });
  } catch (_) {}
}

chrome.runtime.onInstalled.addListener(() => {
  setupContextMenus();
  ensureHeartbeatAlarm();
  checkDesktopHealthAndAutoUpdate();
});

chrome.runtime.onStartup.addListener(() => {
  setupContextMenus();
  ensureHeartbeatAlarm();
  checkDesktopHealthAndAutoUpdate();
});

chrome.alarms.onAlarm.addListener((alarm) => {
  if (alarm && alarm.name === HEARTBEAT_ALARM) {
    checkDesktopHealthAndAutoUpdate();
  }
});

ensureHeartbeatAlarm();

function setBadge(text, color, clearAfterMs = 0) {
  chrome.action.setBadgeText({ text });
  if (color) {
    chrome.action.setBadgeBackgroundColor({ color });
  }
  if (clearAfterMs > 0) {
    setTimeout(() => chrome.action.setBadgeText({ text: "" }), clearAfterMs);
  }
}

function notify(title, message) {
  chrome.notifications.create({
    type: "basic",
    iconUrl: "icons/icon128.png",
    title,
    message,
  });
}

// Executed inside the active webpage to read live rendered DOM content
// (supports WeChat MP, Zhihu, Feishu, Notion, Bilibili, login-walled pages & SPAs)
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

async function extractFromTab(tabId) {
  try {
    const results = await chrome.scripting.executeScript({
      target: { tabId },
      func: domExtractFunction,
    });
    if (results && results[0] && results[0].result) {
      return results[0].result;
    }
  } catch (_) {}
  return null;
}

async function getUseAiPref() {
  try {
    const data = await chrome.storage.local.get({ useAi: true });
    return data.useAi !== false;
  } catch (_) {
    return true;
  }
}

async function sendClipToDesktop(payload) {
  const res = await fetch(`${BRIDGE_BASE}/api/web/clip`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(payload),
  });
  const data = await res.json();
  if (!res.ok || !data.ok) {
    throw new Error(data.error || `HTTP ${res.status}`);
  }
  return { item: data.item, queued: Boolean(data.queued) };
}

function renderInPageToast(state, title, subtitle, durationMs) {
  const HOST_ID = "foliomind-clip-toast-host";
  let host = document.getElementById(HOST_ID);
  if (!host) {
    host = document.createElement("div");
    host.id = HOST_ID;
    host.style.cssText =
      "position:fixed;top:18px;right:20px;z-index:2147483647;pointer-events:none;";
    document.documentElement.appendChild(host);
  }
  const shadow = host.shadowRoot || host.attachShadow({ mode: "open" });
  if (host.__fmTimer) {
    clearTimeout(host.__fmTimer);
    host.__fmTimer = null;
  }

  const palette = {
    loading: { accent: "#B83B28", bg: "#FBF8F3", border: "rgba(184,59,40,0.28)", badge: "●" },
    success: { accent: "#2E7D4F", bg: "#F7FBF8", border: "rgba(46,125,79,0.28)", badge: "✓" },
    offline: { accent: "#A27B38", bg: "#FDFBF5", border: "rgba(162,123,56,0.32)", badge: "存" },
    error: { accent: "#C62828", bg: "#FDF6F6", border: "rgba(198,40,40,0.32)", badge: "!" },
  }[state] || { accent: "#B83B28", bg: "#FBF8F3", border: "rgba(184,59,40,0.28)", badge: "●" };

  shadow.innerHTML = `
    <style>
      @keyframes fmSlideIn {
        from { opacity: 0; transform: translateY(-10px) scale(0.97); }
        to { opacity: 1; transform: translateY(0) scale(1); }
      }
      @keyframes fmPulse {
        0%, 100% { opacity: 1; }
        50% { opacity: 0.35; }
      }
      .pill {
        pointer-events: auto;
        cursor: pointer;
        display: flex;
        align-items: flex-start;
        gap: 10px;
        max-width: 340px;
        padding: 11px 14px;
        border-radius: 12px;
        background: ${palette.bg};
        border: 1px solid ${palette.border};
        box-shadow: 0 10px 28px rgba(24, 20, 16, 0.14), 0 2px 6px rgba(24, 20, 16, 0.06);
        font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif;
        color: #1F1C18;
        animation: fmSlideIn 180ms cubic-bezier(0.2, 0.9, 0.3, 1);
        transition: opacity 220ms ease, transform 220ms ease;
      }
      .pill.hide {
        opacity: 0;
        transform: translateY(-6px);
      }
      .dot {
        width: 20px;
        height: 20px;
        border-radius: 999px;
        background: ${palette.accent};
        color: #fff;
        font-size: 11px;
        font-weight: 700;
        display: flex;
        align-items: center;
        justify-content: center;
        flex-shrink: 0;
        margin-top: 1px;
        ${state === "loading" ? "animation: fmPulse 1s infinite;" : ""}
      }
      .body { min-width: 0; }
      .title {
        font-size: 13px;
        font-weight: 600;
        line-height: 1.35;
        color: #1F1C18;
      }
      .sub {
        margin-top: 2px;
        font-size: 11.5px;
        line-height: 1.4;
        color: #6E655A;
        overflow: hidden;
        text-overflow: ellipsis;
        display: -webkit-box;
        -webkit-line-clamp: 2;
        -webkit-box-orient: vertical;
        word-break: break-word;
      }
    </style>
    <div class="pill" id="fmPill" title="点击关闭">
      <div class="dot">${palette.badge}</div>
      <div class="body">
        <div class="title"></div>
        <div class="sub"></div>
      </div>
    </div>
  `;
  const titleEl = shadow.querySelector(".title");
  const subEl = shadow.querySelector(".sub");
  const pillEl = shadow.querySelector("#fmPill");
  if (titleEl) titleEl.textContent = title || "";
  if (subEl) {
    subEl.textContent = subtitle || "";
    if (!subtitle) subEl.style.display = "none";
  }
  const dismiss = () => {
    if (pillEl) pillEl.classList.add("hide");
    setTimeout(() => {
      if (host && host.parentNode) host.remove();
    }, 230);
  };
  if (pillEl) pillEl.addEventListener("click", dismiss);
  if (durationMs > 0) {
    host.__fmTimer = setTimeout(dismiss, durationMs);
  }
}

async function showInPageToast(tabId, state, title, subtitle, durationMs = 2400) {
  if (!tabId) return;
  try {
    await chrome.scripting.executeScript({
      target: { tabId },
      func: renderInPageToast,
      args: [state, title, subtitle, durationMs],
    });
  } catch (_) {}
}

async function quickClipTab(tab, overrideSelection = "", overrideUrl = "") {
  const targetUrl = overrideUrl || tab?.url || "";
  if (!/^https?:\/\//i.test(targetUrl)) {
    notify("无法收藏此页面", "浏览器内部设置页或本地空白页无法加入网页智库。");
    return;
  }

  setBadge("...", "#B83B28");
  const tabId = tab?.id;
  showInPageToast(
    tabId,
    "loading",
    "正在存入 FolioMind 智匣...",
    tab?.title || targetUrl,
    0
  );

  let payload = {
    url: targetUrl,
    title: tab?.title || "",
    favicon_url: tab?.favIconUrl || "",
    selected_text: overrideSelection || "",
    user_note: "",
    use_ai: true,
  };

  try {
    const useAi = await getUseAiPref();
    if (overrideUrl) {
      payload = {
        url: overrideUrl,
        title: "",
        user_note: "",
        use_ai: useAi,
      };
    } else {
      const extracted = tabId ? await extractFromTab(tabId) : null;
      payload = extracted
        ? {
            ...extracted,
            selected_text: overrideSelection || extracted.selected_text || "",
            user_note: "",
            use_ai: useAi,
          }
        : {
            url: targetUrl,
            title: tab?.title || "",
            favicon_url: tab?.favIconUrl || "",
            selected_text: overrideSelection || "",
            user_note: "",
            use_ai: useAi,
          };
    }

    const { item, queued } = await sendClipToDesktop(payload);
    setBadge("✓", "#2E7D4F", 3500);
    const toastTitle = queued
      ? "已秒存智匣 · 后台 AI 提炼中"
      : item.ai_analyzed
      ? `已收录 · ${item.category}`
      : "已快速收录到网页智库";
    const toastSub = queued
      ? `${item.title || item.domain}（提炼完自动同步 Obsidian）`
      : `${item.title}${item.summary ? " · " + item.summary.slice(0, 60) : ""}`;
    showInPageToast(tabId, "success", toastTitle, toastSub, 2400);
    notify(toastTitle, toastSub);
  } catch (err) {
    const msg = String(err || "");
    if (msg.includes("Failed to fetch")) {
      const qLen = await enqueueOfflineClip(payload);
      setBadge("存", "#A27B38", 4000);
      const offTitle = "桌面端未启动 · 已暂存离线队列";
      const offSub = `当前共暂存 ${qLen} 篇，下次打开智匣将自动补传入库`;
      showInPageToast(tabId, "offline", offTitle, offSub, 3200);
      notify(offTitle, offSub);
    } else {
      setBadge("!", "#C62828", 4000);
      showInPageToast(tabId, "error", "收藏到网页智库失败", msg.slice(0, 120), 3800);
      notify("收藏到网页智库失败", msg.slice(0, 120));
    }
  }
}

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId === MENU_CLIP_PAGE) {
    await quickClipTab(tab);
  } else if (info.menuItemId === MENU_CLIP_SELECTION) {
    await quickClipTab(tab, info.selectionText || "");
  } else if (info.menuItemId === MENU_CLIP_LINK && info.linkUrl) {
    await quickClipTab(tab, "", info.linkUrl);
  }
});

chrome.commands.onCommand.addListener(async (command) => {
  if (command === "quick-clip-page") {
    const [tab] = await chrome.tabs.query({ active: true, currentWindow: true });
    if (tab) {
      await quickClipTab(tab);
    }
  }
});

// Allow popup.js to hand off clips and extension reloads to the persistent service worker
// so closing the popup immediately never cancels the operation.
chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (!msg) return false;
  if (msg.type === "RELOAD_EXTENSION") {
    const sig = msg.remoteSig || "";
    const ver = msg.remoteVer || "";
    const updates = {};
    if (sig) updates[EXT_SIG_KEY] = sig;
    if (ver || sig) updates[EXT_RELOAD_GUARD_KEY] = `${ver}:${sig}`;
    chrome.storage.local.set(updates).finally(() => {
      sendResponse({ ok: true });
      setTimeout(() => {
        try {
          chrome.runtime.reload();
        } catch (_) {}
      }, 120);
    });
    return true;
  }
  if (msg.type !== "CLIP_IN_BACKGROUND" || !msg.payload) {
    return false;
  }
  setBadge("...", "#B83B28");
  sendClipToDesktop(msg.payload)
    .then(({ item, queued }) => {
      setBadge("✓", "#2E7D4F", 3500);
      sendResponse({ ok: true, queued, item });
    })
    .catch(async (err) => {
      const errStr = String(err || "");
      if (errStr.includes("Failed to fetch")) {
        const qLen = await enqueueOfflineClip(msg.payload);
        setBadge("存", "#A27B38", 4000);
        sendResponse({ ok: true, offline: true, queueLen: qLen });
      } else {
        setBadge("!", "#C62828", 4000);
        sendResponse({ ok: false, error: errStr });
      }
    });
  return true;
});
