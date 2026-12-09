//! Explicit, bounded MAA JSON imports. No imported content is executable.
//! Public API endpoint verified against upstream MaaUrls.cs / CopilotHelper.cs.
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const MAX_BYTES: usize = 512 * 1024;
const MAX_NODES: usize = 65_536;
const MAX_DEPTH: usize = 48;
#[cfg(windows)]
const API_HOST: &str = "prts.maa.plus";
static STORE: OnceLock<Arc<Mutex<Store>>> = OnceLock::new();

#[derive(Clone, Debug, PartialEq)]
enum Input {
    Json(String),
    File(PathBuf),
    Remote(u32),
    Search(String),
}
impl Input {
    fn source(&self) -> String {
        match self {
            Self::Json(_) => "作业 JSON".to_owned(),
            Self::File(path) => format!(
                "本地 JSON：{}",
                path.file_name().unwrap_or_default().to_string_lossy()
            ),
            Self::Remote(id) => format!("MAA 作业 {id}"),
            Self::Search(stage) => format!("PRTS Plus：{stage}"),
        }
    }
}
#[derive(Default)]
struct Store {
    generation: u64,
    worker_busy: bool,
    status: Option<Value>,
}
impl Store {
    fn snapshot(&self) -> Value {
        let mut value = self
            .status
            .clone()
            .unwrap_or_else(|| json!({"id":self.generation,"status":"idle","source":""}));
        value["workerBusy"] = self.worker_busy.into();
        value
    }
    fn clear(&mut self) -> Value {
        self.generation = self.generation.wrapping_add(1);
        self.status = None;
        self.snapshot()
    }
}
fn global() -> &'static Arc<Mutex<Store>> {
    STORE.get_or_init(|| Arc::new(Mutex::new(Store::default())))
}
pub fn dispatch(action: &str, payload: Value) -> Result<Value> {
    match action {
        "load" => {
            let fields = payload.as_object().context("导入参数必须为对象")?;
            if fields.keys().any(|key| key != "kind" && key != "input") {
                bail!("未知导入参数");
            }
            let kind = payload["kind"].as_str().context("缺少导入类型")?;
            let text = payload["input"].as_str().context("缺少导入内容")?;
            let input = classify(kind, text)?;
            begin(global(), input, load)
        }
        "search" => {
            let fields = payload.as_object().context("检索参数必须为对象")?;
            if fields.len() != 1 {
                bail!("仅允许指定关卡 ID");
            }
            let stage = payload["stage"].as_str().context("缺少关卡 ID")?;
            if stage.is_empty()
                || stage.len() > 96
                || !stage
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
            {
                bail!("关卡 ID 无效");
            }
            begin(global(), Input::Search(stage.to_owned()), load)
        }
        "status" => Ok(global()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .snapshot()),
        "clear" => Ok(global()
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear()),
        _ => bail!("未知 MAA 导入操作"),
    }
}
fn begin(
    store: &Arc<Mutex<Store>>,
    input: Input,
    loader: impl FnOnce(Input) -> Result<Value> + Send + 'static,
) -> Result<Value> {
    let source = input.source();
    let id = {
        let mut state = store.lock().unwrap_or_else(|p| p.into_inner());
        if state.worker_busy {
            bail!("上次作业导入尚未结束，请稍后重试");
        }
        state.generation = state.generation.wrapping_add(1);
        let id = state.generation;
        state.worker_busy = true;
        state.status = Some(json!({"id":id,"status":"loading","source":source}));
        id
    };
    let shared = Arc::clone(store);
    let started = std::thread::Builder::new()
        .name("dtnext-maa-import".to_owned())
        .spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loader(input)))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("作业导入线程异常退出")));
            let mut state = shared.lock().unwrap_or_else(|p| p.into_inner());
            state.worker_busy = false;
            // Clear invalidates the job, but its bounded worker must finish
            // before another worker may start. It can never publish stale data.
            if state.generation != id {
                return;
            }
            state.status = Some(match outcome {
                Ok(content) => {
                    json!({"id":id,"status":"ready","source":source,"content":content})
                }
                Err(error) => {
                    json!({"id":id,"status":"error","source":source,"error":format!("{error:#}")})
                }
            });
        });
    if let Err(error) = started {
        let mut state = store.lock().unwrap_or_else(|p| p.into_inner());
        state.worker_busy = false;
        state.status =
            Some(json!({"id":id,"status":"error","error":format!("无法启动导入线程：{error}")}));
        bail!("无法启动作业导入线程：{error}");
    }
    Ok(store.lock().unwrap_or_else(|p| p.into_inner()).snapshot())
}
fn numeric_id(value: &str) -> Result<u32> {
    if value.is_empty() || value.len() > 10 || !value.bytes().all(|c| c.is_ascii_digit()) {
        bail!("MAA 分享码须为正整数");
    }
    let id: u32 = value.parse().context("MAA 分享码超出范围")?;
    if id == 0 || id > i32::MAX as u32 {
        bail!("MAA 分享码超出范围");
    }
    Ok(id)
}
fn remote_id(value: &str) -> Result<u32> {
    if value
        .get(..6)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("maa://"))
    {
        return numeric_id(&value[6..]);
    }
    let path = value
        .strip_prefix("https://prts.plus/")
        .or_else(|| value.strip_prefix("https://prts.maa.plus/"))
        .context("仅支持官方 HTTPS 作业链接、maa://分享码或 JSON")?;
    // Exact host/path allowlist: no credentials, query strings, fragments,
    // percent escapes or redirection targets become an outbound destination.
    let id = path
        .strip_prefix("copilot/get/")
        .or_else(|| path.strip_prefix("copilot/"))
        .context("不支持该官方站点链接，请复制单份作业的分享码")?;
    numeric_id(id.strip_suffix('/').unwrap_or(id))
}
fn share_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '(' | ')'
                | '['
                | ']'
                | '<'
                | '>'
                | '"'
                | '\''
                | '`'
                | ','
                | ';'
                | '!'
                | '“'
                | '”'
                | '‘'
                | '’'
                | '【'
                | '】'
                | '《'
                | '》'
                | '，'
                | '。'
                | '；'
                | '！'
                | '？'
                | '、'
        )
}
fn explicit_share_text(value: &str) -> Result<u32> {
    if value.len() > 4096 {
        bail!("分享文案超过 4 KiB，请粘贴单份作业代码／链接或完整 JSON");
    }
    let mut target = None;
    let mut record = |id| -> Result<()> {
        if target.is_some_and(|old| old != id) {
            bail!("分享文案包含多个不同作业，请一次只导入一份");
        }
        target = Some(id);
        Ok(())
    };
    for (offset, _) in value.char_indices() {
        let rest = &value[offset..];
        let boundary = offset == 0
            || value[..offset]
                .chars()
                .next_back()
                .is_some_and(|c| share_separator(c) || c == ':' || c == '：');
        if !boundary {
            continue;
        }
        if ["maa://", "https://", "http://"].iter().any(|scheme| {
            rest.get(..scheme.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(scheme))
        }) {
            let end = rest
                .char_indices()
                .find_map(|(index, c)| share_separator(c).then_some(index))
                .unwrap_or(rest.len());
            record(remote_id(rest[..end].trim_end_matches('.'))?)?;
        }
        // Bare numbers in prose are never guessed. A numeric code must follow
        // one of these explicit MAA/share labels and a real colon separator.
        for label in [
            "MAA作业代码",
            "MAA 作业代码",
            "MAA作业码",
            "MAA 作业码",
            "MAA分享码",
            "MAA 分享码",
            "作业代码",
            "作业码",
        ] {
            if let Some(after) = rest
                .get(..label.len())
                .filter(|prefix| prefix.eq_ignore_ascii_case(label))
                .map(|_| &rest[label.len()..])
            {
                let after = after.trim_start();
                if let Some(code) = after.strip_prefix(':').or_else(|| after.strip_prefix('：')) {
                    let code = code.trim_start();
                    if code.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                        let end = code
                            .char_indices()
                            .find_map(|(index, c)| share_separator(c).then_some(index))
                            .unwrap_or(code.len());
                        if code[end..]
                            .trim_start_matches(|c| share_separator(c) || c == '/' || c == '|')
                            .as_bytes()
                            .first()
                            .is_some_and(u8::is_ascii_digit)
                        {
                            bail!("分享码字段包含多个数字代码，请一次只导入一份");
                        }
                        record(numeric_id(code[..end].trim_end_matches('.'))?)?;
                    }
                }
            }
        }
    }
    target.context("请输入作业 JSON、数字分享码、maa://代码或唯一官方作业链接")
}
fn classify_text(value: &str) -> Result<Input> {
    if value.starts_with('{') {
        return Ok(Input::Json(value.to_owned()));
    }
    if value.starts_with("```") {
        let (language, rest) = value.split_once('\n').context("JSON 代码围栏缺少正文")?;
        if !language.trim().eq_ignore_ascii_case("```json") && language.trim() != "```" {
            bail!("只支持单个 JSON 代码围栏，不执行其他代码");
        }
        let body = rest
            .trim_end()
            .strip_suffix("```")
            .context("JSON 代码围栏必须完整且末尾不能包含其他内容")?
            .trim();
        if !body.starts_with('{') || !parse_json(body.as_bytes())?.is_object() {
            bail!("代码围栏必须只包含一份 JSON 作业对象");
        }
        return Ok(Input::Json(body.to_owned()));
    }
    if value.bytes().all(|c| c.is_ascii_digit()) {
        return Ok(Input::Remote(numeric_id(value)?));
    }
    Ok(Input::Remote(explicit_share_text(value)?))
}
fn classify(kind: &str, value: &str) -> Result<Input> {
    if value.len() > MAX_BYTES {
        bail!("作业内容超过 512 KiB");
    }
    let value = value.trim().trim_start_matches('\u{feff}').trim();
    if value.is_empty() {
        bail!("剪贴板或文件路径为空");
    }
    match kind {
        "text" => classify_text(value),
        "file" => {
            let value = value
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .unwrap_or(value);
            validate_path(value)?;
            Ok(Input::File(PathBuf::from(value)))
        }
        _ => bail!("未知导入类型"),
    }
}
fn validate_path(value: &str) -> Result<()> {
    if value.len() > 4096
        || value.chars().any(|c| c.is_control())
        || value.starts_with("\\\\")
        || value.starts_with("//")
        || value.starts_with("\\??\\")
    {
        bail!("仅可读取明确指定的本地 JSON 文件，不支持网络或设备路径");
    }
    let path = Path::new(value);
    if !path.is_absolute()
        || !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("json"))
    {
        bail!("请复制本地 .json 文件的绝对路径");
    }
    // Win32 treats reserved DOS names as devices even with an extension.
    for (index, component) in value.split(['/', '\\']).enumerate() {
        if index == 0 && component.len() == 2 && component.ends_with(':') {
            continue;
        }
        if component.contains(':') {
            bail!("不支持备用数据流或设备路径");
        }
        let stem = component
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end_matches(' ')
            .to_ascii_uppercase();
        if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || (stem.len() == 4
                && (stem.starts_with("COM") || stem.starts_with("LPT"))
                && matches!(stem.as_bytes()[3], b'1'..=b'9'))
        {
            bail!("不支持 Windows 设备文件");
        }
    }
    Ok(())
}
fn read_limited(mut reader: impl Read) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .context("作业正文读取失败")?;
    if bytes.len() > MAX_BYTES {
        bail!("作业内容超过 512 KiB");
    }
    Ok(bytes)
}
fn load(input: Input) -> Result<Value> {
    let (bytes, remote) = match input {
        Input::Json(text) => (text.into_bytes(), false),
        Input::Remote(id) => (download(id)?, true),
        Input::Search(stage) => return search(&stage),
        Input::File(path) => {
            let canonical = path.canonicalize().context("无法定位本地 JSON 文件")?;
            let canonical_text = canonical.to_string_lossy();
            // Rust canonicalize returns the Win32 extended local-drive form.
            // It is an internal result, never an accepted user device path.
            let normalized = canonical_text
                .strip_prefix("\\\\?\\")
                .unwrap_or(&canonical_text);
            validate_path(normalized)?;
            let file = File::open(&canonical).context("无法打开本地 JSON 文件")?;
            let metadata = file.metadata().context("无法读取 JSON 文件信息")?;
            if !metadata.is_file() || metadata.len() > MAX_BYTES as u64 {
                bail!("作业文件不是普通文件或超过 512 KiB");
            }
            (read_limited(file)?, false)
        }
    };
    decode(&bytes, remote)
}
fn parse_json(bytes: &[u8]) -> Result<Value> {
    if bytes.len() > MAX_BYTES {
        bail!("作业内容超过 512 KiB");
    }
    let text = std::str::from_utf8(bytes).context("作业不是有效 UTF-8 文本")?;
    let text = text.trim_start_matches('\u{feff}');
    let result: Value = dtnext_json::from_str(text).context("作业不是有效 JSON")?;
    let mut stack = vec![(&result, 0)];
    let mut count = 0;
    while let Some((value, depth)) = stack.pop() {
        count += 1;
        if count > MAX_NODES || depth > MAX_DEPTH {
            bail!("作业 JSON 的深度或节点数超过上限");
        }
        match value {
            Value::Array(values) => stack.extend(values.iter().map(|v| (v, depth + 1))),
            Value::Object(values) => stack.extend(values.values().map(|v| (v, depth + 1))),
            _ => (),
        }
    }
    Ok(result)
}
fn decode(bytes: &[u8], remote: bool) -> Result<Value> {
    let mut value = parse_json(bytes)?;
    if remote || (value.get("status_code").is_some() && value.get("stage_name").is_none()) {
        if value["status_code"] != 200 {
            bail!("MAA 作业服务未返回成功状态，请检查分享码");
        }
        value = match value
            .get_mut("data")
            .and_then(|data| data.get_mut("content"))
        {
            Some(Value::String(text)) => parse_json(text.as_bytes())?,
            Some(content @ Value::Object(_)) => content.take(),
            _ => bail!("MAA 服务响应缺少作业 data.content"),
        };
    }
    if !value.is_object()
        || !value["stage_name"]
            .as_str()
            .is_some_and(|name| !name.trim().is_empty())
        || !value["actions"].is_array()
    {
        bail!("不是标准战斗作业：需要 stage_name 和 actions；不支持保全派驻作业集");
    }
    Ok(value)
}

