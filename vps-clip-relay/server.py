"""
FolioMind Mobile Clip Relay (VPS Buffer & Extractor)
----------------------------------------------------
Dual-port FastAPI + SQLite WAL service designed to pair with FolioMind desktop:
  1. Public Ingress (default 127.0.0.1:8765, behind Caddy HTTPS):
     - GET  /health
     - POST /v1/inbox   (Bearer auth + invalid-token rate limit)
  2. Private Sync API (default 0.0.0.0:8766 or Tailscale IP:8766):
     - GET  /v1/health
     - GET  /v1/pending?limit=15
     - GET  /v1/assets/{clip_id}/{filename}
     - POST /v1/ack/{clip_id}
     - POST /v1/retry/{clip_id}
"""

from __future__ import annotations

import asyncio
import hashlib
import hmac
import json
import mimetypes
import os
import re
import shutil
import sqlite3
import time
import uuid
from collections import defaultdict
from contextlib import asynccontextmanager
from pathlib import Path
from typing import Any
from urllib.parse import parse_qsl, urlencode, urljoin, urlparse, urlunparse

import httpx
import trafilatura
import uvicorn
from bs4 import BeautifulSoup
from fastapi import Depends, FastAPI, Header, HTTPException, Request
from fastapi.responses import FileResponse
from pydantic import BaseModel, Field

VERSION = "1.0.0"

DATA_DIR = Path(os.environ.get("CLIP_DATA_DIR", "/data"))
DB_PATH = DATA_DIR / "clips.db"
ASSETS_DIR = DATA_DIR / "assets"

PUBLIC_HOST = os.environ.get("PUBLIC_HOST", "0.0.0.0")
PUBLIC_PORT = int(os.environ.get("PUBLIC_PORT", "8765"))
SYNC_HOST = os.environ.get("SYNC_HOST", "0.0.0.0")
SYNC_PORT = int(os.environ.get("SYNC_PORT", "8766"))

INBOX_TOKEN = os.environ.get("CLIP_INBOX_TOKEN", "").strip()
SYNC_TOKEN = os.environ.get("CLIP_SYNC_TOKEN", "").strip() or INBOX_TOKEN
DOWNLOAD_IMAGES = os.environ.get("CLIP_DOWNLOAD_IMAGES", "true").lower() in ("1", "true", "yes")
MAX_IMAGES_PER_CLIP = int(os.environ.get("CLIP_MAX_IMAGES", "20"))
MAX_IMAGE_BYTES = int(os.environ.get("CLIP_MAX_IMAGE_BYTES", str(8 * 1024 * 1024)))

USER_AGENT = (
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) "
    "AppleWebKit/537.36 (KHTML, like Gecko) "
    "Chrome/131.0.0.0 Safari/537.36"
)

TRACKING_PARAMS = {
    "utm_source", "utm_medium", "utm_campaign", "utm_term", "utm_content",
    "spm", "spm_id_from", "vd_source", "from_spmid", "share_source",
    "share_medium", "share_plat", "share_session_id", "share_tag",
    "xsec_token", "xsec_source", "apptime", "share_id", "xhsshare",
    "chksm", "scene", "subscene", "clicktime", "enterid", "mpshare",
    "fbclid", "gclid", "igshid",
}

URL_REGEX = re.compile(r"https?://[^\s<>\"'\]）)，。！？；、]+", re.IGNORECASE)
MD_IMG_REGEX = re.compile(r"!\[([^\]]*)\]\((https?://[^)\s]+)(?:\s+\"[^\"]*\")?\)")

# Simple in-memory rate limit for failed Bearer auth attempts: 10 failures / 60s -> 5 min block
_auth_failures: dict[str, list[float]] = defaultdict(list)
_auth_blocked_until: dict[str, float] = {}


def init_db() -> None:
    DATA_DIR.mkdir(parents=True, exist_ok=True)
    ASSETS_DIR.mkdir(parents=True, exist_ok=True)
    with sqlite3.connect(DB_PATH) as conn:
        conn.execute("PRAGMA journal_mode=WAL;")
        conn.execute(
            """
            CREATE TABLE IF NOT EXISTS clips (
                id TEXT PRIMARY KEY,
                raw_text TEXT NOT NULL,
                url TEXT NOT NULL,
                final_url TEXT DEFAULT '',
                note TEXT DEFAULT '',
                source TEXT DEFAULT '',
                status TEXT NOT NULL DEFAULT 'queued',
                title TEXT DEFAULT '',
                description TEXT DEFAULT '',
                site_name TEXT DEFAULT '',
                author TEXT DEFAULT '',
                cover_image TEXT DEFAULT '',
                favicon_url TEXT DEFAULT '',
                headings_json TEXT DEFAULT '[]',
                main_text TEXT DEFAULT '',
                assets_json TEXT DEFAULT '[]',
                error TEXT DEFAULT '',
                created_at REAL NOT NULL,
                updated_at REAL NOT NULL
            )
            """
        )
        conn.execute("CREATE INDEX IF NOT EXISTS idx_clips_status ON clips(status, created_at);")
        conn.commit()


