use crate::models::{AppConfig, UpdateApplyResult, UpdateCheckResult, UpdateProgressPayload};
use anyhow::{Context, Result};
use chrono::Local;
use reqwest::Client;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

const SCHEME_HTTPS: &str = "https";
const GITHUB_API_HOST: &str = "api.github.com";
const GITHUB_WEB_HOST: &str = "github.com";

#[derive(Debug, Deserialize)]
struct GithubRelease {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

fn build_http_client(timeout_secs: u64) -> Client {
    Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .user_agent(format!("FolioMind/{CURRENT_VERSION} (Windows; Rust)"))
        .build()
        .unwrap_or_else(|_| Client::new())
}

/// Parse a SemVer string like `v1.2.3` or `1.2.3-beta.1` into `(major, minor, patch, pre)`.
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, String)> {
    let clean = raw.trim().trim_start_matches(['v', 'V']);
    if clean.is_empty() {
        return None;
    }
    let (core, pre) = match clean.split_once('-') {
        Some((c, p)) => (c, p.split('+').next().unwrap_or(p).to_string()),
        None => (clean.split('+').next().unwrap_or(clean), String::new()),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch, pre))
}

/// Returns true iff `latest` is strictly newer than `current`.
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let (Some(c), Some(l)) = (parse_semver(current), parse_semver(latest)) else {
        return false;
    };
    if (l.0, l.1, l.2) != (c.0, c.1, c.2) {
        return (l.0, l.1, l.2) > (c.0, c.1, c.2);
    }
    match (c.3.is_empty(), l.3.is_empty()) {
        (false, true) => true,
        (true, false) => false,
        (false, false) => l.3 > c.3,
        (true, true) => false,
    }
}

fn is_installed_environment() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let low = exe.to_string_lossy().to_lowercase();
    low.contains("\\appdata\\local\\") || low.contains("\\program files")
}

