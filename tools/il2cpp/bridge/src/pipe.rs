use anyhow::{bail, Context, Result};
#[cfg(windows)]
use std::ffi::c_void;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::time::Duration;
use std::time::Instant;

use crate::host::Host;
use crate::ops::Bridge;

/// Maximum bytes before the newline, shared by the server and all clients.
pub const MAX_REQUEST_BYTES: usize = 1024 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);
pub const DEFAULT_ANDROID_ENDPOINT: &str = "tcp://127.0.0.1:18791";
const MAX_TOKEN_BYTES: usize = 256;

/// Accept numeric loopback addresses only. No DNS lookup or wildcard binding.
fn tcp_address(endpoint: &str) -> Result<Option<SocketAddr>> {
    let Some(address) = endpoint.strip_prefix("tcp://") else {
        if endpoint.contains("://") {
            bail!("不支持的桥传输端点：{endpoint}");
        }
        return Ok(None);
    };
    let address: SocketAddr = address.parse().context("TCP 端点需要数字回环地址与端口")?;
    if !address.ip().is_loopback() || address.port() == 0 {
        bail!("桥 TCP 端点只允许非零端口的回环地址");
    }
    Ok(Some(address))
}

/// 服务端统一入口；TCP 的 `max_requests` 包括被拒绝或超时的连接。
pub fn serve<H: Host>(bridge: Bridge<H>, endpoint: &str, max_requests: u64) -> Result<()> {
    if let Some(address) = tcp_address(endpoint)? {
        let listener =
            TcpListener::bind(address).with_context(|| format!("监听桥端点 {endpoint} 失败"))?;
        return serve_tcp_listener(bridge, listener, max_requests, DEFAULT_TIMEOUT);
    }
    serve_named_pipe(bridge, endpoint, max_requests)
}

/// Android must use this authenticated entry point: other apps can reach loopback.
pub fn serve_tcp_authenticated<H: Host>(
    bridge: Bridge<H>,
    endpoint: &str,
    max_requests: u64,
    token: &str,
) -> Result<()> {
    validate_token(token)?;
    let address = tcp_address(endpoint)?.context("鉴权桥需要 TCP 回环端点")?;
    let listener = TcpListener::bind(address).context("监听鉴权 TCP 桥失败")?;
    serve_tcp_listener_authenticated(bridge, listener, max_requests, DEFAULT_TIMEOUT, token)
}

fn validate_token(token: &str) -> Result<()> {
    if token.is_empty()
        || token.len() > MAX_TOKEN_BYTES
        || !token.bytes().all(|b| b.is_ascii_graphic())
    {
        bail!("桥鉴权令牌须为 1–256 字节可见 ASCII 字符");
    }
    Ok(())
}

/// Fixed-bound comparison, including length, without echoing either value.
fn token_matches(expected: &str, presented: &str) -> bool {
    let mut difference = expected.len() ^ presented.len();
    for offset in 0..MAX_TOKEN_BYTES {
        difference |= usize::from(
            expected.as_bytes().get(offset).copied().unwrap_or(0)
                ^ presented.as_bytes().get(offset).copied().unwrap_or(0),
        );
    }
    difference == 0
}

fn authenticated_line(frame: &[u8], token: &str) -> Option<String> {
    let mut value: serde_json::Value = dtnext_json::from_slice(frame).ok()?;
    let object = value.as_object_mut()?;
    if !token_matches(token, object.get("auth")?.as_str()?) {
        return None;
    }
    object.remove("auth");
    serde_json::to_string(&value).ok()
}

