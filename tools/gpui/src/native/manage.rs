//! 管理请求只发给当前窗口绑定的本机服务。
mod discovery {
    use super::{backend, os};
    use anyhow::Result;
    use regex::Regex;
    use serde::Deserialize;
    use serde_json::{Value, json};
    use std::{
        net::{Ipv4Addr, SocketAddrV4},
        path::Path,
    };
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

    #[derive(Deserialize)]
    struct ServiceListeners {
        listen: SocketAddrV4,
        manage: ManageListener,
    }

    #[derive(Deserialize)]
    struct ManageListener {
        listen: SocketAddrV4,
    }

    fn desktop_port(address: SocketAddrV4) -> Option<u16> {
        (*address.ip() == Ipv4Addr::LOCALHOST && address.port() >= 1024).then_some(address.port())
    }

    // 发现外部服务只检查桌面启动配置与监听归属，不读取管理凭据。
    pub(super) fn discover(repo: &Path) -> Result<Value> {
        let repo = repo.canonicalize()?;
        let reports = repo.join("run/native-gpui/reports");
        let pids: Vec<_> = os::processes("dtnext")
            .into_iter()
            .map(Pid::from_u32)
            .collect();
        if pids.is_empty() {
            return Ok(json!([]));
        }
        let mut system = System::new();
        system.refresh_processes_specifics(
            ProcessesToUpdate::Some(&pids),
            ProcessRefreshKind::new().with_cmd(UpdateKind::Always),
        );
        let directory = Regex::new(r"^service-[0-9]+-[0-9]+$")?;
        let slot_pattern = Regex::new(r"^(normal|maxed|slot-[a-f0-9]{16})$")?;
        let found = system
        .processes()
        .iter()
        .filter_map(|(id, process)| {
            let pid = id.as_u32();
            let handle = os::Process::server(&repo, pid)?;
            let args = process.cmd();
            let argument = |key: &str| args.windows(2).find(|pair| pair[0] == key).and_then(|pair| pair[1].to_str());
            let slot = argument("--launcher-slot").filter(|s| slot_pattern.is_match(s));
            let release = if slot.is_some() { Some(argument("--resource-release").filter(|id| backend::hex64(id))?) } else { None };
            if slot.is_none() && !args.iter().any(|arg| arg == "--launcher-stdin") {
                return None;
            }
            let config = Path::new(&args.windows(2).find(|pair| pair[0] == "--config")?[1]);
            let parent = config.parent()?;
            if config.file_name()? != "server.toml"
                || !directory.is_match(parent.file_name()?.to_str()?)
                || !config.is_absolute()
                || !os::plain(config)
                || parent.parent()?.canonicalize().ok()? != reports
            {
                return None;
            }
            let text = String::from_utf8(backend::read_limit(config, 16384).ok()?).ok()?;
            let listeners: ServiceListeners = toml::from_str(&text).ok()?;
            let game = desktop_port(listeners.listen)?;
            let manage = desktop_port(listeners.manage.listen)?;
            (game != manage
                && handle.running()
                && os::listening(game, pid)
                && os::listening(manage, pid))
            .then(|| json!({"pid":pid, "game":game, "manage":manage, "slot":slot, "release":release, "run":slot.and_then(|_| parent.file_name()?.to_str())}))
        })
        .collect();
        Ok(Value::Array(found))
    }
}
mod overview {
    use super::{STRONGHOLD, Session, save, status};
    use anyhow::{Result, ensure};
    use reqwest::StatusCode;
    use serde_json::{Value, json};
    use std::{thread, time::Instant};

