//! 管理请求只发给当前窗口绑定的本机服务。
mod discovery;
mod overview;
mod save;

use super::{Args, os};
use crate::backend;
use anyhow::{Context, Result, bail, ensure};
use reqwest::{StatusCode, blocking::Client, header::CONTENT_TYPE};
use serde_json::{Value, json};
use std::{
    fmt,
    path::Path,
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Debug)]
pub(super) struct MissingSnapshot;
impl fmt::Display for MissingSnapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("本机服务暂无可用的基建快照。")
    }
}
impl std::error::Error for MissingSnapshot {}

const STRONGHOLD: &str = "players/1/stronghold/save";

pub(super) fn run(op: &str, args: &Args) -> Result<Value> {
    match op {
        "server-discover" => return discovery::discover(args.repo()),
        "save-squad" => return save::squad(args),
        _ => {}
    }
    let session = Session::open(args, op == "save-overview")?;
    match op {
        "manage-query" => query(&session, args),
        "friends" => friends(&session, args),
        "base-snapshot" => session.partition("basePlanSnapshot").map_err(|error| {
            if status(&error) == Some(StatusCode::NOT_FOUND) {
                MissingSnapshot.into()
            } else {
                error
            }
        }),
        "save-overview" => {
            if let Some(key) = args.get("Journey") {
                ensure!(regex::Regex::new(r"^journey(Inbox[0-9]{1,6}|Gate[A-Za-z0-9_~-]{1,53}|Shop(?:[0-9]{1,6}_[A-Za-z0-9_-]{1,42})?|Target[0-9]{1,19})$")?.is_match(key), "无效的玩家详情。");
                session.partition(key)
            } else {
                overview::read(&session)
            }
        }
        "save-action" => save::action(&session, args),
        "save-replay" => save::replay(&session, args),
        "save-base-room" => room(&session, args),
        "save-stronghold" => stronghold(&session, args),
        _ => bail!("未知管理操作。"),
    }
}

pub(super) fn troop(args: &Args) -> Result<Value> {
    let value = Session::open(args, false)?.partition("troop")?;
    ensure!(value.is_object(), "干员列表格式无效。");
    Ok(value)
}

#[derive(Debug)]
struct HttpError(StatusCode);

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "管理查询失败：HTTP {}", self.0.as_u16())
    }
}
impl std::error::Error for HttpError {}

fn status(error: &anyhow::Error) -> Option<StatusCode> {
    error.downcast_ref::<HttpError>().map(|e| e.0)
}

pub(crate) struct Session {
    client: Client,
    process: os::Process,
    pid: u32,
    port: u16,
    token: String,
    trace: Option<(String, Mutex<Value>)>,
}

impl Session {
    fn open(args: &Args, wait: bool) -> Result<Self> {
        let port: u16 = args.req("ManagePort")?.parse()?;
        let pid: u32 = args.req("ServiceId")?.parse()?;
        let repo = args.repo().canonicalize()?;
        let work = Path::new(args.req("ServiceWork")?).canonicalize()?;
        let root = repo.join("run/native-gpui/service");
        ensure!(
            port >= 1024 && pid != 0 && work != root && work.starts_with(root),
            "本窗口启动的服务尚未就绪，不会查询其他实例。"
        );
        let mut session = Self::connect(&repo, pid, port, wait, || Self::token_file(&work))?;
        session.trace = args
            .get("TraceId")
            .filter(|s| {
                s.len() == 16
                    && s.bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
            })
            .map(|id| {
                (
                    id.to_string(),
                    Mutex::new(json!({"id":id, "version":1,"partitions":{}})),
                )
            });
        Ok(session)
    }

    pub(crate) fn console(
        repo: &Path,
        service: &crate::service::Service,
        token: Option<String>,
    ) -> Result<Self> {
        Self::connect(repo, service.pid, service.manage, false, || match token {
            Some(value) => Ok(value),
            None => Self::token_file(service.managed_work()?),
        })
    }

    fn token_file(work: &Path) -> Result<String> {
        let path = work.join("state/admin-token");
        ensure!(path.canonicalize()? == path, "管理凭据路径无效。");
        let bytes = backend::read_limit(&path, 4096)?;
        Ok(std::str::from_utf8(&bytes)?
            .trim_start_matches('\u{feff}')
            .trim()
            .to_owned())
    }