#[cfg(windows)]
mod sys {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    extern "system" {
        pub fn CreateNamedPipeW(
            name: *const u16,
            open_mode: u32,
            pipe_mode: u32,
            max_instances: u32,
            out_buffer_size: u32,
            in_buffer_size: u32,
            default_timeout: u32,
            security_attributes: *mut c_void,
        ) -> *mut c_void;
        pub fn ConnectNamedPipe(pipe: *mut c_void, overlapped: *mut c_void) -> i32;
        pub fn GetNamedPipeServerProcessId(pipe: *mut c_void, pid: *mut u32) -> i32;
        pub fn DisconnectNamedPipe(pipe: *mut c_void) -> i32;
        pub fn ReadFile(
            file: *mut c_void,
            buffer: *mut u8,
            to_read: u32,
            read: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        pub fn WriteFile(
            file: *mut c_void,
            buffer: *const u8,
            to_write: u32,
            written: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        pub fn CreateFileW(
            name: *const u16,
            access: u32,
            share: u32,
            security: *mut c_void,
            disposition: u32,
            flags: u32,
            template: *mut c_void,
        ) -> *mut c_void;
        pub fn CloseHandle(handle: *mut c_void) -> i32;
        pub fn FlushFileBuffers(handle: *mut c_void) -> i32;
        pub fn CreateEventW(
            attributes: *mut c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> *mut c_void;
        pub fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        pub fn GetOverlappedResult(
            file: *mut c_void,
            overlapped: *mut Overlapped,
            transferred: *mut u32,
            wait: i32,
        ) -> i32;
        pub fn CancelIoEx(file: *mut c_void, overlapped: *mut Overlapped) -> i32;
    }

    #[repr(C)]
    pub struct Overlapped {
        pub internal: usize,
        pub internal_high: usize,
        pub offset: u32,
        pub offset_high: u32,
        pub event: *mut c_void,
    }

    pub const PIPE_ACCESS_DUPLEX: u32 = 0x0000_0003;
    pub const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    pub const PIPE_READMODE_BYTE: u32 = 0x0000_0000;
    pub const PIPE_WAIT: u32 = 0x0000_0000;
    pub const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
    pub const PIPE_UNLIMITED_INSTANCES: u32 = 255;
    pub const GENERIC_READ: u32 = 0x8000_0000;
    pub const GENERIC_WRITE: u32 = 0x4000_0000;
    pub const OPEN_EXISTING: u32 = 3;
    pub const INVALID_HANDLE_VALUE: isize = -1;
    pub const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    pub const ERROR_IO_PENDING: i32 = 997;
    pub const WAIT_OBJECT_0: u32 = 0;
    pub const WAIT_TIMEOUT: u32 = 258;
}

#[cfg(windows)]
struct Handle(*mut c_void);

#[cfg(windows)]
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { sys::CloseHandle(self.0) };
    }
}

#[cfg(windows)]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

/// 服务端：处理 `max_requests` 个请求（`u64::MAX` 表示一直服务）。
///
/// 在 DLL 的初始化线程里调用；每次连接一次一问一答。
#[cfg(windows)]
fn serve_named_pipe<H: Host>(
    mut bridge: Bridge<H>,
    pipe_name: &str,
    max_requests: u64,
) -> Result<()> {
    use sys::*;
    let name = wide(pipe_name);
    let mut handled = 0u64;
    while handled < max_requests {
        let pipe = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                64 * 1024,
                64 * 1024,
                0,
                std::ptr::null_mut(),
            )
        };
        if pipe as isize == INVALID_HANDLE_VALUE {
            bail!("CreateNamedPipeW 失败：{}", std::io::Error::last_os_error());
        }
        let pipe = Handle(pipe);
        let connected = unsafe { ConnectNamedPipe(pipe.0, std::ptr::null_mut()) };
        if connected == 0 {
            let err = std::io::Error::last_os_error();
            // ERROR_PIPE_CONNECTED = 535：客户端在 ConnectNamedPipe 前就连上了，正常。
            if err.raw_os_error() != Some(535) {
                bail!("ConnectNamedPipe 失败：{err}");
            }
        }

