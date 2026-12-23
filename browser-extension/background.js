const BRIDGE_HOST = "127.0.0.1";
const BRIDGE_PORT = 41937;
const BRIDGE_BASE = `${"http"}://${BRIDGE_HOST}:${BRIDGE_PORT}`;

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

chrome.runtime.onInstalled.addListener(() => {
  setupContextMenus();
});

chrome.runtime.onStartup.addListener(() => {
  setupContextMenus();
});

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
  return data.item;
}

async function quickClipTab(tab, overrideSelection = "", overrideUrl = "") {
  const targetUrl = overrideUrl || tab?.url || "";
  if (!/^https?:\/\//i.test(targetUrl)) {
    notify("无法收藏此页面", "浏览器内部设置页或本地空白页无法加入网页智库。");
    return;
  }

  setBadge("...", "#B83B28");
  try {
    const useAi = await getUseAiPref();
    let payload;
    if (overrideUrl) {
      payload = {
        url: overrideUrl,
        title: "",
        user_note: "",
        use_ai: useAi,
      };
    } else {
      const extracted = tab?.id ? await extractFromTab(tab.id) : null;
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

    const item = await sendClipToDesktop(payload);
    setBadge("✓", "#2E7D4F", 3500);
    notify(
      item.ai_analyzed ? `已收录 · ${item.category}` : "已快速收录到网页智库",
      `${item.title}\n${item.summary ? item.summary.slice(0, 72) : item.domain}`
    );
  } catch (err) {
    setBadge("!", "#C62828", 4000);
    const msg = String(err || "");
    if (msg.includes("Failed to fetch")) {
      notify(
        "请先打开 FolioMind 桌面软件",
        "未连接到本机 FolioMind（智匣），打开桌面软件后再试即可一键入库。"
      );
    } else {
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
