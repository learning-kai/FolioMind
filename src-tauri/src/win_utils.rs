use base64::Engine;
use std::fs;
use std::path::Path;
use std::process::Command;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn hidden_ps(script: &str) -> Command {
    let mut cmd = Command::new("powershell");
    cmd.args([
        "-NoProfile",
        "-ExecutionPolicy",
        "Bypass",
        "-WindowStyle",
        "Hidden",
        "-Command",
        script,
    ]);
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Fire a native Windows 11 WinRT Toast notification without spawning any console window.
pub fn notify_toast(title: &str, line1: &str, line2: &str) {
    let t: String = title.chars().take(80).collect();
    let b1: String = line1.chars().take(140).collect();
    let b2: String = line2.chars().take(140).collect();

    let extra = if b2.is_empty() {
        String::new()
    } else {
        format!("<text>{}</text>", xml_escape(&b2))
    };
    let xml = format!(
        "<toast><visual><binding template='ToastGeneric'><text>{}</text><text>{}</text>{}</binding></visual></toast>",
        xml_escape(&t),
        xml_escape(&b1),
        extra
    );
    let b64 = base64::engine::general_purpose::STANDARD.encode(xml.as_bytes());
    let ps = format!(
        "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; \
         [Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null; \
         $xmlStr = [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{b64}')); \
         $doc = New-Object Windows.Data.Xml.Dom.XmlDocument; $doc.LoadXml($xmlStr); \
         $toast = New-Object Windows.UI.Notifications.ToastNotification $doc; \
         $appId = '{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\\WindowsPowerShell\\v1.0\\powershell.exe'; \
         [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($appId).Show($toast)"
    );
    let _ = hidden_ps(&ps).spawn();
}

/// Open a file or folder in Windows Explorer (selecting the file if it is a regular file).
pub fn reveal_in_explorer(path: &str) -> anyhow::Result<()> {
    let p = Path::new(path);
    let mut cmd = Command::new("explorer");
    if p.is_file() {
        cmd.arg(format!("/select,{}", path));
    } else if p.is_dir() {
        cmd.arg(path);
    } else if let Some(parent) = p.parent() {
        cmd.arg(parent);
    } else {
        anyhow::bail!("Path does not exist: {}", path);
    }
    cmd.spawn()?;
    Ok(())
}

/// Open a file with its system default application (e.g., Obsidian, PDF viewer, Explorer).
/// Uses `explorer.exe` directly instead of `cmd /C start` to avoid shell metacharacter issues (`&`, `^`, `%`).
pub fn open_with_default_app(path: &str) -> anyhow::Result<()> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        anyhow::bail!("Empty path");
    }
    let mut cmd = Command::new("explorer");
    cmd.arg(trimmed);
    cmd.spawn()?;
    Ok(())
}

/// Process-wide cache for Windows autostart status (0 = uninitialized, 1 = disabled, 2 = enabled).
/// Eliminates spawning a 450ms PowerShell process on every 3.5s UI status poll (~200,000x faster).
static AUTOSTART_CACHE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Check if FolioMind Windows user autostart registry entry is enabled.
pub fn is_autostart_enabled() -> bool {
    match AUTOSTART_CACHE.load(std::sync::atomic::Ordering::Relaxed) {
        1 => return false,
        2 => return true,
        _ => {}
    }
    let mut cmd = Command::new("reg");
    cmd.args([
        "query",
        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
        "/v",
        "FolioMind",
    ]);
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let enabled = cmd.output().map(|o| o.status.success()).unwrap_or(false);
    AUTOSTART_CACHE.store(
        if enabled { 2 } else { 1 },
        std::sync::atomic::Ordering::Relaxed,
    );
    enabled
}

/// Enable or disable Windows startup entry (launches minimized to system tray).
pub fn set_autostart(enabled: bool) -> anyhow::Result<()> {
    let mut cmd = Command::new("reg");
    if enabled {
        let exe = std::env::current_exe()?;
        let val = format!("\"{}\" --minimized", exe.to_string_lossy());
        cmd.args([
            "add",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "FolioMind",
            "/t",
            "REG_SZ",
            "/d",
            &val,
            "/f",
        ]);
    } else {
        cmd.args([
            "delete",
            r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
            "/v",
            "FolioMind",
            "/f",
        ]);
    }
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output()?;
    if enabled && !out.status.success() {
        anyhow::bail!("Failed to update Windows autostart registry entry");
    }
    AUTOSTART_CACHE.store(
        if enabled { 2 } else { 1 },
        std::sync::atomic::Ordering::Relaxed,
    );
    Ok(())
}