#[cfg(not(windows))]
fn search(_stage: &str) -> Result<Value> {
    bail!("在线作业检索仅在 Windows 客户端可用");
}

#[cfg(windows)]
fn search(stage: &str) -> Result<Value> {
    const LIMIT: usize = 32;
    let bytes = windows_http::get(
        API_HOST,
        &format!(
            "/copilot/query?page=1&limit={LIMIT}&desc=true&orderBy=views&levelKeyword={stage}"
        ),
    )?;
    let value = parse_json(&bytes)?;
    if value["status_code"] != 200 {
        bail!("PRTS Plus 作业检索未成功");
    }
    let rows = value["data"]["data"]
        .as_array()
        .context("作业站检索结果格式已变化")?;
    let mut seen = std::collections::HashSet::new();
    let mut ids = Vec::new();
    for row in rows.iter().take(LIMIT) {
        if row["available"].as_bool() != Some(true)
            || row["status"].as_str() != Some("PUBLIC")
            || row["type"].as_str() != Some("PRTS")
        {
            continue;
        }
        if let Some(id) = row["id"]
            .as_u64()
            .filter(|id| *id > 0 && *id <= i32::MAX as u64)
        {
            if seen.insert(id) {
                ids.push(id);
            }
        }
    }
    Ok(json!({"ids":ids}))
}

#[cfg(not(windows))]
fn download(_id: u32) -> Result<Vec<u8>> {
    bail!("在线 MAA 作业下载仅在 Windows 客户端可用，请导入 JSON 文件");
}

#[cfg(windows)]
fn download(id: u32) -> Result<Vec<u8>> {
    windows_http::get(API_HOST, &format!("/copilot/get/{id}"))
}

#[cfg(windows)]
mod windows_http {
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
}
