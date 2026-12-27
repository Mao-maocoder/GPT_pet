use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sysinfo::System;
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, PhysicalPosition, State, WebviewWindow,
};

#[derive(Debug, Clone, Deserialize)]
pub struct HitRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl HitRect {
    fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x && x <= self.x + self.w && y >= self.y && y <= self.y + self.h
    }
}

#[derive(Deserialize)]
struct MenuRegion {
    id: u32,
    bounds: HitRect,
    anchor: Option<[f64; 2]>,
}

#[derive(Default)]
struct MenuHover {
    id: u32,
    entered: bool,
    outside_since: Option<Instant>,
    dismissed: bool,
}

impl MenuHover {
    fn should_close(&mut self, menu: &MenuRegion, x: f64, y: f64, now: Instant) -> bool {
        if self.id != menu.id {
            *self = Self {
                id: menu.id,
                ..Self::default()
            };
        }
        if self.dismissed {
            return false;
        }
        if menu.bounds.contains(x, y) {
            self.entered = true;
            self.outside_since = None;
            return false;
        }
        // 右键尾尖时鼠标可能还在菜单外，停在原处不关，给移入菜单留出时间。
        if !self.entered
            && menu
                .anchor
                .is_some_and(|[ax, ay]| (x - ax).hypot(y - ay) <= 4.0)
        {
            self.outside_since = None;
            return false;
        }
        let delay = if self.entered { 200 } else { 500 };
        let since = self.outside_since.get_or_insert(now);
        self.dismissed = now.duration_since(*since) >= Duration::from_millis(delay);
        self.dismissed
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;

    fn menu(id: u32) -> MenuRegion {
        MenuRegion {
            id,
            bounds: HitRect {
                x: 115.,
                y: 38.,
                w: 213.,
                h: 376.,
            },
            anchor: Some([80., 270.]),
        }
    }

    #[test]
    fn brief_exit_cancels_and_leaving_the_window_closes_once() {
        let mut hover = MenuHover::default();
        let m = menu(1);
        let start = Instant::now();
        let mut close = |ms, x| hover.should_close(&m, x, 270., start + Duration::from_millis(ms));
        assert!(!close(0, 200.));
        assert!(!close(50, 80.));
        assert!(!close(220, 120.));
        assert!(!close(800, 328.));
        assert!(!close(900, -80.));
        assert!(!close(1099, -90.));
        assert!(close(1100, -90.));
        assert!(!close(1500, -90.));
    }

    #[test]
    fn right_click_outside_menu_and_fast_reopen_have_independent_grace_periods() {
        let mut hover = MenuHover::default();
        let start = Instant::now();
        let mut close =
            |ms, id, x| hover.should_close(&menu(id), x, 270., start + Duration::from_millis(ms));
        assert!(!close(0, 1, 80.));
        assert!(!close(1500, 1, 81.));
        assert!(!close(1600, 1, 100.));
        assert!(!close(2000, 1, 110.));
        assert!(!close(2040, 1, 130.));
        assert!(!close(2080, 1, 80.));
        assert!(!close(2350, 2, 60.));
        assert!(close(2850, 2, 40.));
        assert!(!close(3000, 3, 120.));
    }
}

#[derive(Default)]
pub struct HitTestState {
    pub regions: Vec<HitRect>,
    pub dragging: bool,
    menu: Option<MenuRegion>,
}

pub type SharedHitState = Arc<Mutex<HitTestState>>;

#[derive(Debug, Clone, Serialize)]
pub struct PerchTarget {
    pub hwnd: u64,
    pub title: String,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub perch_center_x: i32,
}

#[derive(Debug, Clone, Serialize)]
struct TelemetryPayload {
    cpu: f32,
    ram: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AgentStatePayload {
    #[serde(default)]
    state: Option<String>,
    text: Option<String>,
    quota: Option<String>,
    duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuotaWindowInfo {
    pub remaining_percent: i64,
    pub resets_at_unix: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CodexQuotaSnapshot {
    pub ok: bool,
    pub five_hour: Option<QuotaWindowInfo>,
    pub weekly: Option<QuotaWindowInfo>,
    pub updated_at_unix: i64,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct QuotaCacheState {
    pub latest: Option<CodexQuotaSnapshot>,
    observed_at: Option<std::time::SystemTime>,
    pub cached_exe: Option<std::path::PathBuf>,
}

pub type SharedQuotaState = Arc<Mutex<QuotaCacheState>>;
pub type SharedQuotaLock = Arc<tokio::sync::Mutex<()>>;
type SharedCodexActivity = Arc<Mutex<codex_bridge::Bridge>>;

mod agent_api;
mod codex_bridge;
mod plugin_install;
use plugin_install::{codex_plugin_status, install_codex_plugin};
mod codex_activity;
#[cfg(any(windows, test))]
mod desktop_reviews;
#[cfg(any(target_os = "macos", test))]
mod mac_tools;
mod quota;

mod codex_quota {
    use super::{quota, CodexQuotaSnapshot, SharedQuotaLock, SharedQuotaState};
    use std::path::{Path, PathBuf};
    use std::process::Stdio;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};
    use sysinfo::{ProcessesToUpdate, System};
    use tauri::{AppHandle, Emitter};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::process::Command;

    fn now_unix() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0)
    }

    #[cfg(target_os = "macos")]
    fn resolve_candidate(path: &Path) -> Option<PathBuf> {
        let cli = super::mac_tools::cli_path(path);
        super::mac_tools::executable(&cli).then_some(cli)
    }

    #[cfg(not(target_os = "macos"))]
    fn resolve_candidate(path: &Path) -> Option<PathBuf> {
        if !path.is_file() {
            return None;
        }
        if let Some(parent) = path.parent() {
            let inner = parent
                .join("resources")
                .join(if cfg!(target_os = "windows") {
                    "codex.exe"
                } else {
                    "codex"
                });
            if inner.is_file() {
                return Some(inner);
            }
        }
        Some(path.to_path_buf())
    }

    #[cfg(windows)]
    fn from_install_root(root: &Path) -> Option<PathBuf> {
        let bin_name = if cfg!(target_os = "windows") {
            "codex.exe"
        } else {
            "codex"
        };
        for rel in [
            Path::new("app").join("resources").join(bin_name),
            Path::new("resources").join(bin_name),
            Path::new("bin").join(bin_name),
        ] {
            if let Some(found) = resolve_candidate(&root.join(rel)) {
                return Some(found);
            }
        }
        None
    }

    pub(super) async fn locate_codex_exe(state: &SharedQuotaState) -> Result<PathBuf, String> {
        if let Ok(guard) = state.lock() {
            if let Some(ref p) = guard.cached_exe {
                if p.is_file() {
                    return Ok(p.clone());
                }
            }
        }

        let store = |found: PathBuf| -> PathBuf {
            if let Ok(mut guard) = state.lock() {
                guard.cached_exe = Some(found.clone());
            }
            found
        };

        // 1. Explicit CODEX_PATH environment variable
        if let Some(env_p) = std::env::var_os("CODEX_PATH") {
            if let Some(found) = resolve_candidate(Path::new(&env_p)) {
                return Ok(store(found));
            }
        }

        #[cfg(target_os = "macos")]
        if let Some(found) = super::mac_tools::installed_cli() {
            return Ok(store(found));
        }

        // 2. Running Codex desktop/CLI process
        {
            let mut sys = System::new();
            sys.refresh_processes(ProcessesToUpdate::All, true);
            for proc_info in sys.processes().values() {
                let name = proc_info.name().to_string_lossy().to_ascii_lowercase();
                if name == "codex.exe" || name == "codex" {
                    if let Some(exe) = proc_info.exe() {
                        if let Some(found) = resolve_candidate(exe) {
                            let s = found.to_string_lossy().to_ascii_lowercase();
                            if !cfg!(target_os = "windows")
                                || s.ends_with("resources\\codex.exe")
                                || s.ends_with("codex\\codex.exe")
                            {
                                return Ok(store(found));
                            }
                        }
                    }
                }
            }
        }

        // 3. Global npm @openai/codex vendor binary on Windows
        #[cfg(target_os = "windows")]
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let npm_vendor = Path::new(&appdata).join(
                r"npm\node_modules\@openai\codex\node_modules\@openai\codex-win32-x64\vendor\x86_64-pc-windows-msvc\codex\codex.exe",
            );
            if let Some(found) = resolve_candidate(&npm_vendor) {
                return Ok(store(found));
            }
        }

        // 4. System PATH directories (macOS handled above, including Finder)
        #[cfg(not(target_os = "macos"))]
        {
            let bin_name = if cfg!(target_os = "windows") {
                "codex.exe"
            } else {
                "codex"
            };
            if let Some(path_var) = std::env::var_os("PATH") {
                for dir in std::env::split_paths(&path_var) {
                    if let Some(found) = resolve_candidate(&dir.join(bin_name)) {
                        return Ok(store(found));
                    }
                    #[cfg(target_os = "windows")]
                    {
                        let sub = dir.join(
                        r"node_modules\@openai\codex\node_modules\@openai\codex-win32-x64\vendor\x86_64-pc-windows-msvc\codex\codex.exe",
                    );
                        if let Some(found) = resolve_candidate(&sub) {
                            return Ok(store(found));
                        }
                    }
                }
            }
        }
        // 5. Common Windows install roots & Microsoft Store OpenAI.Codex package
        #[cfg(target_os = "windows")]
        {
            for env_key in ["LOCALAPPDATA", "ProgramFiles"] {
                if let Some(base) = std::env::var_os(env_key) {
                    let base_path = Path::new(&base);
                    for sub in [
                        base_path.join("Programs").join("Codex"),
                        base_path.join("Codex"),
                    ] {
                        if let Some(found) = from_install_root(&sub) {
                            return Ok(store(found));
                        }
                    }
                }
            }

            let mut ps = Command::new("powershell.exe");
            ps.args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-AppxPackage -Name OpenAI.Codex | ForEach-Object { $_.InstallLocation }",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(0x08000000);

            if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(10), ps.output()).await {
                if out.status.success() {
                    let text = String::from_utf8_lossy(&out.stdout);
                    for line in text.lines() {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            if let Some(found) = from_install_root(Path::new(trimmed)) {
                                return Ok(store(found));
                            }
                        }
                    }
                }
            }
        }