        let mut request = Vec::new();
        let mut buffer = [0u8; 8192];
        let mut complete = false;
        let mut oversized = false;
        loop {
            let mut read = 0u32;
            let ok = unsafe {
                ReadFile(
                    pipe.0,
                    buffer.as_mut_ptr(),
                    buffer.len() as u32,
                    &mut read,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || read == 0 {
                break;
            }
            let bytes = &buffer[..read as usize];
            let newline = bytes.iter().position(|byte| *byte == b'\n');
            let part = &bytes[..newline.unwrap_or(bytes.len())];
            if request.len() + part.len() > MAX_REQUEST_BYTES {
                oversized = true;
                break;
            }
            request.extend_from_slice(part);
            if newline.is_some() {
                complete = true;
                break;
            }
        }

        if !request.is_empty() || oversized || complete {
            // Framing/encoding failures must never execute a truncated command.
            let response = if oversized {
                crate::protocol::Response::err(0, "管道请求超过 1 MiB").to_line()
            } else if !complete {
                crate::protocol::Response::err(0, "管道请求缺少换行结束符").to_line()
            } else {
                match std::str::from_utf8(&request) {
                    Ok(line) => bridge.handle_line(line.trim_end_matches('\r')),
                    Err(_) => crate::protocol::Response::err(0, "管道请求不是有效 UTF-8").to_line(),
                }
            };
            let response = if response.len() > MAX_RESPONSE_BYTES {
                crate::protocol::Response::err(0, "管道响应超过 4 MiB").to_line()
            } else {
                response
            };
            // An MCP client can time out and disconnect before a reply. That
            // ends only this connection, not the long-lived bridge service.
            let written =
                write_all(pipe.0, response.as_bytes()).and_then(|_| write_all(pipe.0, b"\n"));
            // 等客户端把缓冲里的数据都读走再断开：大响应（例如整对象 65 个字段）
            // 超过管道缓冲时，DisconnectNamedPipe 会直接丢弃未读字节。
            if written.is_ok() {
                unsafe {
                    FlushFileBuffers(pipe.0);
                }
            }
            handled += 1;
        }

        unsafe {
            DisconnectNamedPipe(pipe.0);
        }
    }
    Ok(())
}

#[cfg(windows)]
fn write_all(pipe: *mut c_void, bytes: &[u8]) -> Result<()> {
    use sys::*;
    let mut offset = 0usize;
    while offset < bytes.len() {
        let mut written = 0u32;
        let ok = unsafe {
            WriteFile(
                pipe,
                bytes[offset..].as_ptr(),
                (bytes.len() - offset) as u32,
                &mut written,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || written == 0 {
            bail!("WriteFile 失败：{}", std::io::Error::last_os_error());
        }
        offset += written as usize;
    }
    Ok(())
}

#[cfg(not(windows))]
fn serve_named_pipe<H: Host>(
    _bridge: Bridge<H>,
    _pipe_name: &str,
    _max_requests: u64,
) -> Result<()> {
    bail!("命名管道只在 Windows 上实现")
}

pub fn exchange(pipe_name: &str, request_line: &str) -> Result<String> {
    exchange_timeout(pipe_name, request_line, DEFAULT_TIMEOUT)
}

fn timed_out(stage: &str) -> anyhow::Error {
    std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        format!("桥交换超时（{stage}）"),
    )
    .into()
}

fn remaining(deadline: std::time::Instant, stage: &str) -> Result<Duration> {
    deadline
        .checked_duration_since(std::time::Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(|| timed_out(stage))
}

/// Issue one overlapped operation without letting its buffers outlive the I/O.
/// Named-pipe cancellation completes in the kernel; draining cancellation before
/// dropping OVERLAPPED/event/buffer is mandatory, even on an error path.
#[cfg(windows)]
fn overlapped_io(
    handle: *mut c_void,
    deadline: std::time::Instant,
    stage: &str,
    issue: impl FnOnce(*mut sys::Overlapped, *mut u32) -> i32,
) -> Result<usize> {
    use sys::*;
    remaining(deadline, stage)?;
    let event = unsafe { CreateEventW(std::ptr::null_mut(), 1, 0, std::ptr::null()) };
    if event.is_null() {
        return Err(std::io::Error::last_os_error()).context("CreateEventW 失败");
    }
    let event = Handle(event);
    let mut operation = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        event: event.0,
    };
    let mut transferred = 0u32;
    let issued = issue(&mut operation, &mut transferred);
    if issued == 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_IO_PENDING) {
            return Err(error).with_context(|| format!("命名管道{stage}失败"));
        }
        let wait = remaining(deadline, stage).map(|left| {
            // Round up: truncation to zero could turn a remaining fraction of
            // a millisecond into an early timeout. Never request INFINITE.
            left.as_millis()
                .saturating_add(u128::from(left.subsec_nanos() % 1_000_000 != 0))
                .min((u32::MAX - 1) as u128) as u32
        });
        let waited = match wait {
            Ok(milliseconds) => unsafe { WaitForSingleObject(event.0, milliseconds) },
            Err(_) => WAIT_TIMEOUT,
        };
        if waited != WAIT_OBJECT_0 {
            let error = if waited == WAIT_TIMEOUT {
                timed_out(stage)
            } else {
                anyhow::Error::from(std::io::Error::last_os_error())
                    .context("WaitForSingleObject 失败")
            };
            unsafe {
                CancelIoEx(handle, &mut operation);
                // CancelIoEx is asynchronous and can race successful completion.
                // In either case the operation must finish before stack unwind.
                GetOverlappedResult(handle, &mut operation, &mut transferred, 1);
            }
            return Err(error);
        }
    }
    if unsafe { GetOverlappedResult(handle, &mut operation, &mut transferred, 0) } == 0 {
        return Err(std::io::Error::last_os_error())
            .with_context(|| format!("命名管道{stage}失败"));
    }
    Ok(transferred as usize)
}