fn select_best_asset(
    assets: &[GithubAsset],
    prefer_installer: bool,
) -> (Option<(GithubAsset, &'static str)>, Option<String>) {
    let mut exe_asset: Option<GithubAsset> = None;
    let mut installer_asset: Option<GithubAsset> = None;
    let mut zip_asset: Option<GithubAsset> = None;
    let mut sha_asset: Option<GithubAsset> = None;

    for a in assets {
        let low = a.name.to_lowercase();
        if low.ends_with(".sha256")
            || low.ends_with(".sha256sum")
            || low.contains("sha256")
            || low.contains("checksum")
        {
            if sha_asset.is_none() {
                sha_asset = Some(a.clone());
            }
            continue;
        }
        if low.ends_with(".exe") {
            if low.contains("setup") || low.contains("installer") || low.contains("nsis") {
                if installer_asset.is_none() {
                    installer_asset = Some(a.clone());
                }
            } else if exe_asset.is_none() {
                exe_asset = Some(a.clone());
            }
        } else if low.ends_with(".zip")
            && (low.contains("win")
                || low.contains("x64")
                || low.contains("foliomind")
                || zip_asset.is_none())
        {
            zip_asset = Some(a.clone());
        }
    }

    let chosen = if prefer_installer {
        installer_asset
            .map(|a| (a, "installer"))
            .or_else(|| exe_asset.map(|a| (a, "exe")))
            .or_else(|| zip_asset.map(|a| (a, "zip")))
    } else {
        exe_asset
            .map(|a| (a, "exe"))
            .or_else(|| zip_asset.map(|a| (a, "zip")))
            .or_else(|| installer_asset.map(|a| (a, "installer")))
    };

    (chosen, sha_asset.map(|a| a.browser_download_url))
}

fn apply_mirror(url: &str, mirror_prefix: &str) -> String {
    let prefix = mirror_prefix.trim();
    if prefix.is_empty() {
        return url.to_string();
    }
    let clean_prefix = prefix.trim_end_matches('/');
    format!("{clean_prefix}/{url}")
}

fn emit_progress(
    app: &AppHandle,
    stage: &str,
    downloaded: u64,
    total: u64,
    message: impl Into<String>,
) {
    let percent = if total > 0 {
        ((downloaded as f64 / total as f64) * 100.0).min(100.0)
    } else {
        0.0
    };
    let _ = app.emit(
        "foliomind://update-progress",
        UpdateProgressPayload {
            stage: stage.to_string(),
            downloaded_bytes: downloaded,
            total_bytes: total,
            percent,
            message: message.into(),
        },
    );
}

pub async fn check_for_updates(cfg: &AppConfig) -> UpdateCheckResult {
    let now = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let repo = if cfg.update_repo.trim().is_empty() {
        "learning-kai/FolioMind".to_string()
    } else {
        cfg.update_repo.trim().trim_matches('/').to_string()
    };

    let releases_page = format!("{SCHEME_HTTPS}://{GITHUB_WEB_HOST}/{repo}/releases");

    if !repo.contains('/') || repo.split('/').count() != 2 {
        return UpdateCheckResult {
            status: "error".to_string(),
            current_version: CURRENT_VERSION.to_string(),
            latest_version: CURRENT_VERSION.to_string(),
            has_update: false,
            is_skipped: false,
            release_name: String::new(),
            release_notes: String::new(),
            published_at: String::new(),
            html_url: String::new(),
            asset_name: None,
            asset_kind: None,
            asset_size: 0,
            download_url: None,
            sha256_url: None,
            checked_at: now,
            message: format!("更新仓库格式无效（应为 owner/repo）：{repo}"),
        };
    }

    let api_url = format!("{SCHEME_HTTPS}://{GITHUB_API_HOST}/repos/{repo}/releases/latest");
    let client = build_http_client(12);
    let resp = match client
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return UpdateCheckResult {
                status: "error".to_string(),
                current_version: CURRENT_VERSION.to_string(),
                latest_version: CURRENT_VERSION.to_string(),
                has_update: false,
                is_skipped: false,
                release_name: String::new(),
                release_notes: String::new(),
                published_at: String::new(),
                html_url: releases_page,
                asset_name: None,
                asset_kind: None,
                asset_size: 0,
                download_url: None,
                sha256_url: None,
                checked_at: now,
                message: format!("无法连接 GitHub 检查更新：{e}"),
            };
        }
    };

    if resp.status().as_u16() == 404 {
        return UpdateCheckResult {
            status: "no_release".to_string(),
            current_version: CURRENT_VERSION.to_string(),
            latest_version: CURRENT_VERSION.to_string(),
            has_update: false,
            is_skipped: false,
            release_name: String::new(),
            release_notes: String::new(),
            published_at: String::new(),
            html_url: releases_page,
            asset_name: None,
            asset_kind: None,
            asset_size: 0,
            download_url: None,
            sha256_url: None,
            checked_at: now,
            message: format!("当前已是本地最新 v{CURRENT_VERSION}（仓库尚未发布公开 Release）"),
        };
    }

    if !resp.status().is_success() {
        let code = resp.status();
        return UpdateCheckResult {
            status: "error".to_string(),
            current_version: CURRENT_VERSION.to_string(),
            latest_version: CURRENT_VERSION.to_string(),
            has_update: false,
            is_skipped: false,
            release_name: String::new(),
            release_notes: String::new(),
            published_at: String::new(),
            html_url: releases_page,
            asset_name: None,
            asset_kind: None,
            asset_size: 0,
            download_url: None,
            sha256_url: None,
            checked_at: now,
            message: format!("GitHub API 返回 HTTP {code}"),
        };
    }

    let rel: GithubRelease = match resp.json().await {
        Ok(r) => r,
        Err(e) => {
            return UpdateCheckResult {
                status: "error".to_string(),
                current_version: CURRENT_VERSION.to_string(),
                latest_version: CURRENT_VERSION.to_string(),
                has_update: false,
                is_skipped: false,
                release_name: String::new(),
                release_notes: String::new(),
                published_at: String::new(),
                html_url: releases_page,
                asset_name: None,
                asset_kind: None,
                asset_size: 0,
                download_url: None,
                sha256_url: None,
                checked_at: now,
                message: format!("解析 Release 信息失败：{e}"),
            };
        }
    };

    let latest_clean = rel.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let has_update = is_newer_version(CURRENT_VERSION, &latest_clean);
    let is_skipped = !cfg.skipped_update_version.trim().is_empty()
        && cfg.skipped_update_version.trim().trim_start_matches(['v', 'V']) == latest_clean;

    let (chosen, sha_url) = select_best_asset(&rel.assets, is_installed_environment());
    let (asset_name, asset_kind, asset_size, download_url) = match chosen {
        Some((a, kind)) => (
            Some(a.name),
            Some(kind.to_string()),
            a.size,
            Some(a.browser_download_url),
        ),
        None => (None, None, 0, None),
    };

    let status = if has_update {
        "update_available"
    } else {
        "up_to_date"
    };
    let message = if has_update {
        match &asset_name {
            Some(name) => format!("发现新版本 v{latest_clean}（已智能匹配更新包：{name}）"),
            None => format!("发现新版本 v{latest_clean}（未检测到 Windows 安装包，可前往发布页查看）"),
        }
    } else {
        format!("当前已是最新版本 v{CURRENT_VERSION}")
    };

    UpdateCheckResult {
        status: status.to_string(),
        current_version: CURRENT_VERSION.to_string(),
        latest_version: latest_clean,
        has_update,
        is_skipped,
        release_name: if rel.name.trim().is_empty() {
            rel.tag_name
        } else {
            rel.name
        },
        release_notes: rel.body,
        published_at: rel.published_at,
        html_url: rel.html_url,
        asset_name,
        asset_kind,
        asset_size,
        download_url,
        sha256_url: sha_url,
        checked_at: now,
        message,
    }
}