        Err("notFound".to_string())
    }

    fn classify_error(raw: &str) -> String {
        let lower = raw.to_ascii_lowercase();
        if lower.contains("401")
            || lower.contains("not authenticated")
            || lower.contains("not logged in")
            || lower.contains("authentication required")
            || lower.contains("sign in")
            || lower.contains("log in")
        {
            "login".to_string()
        } else if lower.contains("429") || lower.contains("too many requests") {
            "rateLimit".to_string()
        } else if lower.contains("error sending request")
            || lower.contains("connection")
            || lower.contains("network")
            || lower.contains("timed out")
            || lower.contains("timeout")
        {
            "timeout".to_string()
        } else {
            "quotaError".to_string()
        }
    }

    pub(super) async fn rpc_call(
        stdin: &mut tokio::process::ChildStdin,
        lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
        id: u64,
        method: &str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, String> {
        let payload = serde_json::json!({
            "id": id,
            "method": method,
            "params": params,
        });
        let mut line_bytes = payload.to_string().into_bytes();
        line_bytes.push(b'\n');
        stdin
            .write_all(&line_bytes)
            .await
            .map_err(|_| "Codex 进程写入失败".to_string())?;
        stdin
            .flush()
            .await
            .map_err(|_| "Codex 进程刷新失败".to_string())?;

        while let Some(line) = lines
            .next_line()
            .await
            .map_err(|_| "connection".to_string())?
        {
            let Ok(msg) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            if msg.get("id").and_then(|v| v.as_u64()) != Some(id) {
                continue;
            }
            if let Some(err) = msg.get("error") {
                let raw_msg = err
                    .get("message")
                    .and_then(|m| m.as_str())
                    .unwrap_or("Codex 接口返回错误");
                return Err(if method == "hooks/list" {
                    raw_msg.to_owned()
                } else {
                    classify_error(raw_msg)
                });
            }
            return Ok(msg
                .get("result")
                .cloned()
                .unwrap_or(serde_json::Value::Null));
        }
        Err("Codex 连接已关闭".to_string())
    }

    pub(super) fn command(exe: &Path) -> Result<Command, String> {
        #[cfg(target_os = "macos")]
        {
            let path =
                std::env::join_paths(super::mac_tools::search_dirs()).map_err(|e| e.to_string())?;
            let mut cmd = Command::new(exe);
            cmd.env("PATH", path);
            Ok(cmd)
        }
        #[cfg(not(target_os = "macos"))]
        Ok(Command::new(exe))
    }

    async fn query_once(exe: &Path, direct: bool) -> Result<CodexQuotaSnapshot, String> {
        let mut cmd = command(exe)?;
        if direct {
            for key in quota::PROXY_KEYS {
                cmd.env_remove(key);
            }
        }
        cmd.arg("app-server")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);

        #[cfg(target_os = "windows")]
        {
            cmd.creation_flags(0x08000000);
        }

        let fut = async move {
            let mut child = cmd.spawn().map_err(|_| "无法启动 Codex 服务".to_string())?;
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| "无法打开输入流".to_string())?;
            let stdout = child
                .stdout
                .take()
                .ok_or_else(|| "无法打开输出流".to_string())?;
            let mut lines = BufReader::new(stdout).lines();

            rpc_call(
                &mut stdin,
                &mut lines,
                1,
                "initialize",
                serde_json::json!({
                    "clientInfo": {
                        "name": "gpt_dragon_pet",
                        "title": "GPT Dragon Pet",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }),
            )
            .await?;

            stdin
                .write_all(b"{\"method\":\"initialized\"}\n")
                .await
                .map_err(|_| "初始化确认发送失败".to_string())?;
            let _ = stdin.flush().await;

            let result = rpc_call(
                &mut stdin,
                &mut lines,
                2,
                "account/rateLimits/read",
                serde_json::json!({}),
            )
            .await?;

            drop(stdin);
            let _ = child.kill().await;

            let bucket = result
                .pointer("/rateLimitsByLimitId/codex")
                .or_else(|| result.get("rateLimits"))
                .ok_or_else(|| "未返回额度结构".to_string())?;

            let now = now_unix();
            let limits: quota::Limits =
                serde_json::from_value(bucket.clone()).map_err(|e| format!("无法解析额度: {e}"))?;
            limits
                .snapshot(now, now)
                .ok_or_else(|| "未识别到 5h 或 本周 额度窗口".to_string())
        };

        match tokio::time::timeout(Duration::from_secs(18), fut).await {
            Ok(res) => res,
            Err(_) => Err("timeout".to_string()),
        }
    }

    pub async fn fetch_and_broadcast(
        app: &AppHandle,
        state: &SharedQuotaState,
        lock: &SharedQuotaLock,
    ) -> CodexQuotaSnapshot {
        let _guard = lock.lock().await;

        let started = SystemTime::now();
        let result = match locate_codex_exe(state).await {
            Err(e) => Err(e),
            Ok(exe) => {
                let mut result = query_once(&exe, false).await;
                if let Err(msg) = &result {
                    if matches!(msg.as_str(), "timeout" | "connection") {
                        let direct = quota::refused_local_proxy().await;
                        if !direct {
                            tokio::time::sleep(Duration::from_secs(3)).await;
                        }
                        result = query_once(&exe, direct).await;
                    }
                }
                result
            }
        };
        let snap = state
            .lock()
            .expect("quota cache")
            .finish_query(started, result, now_unix());
        if let Err(err) = app.emit("codex-quota", snap.clone()) {
            eprintln!("广播额度失败: {err}");
        }
        snap
    }
}