/// A single total deadline covers connection, all writes, and all reads.
/// On timeout pending kernel I/O is cancelled; no detached worker remains.
#[cfg(windows)]
fn exchange_named_pipe_timeout(
    pipe_name: &str,
    request_line: &str,
    timeout: Duration,
    expected_pid: Option<u32>,
) -> Result<String> {
    use sys::*;
    let request = request_line.trim();
    if request.is_empty() {
        bail!("管道请求不能为空");
    }
    if request.len() > MAX_REQUEST_BYTES {
        bail!("管道请求超过 1 MiB");
    }
    if request.contains(['\r', '\n']) {
        bail!("管道请求必须是单行 JSON");
    }
    if pipe_name.contains('\0') {
        bail!("管道名称不能包含 NUL");
    }
    let deadline = std::time::Instant::now()
        .checked_add(timeout)
        .context("管道超时时长超出范围")?;
    let name = wide(pipe_name);
    let handle = loop {
        remaining(deadline, "连接")?;
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                0,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                std::ptr::null_mut(),
            )
        };
        if handle as isize != INVALID_HANDLE_VALUE {
            break Handle(handle);
        }
        let error = std::io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(2) | Some(231)) {
            return Err(error).with_context(|| format!("连接命名管道 {pipe_name} 失败"));
        }
        std::thread::sleep(remaining(deadline, "连接")?.min(Duration::from_millis(25)));
    };
    if let Some(expected) = expected_pid {
        let mut actual = 0u32;
        if expected == 0
            || unsafe { GetNamedPipeServerProcessId(handle.0, &mut actual) } == 0
            || actual != expected
        {
            bail!("safe observation pipe server PID mismatch")
        }
    }
    let mut payload = request.as_bytes().to_vec();
    payload.push(b'\n');
    let mut offset = 0;
    while offset < payload.len() {
        let part = &payload[offset..payload.len().min(offset + 64 * 1024)];
        let written = overlapped_io(handle.0, deadline, "写入请求", |operation, count| unsafe {
            WriteFile(
                handle.0,
                part.as_ptr(),
                part.len() as u32,
                count,
                operation.cast(),
            )
        })?;
        if written == 0 {
            bail!("管道在完整请求写入前关闭");
        }
        offset += written;
    }
    let mut response = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let read = overlapped_io(handle.0, deadline, "读取响应", |operation, count| unsafe {
            ReadFile(
                handle.0,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                count,
                operation.cast(),
            )
        })
        .context("管道未返回完整的换行结束响应")?;
        if read == 0 {
            bail!("管道响应缺少换行结束符");
        }
        let bytes = &buffer[..read];
        let newline = bytes.iter().position(|byte| *byte == b'\n');
        let part = &bytes[..newline.unwrap_or(bytes.len())];
        if response.len() + part.len() > MAX_RESPONSE_BYTES {
            bail!("管道响应超过 4 MiB");
        }
        response.extend_from_slice(part);
        if let Some(newline) = newline {
            if bytes[newline + 1..]
                .iter()
                .any(|byte| !byte.is_ascii_whitespace())
            {
                bail!("管道返回了多条响应");
            }
            if response.last() == Some(&b'\r') {
                response.pop();
            }
            if response.is_empty() {
                bail!("管道返回空响应");
            }
            return String::from_utf8(response).context("管道响应不是有效 UTF-8");
        }
    }
}

#[cfg(not(windows))]
fn exchange_named_pipe_timeout(
    _pipe_name: &str,
    _request_line: &str,
    _timeout: Duration,
    _expected_pid: Option<u32>,
) -> Result<String> {
    bail!("命名管道只在 Windows 上实现")
}