    fn operator(key: &str, row: &Value) -> Option<Value> {
        let id = row["charId"].as_str().filter(|s| !s.is_empty())?;
        let instance = key
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .or_else(|| row["instId"].as_u64());
        let form = row["currentTmpl"]
            .as_str()
            .and_then(|id| row["tmpl"].get(id));
        let field = |k: &str| {
            form.and_then(|v| v.get(k))
                .filter(|v| !v.is_null())
                .unwrap_or(&row[k])
        };
        let equipment = field("currentEquip")
            .as_str()
            .and_then(|id| field("equip").get(id));
        let skills: Vec<_> = field("skills")
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|skill| {
            let skill_id = skill["skillId"].as_str().filter(|s| !s.is_empty())?;
            let unlock = skill["unlock"]
                .as_bool()
                .or_else(|| skill["unlock"].as_i64().map(|n| n == 1));
            Some(
                json!({"id":skill_id, "unlock":unlock, "specializeLevel":skill["specializeLevel"]}),
            )
        })
        .collect();
        Some(json!({
            "id":id, "instanceId":instance, "level":row["level"], "phase":row["evolvePhase"],
            "gainTime":row["gainTime"], "favorPoint":row["favorPoint"], "potential":row["potentialRank"],
            "skillLevel":row["mainSkillLvl"], "exp":row["exp"], "currentTmpl":row["currentTmpl"],
            "defaultSkillIndex":field("defaultSkillIndex"),
            "equipLevel":equipment.and_then(|e| e.get("level")),
            "equipLocked":equipment.and_then(|e| e["locked"].as_bool().or_else(|| e["locked"].as_i64().map(|n| n != 0))),
            "skills":skills, "currentEquip":field("currentEquip"), "skin":field("skin"),
        }))
    }

    fn squads(troop: &Value) -> Vec<Value> {
        troop["squads"]
            .as_object()
            .into_iter()
            .flatten()
            .take(32)
            .map(|(key, squad)| {
                let slots = &squad["slots"];
                let instances: Vec<_> = slots
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(save::SQUAD_SLOTS)
                    .map(save::instance)
                    .collect();
                let members: Vec<_> = instances
                    .iter()
                    .map(|id| {
                        let key = id.as_ref()?.to_string();
                        troop["chars"].get(key)?.get("charId")?.as_str()
                    })
                    .collect();
                // 防止异常成员被当作空位回写。
                json!({"id":key, "name":squad["name"], "members":members,
            "memberInstances":save::readable_slots(slots).then_some(instances)})
            })
            .collect()
    }

    fn items(inventory: &Value) -> Vec<Value> {
        inventory
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(id, value)| {
                let count = value.as_i64().filter(|n| *n > 0)?;
                Some(json!({"id":id, "count":count}))
            })
            .take(4096)
            .collect()
    }

    fn projection(session: &Session, key: &str) -> Result<Value> {
        if key == "stronghold" {
            let row = session.get(STRONGHOLD)?;
            ensure!(
                row["uid"] == "1" && !row["seasons"].is_null(),
                "卫戍协议存档回执不符。"
            );
            Ok(row)
        } else {
            session.partition(key)
        }
    }

    pub(super) fn read(session: &Session) -> Result<Value> {
        let started = Instant::now();
        let finish = |mut view: Value, projection: Option<Instant>| {
            if let Some((_, trace)) = &session.trace {
                let mut trace = trace.lock().unwrap();
                trace["httpWallUs"] = json!(
                    projection
                        .unwrap_or_else(Instant::now)
                        .duration_since(started)
                        .as_micros() as u64
                );
                trace["projectionUs"] = json!(projection.map(|t| t.elapsed().as_micros() as u64));
                view["readTrace"] = trace.take();
            }
            view
        };
        let status = match session.partition("status") {
            Ok(value) => value,
            Err(e) if status(&e) == Some(StatusCode::NOT_FOUND) => {
                return Ok(finish(json!({"found":false, "source":"live"}), None));
            }
            Err(e) => return Err(e),
        };
        // 可选分区独立读取，缺失时仍展示其余存档。
        let [
            troop,
            inventory,
            building,
            rogue,
            shop,
            replays,
            history,
            stronghold,
        ] = thread::scope(|scope| {
            [
                "troop",
                "inventory",
                "buildingOverview",
                "rlv2Overview",
                "shop",
                "replayIndex",
                "gachaHistory",
                "stronghold",
            ]
            .map(|key| scope.spawn(move || projection(session, key)))
            .map(|job| job.join().ok().and_then(Result::ok))
        });
        let journey = session.partition("journeyOverview").ok();
        let projection_started = Instant::now();
        ensure!(session.ready(), "请求期间服务已停止。");
        let roster = troop.as_ref().and_then(|v| v["chars"].as_object());
        let operators: Vec<_> = roster
            .into_iter()
            .flatten()
            .take(600)
            .filter_map(|(key, row)| operator(key, row))
            .collect();
        let view = json!({
            "journey":journey, "found":true, "source":"live", "uid":"1", "name":status["nickName"], "level":status["level"],
            "gold":status["gold"], "orundum":status["diamondShard"], "ap":status["ap"],
            "stage":status["mainStageProgress"], "operatorCount":roster.map(|map| map.len()),
            "exp":status["exp"], "maxAp":status["maxAp"], "socialPoint":status["socialPoint"],
            "recruitLicense":status["recruitLicense"], "operators":operators,
            "items":inventory.as_ref().map(items), "squads":troop.as_ref().map(squads),
            "drawHistory":history, "replays":replays, "shopStatus":shop, "rogue":rogue,
            "building":building, "stronghold":stronghold,
        });
        Ok(finish(view, Some(projection_started)))
    }
}
mod save;