#[cfg(target_os = "macos")]
mod macos;

#[cfg(windows)]
mod win_perch {
    use super::perch::{ZOrderWindow, RECT};
    use std::ffi::c_void;

    type HWND = *mut c_void;
    type BOOL = i32;
    type LPARAM = isize;
    type WNDENUMPROC = unsafe extern "system" fn(HWND, LPARAM) -> BOOL;

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_TOOLWINDOW: isize = 0x00000080;
    const WS_EX_TRANSPARENT: isize = 0x00000020;
    const WS_EX_NOACTIVATE: isize = 0x08000000;
    const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
    const DWMWA_CLOAKED: u32 = 14;

    #[link(name = "user32")]
    extern "system" {
        fn EnumWindows(lpEnumFunc: WNDENUMPROC, lParam: LPARAM) -> BOOL;
        fn IsWindow(hWnd: HWND) -> BOOL;
        fn IsWindowVisible(hWnd: HWND) -> BOOL;
        fn IsIconic(hWnd: HWND) -> BOOL;
        fn IsZoomed(hWnd: HWND) -> BOOL;
        fn GetWindowRect(hWnd: HWND, lpRect: *mut RECT) -> BOOL;
        fn GetWindowTextLengthW(hWnd: HWND) -> i32;
        fn GetWindowTextW(hWnd: HWND, lpString: *mut u16, nMaxCount: i32) -> i32;
        fn GetClassNameW(hWnd: HWND, lpClassName: *mut u16, nMaxCount: i32) -> i32;
        fn GetWindowLongPtrW(hWnd: HWND, nIndex: i32) -> isize;
    }

    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmGetWindowAttribute(
            hwnd: HWND,
            dwAttribute: u32,
            pvAttribute: *mut c_void,
            cbAttribute: u32,
        ) -> i32;
    }

    unsafe fn get_visible_frame(hwnd: HWND) -> Option<RECT> {
        let mut cloaked: u32 = 0;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        );
        if cloaked != 0 {
            return None;
        }
        let mut rect = RECT::default();
        let hr = DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            &mut rect as *mut RECT as *mut c_void,
            std::mem::size_of::<RECT>() as u32,
        );
        if hr != 0 && GetWindowRect(hwnd, &mut rect) == 0 {
            return None;
        }
        if rect.right - rect.left <= 20 || rect.bottom - rect.top <= 20 {
            return None;
        }
        Some(rect)
    }

    unsafe fn is_ignored_system_class(hwnd: HWND) -> bool {
        let mut class_buf = [0u16; 128];
        let clen = GetClassNameW(hwnd, class_buf.as_mut_ptr(), 128);
        let class_name = String::from_utf16_lossy(&class_buf[..clen.max(0) as usize]);
        matches!(
            class_name.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "XamlExplorerHostIslandWindow"
                | "TopLevelWindowForOverflowXamlIsland"
        )
    }

    struct CollectCtx {
        own_hwnd: u64,
        windows: Vec<ZOrderWindow>,
    }

    unsafe extern "system" fn collect_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut CollectCtx);
        let hwnd_u64 = hwnd as usize as u64;
        if hwnd_u64 == 0 || hwnd_u64 == ctx.own_hwnd {
            return 1;
        }
        if IsWindow(hwnd) == 0 || IsWindowVisible(hwnd) == 0 || IsIconic(hwnd) != 0 {
            return 1;
        }
        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        if (ex_style & WS_EX_TOOLWINDOW) != 0
            || (ex_style & WS_EX_TRANSPARENT) != 0
            || (ex_style & WS_EX_NOACTIVATE) != 0
        {
            return 1;
        }
        if is_ignored_system_class(hwnd) {
            return 1;
        }
        let title_len = GetWindowTextLengthW(hwnd);
        if title_len <= 0 {
            return 1;
        }
        let Some(rect) = get_visible_frame(hwnd) else {
            return 1;
        };
        let mut tbuf = vec![0u16; (title_len + 2) as usize];
        let actual = GetWindowTextW(hwnd, tbuf.as_mut_ptr(), title_len + 1);
        let title = String::from_utf16_lossy(&tbuf[..actual.max(0) as usize]);
        if title == "GPT 龙娘桌宠" || title == "Program Manager" {
            return 1;
        }

        ctx.windows.push(ZOrderWindow {
            hwnd: hwnd_u64,
            title,
            rect,
            is_zoomed: IsZoomed(hwnd) != 0,
        });
        1
    }

    pub(super) fn collect_z_windows(window: &tauri::WebviewWindow) -> Vec<ZOrderWindow> {
        let mut ctx = CollectCtx {
            own_hwnd: window.hwnd().map(|h| h.0 as usize as u64).unwrap_or(0),
            windows: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(collect_proc, &mut ctx as *mut CollectCtx as LPARAM);
        }
        ctx.windows
    }
}