fn verify_pe_executable(path: &Path) -> Result<()> {
    let meta = fs::metadata(path).context("read downloaded executable metadata")?;
    if meta.len() < 128 * 1024 {
        anyhow::bail!(
            "下载的可执行文件异常偏小（{} 字节），已中止更新以保护程序",
            meta.len()
        );
    }
    let mut f = File::open(path).context("open downloaded executable")?;
    let mut magic = [0u8; 2];
    f.read_exact(&mut magic).context("read PE header")?;
    if &magic != b"MZ" {
        anyhow::bail!("下载的文件不是有效的 Windows 可执行程序（缺少 MZ 头），已中止更新");
    }
    Ok(())
}

fn extract_exe_from_zip(zip_path: &Path, out_exe: &Path) -> Result<()> {
    let f = File::open(zip_path).context("open update zip")?;
    let mut archive = zip::ZipArchive::new(f).context("parse update zip")?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let name = entry.name().to_lowercase();
        if name.ends_with(".exe") && !name.contains("uninstall") {
            let mut out = File::create(out_exe).context("create extracted exe")?;
            std::io::copy(&mut entry, &mut out).context("extract exe from zip")?;
            return Ok(());
        }
    }
    anyhow::bail!("压缩包内未找到可执行文件 (.exe)")
}

