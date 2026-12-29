//! SocketNetwork application-frame observations, copied before pooled buffers change.
//! Native callbacks never enter Lua, perform I/O, or wait for the observation queue.
#![cfg(windows)]
use super::{
    api, cstr, install_static4_trace_hook, trace_hook_is_installed, trace_hook_matches,
    unhook_trace_hook, Ptr, TraceHook,
};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::ffi::CStr;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

const OBJECT_HEADER: usize = 16;
const ARRAY_LENGTH: usize = 24;
const ARRAY_DATA: usize = 32;
const MAX_QUEUE: usize = 256;
const MAX_QUEUE_BYTES: usize = 4 * 1024 * 1024;
const MAX_CONNECTIONS: usize = 256;
static ENABLED: AtomicBool = AtomicBool::new(false);
static PAYLOADS: AtomicBool = AtomicBool::new(false);
static LIMIT: AtomicUsize = AtomicUsize::new(16 * 1024);
static GENERATION: AtomicU64 = AtomicU64::new(1);
static SEQUENCE: AtomicU64 = AtomicU64::new(1);
static OBSERVED: AtomicU64 = AtomicU64::new(0);
static DROPPED: AtomicU64 = AtomicU64::new(0);
static INVALID: AtomicU64 = AtomicU64::new(0);
static CLEARED: AtomicU64 = AtomicU64::new(0);
static LAYOUT: OnceLock<Layout> = OnceLock::new();
static CONTROL: Mutex<Control> = Mutex::new(Control {
    hooks: Vec::new(),
    warnings: Vec::new(),
});
static QUEUE: Mutex<Queue> = Mutex::new(Queue {
    items: VecDeque::new(),
    bytes: 0,
});
static CONNECTIONS: OnceLock<Mutex<Connections>> = OnceLock::new();

#[derive(Clone, Copy)]
struct Layout {
    msg_id: usize,
    msg_data: usize,
    id_main: usize,
    id_sub: usize,
    buffer: usize,
    position: usize,
    size: usize,
    endian: usize,
    serializer: usize,
    epoch: usize,
    ip_address: usize,
    ip_numbers: usize,
}
struct Control {
    hooks: Vec<(u64, TraceHook)>,
    warnings: Vec<String>,
}
struct Queue {
    items: VecDeque<Snapshot>,
    bytes: usize,
}
#[derive(Clone)]
struct Connection {
    id: String,
    epoch: i32,
    remote: String,
}
#[derive(Default)]
struct Connections {
    by_object: HashMap<usize, Connection>,
    by_serializer: HashMap<usize, Connection>,
}
struct Snapshot {
    sequence: u64,
    at: u64,
    source: &'static str,
    direction: &'static str,
    connection: Connection,
    main: u32,
    sub: u64,
    length: usize,
    payload: Option<Vec<u8>>,
}
#[derive(Clone, Copy)]
enum Protocol {
    Server,
    LongService,
}
impl Protocol {
    fn source(self) -> &'static str {
        match self {
            Self::Server => "ServerNetMsgSerializer",
            Self::LongService => "LongServiceNetMsgSerializer",
        }
    }
    fn header(self) -> usize {
        match self {
            Self::Server => 8,
            Self::LongService => 16,
        }
    }
}