#[cfg(any(windows, target_os = "macos"))]
mod perch {
    use super::{PerchTarget, WebviewWindow};
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    pub struct RECT {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    impl RECT {
        fn intersects(&self, other: &RECT) -> bool {
            self.left < other.right
                && self.right > other.left
                && self.top < other.bottom
                && self.bottom > other.top
        }
    }

    /// 按 Z 轴从最顶层往下枚举所有真实可见窗口（包含最大化窗口以记录遮挡关系）
    pub(super) struct ZOrderWindow {
        pub(super) hwnd: u64,
        pub(super) title: String,
        pub(super) rect: RECT,
        pub(super) is_zoomed: bool,
    }

    /// 体型判定 + Z轴遮挡判定：
    /// 1. 窗口上方必须留有 >= headroom_px (龙娘坐姿上半身 + 龙角 + 呆毛完整高度)，且下方留有晃腿空间；
    /// 2. 窗口宽度必须足以同时容纳龙娘裙摆+龙尾并避开窗口控制按钮区；
    /// 3. 落座区域的龙娘身体包围盒绝不能被更高 Z 轴的其他窗口（例如全屏最大化的主软件）遮挡！
    fn check_window_candidate(
        w: &ZOrderWindow,
        occluders_above: &[RECT],
        mon_rect: RECT,
        scale: f64,
        preferred_center_x: Option<i32>,
    ) -> Option<PerchTarget> {
        if w.is_zoomed {
            return None;
        }

        // AppKit may constrain the top of the entire borderless window below
        // the menu bar. The seat is 280 points below the window origin.
        let headroom = if cfg!(target_os = "macos") {
            280.
        } else {
            182.
        };
        let headroom_px = (headroom * scale) as i32;
        let leg_hang_px = (85.0 * scale) as i32; // 悬垂晃动小腿高度
        let body_half_w = (68.0 * scale) as i32; // 坐姿身体+龙尾横向半宽支撑要求
                                                 // macOS 的红黄绿按钮位于左上角。
        let (left, right) = if cfg!(target_os = "macos") {
            (110., 48.)
        } else {
            (75., 175.)
        };
        let left_icon_reserve = (left * scale) as i32;
        let close_btn_reserve = (right * scale) as i32;

        // 1. 屏幕边界与龙娘体型净空判定
        if w.rect.top < mon_rect.top + headroom_px {
            return None;
        }
        if w.rect.top + leg_hang_px > mon_rect.bottom {
            return None;
        }
        if (w.rect.bottom - w.rect.top) < (150.0 * scale) as i32 {
            return None;
        }

        // 计算该窗口顶边允许落座的安全 X 区间 [min_cx, max_cx]
        let min_cx =
            (w.rect.left + left_icon_reserve + body_half_w).max(mon_rect.left + body_half_w + 12);
        let max_cx =
            (w.rect.right - close_btn_reserve - body_half_w).min(mon_rect.right - body_half_w - 12);

        if max_cx < min_cx {
            // 窗口太窄，不够放下龙娘身体+避开关闭按钮
            return None;
        }

        // 优先测试首选落座点（或从偏右黄金位置往左采样几个候选落座点，找未被上层窗口遮挡的位置！）
        let mut candidate_xs = Vec::new();
        if let Some(pref_x) = preferred_center_x {
            candidate_xs.push(pref_x.clamp(min_cx, max_cx));
        } else {
            let ideal_right = (w.rect.right - (235.0 * scale) as i32).clamp(min_cx, max_cx);
            candidate_xs.push(ideal_right);
            candidate_xs.push((min_cx + max_cx) / 2);
            candidate_xs.push(min_cx);
        }

        for cx in candidate_xs {
            // 构造龙娘坐在此处时的核心体型判定包围盒（上半身龙角到窗口标题栏垂腿处）
            let pet_body_box = RECT {
                left: cx - (54.0 * scale) as i32,
                top: w.rect.top - (148.0 * scale) as i32,
                right: cx + (62.0 * scale) as i32,
                bottom: w.rect.top + (42.0 * scale) as i32,
            };

            // 2. Z轴遮挡判定：若任何位于该窗口上方的窗口（如全屏编辑器）遮挡了龙娘落座区，则不可落座！
            let is_occluded = occluders_above
                .iter()
                .any(|occ| occ.intersects(&pet_body_box));
            if !is_occluded {
                return Some(PerchTarget {
                    hwnd: w.hwnd,
                    title: w.title.clone(),
                    left: w.rect.left,
                    top: w.rect.top,
                    right: w.rect.right,
                    bottom: w.rect.bottom,
                    perch_center_x: cx,
                });
            }
        }

        None
    }

    pub(super) fn select(
        windows: &[ZOrderWindow],
        bounds: RECT,
        scale: f64,
        tracking: Option<(u64, i32)>,
    ) -> Option<PerchTarget> {
        let mut above = Vec::new();
        for w in windows {
            if let Some((id, offset)) = tracking {
                if w.hwnd == id {
                    return check_window_candidate(
                        w,
                        &above,
                        bounds,
                        scale,
                        Some(w.rect.left.saturating_add(offset)),
                    );
                }
            } else if let Some(target) = check_window_candidate(w, &above, bounds, scale, None) {
                return Some(target);
            }
            above.push(w.rect);
        }
        None
    }

    pub(super) fn locate(
        window: &WebviewWindow,
        tracking: Option<(u64, i32)>,
    ) -> Option<PerchTarget> {
        let monitor = window.current_monitor().ok()??;
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        let bounds = RECT {
            left: area.position.x,
            top: area.position.y,
            right: area.position.x + area.size.width as i32,
            bottom: area.position.y + area.size.height as i32,
        };
        #[cfg(windows)]
        let windows = super::win_perch::collect_z_windows(window);
        #[cfg(target_os = "macos")]
        let windows = super::macos::visible_windows(scale)?;
        select(&windows, bounds, scale, tracking)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const SCREEN: RECT = RECT {
            left: -2880,
            top: 50,
            right: 0,
            bottom: 1700,
        };
        fn window(id: u64, left: i32, top: i32) -> ZOrderWindow {
            ZOrderWindow {
                hwnd: id,
                title: String::new(),
                is_zoomed: false,
                rect: RECT {
                    left,
                    top,
                    right: left + 1600,
                    bottom: top + 800,
                },
            }
        }

        #[test]
        fn retina_external_display_tracks_window_by_id() {
            let seat = select(&[window(2, -2400, 720)], SCREEN, 2., None).unwrap();
            let offset = seat.perch_center_x - seat.left;
            let moved = select(&[window(2, -2300, 810)], SCREEN, 2., Some((2, offset))).unwrap();
            assert_eq!(moved.perch_center_x, seat.perch_center_x + 100);
            assert_eq!(moved.top, 810);
            assert!(select(&[window(3, -2300, 810)], SCREEN, 2., Some((2, offset))).is_none());
        }

        #[test]
        fn rejects_menu_bar_dock_and_other_displays() {
            for (x, y) in [(-2300, 300), (-2300, 1600), (100, 720)] {
                assert!(select(&[window(1, x, y)], SCREEN, 2., None).is_none());
            }
        }

        #[test]
        fn foreground_window_blocks_a_seat() {
            let windows = [window(1, -2300, 200), window(2, -2300, 780)];
            assert!(select(&windows, SCREEN, 2., None).is_none());
            assert!(select(&windows, SCREEN, 2., Some((2, 800))).is_none());
        }
    }
}

#[tauri::command]
fn find_perch_window(window: WebviewWindow) -> Option<PerchTarget> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        perch::locate(&window, None)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = window;
        None
    }
}