use super::{Args, os};
use crate::backend;
use anyhow::{Context, Result, bail, ensure};
use reqwest::{StatusCode, blocking::Client, header::CONTENT_TYPE};
use serde_json::{Value, json};
use std::{
    fmt,
    path::{Path, PathBuf},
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
    repo: PathBuf,
    game: Option<u16>,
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
        session.game = args.get("GamePort").map(str::parse).transpose()?;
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
        let mut session = Self::connect(repo, service.pid, service.manage, false, || match token {
            Some(value) => Ok(value),
            None => Self::token_file(service.managed_work()?),
        })?;
        session.game = Some(service.game);
        Ok(session)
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
            .connect_timeout(Duration::from_secs(3))
            .timeout(None)
            .build()?;
        Ok(Self {
            client,
            repo: repo.to_owned(),
            game: None,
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

    // 存档已提交，桥的回执只影响提示，不能让调用方重试写入。
    pub(crate) fn sync_save(&self, uid: &str) -> &'static str {
        let Some(port) = self.game.filter(|_| self.ready()) else {
            return "待游戏下次同步时刷新";
        };
        match super::client::sync_player_save(&self.repo, self.pid, port, uid) {
            Ok(true) => "游戏已发起同步",
            Ok(false) => "本机未连接该角色",
            Err(_) => "未确认即时同步，请检查客户端桥或在游戏内进行一次联网操作",
        }
    }

    pub(crate) fn unauthorized(error: &anyhow::Error) -> bool {
        status(error) == Some(StatusCode::UNAUTHORIZED)
    }

    fn send(&self, route: &str, body: Option<Vec<u8>>) -> Result<(StatusCode, Vec<u8>)> {
        ensure!(self.ready(), "本窗口的服务已停止。");
        let url = format!("http://127.0.0.1:{}/admin/v1/{route}", self.port);
        let writing = body.is_some();
        let request = match body {
            Some(body) => self
                .client
                .post(url)
                .header(CONTENT_TYPE, "application/json")
                .body(body),
            None => self.client.get(url).timeout(Duration::from_secs(3)),
        };
        let request = if let Some((id, _)) = &self.trace
            && route.starts_with("players/1/partitions/")
        {
            request.header("X-DTNext-Save-Trace", id)
        } else {
            request
        };
        let response = request.bearer_auth(&self.token).send().map_err(|err| {
            if writing && !err.is_connect() {
                anyhow::Error::new(err).context(WRITE_UNCONFIRMED)
            } else {
                anyhow::Error::new(err)
            }
        })?;
        let code = response.status();
        let bytes = response.bytes().map_err(|err| {
            if writing { anyhow::Error::new(err).context(WRITE_UNCONFIRMED) } else { anyhow::Error::new(err) }
        })?;
        ensure!(self.ready(), "{}", if writing { WRITE_UNCONFIRMED } else { "请求期间服务已停止。" });
        Ok((code, bytes.to_vec()))
    }

    fn request(&self, route: &str, body: Option<Vec<u8>>) -> Result<Value> {
        let writing = body.is_some();
        let (code, bytes) = self.send(route, body)?;
        if !code.is_success() {
            let failure = anyhow::Error::new(HttpError(code));
            if let Ok(data) = dtnext_json::from_slice::<Value>(&bytes)
                && let Some(message) = data["error"]["msg"].as_str()
            {
                return Err(failure.context(message.to_owned()));
            }
            return if writing { Err(failure.context(WRITE_UNCONFIRMED)) } else { Err(failure) };
        }
        let started = Instant::now();
        let mut envelope: Value = dtnext_json::from_slice(&bytes)
            .context(if writing { WRITE_UNCONFIRMED } else { "管理查询没有返回有效结果。" })?;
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
            "{}", if writing { WRITE_UNCONFIRMED } else { "管理查询没有返回有效结果。" }
        );
        Ok(envelope["data"].take())
    }

    pub(crate) fn get(&self, route: &str) -> Result<Value> {
        self.request(route, None)
    }

    pub(crate) fn post(&self, route: &str, data: &impl serde::Serialize) -> Result<Value> {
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

const WRITE_UNCONFIRMED: &str = "未收到最终写入回执，结果未知；请刷新核对，不要重复提交。";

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
        let body: Value = dtnext_json::from_slice(&bytes).context(WRITE_UNCONFIRMED)?;
        if !code.is_success() || body["ok"] != true || body["data"]["saved"] != true {
            if let Some(msg) = body["error"]["msg"]
                .as_str()
                .filter(|s| s.chars().count() < 200 && !s.contains(&session.token))
            {
                bail!("{msg}");
            }
            bail!("{WRITE_UNCONFIRMED}（HTTP {}）", code.as_u16());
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
    let sync = saved.then(|| session.sync_save("1"));
    let view = session.partition("buildingOverview").ok();
    Ok(
        json!({"serviceId":session.pid, "packageHash":hash, "saved":saved, "building":view, "notice":notice, "sync":sync}),
    )
}

fn stronghold(session: &Session, args: &Args) -> Result<Value> {
    let hash = session.check_package(args)?;
    let uncertain = "未收到保存确认，请先刷新核对。";
    let (saved, notice, view) = match session.post(STRONGHOLD, &payload(args)?) {
        Ok(view) => {
            let saved = view["saved"] == true && view["uid"] == "1";
            let notice = if saved {
                format!("卫戍协议存档已保存，{}", session.sync_save("1"))
            } else {
                uncertain.to_owned()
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
            (false, notice.to_owned(), session.get(STRONGHOLD).ok())
        }
    };
    Ok(
        json!({"serviceId":session.pid, "packageHash":hash, "saved":saved, "notice":notice, "stronghold":view}),
    )
}