def db_conn() -> sqlite3.Connection:
    conn = sqlite3.connect(DB_PATH, timeout=15)
    conn.row_factory = sqlite3.Row
    return conn


def verify_token(expected: str):
    async def _dep(
        request: Request,
        authorization: str | None = Header(default=None),
        x_api_token: str | None = Header(default=None),
    ) -> None:
        if not expected:
            return
        client_ip = request.client.host if request.client else "unknown"
        now = time.time()
        if _auth_blocked_until.get(client_ip, 0) > now:
            raise HTTPException(status_code=429, detail="Too many failed auth attempts")

        provided = ""
        if authorization and authorization.lower().startswith("bearer "):
            provided = authorization[7:].strip()
        elif x_api_token:
            provided = x_api_token.strip()

        if not provided or not hmac.compare_digest(provided, expected):
            fails = [t for t in _auth_failures[client_ip] if now - t < 60]
            fails.append(now)
            _auth_failures[client_ip] = fails
            if len(fails) >= 10:
                _auth_blocked_until[client_ip] = now + 300
                raise HTTPException(status_code=429, detail="Rate limited after repeated auth failures")
            raise HTTPException(status_code=401, detail="Invalid or missing Bearer token")

    return _dep


def extract_url_from_text(raw_text: str) -> str:
    m = URL_REGEX.search(raw_text or "")
    if not m:
        return ""
    return m.group(0).rstrip(".,;:!?\"'）)】》")


def strip_tracking_params(url: str) -> str:
    try:
        parsed = urlparse(url)
        kept = [(k, v) for k, v in parse_qsl(parsed.query, keep_blank_values=True) if k.lower() not in TRACKING_PARAMS]
        return urlunparse(parsed._replace(query=urlencode(kept)))
    except Exception:
        return url


def extract_headings_and_meta(html: str, base_url: str) -> dict[str, Any]:
    soup = BeautifulSoup(html, "lxml")

    def meta_val(*keys: str) -> str:
        for k in keys:
            tag = soup.find("meta", attrs={"property": k}) or soup.find("meta", attrs={"name": k})
            if tag and tag.get("content"):
                val = str(tag["content"]).strip()
                if val:
                    return val
        return ""

    title = meta_val("og:title", "twitter:title")
    if not title and soup.title and soup.title.string:
        title = soup.title.string.strip()

    description = meta_val("og:description", "description", "twitter:description")
    site_name = meta_val("og:site_name")
    author = meta_val("author", "article:author")
    cover_image = meta_val("og:image", "twitter:image")
    if cover_image:
        cover_image = urljoin(base_url, cover_image)

    favicon_url = ""
    icon_tag = soup.find("link", rel=lambda r: r and any("icon" in x.lower() for x in (r if isinstance(r, list) else [r])))
    if icon_tag and icon_tag.get("href"):
        favicon_url = urljoin(base_url, str(icon_tag["href"]))

    headings: list[str] = []
    for h in soup.find_all(["h1", "h2", "h3"]):
        txt = " ".join(h.get_text(" ", strip=True).split())
        if 2 <= len(txt) <= 120 and txt not in headings:
            headings.append(txt)
        if len(headings) >= 18:
            break

    # Special handling for WeChat Official Account articles (mp.weixin.qq.com)
    if "mp.weixin.qq.com" in base_url:
        wx_title = soup.select_one("#activity-name")
        if wx_title:
            t = wx_title.get_text(" ", strip=True)
            if t:
                title = t
        wx_author = soup.select_one("#js_name")
        if wx_author:
            a = wx_author.get_text(" ", strip=True)
            if a:
                author = a
                site_name = site_name or "微信公众号"
        # Convert lazy data-src to src so downstream extractors see images
        for img in soup.select("#js_content img"):
            if img.get("data-src") and not img.get("src"):
                img["src"] = img["data-src"]

    return {
        "title": title,
        "description": description,
        "site_name": site_name,
        "author": author,
        "cover_image": cover_image,
        "favicon_url": favicon_url,
        "headings": headings,
        "soup": soup,
    }