#[tauri::command]
fn inspect_perch_window(
    window: WebviewWindow,
    hwnd: u64,
    rel_center_x: i32,
) -> Option<PerchTarget> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        perch::locate(&window, Some((hwnd, rel_center_x)))
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (window, hwnd, rel_center_x);
        None
    }
}

#[tauri::command]
fn update_hit_regions(
    state: State<'_, SharedHitState>,
    regions: Vec<HitRect>,
    dragging: bool,
    menu: Option<MenuRegion>,
) {
    if let Ok(mut guard) = state.lock() {
        guard.regions = regions;
        guard.dragging = dragging;
        guard.menu = menu;
    }
}

#[cfg(target_os = "windows")]
fn is_primary_mouse_pressed() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(vKey: i32) -> i16;
        fn GetSystemMetrics(nIndex: i32) -> i32;
    }
    const VK_LBUTTON: i32 = 0x01;
    const VK_RBUTTON: i32 = 0x02;
    const SM_SWAPBUTTON: i32 = 23;
    unsafe {
        let swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
        let vk = if swapped { VK_RBUTTON } else { VK_LBUTTON };
        (GetAsyncKeyState(vk) as u16 & 0x8000) != 0
    }
}

/// 125Hz 硬件级鼠标左键按住拖拽循环：
/// 按住期间全程不阻塞 WebView 60FPS 动画渲染（持续播放 dragging 扑腾），直到物理松开左键那一刻才返回落地坐标！
#[tauri::command]
async fn run_pet_drag(window: WebviewWindow) -> Option<(i32, i32)> {
    #[cfg(target_os = "windows")]
    {
        let Ok(start_cursor) = window.cursor_position() else {
            return None;
        };
        let Ok(start_win) = window.outer_position() else {
            return None;
        };
        let mut last_x = start_win.x;
        let mut last_y = start_win.y;

        while is_primary_mouse_pressed() {
            if let Ok(cur) = window.cursor_position() {
                let nx = start_win.x + (cur.x - start_cursor.x).round() as i32;
                let ny = start_win.y + (cur.y - start_cursor.y).round() as i32;
                if nx != last_x || ny != last_y {
                    last_x = nx;
                    last_y = ny;
                    let _ = window.set_position(PhysicalPosition::new(nx, ny));
                }
            }
            tokio::time::sleep(Duration::from_millis(8)).await;
        }
        Some((last_x, last_y))
    }
    #[cfg(target_os = "macos")]
    {
        macos::drag(window).await
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = window.start_dragging();
        window.outer_position().ok().map(|p| (p.x, p.y))
    }
}