fn connections() -> &'static Mutex<Connections> {
    CONNECTIONS.get_or_init(|| Mutex::new(Connections::default()))
}
fn field(class: Ptr, name: &str, expected: &str) -> Result<(usize, Ptr)> {
    let a = api().context("IL2CPP API 尚未就绪")?;
    let f =
        super::lua::find_field(class, name)?.with_context(|| format!("TCP 字段不存在：{name}"))?;
    let ty = unsafe { (a.field_get_type)(f) };
    let p = unsafe { (a.type_get_name)(ty) };
    if p.is_null() {
        bail!("TCP 字段类型不可读取：{name}");
    }
    let actual = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
    if let Some(free) = a.free {
        unsafe { free(p as Ptr) };
    }
    let offset = unsafe { (a.field_get_offset)(f) };
    if actual != expected
        || !(16..=4096).contains(&offset)
        || unsafe { (a.field_get_flags)(f) } & super::FIELD_STATIC != 0
    {
        bail!("TCP 字段契约不匹配：{name} ({actual})");
    }
    Ok((offset as usize, unsafe { (a.class_from_type)(ty) }))
}
fn layout() -> Result<Layout> {
    if let Some(l) = LAYOUT.get() {
        return Ok(*l);
    }
    let a = api().context("IL2CPP API 尚未就绪")?;
    let msg = super::lua::find_class("Torappu.SocketNetwork.Msg", "NetMsg")?;
    let (msg_id, id_class) = field(
        msg,
        "<id>k__BackingField",
        "Torappu.SocketNetwork.Msg.NetMsgID",
    )?;
    if !unsafe { (a.class_is_valuetype)(id_class) }
        || unsafe { (a.class_value_size)(id_class, std::ptr::null_mut()) } != 16
    {
        bail!("NetMsgID 值类型布局不匹配");
    }
    let id_main = field(id_class, "<value0>k__BackingField", "System.UInt32")?.0 - OBJECT_HEADER;
    let id_sub = field(id_class, "<value1>k__BackingField", "System.UInt64")?.0 - OBJECT_HEADER;
    if id_main + 4 > 16 || id_sub + 8 > 16 {
        bail!("NetMsgID 子字段超出值类型范围");
    }
    let (msg_data, bytes) = field(msg, "<data>k__BackingField", "Torappu.DataStream.ByteArray")?;
    let connection = super::lua::find_class("Torappu.SocketNetwork.Connections", "Connection")?;
    let (config, config_class) = field(
        connection,
        "m_config",
        "Torappu.SocketNetwork.Connections.Connection.Config",
    )?;
    let serializer_field = super::lua::find_field(config_class, "msgSerializer")?
        .context("缺少 TCP serializer 关联字段")?;
    let serializer_offset = unsafe { (a.field_get_offset)(serializer_field) };
    if !(16..=256).contains(&serializer_offset) {
        bail!("TCP Config 布局不匹配");
    }
    let ip = super::lua::find_class("System.Net", "IPAddress")?;
    let l = Layout {
        msg_id,
        msg_data,
        id_main,
        id_sub,
        buffer: field(bytes, "m_buffer", "System.Byte[]")?.0,
        position: field(bytes, "m_pos", "System.Int32")?.0,
        size: field(bytes, "m_size", "System.Int32")?.0,
        endian: field(bytes, "m_inc", "System.Int32")?.0,
        serializer: config + serializer_offset as usize - OBJECT_HEADER,
        epoch: field(connection, "m_sendEpoch", "System.Int32")?.0,
        ip_address: field(ip, "_addressOrScopeId", "System.UInt32")?.0,
        ip_numbers: field(ip, "_numbers", "System.UInt16[]")?.0,
    };
    let _ = LAYOUT.set(l);
    Ok(l)
}
unsafe fn read<T: Copy>(object: usize, offset: usize) -> T {
    unsafe { std::ptr::read_unaligned((object as *const u8).add(offset) as *const T) }
}
// All pointers originate from the verified native method signature and are used
// only during that call. No managed pointer enters the deferred observation queue.
unsafe fn bytes(object: usize, l: Layout) -> Option<(usize, usize)> {
    if object == 0 {
        return None;
    }
    let array: usize = unsafe { read(object, l.buffer) };
    let size: i32 = unsafe { read(object, l.size) };
    if array == 0 || size < 0 {
        return None;
    }
    let capacity: usize = unsafe { read(array, ARRAY_LENGTH) };
    if capacity > 1024 * 1024 * 1024 || size as usize > capacity {
        return None;
    }
    Some((array + ARRAY_DATA, size as usize))
}
fn connection_for(serializer: usize) -> Connection {
    if let Ok(c) = connections().try_lock() {
        if let Some(info) = c.by_serializer.get(&serializer) {
            return info.clone();
        }
    }
    Connection {
        id: format!("serializer-{serializer:x}"),
        epoch: 0,
        remote: String::new(),
    }
}
fn enqueue(
    generation: u64,
    protocol: Protocol,
    serializer: usize,
    direction: &'static str,
    main: u32,
    sub: u64,
    data: &[u8],
) {
    let safe_mode = crate::plugin::safe_observation::policy();
    if safe_mode && (!crate::plugin::safe_observation::active() || matches!(main, 0 | 5 | 6)) {
        return;
    }
    OBSERVED.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut q) = QUEUE.try_lock() {
        let capture = !safe_mode && PAYLOADS.load(Ordering::Relaxed);
        let size = if capture {
            data.len().min(LIMIT.load(Ordering::Relaxed))
        } else {
            0
        };
        if ENABLED.load(Ordering::Acquire)
            && GENERATION.load(Ordering::Acquire) == generation
            && q.items.len() < MAX_QUEUE
            && q.bytes + size <= MAX_QUEUE_BYTES
        {
            // Check pressure before allocating/copying a packet prefix.
            let snapshot = Snapshot {
                sequence: SEQUENCE.fetch_add(1, Ordering::Relaxed),
                at: crate::plugin::recording::now_ms(),
                source: protocol.source(),
                direction,
                connection: if safe_mode {
                    Connection {
                        id: String::new(),
                        epoch: 0,
                        remote: String::new(),
                    }
                } else {
                    connection_for(serializer)
                },
                main,
                sub: if safe_mode { 0 } else { sub },
                length: data.len(),
                payload: capture.then(|| data[..size].to_vec()),
            };
            if !ENABLED.load(Ordering::Acquire) || GENERATION.load(Ordering::Acquire) != generation
            {
                DROPPED.fetch_add(1, Ordering::Relaxed);
                return;
            }
            q.bytes += size;
            q.items.push_back(snapshot);
            return;
        }
    }
    DROPPED.fetch_add(1, Ordering::Relaxed);
}
fn send(protocol: Protocol, serializer: usize, msg: usize) {
    if !ENABLED.load(Ordering::Acquire)
        || msg == 0
        || (crate::plugin::safe_observation::policy() && !crate::plugin::safe_observation::active())
    {
        return;
    }
    let generation = GENERATION.load(Ordering::Acquire);
    let Some(l) = LAYOUT.get().copied() else {
        return;
    };
    let result = unsafe {
        let data: usize = read(msg, l.msg_data);
        bytes(data, l).map(|(buffer, size)| {
            let main = read(msg, l.msg_id + l.id_main);
            let sub = match protocol {
                Protocol::Server => 0,
                Protocol::LongService => read(msg, l.msg_id + l.id_sub),
            };
            enqueue(
                generation,
                protocol,
                serializer,
                "send",
                main,
                sub,
                std::slice::from_raw_parts(buffer as *const u8, size),
            );
        })
    };
    if result.is_none() {
        INVALID.fetch_add(1, Ordering::Relaxed);
    }
}
enum Frame<'a> {
    Incomplete,
    Invalid,
    Complete {
        main: u32,
        sub: u64,
        payload: &'a [u8],
    },
}
fn frame(data: &[u8], available: i32, little: bool, protocol: Protocol) -> Frame<'_> {
    if available < 0 || available as usize > data.len() {
        return Frame::Invalid;
    }
    let data = &data[..available as usize];
    let header = protocol.header();
    if data.len() < header {
        return Frame::Incomplete;
    }
    let u32_at = |i| {
        let b = data[i..i + 4].try_into().unwrap();
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let declared = u32_at(0) as usize;
    let total = match protocol {
        Protocol::Server => match declared.checked_add(header) {
            Some(v) => v,
            None => return Frame::Invalid,
        },
        Protocol::LongService => {
            if declared < header {
                return Frame::Invalid;
            }
            declared
        }
    };
    if total > i32::MAX as usize {
        return Frame::Invalid;
    }
    if total > data.len() {
        return Frame::Incomplete;
    }
    let sub = match protocol {
        Protocol::Server => 0,
        Protocol::LongService => {
            let b = data[8..16].try_into().unwrap();
            if little {
                u64::from_le_bytes(b)
            } else {
                u64::from_be_bytes(b)
            }
        }
    };
    Frame::Complete {
        main: u32_at(4),
        sub,
        payload: &data[header..total],
    }
}
fn receive(protocol: Protocol, serializer: usize, buffer: usize, left: usize) {
    if !ENABLED.load(Ordering::Acquire)
        || left == 0
        || (crate::plugin::safe_observation::policy() && !crate::plugin::safe_observation::active())
    {
        return;
    }
    let generation = GENERATION.load(Ordering::Acquire);
    let Some(l) = LAYOUT.get().copied() else {
        return;
    };
    let observed = unsafe {
        bytes(buffer, l).and_then(|(data, size)| {
            let position: i32 = read(buffer, l.position);
            if position < 0 || position as usize > size {
                return None;
            }
            let remaining = size - position as usize;
            let data =
                std::slice::from_raw_parts((data + position as usize) as *const u8, remaining);
            let available: i32 = std::ptr::read_unaligned(left as *const i32);
            let little = read::<i32>(buffer, l.endian) > 0;
            match frame(data, available, little, protocol) {
                Frame::Incomplete => Some(()),
                Frame::Invalid => None,
                Frame::Complete { main, sub, payload } => {
                    enqueue(
                        generation, protocol, serializer, "receive", main, sub, payload,
                    );
                    Some(())
                }
            }
        })
    };
    if observed.is_none() {
        INVALID.fetch_add(1, Ordering::Relaxed);
    }
}
unsafe extern "C" fn server_send(a: usize, _: usize, c: usize, _: usize) {
    send(Protocol::Server, a, c);
}
unsafe extern "C" fn long_send(a: usize, _: usize, c: usize, _: usize) {
    send(Protocol::LongService, a, c);
}
unsafe extern "C" fn server_receive(a: usize, b: usize, c: usize, _: usize) {
    receive(Protocol::Server, a, b, c);
}
unsafe extern "C" fn long_receive(a: usize, b: usize, c: usize, _: usize) {
    receive(Protocol::LongService, a, b, c);
}
unsafe extern "C" fn associate(object: usize, _: usize, _: usize, _: usize) {
    if !ENABLED.load(Ordering::Acquire) || object == 0 {
        return;
    }
    let Some(l) = LAYOUT.get().copied() else {
        return;
    };
    let serializer: usize = unsafe { read(object, l.serializer) };
    let epoch: i32 = unsafe { read(object, l.epoch) };
    if serializer == 0 {
        return;
    }
    if let Ok(mut c) = connections().try_lock() {
        if c.by_object.len() >= MAX_CONNECTIONS || c.by_serializer.len() >= MAX_CONNECTIONS {
            c.by_object.clear();
            c.by_serializer.clear();
        }
        let info = c.by_object.entry(object).or_insert_with(|| Connection {
            id: format!("connection-{object:x}-{epoch}"),
            epoch,
            remote: String::new(),
        });
        if info.epoch != epoch {
            info.epoch = epoch;
            info.id = format!("connection-{object:x}-{epoch}");
        }
        let info = info.clone();
        c.by_serializer.insert(serializer, info);
    }
}
unsafe extern "C" fn destination(object: usize, address: usize, port: usize, _: usize) {
    if !ENABLED.load(Ordering::Acquire) || object == 0 || address == 0 {
        return;
    }
    let Some(l) = LAYOUT.get().copied() else {
        return;
    };
    let port = port as i32;
    if !(0..=65535).contains(&port) {
        return;
    }
    let scope: u32 = unsafe { read(address, l.ip_address) };
    let numbers: usize = unsafe { read(address, l.ip_numbers) };
    let remote = if numbers == 0 {
        format!("{}:{port}", Ipv4Addr::from(scope.to_le_bytes()))
    } else {
        if unsafe { read::<usize>(numbers, ARRAY_LENGTH) } != 8 {
            return;
        }
        let words = unsafe { std::slice::from_raw_parts((numbers + ARRAY_DATA) as *const u16, 8) };
        let ip = Ipv6Addr::new(
            words[0], words[1], words[2], words[3], words[4], words[5], words[6], words[7],
        );
        if scope == 0 {
            format!("[{ip}]:{port}")
        } else {
            format!("[{ip}%{scope}]:{port}")
        }
    };
    let epoch: i32 = unsafe { read(object, l.epoch) };
    if let Ok(mut c) = connections().try_lock() {
        if c.by_object.len() >= MAX_CONNECTIONS {
            c.by_object.clear();
            c.by_serializer.clear();
        }
        c.by_object.insert(
            object,
            Connection {
                id: format!("connection-{object:x}-{epoch}"),
                epoch,
                remote,
            },
        );
    }
}
fn install(
    control: &mut Control,
    namespace: &str,
    class: &str,
    method: &str,
    argc: i32,
    callback: TraceHook,
) -> Result<()> {
    let class = super::lua::find_class(namespace, class)?;
    let a = api().context("IL2CPP API 尚未就绪")?;
    let m = unsafe { (a.class_get_method_from_name)(class, cstr(method)?.as_ptr(), argc) };
    if m.is_null() {
        bail!("缺少 TCP 方法 {method}");
    }
    verify_signature(m, method)?;
    let code = unsafe { *(m as *const usize) } as u64;
    if code == 0 {
        bail!("TCP 方法入口为空 {method}");
    }
    if trace_hook_is_installed(code) && !trace_hook_matches(code, callback) {
        bail!("TCP 入口 {method} 已由其他 hook 占用");
    }
    install_static4_trace_hook(class, method, argc, callback, true, "tcp-frame-capture")?
        .context("TCP hook 安装失败")?;
    if !trace_hook_matches(code, callback) {
        bail!("TCP hook 所有权不匹配");
    }
    if !control.hooks.iter().any(|(c, _)| *c == code) {
        control.hooks.push((code, callback));
    }
    Ok(())
}
fn verify_signature(method: Ptr, name: &str) -> Result<()> {
    let a = api().context("IL2CPP API 尚未就绪")?;
    let module_name: Vec<u16> = "GameAssembly.dll".encode_utf16().chain(Some(0)).collect();
    let module = unsafe { super::GetModuleHandleW(module_name.as_ptr()) };
    let param = unsafe { super::GetProcAddress(module, cstr("il2cpp_method_get_param")?.as_ptr()) };
    let byref = unsafe { super::GetProcAddress(module, cstr("il2cpp_type_is_byref")?.as_ptr()) };
    if param.is_null() || byref.is_null() {
        bail!("缺少 TCP 方法签名检查 API");
    }
    let param: unsafe extern "C" fn(Ptr, u32) -> Ptr = unsafe { std::mem::transmute(param) };
    let byref: unsafe extern "C" fn(Ptr) -> bool = unsafe { std::mem::transmute(byref) };
    let expected: &[(&str, bool)] = match name {
        "Serialize" => &[
            ("Torappu.DataStream.ByteArray", false),
            ("Torappu.SocketNetwork.Msg.NetMsg", false),
        ],
        "TryDeserialize" => &[
            ("Torappu.DataStream.ByteArray", false),
            ("System.Int32", true),
        ],
        "_TryFillSendData" | "_TryParseReceivedData" => &[("Torappu.DataStream.ByteArray", false)],
        "OnStart" => &[("System.Net.IPAddress", false), ("System.Int32", false)],
        _ => bail!("未知 TCP 方法契约"),
    };
    let flags = a.method_get_flags.context("无法检查 TCP 方法 flags")?;
    if unsafe { flags(method, std::ptr::null_mut()) } & super::METHOD_STATIC != 0
        || unsafe { (a.method_get_param_count)(method) } as usize != expected.len()
    {
        bail!("TCP 方法实例／参数数量不匹配：{name}");
    }
    for (index, (wanted, is_ref)) in expected.iter().enumerate() {
        let ty = unsafe { param(method, index as u32) };
        let raw = unsafe { (a.type_get_name)(ty) };
        if raw.is_null() {
            bail!("TCP 参数类型不可读取");
        }
        let actual = unsafe { CStr::from_ptr(raw) }
            .to_string_lossy()
            .into_owned();
        if let Some(free) = a.free {
            unsafe { free(raw as Ptr) };
        }
        if actual.trim_end_matches('&') != *wanted || unsafe { byref(ty) } != *is_ref {
            bail!("TCP 参数契约不匹配：{name}[{index}] {actual}");
        }
    }
    let ret = unsafe { (a.class_from_type)((a.method_get_return_type)(method)) };
    if !ret.is_null()
        && unsafe { (a.class_is_valuetype)(ret) }
        && unsafe { (a.class_value_size)(ret, std::ptr::null_mut()) } > 8
    {
        bail!("TCP hook 不支持隐藏返回缓冲区");
    }
    Ok(())
}
fn remove(control: &mut Control) -> Result<()> {
    let mut failure = None;
    control.hooks.retain(|(code, callback)| {
        if !trace_hook_matches(*code, *callback) {
            return false;
        }
        match unhook_trace_hook(*code) {
            Ok(_) => false,
            Err(e) => {
                failure = Some(e);
                true
            }
        }
    });
    if let Some(e) = failure {
        return Err(e);
    }
    Ok(())
}
fn start(p: &Value) -> Result<Value> {
    let capture = p
        .get("capturePayloads")
        .map(|v| v.as_bool().context("capturePayloads 必须为 bool"))
        .transpose()?
        .unwrap_or(false);
    let limit = p
        .get("bodyLimitKb")
        .map(|v| v.as_u64().context("bodyLimitKb 必须为整数"))
        .transpose()?
        .unwrap_or(16);
    if !(1..=64).contains(&limit) {
        bail!("bodyLimitKb 必须为 1..64");
    }
    layout()?;
    let mut c = CONTROL.lock().unwrap_or_else(|p| p.into_inner());
    ENABLED.store(false, Ordering::Release);
    GENERATION.fetch_add(1, Ordering::AcqRel);
    c.warnings.clear();
    let result = (|| -> Result<()> {
        for (ns, class, send, recv) in [
            (
                "Torappu.SocketNetwork.ServerBase",
                "ServerNetMsgSerializer",
                server_send as TraceHook,
                server_receive as TraceHook,
            ),
            (
                "Torappu.LongServiceKit.Server",
                "LongServiceNetMsgSerializer",
                long_send as TraceHook,
                long_receive as TraceHook,
            ),
        ] {
            install(&mut c, ns, class, "Serialize", 2, send)?;
            install(&mut c, ns, class, "TryDeserialize", 2, recv)?;
        }
        for (class, method, argc, callback) in [
            ("Connection", "_TryFillSendData", 1, associate as TraceHook),
            (
                "Connection",
                "_TryParseReceivedData",
                1,
                associate as TraceHook,
            ),
            ("TCPConnection", "OnStart", 2, destination as TraceHook),
            (
                "ThreadedTCPConnection",
                "OnStart",
                2,
                destination as TraceHook,
            ),
        ] {
            if let Err(e) = install(
                &mut c,
                "Torappu.SocketNetwork.Connections",
                class,
                method,
                argc,
                callback,
            ) {
                c.warnings.push(e.to_string());
            }
        }
        Ok(())
    })();
    if let Err(e) = result {
        let cleanup = remove(&mut c);
        return Err(e).context(
            cleanup
                .err()
                .map(|e| format!("TCP 部分安装清理失败：{e}"))
                .unwrap_or_else(|| "TCP 安装已回滚".into()),
        );
    }
    PAYLOADS.store(capture, Ordering::Release);
    LIMIT.store(limit as usize * 1024, Ordering::Release);
    ENABLED.store(true, Ordering::Release);
    drop(c);
    Ok(status())
}
pub fn stop() -> Result<Value> {
    ENABLED.store(false, Ordering::Release);
    GENERATION.fetch_add(1, Ordering::AcqRel);
    let mut c = CONTROL.lock().unwrap_or_else(|p| p.into_inner());
    let result = remove(&mut c);
    drop(c);
    drain_all();
    if let Ok(mut connections) = connections().lock() {
        *connections = Connections::default();
    }
    result?;
    Ok(status())
}
fn consume(max_events: usize, max_bytes: usize, wait: bool) {
    let mut items = Vec::new();
    let queue = if wait {
        Some(QUEUE.lock().unwrap_or_else(|p| p.into_inner()))
    } else {
        QUEUE.try_lock().ok()
    };
    if let Some(mut q) = queue {
        let mut bytes = 0;
        while items.len() < max_events {
            let Some(next) = q.items.front() else { break };
            let size = next.payload.as_ref().map_or(0, Vec::len);
            if !items.is_empty() && bytes + size > max_bytes {
                break;
            }
            let Some(next) = q.items.pop_front() else {
                break;
            };
            q.bytes -= size;
            bytes += size;
            items.push(next);
        }
    }
    for s in items {
        let mut value = json!({"id":format!("tcp-{}", s.sequence),"connectionId":s.connection.id,
            "event":"data","direction":s.direction,"source":s.source,"stage":"application",
            "atMs":s.at,"remoteEndpoint":s.connection.remote,"localEndpoint":"",
            "byteLength":s.length,"messageType":format!("{}:{}",s.main,s.sub)});
        // A live raw-policy change also applies to observations waiting to drain.
        if let Some(mut payload) = s.payload.filter(|_| PAYLOADS.load(Ordering::Acquire)) {
            payload.truncate(LIMIT.load(Ordering::Acquire));
            value["payloadTruncated"] = (payload.len() < s.length).into();
            value["payloadHex"] = crate::ops::hex_encode(&payload).into();
        }
        if !matches!(crate::plugin::network::dispatch("tcp", value), Ok(v) if v["accepted"] == true)
        {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }
}
pub fn drain() {
    consume(64, 256 * 1024, false);
}
pub fn clear_pending() {
    // Invalidate callbacks that began before Clear but have not enqueued yet.
    GENERATION.fetch_add(1, Ordering::AcqRel);
    let mut q = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
    CLEARED.fetch_add(q.items.len() as u64, Ordering::Relaxed);
    q.items.clear();
    q.bytes = 0;
}
pub(crate) fn drain_all() {
    consume(MAX_QUEUE, MAX_QUEUE_BYTES, true);
}
pub fn status() -> Value {
    let c = CONTROL.lock().unwrap_or_else(|p| p.into_inner());
    let q = QUEUE.lock().unwrap_or_else(|p| p.into_inner());
    let complete = [
        server_send as TraceHook,
        server_receive as TraceHook,
        long_send as TraceHook,
        long_receive as TraceHook,
    ]
    .iter()
    .all(|wanted| {
        c.hooks
            .iter()
            .any(|(code, cb)| *cb as usize == *wanted as usize && trace_hook_matches(*code, *cb))
    });
    json!({"enabled":ENABLED.load(Ordering::Acquire) && complete,"complete":complete,
        "installed":c.hooks.iter().any(|(code,cb)| trace_hook_matches(*code,*cb)),
        "adapters":["TCP"],"observed":OBSERVED.load(Ordering::Relaxed),"dropped":DROPPED.load(Ordering::Relaxed),
        "invalid":INVALID.load(Ordering::Relaxed),"discardedOnClear":CLEARED.load(Ordering::Relaxed),
        "pending":q.items.len(),"pendingBytes":q.bytes,
        "capturePayloads":PAYLOADS.load(Ordering::Relaxed),"payloadLimitBytes":LIMIT.load(Ordering::Relaxed),
        "warnings":c.warnings,
        "coverage":"SocketNetwork Server/LongService application payloads; send serialization / complete receive-frame entry; not wire TCP/PCAP. Remote endpoint is the configured destination; local endpoint may be unknown."})
}
pub fn dispatch(action: &str, p: Value) -> Result<Value> {
    match action {
        "start" => start(&p),
        "stop" => stop(),
        "status" => {
            drain();
            Ok(status())
        }
        _ => bail!("未知 TCP 采集命令：{action}"),
    }
}