def html_to_markdown(html: str, url: str, soup: BeautifulSoup) -> str:
    # For WeChat Official Accounts, extract #js_content cleanly to preserve images & paragraphs
    if "mp.weixin.qq.com" in url:
        content_node = soup.select_one("#js_content")
        if content_node:
            md = trafilatura.extract(
                str(content_node),
                url=url,
                output_format="markdown",
                include_links=True,
                include_images=True,
                include_tables=True,
                favor_recall=True,
            )
            if md and len(md.strip()) >= 80:
                return md.strip()

    md = trafilatura.extract(
        html,
        url=url,
        output_format="markdown",
        include_links=True,
        include_images=True,
        include_tables=True,
        favor_recall=True,
    )
    if md and len(md.strip()) >= 80:
        return md.strip()

    # Fallback: readable text from BeautifulSoup
    for bad in soup(["script", "style", "noscript", "svg", "nav", "footer"]):
        bad.decompose()
    lines = [ln.strip() for ln in soup.get_text("\n").splitlines() if ln.strip()]
    return "\n\n".join(lines)[:40000]


async def localize_images(
    client: httpx.AsyncClient,
    clip_id: str,
    markdown_text: str,
    page_url: str,
) -> tuple[str, list[str]]:
    if not DOWNLOAD_IMAGES or not markdown_text:
        return markdown_text, []

    matches = list(MD_IMG_REGEX.finditer(markdown_text))
    if not matches:
        return markdown_text, []

    clip_assets_dir = ASSETS_DIR / clip_id
    downloaded: list[str] = []
    url_to_local: dict[str, str] = {}

    for m in matches:
        img_url = m.group(2).strip()
        if img_url in url_to_local:
            continue
        if len(downloaded) >= MAX_IMAGES_PER_CLIP:
            break
        try:
            headers = {"User-Agent": USER_AGENT}
            if "qpic.cn" in img_url or "weixin.qq.com" in page_url:
                headers["Referer"] = "https://mp.weixin.qq.com/"
            else:
                headers["Referer"] = page_url

            resp = await client.get(img_url, headers=headers, timeout=15.0, follow_redirects=True)
            if resp.status_code != 200 or len(resp.content) > MAX_IMAGE_BYTES or len(resp.content) < 256:
                continue

            ctype = resp.headers.get("content-type", "").split(";")[0].strip().lower()
            ext = mimetypes.guess_extension(ctype) or ".jpg"
            if ext in (".jpe", ".jpeg"):
                ext = ".jpg"
            if ext not in (".jpg", ".png", ".webp", ".gif", ".svg"):
                ext = ".jpg"

            digest = hashlib.sha256(img_url.encode("utf-8")).hexdigest()[:12]
            fname = f"img_{len(downloaded)+1:02d}_{digest}{ext}"
            clip_assets_dir.mkdir(parents=True, exist_ok=True)
            (clip_assets_dir / fname).write_bytes(resp.content)
            downloaded.append(fname)
            url_to_local[img_url] = f"assets/{fname}"
        except Exception:
            continue

    if not url_to_local:
        return markdown_text, []

    def _replace(match: re.Match[str]) -> str:
        alt = match.group(1)
        orig = match.group(2).strip()
        mapped = url_to_local.get(orig)
        return f"![{alt}]({mapped})" if mapped else match.group(0)

    rewritten = MD_IMG_REGEX.sub(_replace, markdown_text)
    return rewritten, downloaded