#[tauri::command]
fn get_codex_activity(state: State<'_, SharedCodexActivity>) -> codex_bridge::Snapshot {
    state.lock().expect("Codex bridge").latest.clone()
}

#[tauri::command]
fn get_cached_quota(state: State<'_, SharedQuotaState>) -> Option<CodexQuotaSnapshot> {
    state.lock().ok().and_then(|g| g.latest.clone())
}

#[tauri::command]
async fn refresh_codex_quota(
    app: AppHandle,
    state: State<'_, SharedQuotaState>,
    lock: State<'_, SharedQuotaLock>,
) -> Result<CodexQuotaSnapshot, String> {
    Ok(codex_quota::fetch_and_broadcast(&app, state.inner(), lock.inner()).await)
}

#[tauri::command]
fn load_sprite_bytes(name: String) -> Option<Vec<u8>> {
    if name.contains("..") || name.contains('/') || name.contains('\\') {
        return None;
    }
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            // 1. 独立分发包同级 sprites 目录 (<exe_dir>/sprites/<name>)
            candidates.push(dir.join("sprites").join(&name));
            // 2. 开发态相对回溯 (<repo>/src-tauri/target/debug -> <repo>/public/sprites/<name>)
            candidates.push(
                dir.join("..")
                    .join("..")
                    .join("..")
                    .join("public")
                    .join("sprites")
                    .join(&name),
            );
        }
    }
    // 3. 当前工作目录相对路径
    candidates.push(std::path::PathBuf::from("sprites").join(&name));
    candidates.push(
        std::path::PathBuf::from("public")
            .join("sprites")
            .join(&name),
    );
    candidates.push(
        std::path::PathBuf::from("..")
            .join("public")
            .join("sprites")
            .join(&name),
    );

    for path in candidates {
        if path.is_file() {
            if let Ok(bytes) = std::fs::read(&path) {
                return Some(bytes);
            }
        }
    }
    None
}