/// Exchange one frame with a total connection/write/read deadline.
pub fn exchange_timeout(endpoint: &str, request_line: &str, timeout: Duration) -> Result<String> {
    if let Some(address) = tcp_address(endpoint)? {
        let request = match std::env::var("DTNEXT_BRIDGE_TOKEN") {
            Ok(token) => {
                validate_token(&token)?;
                // Validate the original framing before JSON reserialization.
                request_bytes(request_line)?;
                let mut value: serde_json::Value =
                    dtnext_json::from_str(request_line).context("鉴权 TCP 请求不是合法 JSON")?;
                value
                    .as_object_mut()
                    .context("鉴权 TCP 请求必须是 JSON 对象")?
                    .insert("auth".to_owned(), serde_json::Value::String(token));
                serde_json::to_string(&value)?
            }
            Err(std::env::VarError::NotPresent) => request_line.to_owned(),
            Err(std::env::VarError::NotUnicode(_)) => bail!("桥鉴权令牌不是有效文本"),
        };
        return exchange_tcp(address, &request, timeout);
    }
    exchange_named_pipe_timeout(endpoint, request_line, timeout, None)
}

pub fn exchange_safe_pid(request: &str, expected_pid: u32) -> Result<String> {
    exchange_named_pipe_timeout(
        crate::DEFAULT_PIPE,
        request,
        Duration::from_secs(3),
        Some(expected_pid),
    )
}

fn request_bytes(request_line: &str) -> Result<Vec<u8>> {
    let request = request_line.trim();
    if request.is_empty() {
        bail!("桥请求不能为空");
    }
    if request.len() > MAX_REQUEST_BYTES {
        bail!("桥请求超过 1 MiB");
    }
    if request.contains(['\r', '\n']) {
        bail!("桥请求必须是单行 JSON");
    }
    let mut payload = request.as_bytes().to_vec();
    payload.push(b'\n');
    Ok(payload)
}

fn socket_error(error: std::io::Error, stage: &str) -> anyhow::Error {
    if matches!(
        error.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) {
        timed_out(stage)
    } else {
        anyhow::Error::from(error).context(format!("TCP {stage}失败"))
    }
}

fn tcp_write(stream: &mut TcpStream, mut bytes: &[u8], deadline: Instant) -> Result<()> {
    while !bytes.is_empty() {
        stream.set_write_timeout(Some(remaining(deadline, "写入")?))?;
        match stream.write(bytes) {
            Ok(0) => bail!("TCP 在完整帧写入前关闭"),
            Ok(written) => bytes = &bytes[written..],
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(socket_error(error, "写入")),
        }
    }
    Ok(())
}

/// Read at most `limit` bytes before a mandatory newline; memory stays bounded.
fn tcp_read_line(
    stream: &mut TcpStream,
    deadline: Instant,
    limit: usize,
    label: &str,
) -> Result<Vec<u8>> {
    let mut result = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        stream.set_read_timeout(Some(remaining(deadline, "读取")?))?;
        let read = match stream.read(&mut buffer) {
            Ok(0) => bail!("TCP {label}缺少换行结束符"),
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(socket_error(error, "读取")),
        };
        let bytes = &buffer[..read];
        let newline = bytes.iter().position(|byte| *byte == b'\n');
        let part = &bytes[..newline.unwrap_or(bytes.len())];
        if result.len() + part.len() > limit {
            bail!("TCP {label}超过 {} MiB", limit / (1024 * 1024));
        }
        result.extend_from_slice(part);
        if let Some(newline) = newline {
            if bytes[newline + 1..]
                .iter()
                .any(|byte| !byte.is_ascii_whitespace())
            {
                bail!("TCP 每次连接只允许一条{label}");
            }
            if result.last() == Some(&b'\r') {
                result.pop();
            }
            return Ok(result);
        }
    }
}

