use super::{
    jobs::{Controls, Prepared},
    store::{items, string},
};
use crate::{
    config::{Account, StateFile},
    run::Results,
    tasks::{Context as TaskContext, Control, Report, TASKS},
};
use anyhow::{ensure, Context, Result};
use chrono::Utc;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    env,
    fs::File,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

pub(super) struct Live {
    entries: Mutex<BTreeMap<String, Arc<Session>>>,
    path: PathBuf,
    idle: Duration,
    maximum: usize,
}

struct Session {
    _guard: File,
    context: Mutex<TaskContext>,
    busy: AtomicBool,
    touched: Mutex<Instant>,
}

struct Reservation(Arc<Session>);
impl Drop for Reservation {
    fn drop(&mut self) {
        *self.0.touched.lock().unwrap() = Instant::now();
        self.0.busy.store(false, Ordering::Release);
    }
}

impl Session {
    fn view(&self, id: &str) -> Value {
        let mut view = json!({"id":id,"busy":self.busy.load(Ordering::Acquire)});
        if let Ok(ctx) = self.context.try_lock() {
            view["status"] = ctx.snapshot();
            let current = &ctx.data["rlv2"]["current"];
            if current["game"]["theme"].is_string() && current["game"]["mode"] != "NONE" {
                view["roguelike"] = json!({"game":current["game"],"player":current["player"],"map":current["map"],"troop":current["troop"],"preview":ctx.preview()});
            }
        }
        view
    }
}

impl Live {
    pub(super) fn new(dir: &Path) -> Self {
        let get = |name: &str, default: usize, max: usize| {
            env::var(name)
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(default)
                .clamp(1, max)
        };
        Self {
            entries: Mutex::default(),
            path: dir.to_owned(),
            idle: Duration::from_secs(get("WEBUI_LIVE_IDLE_MINUTES", 10, 60) as u64 * 60),
            maximum: get("WEBUI_MAX_LIVE_SESSIONS", 2, 4),
        }
    }
    pub(super) fn contains(&self, id: &str) -> bool {
        self.entries.lock().unwrap().contains_key(id)
    }
    pub(super) fn profile(&self, id: &str) -> Result<Value> {
        let reservation = self.reserve(id)?;
        let data = reservation.0.context.lock().unwrap().planning_data();
        Ok(data)
    }
    pub(super) fn list(&self) -> Value {
        json!({"sessions":self.entries.lock().unwrap().iter().map(|(id,s)|s.view(id)).collect::<Vec<_>>(),
            "maxSessions":self.maximum,"idleMinutes":self.idle.as_secs()/60})
    }
    pub(super) fn open(&self, doc: &Value, body: &Value) -> Result<Value> {
        ensure!(body["confirm"] == true, "登录外部账号需要确认");
        let id = string(body, "accountId");
        {
            let entries = self.entries.lock().unwrap();
            if let Some(s) = entries.get(id) {
                return Ok(s.view(id));
            }
            ensure!(entries.len() < self.maximum, "实时会话数量已达上限");
        }
        let row = items(doc, "accounts")
            .iter()
            .find(|a| a["id"] == id && a["enabled"] == true)
            .context("账号不存在或未启用")?;
        let account = Arc::new(Account::resolve(doc, row, 1)?);
        let guard = account.acquire(&self.path)?;
        let store = StateFile(self.path.join("state.json"));
        let ctx = TaskContext::open(
            account.clone(),
            store.read(&account.state_key)?,
            Arc::new(Control::interactive()),
            false,
            None,
            None,
        )?;
        store.store(&account.state_key, &ctx.state)?;
        let session = Arc::new(Session {
            _guard: guard,
            context: Mutex::new(ctx),
            busy: AtomicBool::new(false),
            touched: Mutex::new(Instant::now()),
        });
        let mut entries = self.entries.lock().unwrap();
        ensure!(entries.len() < self.maximum, "实时会话数量已达上限");
        entries.insert(id.into(), session.clone());
        Ok(session.view(id))
    }
    pub(super) fn close(&self, id: &str) -> Result<()> {
        let mut entries = self.entries.lock().unwrap();
        if let Some(s) = entries.get(id) {
            ensure!(
                !s.busy.load(Ordering::Acquire),
                "有任务正在运行，请先停止该任务"
            );
        }
        entries.remove(id);
        Ok(())
    }
    pub(super) fn expire(&self) {
        self.entries.lock().unwrap().retain(|_, s| {
            s.busy.load(Ordering::Acquire) || s.touched.lock().unwrap().elapsed() < self.idle
        });
    }

    fn reserve(&self, id: &str) -> Result<Reservation> {
        let entries = self.entries.lock().unwrap();
        let session = entries.get(id).context("实时会话不存在或已过期")?;
        ensure!(
            !session.busy.swap(true, Ordering::AcqRel),
            "账号正在执行操作"
        );
        Ok(Reservation(session.clone()))
    }

    pub(super) fn probe(&self, body: &Value) -> Result<Value> {
        let id = string(body, "accountId");
        let reservation = self.reserve(id)?;
        let mut ctx = reservation.0.context.lock().unwrap();
        ctx.control = Arc::new(Control::interactive());
        let path = string(body, "path");
        if path == "/account/syncData" {
            ctx.sync()?;
            return Ok(ctx.snapshot());
        }
        let mut result = ctx.read(path, body.get("body").cloned().unwrap_or_else(|| json!({})))?;
        if let Some(v) = result.as_object_mut() {
            v.shift_remove("playerDataDelta");
            v.shift_remove("user");
        }
        Ok(result)
    }

    pub(super) fn prepare(&self, doc: &Value, body: &Value) -> Result<Prepared> {
        let id = string(body, "accountId");
        let action = string(body, "action");
        ensure!(
            matches!(action, "sync" | "manual" | "all") || TASKS.iter().any(|t| t.id == action),
            "未知实时操作"
        );
        let reservation = self.reserve(id)?;
        let entry = items(doc, "accounts")
            .iter()
            .find(|a| a["id"] == id && a["enabled"] == true)
            .context("账号不存在或未启用")?;
        let account = Arc::new(Account::resolve(doc, entry, 1)?);
        let body = body.clone();
        let state = StateFile(self.path.join("state.json"));
        let control = Arc::new(Control::interactive());
        let controls = Controls::from([(id.into(), control.clone())]);
        Ok(Prepared {
            controls,
            run: Box::new(move || {
                let started_at = Utc::now().to_rfc3339();
                let mut ctx = reservation.0.context.lock().unwrap();
                ctx.account = account;
                ctx.control = control;
                ctx.dry = body["mode"] != "full";
                let mut report = ctx
                    .live_action(&body, &state)
                    .unwrap_or_else(|e| Report::failure(&ctx.account, format!("{e:#}")));
                report.profile = ctx.planning_data();
                Results {
                    started_at,
                    finished_at: Utc::now().to_rfc3339(),
                    reports: vec![report],
                    notifications: vec![],
                }
            }),
        })
    }
}