fn position_bottom_right(window: &WebviewWindow) {
    if let (Ok(Some(monitor)), Ok(win_size)) = (window.current_monitor(), window.outer_size()) {
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        let x = area.position.x
            + (area.size.width as i32 - win_size.width as i32 - (40. * scale) as i32).max(0);
        let y = area.position.y
            + (area.size.height as i32 - win_size.height as i32 - (20. * scale) as i32).max(0);
        let _ = window.set_position(PhysicalPosition::new(x, y));
    }
}

fn spawn_click_through_loop(window: WebviewWindow, hit_state: SharedHitState) {
    tauri::async_runtime::spawn(async move {
        let mut last_ignore: Option<bool> = None;
        let mut hover = MenuHover::default();
        loop {
            tokio::time::sleep(Duration::from_millis(40)).await;

            let (Ok(win_pos), Ok(win_size), Ok(scale)) = (
                window.outer_position(),
                window.outer_size(),
                window.scale_factor(),
            ) else {
                continue;
            };

            #[cfg(target_os = "macos")]
            let Some(cursor) = macos::cursor() else {
                continue;
            };
            #[cfg(not(target_os = "macos"))]
            let Ok(cursor) = window.cursor_position().map(|p| p.to_logical::<f64>(scale)) else {
                continue;
            };
            let local_x = cursor.x - win_pos.x as f64 / scale;
            let local_y = cursor.y - win_pos.y as f64 / scale;
            let win_w = win_size.width as f64 / scale;
            let win_h = win_size.height as f64 / scale;

            let mut dismiss = None;
            let should_ignore = if let Ok(guard) = hit_state.lock() {
                if let Some(menu) = &guard.menu {
                    if hover.should_close(menu, local_x, local_y, Instant::now()) {
                        dismiss = Some(menu.id);
                    }
                }
                // 消散时前端会发空区域，整个透明窗口都应穿透鼠标。
                if guard.dragging {
                    false
                } else if local_x < 0.0 || local_y < 0.0 || local_x > win_w || local_y > win_h {
                    true
                } else {
                    !guard.regions.iter().any(|r| r.contains(local_x, local_y))
                }
            } else {
                false
            };

            if let Some(id) = dismiss {
                if let Err(error) = window.emit("dismiss-menu", id) {
                    eprintln!("关闭右键菜单失败: {error}");
                }
            }
            if last_ignore != Some(should_ignore) {
                if window.set_ignore_cursor_events(should_ignore).is_ok() {
                    last_ignore = Some(should_ignore);
                }
            }
        }
    });
}

fn spawn_telemetry_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut sys = System::new();
        loop {
            sys.refresh_cpu_usage();
            sys.refresh_memory();
            let cpu = sys.global_cpu_usage();
            let total_mem = sys.total_memory().max(1);
            let ram = (sys.used_memory() as f32 / total_mem as f32) * 100.0;

            let _ = app.emit("system-telemetry", TelemetryPayload { cpu, ram });
            tokio::time::sleep(Duration::from_millis(2500)).await;
        }
    });
}