fn exchange_tcp(address: SocketAddr, request_line: &str, timeout: Duration) -> Result<String> {
    let payload = request_bytes(request_line)?;
    let deadline = Instant::now()
        .checked_add(timeout)
        .context("TCP 超时时长超出范围")?;
    let mut stream = loop {
        let left = remaining(deadline, "连接")?;
        match TcpStream::connect_timeout(&address, left) {
            Ok(stream) => break stream,
            Err(error) if error.kind() == std::io::ErrorKind::ConnectionRefused => {
                // Match named-pipe startup behavior without detached retry threads.
                std::thread::sleep(remaining(deadline, "连接")?.min(Duration::from_millis(10)));
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(socket_error(error, "连接")),
        }
    };
    stream.set_nodelay(true)?;
    tcp_write(&mut stream, &payload, deadline)?;
    let response = tcp_read_line(&mut stream, deadline, MAX_RESPONSE_BYTES, "响应")?;
    if response.is_empty() {
        bail!("TCP 返回空响应");
    }
    String::from_utf8(response).context("TCP 响应不是有效 UTF-8")
}

/// Serve an already-bound loopback listener with a total deadline per connection.
///
/// Dispatch remains serial: IL2CPP thread attachment belongs to the owning
/// service thread. Client disconnects and invalid frames terminate only their
/// own connection. The listener is consumed so tests can safely bind port zero.
pub fn serve_tcp_listener<H: Host>(
    bridge: Bridge<H>,
    listener: TcpListener,
    max_requests: u64,
    timeout: Duration,
) -> Result<()> {
    serve_tcp_listener_inner(bridge, listener, max_requests, timeout, None)
}

/// Authenticated variant used by Android; tokens are removed before dispatch.
pub fn serve_tcp_listener_authenticated<H: Host>(
    bridge: Bridge<H>,
    listener: TcpListener,
    max_requests: u64,
    timeout: Duration,
    token: &str,
) -> Result<()> {
    validate_token(token)?;
    serve_tcp_listener_inner(bridge, listener, max_requests, timeout, Some(token))
}

fn serve_tcp_listener_inner<H: Host>(
    mut bridge: Bridge<H>,
    listener: TcpListener,
    max_requests: u64,
    timeout: Duration,
    token: Option<&str>,
) -> Result<()> {
    if !listener.local_addr()?.ip().is_loopback() {
        bail!("桥 TCP 监听器只允许回环地址");
    }
    if timeout.is_zero() {
        bail!("TCP 连接时限必须大于零");
    }
    for _ in 0..max_requests {
        let (mut stream, peer) = loop {
            match listener.accept() {
                Ok(connection) => break connection,
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error).context("接受 TCP 桥连接失败"),
            }
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        let deadline = Instant::now()
            .checked_add(timeout)
            .context("TCP 超时时长超出范围")?;
        let response = match tcp_read_line(&mut stream, deadline, MAX_REQUEST_BYTES, "请求") {
            Ok(frame) if token.is_some() => match authenticated_line(&frame, token.unwrap()) {
                Some(line) => bridge.handle_line(&line),
                None => crate::protocol::Response::err(0, "桥鉴权失败").to_line(),
            },
            Ok(frame) => match std::str::from_utf8(&frame) {
                Ok(line) => bridge.handle_line(line),
                Err(_) => crate::protocol::Response::err(0, "TCP 请求不是有效 UTF-8").to_line(),
            },
            Err(error) => crate::protocol::Response::err(0, format!("{error:#}")).to_line(),
        };
        let response = if response.len() > MAX_RESPONSE_BYTES {
            crate::protocol::Response::err(0, "TCP 响应超过 4 MiB").to_line()
        } else {
            response
        };
        // The same deadline covers a client which sends a request but never
        // reads a large reply. A failed write never ends the listener.
        let _ = tcp_write(&mut stream, response.as_bytes(), deadline)
            .and_then(|_| tcp_write(&mut stream, b"\n", deadline));
    }
    Ok(())
}

pub fn exchange_json(pipe_name: &str, request_line: &str) -> Result<serde_json::Value> {
    exchange_json_timeout(pipe_name, request_line, DEFAULT_TIMEOUT)
}

/// JSON exchange with an explicit total deadline, used by MCP tool calls.
pub fn exchange_json_timeout(
    pipe_name: &str,
    request_line: &str,
    timeout: Duration,
) -> Result<serde_json::Value> {
    let line = exchange_timeout(pipe_name, request_line, timeout).context("管道交换失败")?;
    let value: serde_json::Value = dtnext_json::from_str(&line).context("管道响应不是合法 JSON")?;
    Ok(value)
}
