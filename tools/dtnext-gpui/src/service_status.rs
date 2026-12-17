use std::{
    io::{Read, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    time::{Duration, Instant},
};
#[cfg(windows)]
use std::os::windows::io::{AsRawHandle, OwnedHandle};

use anyhow::{Context as _, Result, ensure};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Stopped,
    Starting,
    Ready,
    Unreachable,
    VersionMismatch,
    Stopping,
    Failed,
}

impl State {
    pub(crate) fn text(self) -> &'static str {
        match self {
            Self::Stopped => "未启动",
            Self::Starting => "启动中",
            Self::Ready => "可连接",
            Self::Unreachable => "暂未就绪",
            Self::VersionMismatch => "版本不匹配",
            Self::Stopping => "正在停服",
            Self::Failed => "运行失败",
        }
    }
}

pub(crate) struct Status {
    pub state: State,
    pub sample: Option<Sample>,
}

impl Status {
    pub(crate) fn new(state: State) -> Self { Self { state, sample: None } }
}

#[derive(Clone)]
pub(crate) struct Sample {
    pub state: State,
    pub resource: Option<String>,
    pub pc: Option<String>,
    pub server: Option<String>,
    pub uptime: Option<u64>,
    pub memory_mib: Option<u64>,
    pub checked: Instant,
}

pub(crate) struct Probe {
    pub game: u16,
    pub manage: u16,
    pub expected_pc: String,
    pub expected_resource: String,
    #[cfg(windows)]
    pub process: Option<OwnedHandle>,
}

#[derive(Clone, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct External {
    pub pid: u32,
    pub game: u16,
    pub manage: u16,
    pub slot: Option<String>,
    pub release: Option<String>,
    pub run: Option<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Discovery {
    #[default]
    Idle,
    Searching,
    Multiple,
    NotReady,
    Unavailable,
}

impl Discovery {
    pub(crate) fn notice(self) -> Option<&'static str> {
        match self {
            Self::Idle => None,
            Self::Searching => Some("正在查找本机服务"),
            Self::Multiple => Some("发现多个本机服务，未自动接入"),
            Self::NotReady => Some("已有服务暂未就绪，未接入"),
            Self::Unavailable => Some("无法确认已有服务，请重新查找"),
        }
    }
}

#[derive(Default)]
pub(crate) struct Watch {
    pub generation: u64,
    pub discovery: Discovery,
    pub choices: Vec<External>,
    pub selected: Option<External>,
}

impl Watch {
    pub(crate) fn restart(&mut self, discovery: Discovery) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.discovery = discovery;
        self.generation
    }
}

impl External {
    pub(crate) fn discover(
        mut cmd: std::process::Command, selected: Option<Self>,
    ) -> Result<(Self, Probe, Sample), (Discovery, Vec<Self>)> {
        let out = cmd.output().map_err(|_| (Discovery::Unavailable, Vec::new()))?;
        if !out.status.success() || out.stdout.len() > 64 * 1024 {
            return Err((Discovery::Unavailable, Vec::new()));
        }
        let mut list = dtnext_json::from_slice::<Vec<Self>>(&out.stdout)
            .map_err(|_| (Discovery::Unavailable, Vec::new()))?;
        let server = if let Some(selection) = selected {
            match list.iter().position(|s| s == &selection) {
                Some(index) => list.swap_remove(index),
                None => return Err((Discovery::NotReady, list)),
            }
        } else {
            if list.len() > 1 { return Err((Discovery::Multiple, list)); }
            list.pop().ok_or((Discovery::Idle, Vec::new()))?
        };
        let Some(probe) = server.probe().filter(Probe::alive) else {
            return Err((Discovery::NotReady, list));
        };
        let sample = probe.duplicate().run();
        if !probe.alive() || sample.state != State::Ready {
            return Err((Discovery::NotReady, list));
        }
        Ok((server, probe, sample))
    }

    pub(crate) fn probe(&self) -> Option<Probe> {
        #[cfg(windows)]
        let process = {
            use std::os::windows::io::FromRawHandle;
            use std::ffi::c_void;
            #[link(name = "kernel32")]
            unsafe extern "system" { fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void; }
            let raw = unsafe { OpenProcess(0x0010_0410, 0, self.pid) };
            if raw.is_null() { return None; }
            Some(unsafe { OwnedHandle::from_raw_handle(raw) })
        };
        Some(Probe {
            game:self.game, manage:self.manage, expected_pc:String::new(), expected_resource:String::new(),
            #[cfg(windows)]
            process,
        })
    }
}