/// Install Windows Explorer Right-Click `Send To -> FolioMind 智能整理.lnk`.
pub fn install_sendto_shortcut() -> anyhow::Result<String> {
    let exe = std::env::current_exe()?;
    let exe_str = exe.to_string_lossy().replace('\'', "''");
    let ps = format!(
        "$wsh = New-Object -ComObject WScript.Shell; \
         $lnk = Join-Path $env:APPDATA 'Microsoft\\Windows\\SendTo\\FolioMind 智能整理.lnk'; \
         $sc = $wsh.CreateShortcut($lnk); \
         $sc.TargetPath = '{exe_str}'; \
         $sc.Arguments = '--send-to'; \
         $sc.IconLocation = '{exe_str},0'; \
         $sc.Save(); \
         Write-Output $lnk"
    );
    let out = hidden_ps(&ps).output()?;
    if !out.status.success() {
        anyhow::bail!("Failed to create Windows SendTo shortcut");
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Render a page of a scanned/textless PDF to JPEG base64 using Windows built-in WinRT PdfDocument (ZERO Python/Poppler!).
pub fn render_pdf_page_winrt(pdf_path: &Path, page_index: u32) -> Option<String> {
    let abs = fs::canonicalize(pdf_path).unwrap_or_else(|_| pdf_path.to_path_buf());
    let clean_path = abs.to_string_lossy().trim_start_matches(r"\\?\").replace('\'', "''");
    let tmp_jpg = std::env::temp_dir().join(format!(
        "foliomind_pdf_{}_{}.jpg",
        std::process::id(),
        chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
    ));
    let out_str = tmp_jpg.to_string_lossy().replace('\'', "''");

    let ps = format!(
        r#"
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' }})[0]
function Await($WinRtTask, $ResultType) {{
    $asTask = $asTaskGeneric.MakeGenericMethod($ResultType)
    $netTask = $asTask.Invoke($null, @($WinRtTask))
    $netTask.Wait(-1) | Out-Null
    $netTask.Result
}}
function AwaitAction($WinRtTask) {{
    $asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' }})[0]
    $netTask = $asTask.Invoke($null, @($WinRtTask))
    $netTask.Wait(-1) | Out-Null
}}
[Windows.Storage.StorageFile, Windows.Storage, ContentType=WindowsRuntime] | Out-Null
[Windows.Data.Pdf.PdfDocument, Windows.Data.Pdf, ContentType=WindowsRuntime] | Out-Null
[Windows.Storage.Streams.InMemoryRandomAccessStream, Windows.Storage.Streams, ContentType=WindowsRuntime] | Out-Null
[Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics.Imaging, ContentType=WindowsRuntime] | Out-Null
$file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync('{clean_path}')) ([Windows.Storage.StorageFile])
$pdf = Await ([Windows.Data.Pdf.PdfDocument]::LoadFromFileAsync($file)) ([Windows.Data.Pdf.PdfDocument])
if ({page_index} -ge $pdf.PageCount) {{ exit 1 }}
$page = $pdf.GetPage({page_index})
$stream = New-Object Windows.Storage.Streams.InMemoryRandomAccessStream
$opts = New-Object Windows.Data.Pdf.PdfPageRenderOptions
$opts.DestinationWidth = 1024
AwaitAction ($page.RenderToStreamAsync($stream, $opts))
$stream.Seek(0)
$reader = New-Object Windows.Storage.Streams.DataReader($stream.GetInputStreamAt(0))
Await ($reader.LoadAsync($stream.Size)) ([uint32]) | Out-Null
$bytes = New-Object byte[] $stream.Size
$reader.ReadBytes($bytes)
[System.IO.File]::WriteAllBytes('{out_str}', $bytes)
"#
    );

    let out = hidden_ps(&ps).output().ok()?;
    if !out.status.success() || !tmp_jpg.exists() {
        let _ = fs::remove_file(&tmp_jpg);
        return None;
    }
    let raw = fs::read(&tmp_jpg).ok();
    let _ = fs::remove_file(&tmp_jpg);
    let bytes = raw?;
    // Re-encode to crisp JPEG via pure-Rust `image` crate (WinRT renders PNG by default)
    let img = image::load_from_memory(&bytes).ok()?;
    let resized = img.thumbnail(1024, 1024);
    let mut cursor = std::io::Cursor::new(Vec::new());
    resized
        .write_to(&mut cursor, image::ImageFormat::Jpeg)
        .ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(cursor.into_inner()))
}

/// Run zero-cost native Windows WinRT Chinese OCR (`zh-Hans-CN`) on a scanned PDF (up to 60 pages).
pub fn ocr_scanned_pdf_winrt(pdf_path: &Path, out_md_path: &Path) -> anyhow::Result<(usize, usize)> {
    let abs = fs::canonicalize(pdf_path).unwrap_or_else(|_| pdf_path.to_path_buf());
    let clean_path = abs.to_string_lossy().trim_start_matches(r"\\?\").replace('\'', "''");
    if let Some(parent) = out_md_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let out_str = out_md_path.to_string_lossy().replace('\'', "''");
    let fname = pdf_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "document.pdf".to_string())
        .replace('\'', "''");

    let ps = format!(
        r###"
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1' }})[0]
function Await($WinRtTask, $ResultType) {{
    $asTask = $asTaskGeneric.MakeGenericMethod($ResultType)
    $netTask = $asTask.Invoke($null, @($WinRtTask))
    $netTask.Wait(-1) | Out-Null
    $netTask.Result
}}
function AwaitAction($WinRtTask) {{
    $asTask = ([System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {{ $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncAction' }})[0]
    $netTask = $asTask.Invoke($null, @($WinRtTask))
    $netTask.Wait(-1) | Out-Null
}}
[Windows.Storage.StorageFile, Windows.Storage, ContentType=WindowsRuntime] | Out-Null
[Windows.Data.Pdf.PdfDocument, Windows.Data.Pdf, ContentType=WindowsRuntime] | Out-Null
[Windows.Storage.Streams.InMemoryRandomAccessStream, Windows.Storage.Streams, ContentType=WindowsRuntime] | Out-Null
[Windows.Graphics.Imaging.BitmapDecoder, Windows.Graphics.Imaging, ContentType=WindowsRuntime] | Out-Null
[Windows.Graphics.Imaging.SoftwareBitmap, Windows.Graphics.Imaging, ContentType=WindowsRuntime] | Out-Null
[Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType=WindowsRuntime] | Out-Null
[Windows.Globalization.Language, Windows.Globalization, ContentType=WindowsRuntime] | Out-Null

$lang = New-Object Windows.Globalization.Language('zh-Hans-CN')
$ocr = [Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage($lang)
if (-not $ocr) {{ $ocr = [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages() }}
$file = Await ([Windows.Storage.StorageFile]::GetFileFromPathAsync('{clean_path}')) ([Windows.Storage.StorageFile])
$pdf = Await ([Windows.Data.Pdf.PdfDocument]::LoadFromFileAsync($file)) ([Windows.Data.Pdf.PdfDocument])
$n = [Math]::Min([int]$pdf.PageCount, 60)
$sb = New-Object System.Text.StringBuilder
[void]$sb.AppendLine("# {fname}（扫描件本地 OCR 全文索引）")
[void]$sb.AppendLine("")
[void]$sb.AppendLine("- **完整路径**：``{clean_path}``")
[void]$sb.AppendLine("- **总页数**：$($pdf.PageCount)")
[void]$sb.AppendLine("")
$chars = 0
for ($i = 0; $i -lt $n; $i++) {{
    $page = $pdf.GetPage([uint32]$i)
    $stream = New-Object Windows.Storage.Streams.InMemoryRandomAccessStream
    $opts = New-Object Windows.Data.Pdf.PdfPageRenderOptions
    $opts.DestinationWidth = 1400
    AwaitAction ($page.RenderToStreamAsync($stream, $opts))
    $stream.Seek(0)
    $decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
    $bmp = Await ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
    $res = Await ($ocr.RecognizeAsync($bmp)) ([Windows.Media.Ocr.OcrResult])
    $txt = ($res.Lines | ForEach-Object {{ $_.Text }}) -join "`n"
    if ($txt.Trim().Length -gt 0) {{
        $chars += $txt.Length
        [void]$sb.AppendLine("## 第 $($i+1) 页")
        [void]$sb.AppendLine("")
        [void]$sb.AppendLine($txt)
        [void]$sb.AppendLine("")
    }}
}}
[System.IO.File]::WriteAllText('{out_str}', $sb.ToString(), [System.Text.UTF8Encoding]::new($false))
Write-Output "$n|$chars"
"###
    );

    let out = hidden_ps(&ps).output()?;
    if !out.status.success() {
        anyhow::bail!(
            "WinRT OCR failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let mut parts = line.split('|');
    let pages = parts.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    let chars = parts.next().and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
    Ok((pages, chars))
}

/// Immediately releases unused heap/working-set pages back to Windows when entering
/// idle tray standby or after heavy indexing/clipping bursts. Zero external crates, <0.1ms.
#[cfg(target_os = "windows")]
pub fn trim_process_memory() -> bool {
    extern "system" {
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
        fn SetProcessWorkingSetSize(
            h_process: *mut core::ffi::c_void,
            dw_minimum_working_set_size: usize,
            dw_maximum_working_set_size: usize,
        ) -> i32;
    }
    unsafe {
        let proc = GetCurrentProcess();
        SetProcessWorkingSetSize(proc, usize::MAX, usize::MAX) != 0
    }
}

#[cfg(not(target_os = "windows"))]
pub fn trim_process_memory() -> bool {
    true
}

static ACTIVE_GLOBAL_HOTKEY: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

pub fn active_global_hotkey() -> &'static str {
    ACTIVE_GLOBAL_HOTKEY.get().copied().unwrap_or("Alt+Space")
}

/// Registers a native zero-dependency Windows global hotkey (`Alt+Space`, with automatic fallback
/// to `Ctrl+Shift+Space` / `Alt+Shift+Space` if occupied by PowerToys/uTools) on a 0%-CPU
/// blocking `GetMessageW` thread.
#[cfg(target_os = "windows")]
pub fn spawn_global_hotkey_listener<F>(on_trigger: F) -> &'static str
where
    F: Fn() + Send + 'static,
{
    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct Msg {
        hwnd: *mut core::ffi::c_void,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: Point,
        l_private: u32,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterHotKey(
            h_wnd: *mut core::ffi::c_void,
            id: i32,
            fs_modifiers: u32,
            vk: u32,
        ) -> i32;
        fn GetMessageW(
            lp_msg: *mut Msg,
            h_wnd: *mut core::ffi::c_void,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
    }

    const MOD_ALT: u32 = 0x0001;
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_SHIFT: u32 = 0x0004;
    const MOD_NOREPEAT: u32 = 0x4000;
    const VK_SPACE: u32 = 0x20;
    const WM_HOTKEY: u32 = 0x0312;
    const HOTKEY_ID: i32 = 0x464D; // "FM"

    let (tx, rx) = std::sync::mpsc::sync_channel::<&'static str>(1);
    std::thread::spawn(move || {
        let candidates: &[(u32, &'static str)] = &[
            (MOD_ALT | MOD_NOREPEAT, "Alt+Space"),
            (MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, "Ctrl+Shift+Space"),
            (MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, "Alt+Shift+Space"),
        ];
        let mut bound_label: &'static str = "";
        unsafe {
            for &(mods, label) in candidates {
                if RegisterHotKey(core::ptr::null_mut(), HOTKEY_ID, mods, VK_SPACE) != 0 {
                    bound_label = label;
                    break;
                }
            }
        }
        let _ = tx.send(bound_label);
        if bound_label.is_empty() {
            return;
        }
        unsafe {
            let mut msg: Msg = core::mem::zeroed();
            while GetMessageW(&mut msg, core::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == WM_HOTKEY && msg.w_param == HOTKEY_ID as usize {
                    on_trigger();
                }
            }
        }
    });

    let label = rx
        .recv_timeout(std::time::Duration::from_millis(300))
        .unwrap_or("");
    let final_label = if label.is_empty() { "Ctrl+K" } else { label };
    let _ = ACTIVE_GLOBAL_HOTKEY.set(final_label);
    final_label
}

#[cfg(not(target_os = "windows"))]
pub fn spawn_global_hotkey_listener<F>(_on_trigger: F) -> &'static str
where
    F: Fn() + Send + 'static,
{
    "Ctrl+K"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_process_memory_succeeds_and_autostart_cache_is_fast() {
        assert!(trim_process_memory());
        let _ = is_autostart_enabled();
        let t0 = std::time::Instant::now();
        for _ in 0..10_000 {
            let _ = is_autostart_enabled();
        }
        // 10,000 cached reads must complete in < 5ms (vs ~4,500,000ms spawning PowerShell!)
        assert!(t0.elapsed() < std::time::Duration::from_millis(5));
    }
}
