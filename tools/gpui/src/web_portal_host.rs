//! Independent Windows WebView2 host for DTNext's own fixed local portal pages.
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

pub(crate) const JOB: &str = "--web-portal-host";
const MAX_REQUEST: usize = 4096;
const PAGES: &[&str] = &[
    "/page/communication-channel",
    "/page/ak-gacha-log",
    "/page/local-activity-bulletin",
];

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    url: String,
    title: String,
}

fn valid_ticket(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

#[derive(Clone)]
struct Scope {
    port: u16,
    page: String,
}

impl Scope {
    fn parse(value: &str) -> Result<Self> {
        let parsed = reqwest::Url::parse(value).map_err(|_| anyhow::anyhow!("本地页面地址无效"))?;
        let port = parsed
            .port()
            .filter(|p| *p >= 1024)
            .context("本地端口无效")?;
        let page = parsed.path();
        let ticket = parsed
            .fragment()
            .and_then(|f| f.strip_prefix("ticket="))
            .filter(|s| valid_ticket(s))
            .context("本地页面凭据格式无效")?;
        ensure!(
            PAGES.contains(&page)
                && value == format!("http://127.0.0.1:{port}{page}#ticket={ticket}"),
            "只允许 DTNext 的本地 Web 页面"
        );
        Ok(Self {
            port,
            page: page.to_owned(),
        })
    }

    fn local(&self, value: &str) -> Option<reqwest::Url> {
        let url = reqwest::Url::parse(value).ok()?;
        (url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port() == Some(self.port)
            && url.username().is_empty()
            && url.password().is_none())
        .then_some(url)
    }

    fn navigate(&self, value: &str) -> bool {
        self.local(value).is_some_and(|url| {
            url.path() == self.page
                && url.query().is_none()
                && url.fragment().is_none_or(|fragment| {
                    fragment.strip_prefix("ticket=").is_some_and(valid_ticket)
                })
        })
    }

    fn resource(&self, value: &str) -> bool {
        if let Some(blob) = value.strip_prefix("blob:") {
            return self
                .local(blob)
                .is_some_and(|url| url.query().is_none() && url.fragment().is_none());
        }
        self.local(value).is_some_and(|url| {
            let path = url.path();
            path == self.page
                || path == "/favicon.ico"
                || match self.page.as_str() {
                    "/page/communication-channel" => {
                        path == "/dtnext/communication-channel/redeem"
                            || path.starts_with("/dtnext/communication-channel/media/")
                            || path.starts_with("/sub-server/communication-channel/api/")
                    }
                    "/page/ak-gacha-log" => matches!(
                        path,
                        "/dtnext/web-portal/v1/redeem" | "/dtnext/web-portal/v1/gacha-log"
                    ),
                    "/page/local-activity-bulletin" => matches!(
                        path,
                        "/dtnext/web-portal/v1/redeem"
                            | "/dtnext/web-portal/v1/bulletin"
                            | "/dtnext/web-portal/v1/bulletin/read"
                    ),
                    _ => false,
                }
        })
    }
}

impl Request {
    fn validate(&self) -> Result<Scope> {
        let scope = Scope::parse(&self.url)?;
        ensure!(
            !self.title.is_empty()
                && self.title.chars().count() <= 128
                && !self.title.chars().any(char::is_control)
                && self
                    .url
                    .rsplit_once("#ticket=")
                    .is_some_and(|(_, ticket)| !self.title.contains(ticket)),
            "本地页面标题无效"
        );
        Ok(scope)
    }
}

/// Launch a separate normal GUI process; the one-use credential goes only through its anonymous stdin.
pub(crate) fn spawn(repo: &Path, url: &str, title: &str) -> Result<()> {
    if !cfg!(windows) {
        anyhow::bail!("独立 WebView2 宿主仅支持 Windows");
    }
    let request = Request {
        url: url.to_owned(),
        title: title.to_owned(),
    };
    request.validate()?;
    let payload = serde_json::to_vec(&request)?;
    ensure!(payload.len() <= MAX_REQUEST, "本地页面启动请求过大");
    let repo = repo.canonicalize()?;
    let scratch = crate::backend::subdirs(&repo, &["tmp"])?;
    let mut command = Command::new(std::env::current_exe()?);
    command
        .current_dir(&repo)
        .arg(JOB)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for name in ["TEMP", "TMP", "TMPDIR"] {
        command.env(name, &scratch);
    }
    // WebView2 supports global environment overrides, including debugging ports and profile overrides.
    // They do not belong to this independent local-only process.
    for name in [
        "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
        "WEBVIEW2_USER_DATA_FOLDER",
        "WEBVIEW2_RELEASE_CHANNEL_PREFERENCE",
        "WEBVIEW2_BROWSER_CHANNEL_SEARCH_KIND",
        "WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER",
        "WEBVIEW2_WAIT_FOR_SCRIPT_DEBUGGER",
        "DTNEXT_CHANNEL_OPENER",
    ] {
        command.env_remove(name);
    }
    let mut child = command.spawn().context("无法启动独立本地页面")?;
    let sent = child
        .stdin
        .take()
        .context("无法建立启动管道")
        .and_then(|mut pipe| pipe.write_all(&payload).context("无法传递本地页面启动请求"));
    if let Err(error) = sent {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok(())
}

pub(crate) fn entry() -> Result<()> {
    let mut bytes = Vec::new();
    std::io::stdin()
        .lock()
        .take((MAX_REQUEST + 1) as u64)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= MAX_REQUEST, "本地页面启动请求过大");
    let request: Request = serde_json::from_slice(&bytes).context("本地页面启动请求无效")?;
    let scope = request.validate()?;
    #[cfg(windows)]
    return win::run(request, scope);
    #[cfg(not(windows))]
    {
        let _ = (request, scope);
        anyhow::bail!("独立 WebView2 宿主仅支持 Windows")
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use std::{cell::RefCell, os::windows::ffi::OsStrExt, ptr, sync::mpsc, time::Duration};
    use webview2_com::{
        CoTaskMemPWSTR, CoreWebView2EnvironmentOptions,
        CreateCoreWebView2ControllerCompletedHandler,
        CreateCoreWebView2EnvironmentCompletedHandler, DownloadStartingEventHandler,
        Microsoft::Web::WebView2::Win32::*, NavigationStartingEventHandler,
        NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
        WebResourceRequestedEventHandler,
    };
    use windows::{
        Win32::{
            Foundation::{HWND as ComHwnd, RECT as ComRect},
            System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize, IStream},
        },
        core::{Interface, PCWSTR, PWSTR, w},
    };
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    };

    const CLASS: &[u16] = &[
        68, 84, 78, 101, 120, 116, 87, 101, 98, 80, 111, 114, 116, 97, 108, 0,
    ];
    const INIT_TIMER: usize = 1;

    thread_local! {
        static CONTROLLER: RefCell<Option<ICoreWebView2Controller>> = const { RefCell::new(None) };
    }

    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe {
                CoUninitialize();
            }
        }
    }
    struct Window(HWND);
    impl Drop for Window {
        fn drop(&mut self) {
            unsafe {
                if IsWindow(self.0) != 0 {
                    DestroyWindow(self.0);
                }
            }
        }
    }
    fn close_controller() {
        let controller = CONTROLLER.with(|slot| slot.borrow_mut().take());
        if let Some(controller) = controller {
            unsafe {
                let _ = controller.Close();
            }
        }
    }

    fn resize(hwnd: HWND) {
        let controller = CONTROLLER.with(|slot| slot.borrow().clone());
        if let Some(controller) = controller {
            let mut r: RECT = unsafe { std::mem::zeroed() };
            unsafe {
                if GetClientRect(hwnd, &mut r) != 0 {
                    let _ = controller.SetBounds(ComRect {
                        left: r.left,
                        top: r.top,
                        right: r.right,
                        bottom: r.bottom,
                    });
                }
            }
        }
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_SIZE => {
                resize(hwnd);
                0
            }
            WM_MOVE => {
                let controller = CONTROLLER.with(|c| c.borrow().clone());
                if let Some(controller) = controller {
                    unsafe {
                        let _ = controller.NotifyParentWindowPositionChanged();
                    }
                }
                0
            }
            WM_CLOSE => {
                close_controller();
                unsafe {
                    DestroyWindow(hwnd);
                }
                0
            }
            WM_DESTROY => {
                close_controller();
                unsafe {
                    PostQuitMessage(0);
                }
                0
            }
            WM_TIMER if wp == INIT_TIMER => {
                unsafe {
                    KillTimer(hwnd, INIT_TIMER);
                    PostQuitMessage(1);
                }
                0
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        }
    }

    fn create_window(title: &str) -> Result<Window> {
        let title = title.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        unsafe {
            let instance = GetModuleHandleW(ptr::null());
            ensure!(!instance.is_null(), "无法获取本地宿主模块");
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance,
                lpszClassName: CLASS.as_ptr(),
                hCursor: LoadCursorW(ptr::null_mut(), IDC_ARROW),
                ..std::mem::zeroed()
            };
            ensure!(RegisterClassW(&wc) != 0, "无法注册本地宿主窗口");
            let hwnd = CreateWindowExW(
                0,
                CLASS.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                1050,
                810,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            );
            ensure!(!hwnd.is_null(), "无法建立本地宿主窗口");
            Ok(Window(hwnd))
        }
    }

    fn initialize(
        profile: &Path,
        hwnd: HWND,
    ) -> Result<(ICoreWebView2Environment, ICoreWebView2Controller)> {
        let user_dir: Vec<u16> = profile.as_os_str().encode_wide().chain(Some(0)).collect();
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            options.set_additional_browser_arguments(
                "--disable-background-networking --disable-sync --disable-component-update --no-proxy-server --host-resolver-rules=\"MAP * ~NOTFOUND, EXCLUDE 127.0.0.1\"".to_owned()
            );
        }
        let options: ICoreWebView2EnvironmentOptions = options.into();
        let (tx, rx) = mpsc::channel();
        CreateCoreWebView2EnvironmentCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                CreateCoreWebView2EnvironmentWithOptions(
                    PCWSTR::null(),
                    PCWSTR(user_dir.as_ptr()),
                    &options,
                    &handler,
                )
                .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |status, environment| {
                status?;
                tx.send(environment).map_err(|_| {
                    windows::core::Error::from(windows::core::HRESULT(0x80004005u32 as i32))
                })?;
                Ok(())
            }),
        )
        .context("无法初始化本机 WebView2 Runtime")?;
        let environment = rx.try_recv()?.context("本机 WebView2 未提供环境")?;
        let (tx, rx) = mpsc::channel();
        let env = environment.clone();
        CreateCoreWebView2ControllerCompletedHandler::wait_for_async_operation(
            Box::new(move |handler| unsafe {
                env.CreateCoreWebView2Controller(ComHwnd(hwnd), &handler)
                    .map_err(webview2_com::Error::WindowsError)
            }),
            Box::new(move |status, controller| {
                status?;
                tx.send(controller).map_err(|_| {
                    windows::core::Error::from(windows::core::HRESULT(0x80004005u32 as i32))
                })?;
                Ok(())
            }),
        )
        .context("无法创建本地 WebView2 控件")?;
        let controller = rx.try_recv()?.context("本机 WebView2 未提供控件")?;
        Ok((environment, controller))
    }

    unsafe fn install_guards(
        web: &ICoreWebView2,
        env: ICoreWebView2Environment,
        scope: Scope,
    ) -> windows::core::Result<()> {
        // No host objects, web messages, script dialogs, developer console or arbitrary navigation.
        unsafe {
            let settings = web.Settings()?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetIsWebMessageEnabled(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultContextMenusEnabled(false)?;
            settings.SetIsStatusBarEnabled(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            if let Ok(extra) = settings.cast::<ICoreWebView2Settings4>() {
                extra.SetIsPasswordAutosaveEnabled(false)?;
                extra.SetIsGeneralAutofillEnabled(false)?;
            }

            let mut token = 0;
            let nav_scope = scope.clone();
            web.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        // Fail closed even if source URI cannot be decoded.
                        args.SetCancel(true)?;
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        let uri = CoTaskMemPWSTR::from(uri).to_string();
                        if nav_scope.navigate(&uri) {
                            args.SetCancel(false)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            web.add_FrameNavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            web.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            web.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let downloads = web.cast::<ICoreWebView2_4>()?;
            downloads.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                        args.SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            web.AddWebResourceRequestedFilter(w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?;
            web.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        let read = args.Request().and_then(|req| req.Uri(&mut uri));
                        let uri = CoTaskMemPWSTR::from(uri).to_string();
                        let allowed = read.is_ok() && scope.resource(&uri);
                        if !allowed {
                            let denied = env.CreateWebResourceResponse(
                                None::<&IStream>,
                                403,
                                w!("Forbidden"),
                                w!("Cache-Control: no-store\r\nContent-Type: text/plain"),
                            )?;
                            args.SetResponse(&denied)?;
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        Ok(())
    }

    fn host(request: &Request, scope: Scope, profile: &Path) -> Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        let _apartment = Apartment;
        let window = create_window(&request.title)?;
        unsafe {
            ensure!(
                SetTimer(window.0, INIT_TIMER, 30_000, None) != 0,
                "无法建立本地宿主启动超时保护"
            );
        }
        let (environment, controller) = initialize(profile, window.0)?;
        unsafe {
            KillTimer(window.0, INIT_TIMER);
        }
        CONTROLLER.with(|slot| *slot.borrow_mut() = Some(controller.clone()));
        resize(window.0);
        let web = unsafe { controller.CoreWebView2()? };
        unsafe {
            install_guards(&web, environment, scope).context("无法启用本地 WebView2 安全限制")?;
            let address = request
                .url
                .encode_utf16()
                .chain(Some(0))
                .collect::<Vec<_>>();
            web.Navigate(PCWSTR(address.as_ptr()))
                .map_err(|_| anyhow::anyhow!("无法打开本地页面"))?;
            controller.SetIsVisible(true)?;
            ShowWindow(window.0, SW_SHOW);
        }
        let mut message: MSG = unsafe { std::mem::zeroed() };
        loop {
            match unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } {
                -1 => anyhow::bail!("本地页面消息循环失败"),
                0 => break,
                _ => unsafe {
                    TranslateMessage(&message);
                    DispatchMessageW(&message);
                },
            }
        }
        close_controller();
        Ok(())
    }

    pub(super) fn run(request: Request, scope: Scope) -> Result<()> {
        let repo = std::env::current_dir()?.canonicalize()?;
        let root = crate::backend::subdirs(&repo, &["tmp"])?;
        let profile = tempfile::Builder::new()
            .prefix("web-portal-")
            .tempdir_in(&root)?;
        let profile_path = profile.path().canonicalize()?;
        ensure!(
            profile_path.parent() == Some(root.as_path()),
            "临时浏览器目录异常"
        );
        let result = host(&request, scope, profile.path());
        let mut removed = profile.close().is_ok();
        // The Runtime may release its profile handles asynchronously after the controller closes.
        // Retry only the exact private directory created above.
        for _ in 0..40 {
            if removed {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
            if let Ok(resolved) = profile_path.canonicalize() {
                ensure!(
                    resolved == profile_path && resolved.parent() == Some(root.as_path()),
                    "临时浏览器目录已改变"
                );
            }
            removed = match std::fs::remove_dir_all(&profile_path) {
                Ok(()) => true,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
                Err(_) => false,
            };
        }
        ensure!(removed, "本地页面已关闭，但临时浏览器目录无法清理");
        result
    }
}
