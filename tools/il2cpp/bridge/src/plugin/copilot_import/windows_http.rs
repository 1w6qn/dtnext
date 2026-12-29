use super::{Result, MAX_BYTES};
use anyhow::{bail, Context};
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

type Handle = *mut c_void;
type Callback = unsafe extern "system" fn(Handle, usize, u32, *mut c_void, u32);
const SENT: u32 = 0x0040_0000;
const HEADERS: u32 = 0x0002_0000;
const READ: u32 = 0x0008_0000;
const ERROR: u32 = 0x0020_0000;
const CLOSING: u32 = 0x0000_0800;
const BUFFER: usize = 8192;
#[link(name = "winhttp")]
extern "system" {
    fn WinHttpOpen(
        agent: *const u16,
        access: u32,
        proxy: *const u16,
        bypass: *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpConnect(session: Handle, host: *const u16, port: u16, reserved: u32) -> Handle;
    fn WinHttpOpenRequest(
        connect: Handle,
        verb: *const u16,
        path: *const u16,
        version: *const u16,
        referer: *const u16,
        accepts: *const *const u16,
        flags: u32,
    ) -> Handle;
    fn WinHttpSetOption(handle: Handle, option: u32, value: *const c_void, length: u32) -> i32;
    fn WinHttpSetTimeouts(
        handle: Handle,
        resolve: i32,
        connect: i32,
        send: i32,
        receive: i32,
    ) -> i32;
    fn WinHttpSetStatusCallback(
        handle: Handle,
        callback: Option<Callback>,
        flags: u32,
        reserved: usize,
    ) -> Option<Callback>;
    fn WinHttpSendRequest(
        handle: Handle,
        headers: *const u16,
        length: u32,
        optional: *mut c_void,
        optional_len: u32,
        total_len: u32,
        context: usize,
    ) -> i32;
    fn WinHttpReceiveResponse(handle: Handle, reserved: *mut c_void) -> i32;
    fn WinHttpQueryHeaders(
        handle: Handle,
        info: u32,
        name: *const u16,
        buffer: *mut c_void,
        length: *mut u32,
        index: *mut u32,
    ) -> i32;
    fn WinHttpReadData(handle: Handle, buffer: *mut c_void, count: u32, read: *mut u32) -> i32;
    fn WinHttpCloseHandle(handle: Handle) -> i32;
}
struct Owned(Handle);
impl Owned {
    fn checked(handle: Handle, label: &str) -> Result<Self> {
        if handle.is_null() {
            bail!("{label}：{}", std::io::Error::last_os_error());
        }
        Ok(Self(handle))
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}
enum Event {
    Sent,
    Headers,
    Read(Vec<u8>),
    Error(u32),
}
struct State {
    sender: SyncSender<Event>,
    buffer: UnsafeCell<[u8; BUFFER]>,
}
// Exactly one read is outstanding. The native callback copies its finished
// buffer before signaling; the worker starts the next read only afterwards.
unsafe impl Sync for State {}
#[repr(C)]
struct AsyncError {
    result: usize,
    error: u32,
}
unsafe extern "system" fn callback(
    _handle: Handle,
    context: usize,
    status: u32,
    info: *mut c_void,
    length: u32,
) {
    if context == 0 {
        return;
    }
    let pointer = context as *const State;
    if status == CLOSING {
        // WinHTTP guarantees this is the handle's final callback. It owns
        // the extra raw Arc, including when the worker timed out/dropped.
        drop(Arc::from_raw(pointer));
        return;
    }
    let state = &*pointer;
    let event = match status {
        SENT => Event::Sent,
        HEADERS => Event::Headers,
        ERROR if !info.is_null() && length as usize >= std::mem::size_of::<AsyncError>() => {
            Event::Error((*(info as *const AsyncError)).error)
        }
        READ if length as usize <= BUFFER && (length == 0 || !info.is_null()) => {
            let bytes = if length == 0 {
                Vec::new()
            } else {
                std::slice::from_raw_parts(info as *const u8, length as usize).to_vec()
            };
            Event::Read(bytes)
        }
        _ => return,
    };
    // A request has only one outstanding operation; this bounded queue is
    // never allowed to block a WinHTTP callback thread.
    let _ = state.sender.try_send(event);
}
fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(Some(0)).collect()
}
fn check(success: i32, label: &str) -> Result<()> {
    if success == 0 {
        bail!("{label}：{}", std::io::Error::last_os_error());
    }
    Ok(())
}
fn pending(success: i32, label: &str) -> Result<()> {
    if success == 0 && std::io::Error::last_os_error().raw_os_error() != Some(997) {
        bail!("{label}：{}", std::io::Error::last_os_error());
    }
    Ok(())
}
fn wait(receiver: &Receiver<Event>, deadline: Instant) -> Result<Event> {
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .context("MAA 作业下载超过 15 秒")?;
    let event = receiver
        .recv_timeout(remaining)
        .context("MAA 作业下载超过 15 秒或连接已关闭")?;
    if let Event::Error(code) = event {
        bail!("MAA 作业下载失败，Windows 网络错误 {code}");
    }
    Ok(event)
}
pub fn get(host: &str, path: &str) -> Result<Vec<u8>> {
    // No cookies, credentials, request body, arbitrary host or redirect.
    // TLS validation is left enabled with the OS's normal trust store.
    let deadline = Instant::now() + Duration::from_secs(15);
    unsafe {
        let agent = wide("DoctorateNext-MAA-Import/1");
        let session = Owned::checked(
            WinHttpOpen(agent.as_ptr(), 4, null(), null(), 0x1000_0000),
            "无法初始化 HTTPS",
        )?;
        check(
            WinHttpSetTimeouts(session.0, 15_000, 15_000, 15_000, 15_000),
            "无法设置网络超时",
        )?;
        let host = wide(host);
        let connection = Owned::checked(
            WinHttpConnect(session.0, host.as_ptr(), 443, 0),
            "无法创建 HTTPS 连接",
        )?;
        let verb = wide("GET");
        let path = wide(path);
        let request = Owned::checked(
            WinHttpOpenRequest(
                connection.0,
                verb.as_ptr(),
                path.as_ptr(),
                null(),
                null(),
                null(),
                0x0080_0000,
            ),
            "无法创建作业下载请求",
        )?;
        let disabled: u32 = 1 | 2 | 4; // Cookies, redirects, authentication.
        check(
            WinHttpSetOption(request.0, 63, (&disabled as *const u32).cast(), 4),
            "无法限制下载请求",
        )?;
        let redirect_policy: u32 = 0;
        check(
            WinHttpSetOption(request.0, 88, (&redirect_policy as *const u32).cast(), 4),
            "无法禁止下载重定向",
        )?;
        let (sender, receiver) = mpsc::sync_channel(8);
        let state = Arc::new(State {
            sender,
            buffer: UnsafeCell::new([0; BUFFER]),
        });
        let raw = Arc::into_raw(Arc::clone(&state));
        let context = raw as usize;
        if WinHttpSetOption(
            request.0,
            45,
            (&context as *const usize).cast(),
            std::mem::size_of::<usize>() as u32,
        ) == 0
        {
            drop(Arc::from_raw(raw));
            bail!(
                "无法绑定作业下载上下文：{}",
                std::io::Error::last_os_error()
            );
        }
        let previous = WinHttpSetStatusCallback(
            request.0,
            Some(callback),
            SENT | HEADERS | READ | ERROR | CLOSING,
            0,
        );
        if previous.map(|callback| callback as usize) == Some(usize::MAX) {
            drop(Arc::from_raw(raw));
            bail!("无法注册下载回调：{}", std::io::Error::last_os_error());
        }
        let headers = wide("Accept: application/json\r\n");
        pending(
            WinHttpSendRequest(
                request.0,
                headers.as_ptr(),
                u32::MAX,
                null_mut(),
                0,
                0,
                context,
            ),
            "无法发送作业下载请求",
        )?;
        if !matches!(wait(&receiver, deadline)?, Event::Sent) {
            bail!("下载发送状态异常");
        }
        pending(
            WinHttpReceiveResponse(request.0, null_mut()),
            "无法接收作业下载响应",
        )?;
        if !matches!(wait(&receiver, deadline)?, Event::Headers) {
            bail!("下载响应状态异常");
        }
        let mut status: u32 = 0;
        let mut size = 4;
        check(
            WinHttpQueryHeaders(
                request.0,
                19 | 0x2000_0000,
                null(),
                (&mut status as *mut u32).cast(),
                &mut size,
                null_mut(),
            ),
            "无法读取下载状态",
        )?;
        if status != 200 {
            bail!("MAA 作业下载返回 HTTP {status}（未跟随重定向）");
        }
        let mut bytes = Vec::new();
        loop {
            if Instant::now() >= deadline {
                bail!("MAA 作业下载超过 15 秒");
            }
            pending(
                WinHttpReadData(
                    request.0,
                    (*state.buffer.get()).as_mut_ptr().cast(),
                    BUFFER as u32,
                    null_mut(),
                ),
                "无法读取作业正文",
            )?;
            let Event::Read(chunk) = wait(&receiver, deadline)? else {
                bail!("下载正文状态异常");
            };
            if chunk.is_empty() {
                break;
            }
            if bytes.len() + chunk.len() > MAX_BYTES {
                bail!("MAA 作业正文超过 512 KiB");
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
}