async def process_one_clip(clip_id: str) -> None:
    with db_conn() as conn:
        row = conn.execute("SELECT * FROM clips WHERE id = ?", (clip_id,)).fetchone()
        if not row:
            return
        conn.execute(
            "UPDATE clips SET status = 'fetching', updated_at = ? WHERE id = ?",
            (time.time(), clip_id),
        )
        conn.commit()

    raw_url = row["url"]
    raw_text = row["raw_text"]

    try:
        async with httpx.AsyncClient(
            headers={"User-Agent": USER_AGENT, "Accept-Language": "zh-CN,zh;q=0.9,en;q=0.8"},
            follow_redirects=True,
            timeout=25.0,
        ) as client:
            resp = await client.get(raw_url)
            final_url = strip_tracking_params(str(resp.url))
            html = resp.text if resp.status_code < 400 else ""

            if html:
                meta = extract_headings_and_meta(html, final_url)
                md = html_to_markdown(html, final_url, meta["soup"])
                md, assets = await localize_images(client, clip_id, md, final_url)
                title = meta["title"] or urlparse(final_url).netloc
                desc = meta["description"]
                site_name = meta["site_name"] or urlparse(final_url).netloc
                author = meta["author"]
                cover_image = meta["cover_image"]
                favicon_url = meta["favicon_url"]
                headings = meta["headings"]
            else:
                title = urlparse(final_url).netloc or raw_url
                desc = f"抓取返回 HTTP {resp.status_code}，已保留原始链接与分享文本"
                site_name = urlparse(final_url).netloc
                author = ""
                cover_image = ""
                favicon_url = ""
                headings = []
                md = f"原始链接：{final_url}\n\n分享内容：\n{raw_text}"
                assets = []

        with db_conn() as conn:
            conn.execute(
                """
                UPDATE clips
                SET final_url = ?, title = ?, description = ?, site_name = ?,
                    author = ?, cover_image = ?, favicon_url = ?,
                    headings_json = ?, main_text = ?, assets_json = ?,
                    status = 'fetched', error = '', updated_at = ?
                WHERE id = ?
                """,
                (
                    final_url,
                    title,
                    desc,
                    site_name,
                    author,
                    cover_image,
                    favicon_url,
                    json.dumps(headings, ensure_ascii=False),
                    md,
                    json.dumps(assets, ensure_ascii=False),
                    time.time(),
                    clip_id,
                ),
            )
            conn.commit()
    except Exception as exc:
        # Never drop a mobile clip on network/anti-bot error: store fallback card so FolioMind still receives it
        fallback_md = f"原始链接：{raw_url}\n\n分享原文：\n{raw_text}\n\n（VPS 自动抓取受限：{exc}）"
        with db_conn() as conn:
            conn.execute(
                """
                UPDATE clips
                SET final_url = ?, title = ?, description = ?, main_text = ?,
                    status = 'fetched', error = ?, updated_at = ?
                WHERE id = ?
                """,
                (
                    raw_url,
                    urlparse(raw_url).netloc or raw_url,
                    f"自动抓取受限，已保留链接与批注（{exc}）",
                    fallback_md,
                    str(exc),
                    time.time(),
                    clip_id,
                ),
            )
            conn.commit()


async def worker_loop() -> None:
    while True:
        try:
            with db_conn() as conn:
                rows = conn.execute(
                    "SELECT id FROM clips WHERE status = 'queued' ORDER BY created_at ASC LIMIT 3"
                ).fetchall()
            for r in rows:
                await process_one_clip(r["id"])
        except Exception as exc:
            print(f"[worker] error: {exc}")
        await asyncio.sleep(2.0)


# -------------------- Models --------------------
class InboxPayload(BaseModel):
    raw_text: str = Field(default="", description="URL or mixed share text from iOS/Android")
    url: str = Field(default="", description="Optional explicit URL")
    note: str = Field(default="", description="Optional user annotation")
    source: str = Field(default="mobile", description="ios_shortcut | android_http_shortcuts | mobile")


# -------------------- Public App (Caddy -> 8765) --------------------
@asynccontextmanager
async def public_lifespan(_app: FastAPI):
    init_db()
    task = asyncio.create_task(worker_loop())
    try:
        yield
    finally:
        task.cancel()


public_app = FastAPI(title="FolioMind Public Clip Inbox", version=VERSION, lifespan=public_lifespan)


@public_app.get("/health")
async def public_health():
    return {"ok": True, "service": "foliomind-clip-inbox", "version": VERSION}


@public_app.post("/v1/inbox", status_code=202, dependencies=[Depends(verify_token(INBOX_TOKEN))])
async def ingest_clip(payload: InboxPayload):
    raw_combined = payload.url.strip() or payload.raw_text.strip()
    extracted = extract_url_from_text(raw_combined)
    if not extracted:
        raise HTTPException(status_code=400, detail="No valid http/https URL found in raw_text or url")

    cleaned_url = strip_tracking_params(extracted)
    clip_id = uuid.uuid4().hex[:16]
    now = time.time()

    with db_conn() as conn:
        conn.execute(
            """
            INSERT INTO clips (id, raw_text, url, note, source, status, created_at, updated_at)
            VALUES (?, ?, ?, ?, ?, 'queued', ?, ?)
            """,
            (clip_id, raw_combined, cleaned_url, payload.note.strip(), payload.source.strip(), now, now),
        )
        conn.commit()

    return {"ok": True, "id": clip_id, "url": cleaned_url, "status": "queued"}