    fn connect(
        repo: &Path,
        pid: u32,
        port: u16,
        wait: bool,
        credential: impl FnOnce() -> Result<String>,
    ) -> Result<Self> {
        let process = os::Process::server(repo, pid)
            .context("本窗口启动的服务尚未就绪，不会查询其他实例。")?;
        // 进程启动时管理端口可能还没绑定。只等监听就绪，不重试写请求。
        let mut retries = if wait { 3 } else { 0 };
        while !os::listening(port, pid) {
            ensure!(
                retries > 0 && process.running(),
                "本窗口启动的服务尚未就绪，不会查询其他实例。"
            );
            retries -= 1;
            thread::sleep(Duration::from_millis(200));
        }
        let token = credential()?;
        ensure!(
            !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic()),
            "管理凭据格式不正确。"
        );
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(3))
            .build()?;
        Ok(Self {
            client,
            process,
            pid,
            port,
            token,
            trace: None,
        })
    }

    pub(crate) fn ready(&self) -> bool {
        self.process.running() && os::listening(self.port, self.pid)
    }

    pub(crate) fn unauthorized(error: &anyhow::Error) -> bool {
        status(error) == Some(StatusCode::UNAUTHORIZED)
    }

    fn send(&self, route: &str, body: Option<Vec<u8>>) -> Result<(StatusCode, Vec<u8>)> {
        ensure!(self.ready(), "本窗口的服务已停止。");
        let url = format!("http://127.0.0.1:{}/admin/v1/{route}", self.port);
        let request = match body {
            Some(body) => self
                .client
                .post(url)
                .header(CONTENT_TYPE, "application/json")
                .body(body),
            None => self.client.get(url),
        };
        let request = if let Some((id, _)) = &self.trace
            && route.starts_with("players/1/partitions/")
        {
            request.header("X-DTNext-Save-Trace", id)
        } else {
            request
        };
        let response = request.bearer_auth(&self.token).send()?;
        let code = response.status();
        let bytes = response.bytes()?;
        ensure!(self.ready(), "请求期间服务已停止。");
        Ok((code, bytes.to_vec()))
    }

    fn request(&self, route: &str, body: Option<Vec<u8>>) -> Result<Value> {
        let (code, bytes) = self.send(route, body)?;
        if !code.is_success() {
            let failure = anyhow::Error::new(HttpError(code));
            if let Ok(data) = dtnext_json::from_slice::<Value>(&bytes)
                && let Some(message) = data["error"]["msg"].as_str()
            {
                return Err(failure.context(message.to_owned()));
            }
            return Err(failure);
        }
        let started = Instant::now();
        let mut envelope: Value = dtnext_json::from_slice(&bytes)?;
        if let Some((id, trace)) = &self.trace
            && let Some(key) = route.strip_prefix("players/1/partitions/")
        {
            let elapsed = started.elapsed().as_micros() as u64;
            let mut trace = trace.lock().unwrap();
            trace["desktopJsonUs"] = json!(trace["desktopJsonUs"].as_u64().unwrap_or(0) + elapsed);
            let data = &envelope["data"];
            if data["key"] == key && data["uid"] == "1" && data["readTiming"]["id"] == id.as_str() {
                trace["partitions"][key] = data["readTiming"].clone();
            }
        }
        ensure!(
            envelope["ok"] == true && envelope.get("data").is_some(),
            "管理查询没有返回有效结果。"
        );
        Ok(envelope["data"].take())
    }

    pub(crate) fn get(&self, route: &str) -> Result<Value> {
        self.request(route, None)
    }

    pub(crate) fn post(&self, route: &str, data: &Value) -> Result<Value> {
        self.request(route, Some(serde_json::to_vec(data)?))
    }

    fn check_package<'a>(&self, args: &'a Args) -> Result<&'a str> {
        let hash = args.req("PackageHash")?;
        ensure!(backend::hex64(hash), "内容包指纹无效，没有写入。");
        ensure!(
            self.get("catalog/items?limit=1")?["contentHash"] == hash,
            "服务与预览使用的资源版本不一致，没有写入。请切回原版本并刷新。"
        );
        Ok(hash)
    }

    fn partition(&self, key: &str) -> Result<Value> {
        let mut row = self.get(&format!("players/1/partitions/{key}"))?;
        ensure!(
            row["uid"] == "1" && row["key"] == key && !row["json"].is_null(),
            "玩家状态未返回或与当前存档不符，请刷新核对。"
        );
        Ok(row["json"].take())
    }
}