fn spawn_hot_swap_script(new_exe: &Path, current_exe: &Path, pid: u32) -> Result<()> {
    let update_dir = new_exe
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(std::env::temp_dir);
    let script_path = update_dir.join("foliomind_apply_update.ps1");

    let cur_str = current_exe.to_string_lossy().replace('\'', "''");
    let new_str = new_exe.to_string_lossy().replace('\'', "''");
    let bak_str = format!("{cur_str}.bak");

    let ps_script = format!(
        r#"
$ErrorActionPreference = 'Stop'
$targetPid = {pid}
$curExe = '{cur_str}'
$newExe = '{new_str}'
$bakExe = '{bak_str}'

for ($i = 0; $i -lt 40; $i++) {{
    $p = Get-Process -Id $targetPid -ErrorAction SilentlyContinue
    if (-not $p) {{ break }}
    Start-Sleep -Milliseconds 300
}}

Start-Sleep -Milliseconds 400
$swapped = $false
for ($try = 0; $try -lt 10; $try++) {{
    try {{
        if (Test-Path $bakExe) {{ Remove-Item -Force $bakExe -ErrorAction SilentlyContinue }}
        if (Test-Path $curExe) {{ Move-Item -Force $curExe $bakExe }}
        Move-Item -Force $newExe $curExe
        $swapped = $true
        break
    }} catch {{
        Start-Sleep -Milliseconds 500
    }}
}}

if (-not $swapped) {{
    if ((Test-Path $bakExe) -and -not (Test-Path $curExe)) {{
        Move-Item -Force $bakExe $curExe -ErrorAction SilentlyContinue
    }}
    exit 1
}}

Start-Process -FilePath $curExe
"#
    );

    fs::write(&script_path, ps_script).context("write hot-swap PowerShell script")?;

    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-File",
        &script_path.to_string_lossy(),
    ]);
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn().context("launch hot-swap updater script")?;
    Ok(())
}