# -------------------- Private Sync App (Tailscale -> 8766) --------------------
sync_app = FastAPI(title="FolioMind Tailscale Sync API", version=VERSION)


@sync_app.get("/v1/health", dependencies=[Depends(verify_token(SYNC_TOKEN))])
async def sync_health():
    with db_conn() as conn:
        pending = conn.execute("SELECT COUNT(*) FROM clips WHERE status = 'fetched'").fetchone()[0]
        queued = conn.execute("SELECT COUNT(*) FROM clips WHERE status IN ('queued', 'fetching')").fetchone()[0]
    return {"ok": True, "version": VERSION, "pending": pending, "queued": queued}


@sync_app.get("/v1/pending", dependencies=[Depends(verify_token(SYNC_TOKEN))])
async def list_pending(limit: int = 15):
    limit = max(1, min(limit, 50))
    with db_conn() as conn:
        rows = conn.execute(
            "SELECT * FROM clips WHERE status = 'fetched' ORDER BY created_at ASC LIMIT ?",
            (limit,),
        ).fetchall()
        total = conn.execute("SELECT COUNT(*) FROM clips WHERE status = 'fetched'").fetchone()[0]

    items = []
    for r in rows:
        items.append(
            {
                "id": r["id"],
                "url": r["url"],
                "final_url": r["final_url"],
                "title": r["title"],
                "description": r["description"],
                "site_name": r["site_name"],
                "author": r["author"],
                "cover_image": r["cover_image"],
                "favicon_url": r["favicon_url"],
                "headings": json.loads(r["headings_json"] or "[]"),
                "main_text": r["main_text"],
                "note": r["note"],
                "source": r["source"],
                "assets": json.loads(r["assets_json"] or "[]"),
            }
        )
    return {"ok": True, "items": items, "remaining": max(0, total - len(items))}


@sync_app.get("/v1/assets/{clip_id}/{filename}", dependencies=[Depends(verify_token(SYNC_TOKEN))])
async def get_asset(clip_id: str, filename: str):
    if ".." in clip_id or ".." in filename or "/" in filename or "\\" in filename:
        raise HTTPException(status_code=400, detail="Invalid asset path")
    target = ASSETS_DIR / clip_id / filename
    if not target.is_file():
        raise HTTPException(status_code=404, detail="Asset not found")
    return FileResponse(target)


@sync_app.post("/v1/ack/{clip_id}", dependencies=[Depends(verify_token(SYNC_TOKEN))])
async def ack_clip(clip_id: str):
    with db_conn() as conn:
        cur = conn.execute(
            "UPDATE clips SET status = 'acked', updated_at = ? WHERE id = ?",
            (time.time(), clip_id),
        )
        conn.commit()
        if cur.rowcount == 0:
            raise HTTPException(status_code=404, detail="Clip not found")

    # Cleanup temporary localized images after desktop confirms ingestion
    asset_dir = ASSETS_DIR / clip_id
    if asset_dir.is_dir():
        shutil.rmtree(asset_dir, ignore_errors=True)
    return {"ok": True, "id": clip_id, "status": "acked"}


@sync_app.post("/v1/retry/{clip_id}", dependencies=[Depends(verify_token(SYNC_TOKEN))])
async def retry_clip(clip_id: str):
    with db_conn() as conn:
        cur = conn.execute(
            "UPDATE clips SET status = 'queued', error = '', updated_at = ? WHERE id = ?",
            (time.time(), clip_id),
        )
        conn.commit()
        if cur.rowcount == 0:
            raise HTTPException(status_code=404, detail="Clip not found")
    return {"ok": True, "id": clip_id, "status": "queued"}


async def serve_both() -> None:
    init_db()
    pub_cfg = uvicorn.Config(public_app, host=PUBLIC_HOST, port=PUBLIC_PORT, log_level="info")
    sync_cfg = uvicorn.Config(sync_app, host=SYNC_HOST, port=SYNC_PORT, log_level="info")
    pub_server = uvicorn.Server(pub_cfg)
    sync_server = uvicorn.Server(sync_cfg)
    await asyncio.gather(pub_server.serve(), sync_server.serve())


if __name__ == "__main__":
    asyncio.run(serve_both())