fn identifier(s: &str, max: usize) -> bool {
    (1..=max).contains(&s.len())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn query(session: &Session, args: &Args) -> Result<Value> {
    let kind = args.req("Kind")?;
    let key = args.get("Key").unwrap_or_default();
    let route = match kind {
        "player" | "player-status" | "backups" => {
            ensure!(identifier(key, 64), "请输入有效的 UID。");
            let suffix = match kind {
                "backups" => "/backups",
                "player-status" => "/partitions/status",
                _ => "",
            };
            format!("players/{key}{suffix}")
        }
        "stronghold-room" | "stronghold-player" => {
            ensure!(identifier(key, 80), "请输入有效的房间号或 UID。");
            let path = if kind == "stronghold-room" {
                "rooms"
            } else {
                "players"
            };
            format!("stronghold/{path}/{key}")
        }
        "stronghold" if !key.is_empty() => {
            ensure!(identifier(key, 80), "分页游标无效。");
            format!("stronghold/rooms?limit=20&after={key}")
        }
        _ if !key.is_empty() => bail!("当前查询不使用标识参数。"),
        "stronghold" => "stronghold/rooms?limit=20".into(),
        "overview" | "shards" | "config" => kind.into(),
        "activities" | "pools" | "items" => format!("catalog/{kind}?limit=40"),
        "capture" => "capture?limit=30".into(),
        "players" => "players?limit=50".into(),
        _ => bail!("未知管理查询。"),
    };
    let mut data = session.get(&route)?;
    if kind == "backups" {
        ensure!(data.is_object(), "备份列表回执无效。");
        data["nextId"] = json!(Uuid::new_v4().simple().to_string());
    }
    Ok(data)
}

fn friends(session: &Session, args: &Args) -> Result<Value> {
    let uid = args.req("Uid")?;
    ensure!(identifier(uid, 64), "玩家 UID 无效。");
    let route = format!("players/{uid}/friends");
    let kind = args.req("Kind")?;
    let saved = kind != "read";
    if saved {
        ensure!(
            matches!(kind, "send" | "accept" | "reject" | "delete" | "alias"),
            "未知好友操作。"
        );
        let target = args.req("Target")?;
        ensure!(identifier(target, 64) && uid != target, "好友 UID 无效。");
        let mut payload = json!({"action":kind, "target":target});
        if kind == "alias" {
            let alias = args.get("Alias").unwrap_or_default();
            ensure!(alias.len() <= 128, "备注过长。");
            payload["alias"] = json!(alias);
        }
        let (code, bytes) = session.send(
            &format!("{route}/edit"),
            Some(serde_json::to_vec(&payload)?),
        )?;
        ensure!(
            std::str::from_utf8(&bytes)?.encode_utf16().count() <= 16384,
            "好友操作回执格式异常。"
        );
        let body: Value = dtnext_json::from_slice(&bytes)?;
        if !code.is_success() || body["ok"] != true || body["data"]["saved"] != true {
            if let Some(msg) = body["error"]["msg"]
                .as_str()
                .filter(|s| s.chars().count() < 200 && !s.contains(&session.token))
            {
                bail!("{msg}");
            }
            bail!("好友操作失败：HTTP {}。", code.as_u16());
        }
    }
    let snapshot = match session.get(&route) {
        Ok(data) => data,
        Err(_) if saved => Value::Null,
        Err(e) => return Err(e),
    };
    Ok(json!({"serviceId":session.pid, "saved":saved, "snapshot":snapshot}))
}

fn payload(args: &Args) -> Result<Value> {
    let data: Value = dtnext_json::from_str(args.req("RequestJson")?)?;
    ensure!(data.is_object(), "请求格式无效。");
    Ok(data)
}

fn room(session: &Session, args: &Args) -> Result<Value> {
    let hash = session.check_package(args)?;
    let request = payload(args)?;
    let (saved, notice) = match session.post("players/1/building/rooms", &request) {
        Ok(reply) => (
            reply["id"].is_string() && reply["id"] == request["slot"],
            None,
        ),
        Err(e) => (
            false,
            Some(match status(&e) {
                Some(StatusCode::BAD_REQUEST) => "当前房间不支持此操作。",
                Some(StatusCode::FORBIDDEN) => "本机服务不允许写入当前存档。",
                Some(StatusCode::CONFLICT) => {
                    "操作未生效。请核对房间状态、前置条件、建材、电力、进驻及待收取产物。"
                }
                _ => "没有收到写入确认，请先刷新核对再重试。",
            }),
        ),
    };
    let view = session.partition("buildingOverview").ok();
    Ok(
        json!({"serviceId":session.pid, "packageHash":hash, "saved":saved, "building":view, "notice":notice}),
    )
}

fn stronghold(session: &Session, args: &Args) -> Result<Value> {
    let hash = session.check_package(args)?;
    let uncertain = "未收到保存确认，请先刷新核对。";
    let (saved, notice, view) = match session.post(STRONGHOLD, &payload(args)?) {
        Ok(view) => {
            let saved = view["saved"] == true && view["uid"] == "1";
            let notice = if saved {
                "卫戍协议存档已保存。返回玩法首页重新读取。"
            } else {
                uncertain
            };
            (saved, notice, Some(view))
        }
        Err(e) => {
            let notice = match status(&e) {
                Some(StatusCode::BAD_REQUEST) => "字段或数值无效，没有写入。",
                Some(StatusCode::FORBIDDEN) => "当前服务不允许写入存档。",
                Some(StatusCode::CONFLICT) => {
                    "赛季或原值已变化，或仍有未结束的对局。请刷新后再试。"
                }
                _ => uncertain,
            };
            (false, notice, session.get(STRONGHOLD).ok())
        }
    };
    Ok(
        json!({"serviceId":session.pid, "packageHash":hash, "saved":saved, "notice":notice, "stronghold":view}),
    )
}