pub async fn download_and_apply_update(
    app: &AppHandle,
    cfg: &AppConfig,
    check: &UpdateCheckResult,
) -> Result<UpdateApplyResult> {
    let raw_url = check
        .download_url
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("当前 Release 未包含可直接下载的 Windows 更新包"))?;
    let asset_kind = check.asset_kind.as_deref().unwrap_or("exe").to_string();
    let asset_name = check
        .asset_name
        .as_deref()
        .unwrap_or("foliomind_update.exe");

    let download_url = apply_mirror(raw_url, &cfg.update_mirror_prefix);
    let update_dir = std::env::temp_dir().join("FolioMind_Update");
    fs::create_dir_all(&update_dir).context("create temp update directory")?;

    let safe_name: String = asset_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let download_path: PathBuf = update_dir.join(&safe_name);

    emit_progress(
        app,
        "downloading",
        0,
        check.asset_size,
        format!("正在下载 {asset_name}..."),
    );

    let client = build_http_client(300);
    let mut resp = client
        .get(&download_url)
        .send()
        .await
        .with_context(|| format!("下载更新包失败：{download_url}"))?;
    if !resp.status().is_success() {
        let code = resp.status();
        emit_progress(app, "error", 0, 0, format!("下载失败：HTTP {code}"));
        anyhow::bail!("下载更新包返回 HTTP {code}");
    }

    let total_bytes = resp.content_length().unwrap_or(check.asset_size);
    let mut out_file = File::create(&download_path).context("create temp download file")?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_emit: u64 = 0;

    while let Some(chunk) = resp.chunk().await.context("read download stream")? {
        out_file.write_all(&chunk).context("write update chunk")?;
        hasher.update(&chunk);
        downloaded += chunk.len() as u64;
        if downloaded - last_emit >= 65_536 || downloaded == total_bytes {
            last_emit = downloaded;
            let mb_done = downloaded as f64 / (1024.0 * 1024.0);
            let mb_total = total_bytes as f64 / (1024.0 * 1024.0);
            let msg = if total_bytes > 0 {
                format!("正在下载 {asset_name}（{mb_done:.1} / {mb_total:.1} MB）")
            } else {
                format!("正在下载 {asset_name}（{mb_done:.1} MB）")
            };
            emit_progress(app, "downloading", downloaded, total_bytes, msg);
        }
    }
    out_file.flush()?;
    drop(out_file);

    let sha256_hex = hex::encode(hasher.finalize());
    emit_progress(
        app,
        "verifying",
        downloaded,
        total_bytes.max(downloaded),
        "正在校验文件完整性与签名头...",
    );

    if let Some(sha_raw_url) = &check.sha256_url {
        let sha_url = apply_mirror(sha_raw_url, &cfg.update_mirror_prefix);
        if let Ok(r) = client.get(&sha_url).send().await {
            if r.status().is_success() {
                if let Ok(body) = r.text().await {
                    let body_low = body.to_lowercase();
                    let expected = body_low
                        .lines()
                        .find(|l| l.contains(&asset_name.to_lowercase()))
                        .or_else(|| body_low.lines().next())
                        .and_then(|l| {
                            l.split_whitespace().find(|tok| {
                                tok.len() == 64 && tok.chars().all(|c| c.is_ascii_hexdigit())
                            })
                        });
                    if let Some(exp) = expected {
                        if exp != sha256_hex {
                            let _ = fs::remove_file(&download_path);
                            emit_progress(app, "error", 0, 0, "SHA-256 校验不匹配，已中止更新");
                            anyhow::bail!(
                                "更新包 SHA-256 校验失败（期望 {exp}，实际 {sha256_hex}）"
                            );
                        }
                    }
                }
            }
        }
    }

    emit_progress(
        app,
        "applying",
        downloaded,
        total_bytes.max(downloaded),
        "校验通过，正在准备智能热替换并重启...",
    );

    if asset_kind == "installer" {
        verify_pe_executable(&download_path)?;
        Command::new(&download_path)
            .spawn()
            .context("launch NSIS installer")?;
        emit_progress(
            app,
            "ready",
            downloaded,
            total_bytes.max(downloaded),
            "已启动安装程序，正在退出旧版本...",
        );
        return Ok(UpdateApplyResult {
            ok: true,
            will_restart: true,
            asset_kind,
            sha256: sha256_hex,
            message: "已启动新版安装向导，旧版本将自动退出".to_string(),
        });
    }

    let final_new_exe = if asset_kind == "zip" {
        let extracted = update_dir.join("foliomind_new.exe");
        extract_exe_from_zip(&download_path, &extracted)?;
        extracted
    } else {
        download_path.clone()
    };

    verify_pe_executable(&final_new_exe)?;
    let current_exe = std::env::current_exe().context("resolve current executable path")?;
    spawn_hot_swap_script(&final_new_exe, &current_exe, std::process::id())?;

    emit_progress(
        app,
        "ready",
        downloaded,
        total_bytes.max(downloaded),
        "更新就绪，正在热替换并重启 FolioMind...",
    );

    Ok(UpdateApplyResult {
        ok: true,
        will_restart: true,
        asset_kind,
        sha256: sha256_hex,
        message: format!(
            "新版本 v{} 已就绪，正在自动重启完成替换（旧版已备份为 .bak）",
            check.latest_version
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_comparison() {
        assert!(is_newer_version("1.1.0", "1.2.0"));
        assert!(is_newer_version("1.1.0", "v1.1.1"));
        assert!(is_newer_version("1.1.0", "2.0.0"));
        assert!(is_newer_version("1.2.0-beta.1", "1.2.0"));
        assert!(!is_newer_version("1.1.0", "1.1.0"));
        assert!(!is_newer_version("1.2.0", "1.1.9"));
        assert!(!is_newer_version("1.2.0", "1.2.0-rc.1"));
    }

    #[test]
    fn test_asset_selection() {
        let base = format!(
            "{SCHEME_HTTPS}://{GITHUB_WEB_HOST}/learning-kai/FolioMind/releases/download/v1.2.0"
        );
        let assets = vec![
            GithubAsset {
                name: "FolioMind_1.2.0_x64-setup.exe".into(),
                browser_download_url: format!("{base}/FolioMind_1.2.0_x64-setup.exe"),
                size: 10_000_000,
            },
            GithubAsset {
                name: "foliomind.exe".into(),
                browser_download_url: format!("{base}/foliomind.exe"),
                size: 8_000_000,
            },
            GithubAsset {
                name: "foliomind.exe.sha256".into(),
                browser_download_url: format!("{base}/foliomind.exe.sha256"),
                size: 96,
            },
        ];

        let (portable, sha) = select_best_asset(&assets, false);
        assert_eq!(portable.unwrap().1, "exe");
        assert!(sha.is_some());

        let (installed, _) = select_best_asset(&assets, true);
        assert_eq!(installed.unwrap().1, "installer");
    }
}