fn spawn_quota_loop(
    app: AppHandle,
    state: SharedQuotaState,
    lock: SharedQuotaLock,
    task_finished: Arc<tokio::sync::Notify>,
) {
    tauri::async_runtime::spawn(async move {
        // Delay 1.2s on startup so WebView DOM & listener are ready for initial broadcast
        tokio::time::sleep(Duration::from_millis(1200)).await;
        loop {
            let _ = codex_quota::fetch_and_broadcast(&app, &state, &lock).await;
            // One worker handles periodic and post-task queries. Notify coalesces
            // completions while the previous network request is still running.
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(60)) => {},
                _ = task_finished.notified() => {
                    tokio::time::sleep(Duration::from_millis(2500)).await;
                }
            }
        }
    });
}

struct TrayItems([MenuItem<tauri::Wry>; 6]);

#[tauri::command]
fn localize_tray(
    app: AppHandle,
    window: WebviewWindow,
    items: State<'_, TrayItems>,
    title: String,
    labels: [String; 6],
) -> Result<(), String> {
    for (item, text) in items.0.iter().zip(labels) {
        item.set_text(text.replace('&', "&&"))
            .map_err(|e| e.to_string())?;
    }
    let tray = app.tray_by_id("dragon").ok_or("Tray not initialized")?;
    tray.set_tooltip(Some(&title)).map_err(|e| e.to_string())?;
    window.set_title(&title).map_err(|e| e.to_string())
}

fn setup_tray(app: &tauri::App) -> tauri::Result<()> {
    let show_item = MenuItem::with_id(app, "show", "Show or recall pet", true, None::<&str>)?;
    let quota_item = MenuItem::with_id(app, "quota", "Check GPT usage", true, None::<&str>)?;
    let perch_item =
        MenuItem::with_id(app, "perch", "Sit on a window / return", true, None::<&str>)?;
    let reset_item = MenuItem::with_id(app, "reset", "Move to bottom right", true, None::<&str>)?;
    let roam_item = MenuItem::with_id(app, "roam", "Toggle roaming", true, None::<&str>)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[
            &show_item,
            &quota_item,
            &perch_item,
            &reset_item,
            &roam_item,
            &quit_item,
        ],
    )?;

    app.manage(TrayItems([
        show_item, quota_item, perch_item, reset_item, roam_item, quit_item,
    ]));
    let mut builder = TrayIconBuilder::with_id("dragon")
        .tooltip("GPT White Dragon Pet")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
                let _ = app.emit("tray-command", "recall");
            }
            "quota" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                }
                let _ = app.emit("tray-command", "show-quota");
            }
            "perch" => {
                let _ = app.emit("tray-command", "toggle-perch");
            }
            "reset" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    position_bottom_right(&w);
                    let _ = app.emit("tray-command", "force-ground");
                }
            }
            "roam" => {
                let _ = app.emit("tray-command", "toggle-roam");
            }
            "quit" => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                if let Some(w) = tray.app_handle().get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.set_focus();
                }
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}

// The OS releases the lock on exit, including after a crash. Its file can stay
// in place. Removing it would allow a second process to lock a different inode.
#[cfg(any(windows, target_os = "macos"))]
fn claim_instance() -> std::io::Result<Option<std::fs::File>> {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from);
    #[cfg(target_os = "macos")]
    let base = std::env::home_dir().map(|home| home.join("Library/Application Support"));
    let dir = base
        .ok_or_else(|| std::io::Error::other("No application data directory"))?
        .join("com.dragonpet.gpt");
    std::fs::create_dir_all(&dir)?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("instance.lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(any(windows, target_os = "macos"))]
    let Some(_instance) = claim_instance().expect("Cannot lock desktop pet instance") else {
        return;
    };
    let hit_state: SharedHitState = Arc::new(Mutex::new(HitTestState::default()));
    let quota_state: SharedQuotaState = Arc::new(Mutex::new(QuotaCacheState::default()));
    let quota_lock: SharedQuotaLock = Arc::new(tokio::sync::Mutex::new(()));
    let codex_active: SharedCodexActivity = Arc::default();

    tauri::Builder::default()
        .manage(hit_state.clone())
        .manage(quota_state.clone())
        .manage(quota_lock.clone())
        .manage(codex_active.clone())
        .invoke_handler(tauri::generate_handler![
            localize_tray,
            update_hit_regions,
            run_pet_drag,
            get_codex_activity,
            install_codex_plugin,
            codex_plugin_status,
            get_cached_quota,
            refresh_codex_quota,
            load_sprite_bytes,
            find_perch_window,
            inspect_perch_window
        ])
        .setup(move |app| {
            #[cfg(target_os = "macos")]
            app.set_activation_policy(tauri::ActivationPolicy::Accessory);
            setup_tray(app)?;

            if let Some(main_win) = app.get_webview_window("main") {
                position_bottom_right(&main_win);
                spawn_click_through_loop(main_win, hit_state.clone());
            }

            spawn_telemetry_loop(app.handle().clone());
            agent_api::spawn(app.handle().clone(), codex_active.clone());
            let task_finished = Arc::new(tokio::sync::Notify::new());
            spawn_quota_loop(
                app.handle().clone(),
                quota_state.clone(),
                quota_lock.clone(),
                task_finished.clone(),
            );
            codex_activity::spawn_monitor(
                app.handle().clone(),
                codex_active.clone(),
                quota_state.clone(),
                task_finished,
            );

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running GPT Dragon Pet");
}