impl Probe {
    pub(crate) fn alive(&self) -> bool {
        #[cfg(windows)]
        {
            use std::ffi::c_void;
            #[link(name = "kernel32")]
            unsafe extern "system" { fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32; }
            self.process.as_ref().is_some_and(|h| unsafe { WaitForSingleObject(h.as_raw_handle(), 0) } == 258)
        }
        #[cfg(not(windows))]
        { true }
    }

    pub(crate) fn duplicate(&self) -> Self {
        Self {
            game:self.game, manage:self.manage, expected_pc:self.expected_pc.clone(),
            expected_resource:self.expected_resource.clone(),
            #[cfg(windows)]
            process:self.process.as_ref().and_then(|h| h.try_clone().ok()),
        }
    }
}

impl Probe {
    pub(crate) fn run(self) -> Sample {
        let memory_mib = self.memory_mib();
        let version = json(self.game, "/config/prod/official/Windows/version").ok();
        let health = json(self.manage, "/admin/v1/health").ok()
            .filter(|value| value["ok"] == true && value["data"]["status"] == "ok");
        let pc = field(version.as_ref(), "clientVersion");
        let resource = field(version.as_ref(), "resVersion");
        let state = match (pc.as_deref(), resource.as_deref()) {
            (Some(pc), Some(res)) if !self.expected_pc.is_empty() &&
                (pc != self.expected_pc || res != self.expected_resource) => State::VersionMismatch,
            (Some(_), Some(_)) if health.is_some() => State::Ready,
            _ => State::Unreachable,
        };
        let details = health.as_ref().and_then(|x| x.get("data"));
        Sample {
            state,
            pc,
            resource,
            server: field(details, "version"),
            uptime: details.and_then(|v| v["uptimeSec"].as_u64()),
            memory_mib,
            checked: Instant::now(),
        }
    }

    #[cfg(windows)]
    fn memory_mib(&self) -> Option<u64> {
        use std::{ffi::c_void, mem::size_of};
        #[repr(C)]
        #[derive(Default)]
        struct Counters {
            cb: u32,
            faults: u32,
            peak_working_set: usize,
            working_set: usize,
            peak_paged: usize,
            paged: usize,
            peak_nonpaged: usize,
            nonpaged: usize,
            pagefile: usize,
            peak_pagefile: usize,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn K32GetProcessMemoryInfo(process: *mut c_void, counters: *mut Counters, size: u32) -> i32;
        }
        let process = self.process.as_ref()?;
        let size = size_of::<Counters>() as u32;
        let mut counters = Counters { cb: size, ..Counters::default() };
        // An owned duplicate keeps this handle tied to the launched process, even across a stop.
        let read = unsafe { K32GetProcessMemoryInfo(process.as_raw_handle(), &mut counters, size) };
        (read != 0).then_some((counters.working_set as u64).div_ceil(1024 * 1024))
    }

    #[cfg(not(windows))]
    fn memory_mib(&self) -> Option<u64> { None }
}

fn field(value: Option<&Value>, key: &str) -> Option<String> {
    value?.get(key)?.as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 120 && !s.chars().any(char::is_control))
        .map(str::to_owned)
}

// Only two bounded, public endpoints of the already-launched loopback service.
// Never use a proxy, follow redirects, or send credentials.
fn json(port: u16, route: &'static str) -> Result<Value> {
    let span = Duration::from_millis(700);
    let deadline = Instant::now() + span;
    let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port).into();
    let mut stream = TcpStream::connect_timeout(&addr, span)?;
    stream.set_write_timeout(Some(span))?;
    write!(stream, "GET {route} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")?;
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 1024];
    while bytes.len() <= 8192 {
        let time = deadline.saturating_duration_since(Instant::now());
        ensure!(!time.is_zero(), "服务器状态请求超时");
        stream.set_read_timeout(Some(time))?;
        let n = stream.read(&mut chunk)?;
        if n == 0 { break; }
        bytes.extend_from_slice(&chunk[..n]);
    }
    ensure!(bytes.len() <= 8192, "服务器状态响应过长");
    let head = bytes.windows(4).position(|b| b == b"\r\n\r\n").context("状态响应缺少 HTTP 头")?;
    let headers = std::str::from_utf8(&bytes[..head])?;
    let code = headers.lines().next().and_then(|line| line.split_whitespace().nth(1));
    ensure!(code == Some("200"), "服务器状态接口不可用");
    let body = &bytes[head + 4..];
    if let Some(declared) = headers.lines().filter_map(|line| line.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length")).map(|(_, v)| v.trim()) {
        ensure!(declared.parse::<usize>()? == body.len(), "服务器状态响应不完整");
    }
    Ok(dtnext_json::from_slice(body)?)
}
