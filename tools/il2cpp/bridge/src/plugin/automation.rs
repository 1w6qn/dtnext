//! Bounded main-thread automation jobs shared by the pipe and MCP transports.
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

pub const COMMANDS: &[&str] = &[
    "capabilities",
    "task_catalog",
    "task_propose",
    "task_receipts",
    "blackstream_map",
    "run_state",
    "sync_player_save",
    "player_state",
    "alert_state",
    "game_state",
    "plugin_list",
    "plugin_set_enabled",
    "plugin_set_option",
    "plugin_reset",
    "plugin_action",
    "hotkey_list",
    "hotkey_set",
    "hotkey_reset",
    "overlay_state",
    "overlay_set",
    "battle_state",
    "battle_dismiss_defeat",
    "client_solver_probe",
    "battle_action",
    "maa_state",
    "maa_import",
    "maa_action",
    "maa_capabilities",
    "maa_task",
    "rng_state",
    "rng_action",
    "recruit_state",
    "recruit_calculate",
    "recruit_auto",
    "story_skip",
    "story_state",
    "mission_claim",
    "mail_action",
    "checkin_claim",
    "ui_texts",
    "ui_find",
    "ui_find_text",
    "ui_tree",
    "ui_click",
    "ui_set_text",
    "ui_scroll",
    "ui_check",
];
const MAX_JOBS: usize = 128;
const MAX_ACTIVE: usize = 32;
const MAX_INPUT: usize = 768 * 1024;
pub const MAX_RESULT: usize = 1024 * 1024;
const MAX_STORE_BYTES: usize = 8 * 1024 * 1024;
const RETENTION: Duration = Duration::from_secs(120);

#[derive(Debug, Clone)]
pub struct Submission {
    pub command: String,
    pub params: Value,
    pub timeout_ms: u64,
    pub client_token: Option<String>,
}
impl Submission {
    pub fn parse(payload: Value) -> Result<Self> {
        let fields = payload
            .as_object()
            .context("automation submit 参数必须为对象")?;
        if fields.keys().any(|key| {
            !matches!(
                key.as_str(),
                "command" | "params" | "timeoutMs" | "clientToken"
            )
        }) {
            bail!("未知 automation submit 参数");
        }
        let command = payload["command"].as_str().context("缺少 command")?;
        if !COMMANDS.contains(&command) {
            bail!("未知 automation command：{command}");
        }
        let params = payload.get("params").cloned().unwrap_or_else(|| json!({}));
        if !params.is_object() {
            bail!("params 必须为对象");
        }
        let timeout_ms = match payload.get("timeoutMs") {
            Some(value) => value
                .as_u64()
                .filter(|n| (1..=60_000).contains(n))
                .context("timeoutMs 必须为 1..60000 毫秒整数")?,
            None => 15_000,
        };
        let client_token = payload.get("clientToken").map(token).transpose()?;
        if serde_json::to_vec(&params)?.len() > MAX_INPUT {
            bail!("automation 参数超过 768 KiB");
        }
        Ok(Self {
            command: command.into(),
            params,
            timeout_ms,
            client_token,
        })
    }
}
fn token(value: &Value) -> Result<String> {
    let value = value.as_str().context("clientToken 必须为字符串")?;
    if value.is_empty()
        || value.len() > 128
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    {
        bail!("clientToken 须为 1..128 个 ASCII 字母数字或 ._:-");
    }
    Ok(value.into())
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Pending,
    Running,
    Completed,
    Error,
    Cancelled,
    TimedOut,
}
impl State {
    fn active(self) -> bool {
        matches!(self, Self::Pending | Self::Running)
    }
    fn label(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Error => "error",
            Self::Cancelled => "cancelled",
            Self::TimedOut => "timed_out",
        }
    }
}
struct Entry {
    id: u64,
    generation: u64,
    owner: usize,
    submission: Submission,
    deadline: Instant,
    touched: Instant,
    state: State,
    started: bool,
    result: Option<Value>,
    error: Option<String>,
    bytes: usize,
}
impl Entry {
    fn snapshot(&self) -> Value {
        let mut value = json!({"jobId":self.id,"generation":self.generation,"state":self.state.label(),"started":self.started,
            "sideEffectsMayHaveOccurred":self.started && self.state!=State::Completed});
        if let Some(token) = &self.submission.client_token {
            value["clientToken"] = token.clone().into();
        }
        if let Some(result) = &self.result {
            value["result"] = result.clone();
        }
        if let Some(error) = &self.error {
            value["error"] = error.clone().into();
        }
        value
    }
    fn stop(&mut self, state: State, reason: &str, now: Instant) {
        self.state = state;
        self.error = Some(reason.into());
        self.touched = now;
    }
}
#[derive(Default)]
struct Store {
    next_id: u64,
    jobs: VecDeque<Entry>,
}
pub struct Work {
    pub command: String,
    pub params: Value,
}
impl Store {
    fn maintain(&mut self, now: Instant) {
        for entry in &mut self.jobs {
            if entry.state.active() && now >= entry.deadline {
                entry.stop(
                    State::TimedOut,
                    "自动化任务超时；尚未开始的操作不会执行，已开始的操作不回滚",
                    now,
                );
            }
        }
        self.jobs.retain(|entry| {
            entry.state.active() || now.saturating_duration_since(entry.touched) < RETENTION
        });
    }
    fn bytes(&self) -> usize {
        self.jobs.iter().map(|entry| entry.bytes).sum()
    }
    fn submit(
        &mut self,
        submission: Submission,
        generation: u64,
        owner: usize,
        now: Instant,
    ) -> Result<Value> {
        self.maintain(now);
        if let Some(token) = &submission.client_token {
            if let Some(old) = self
                .jobs
                .iter()
                .find(|entry| entry.submission.client_token.as_ref() == Some(token))
            {
                if old.submission.command != submission.command
                    || old.submission.params != submission.params
                    || old.submission.timeout_ms != submission.timeout_ms
                {
                    bail!("clientToken 已用于不同的自动化请求");
                }
                return Ok(old.snapshot());
            }
        }
        if self
            .jobs
            .iter()
            .filter(|entry| entry.state.active())
            .count()
            >= MAX_ACTIVE
        {
            bail!("自动化待处理任务已满");
        }
        let bytes = serde_json::to_vec(&submission.params)?.len() + submission.command.len();
        while self.jobs.len() >= MAX_JOBS || self.bytes() + bytes > MAX_STORE_BYTES {
            let index = self
                .jobs
                .iter()
                .position(|entry| !entry.state.active())
                .context("自动化任务存储已满")?;
            self.jobs.remove(index);
        }
        self.next_id = self.next_id.checked_add(1).context("自动化任务序号耗尽")?;
        let entry = Entry {
            id: self.next_id,
            generation,
            owner,
            deadline: now + Duration::from_millis(submission.timeout_ms),
            touched: now,
            state: State::Pending,
            started: false,
            result: None,
            error: None,
            bytes,
            submission,
        };
        let status = entry.snapshot();
        self.jobs.push_back(entry);
        Ok(status)
    }
    fn take(&mut self, id: u64, generation: u64, owner: usize, now: Instant) -> Option<Work> {
        self.maintain(now);
        let entry = self.jobs.iter_mut().find(|entry| entry.id == id)?;
        if entry.state != State::Pending {
            return None;
        }
        if entry.generation != generation || (entry.owner != 0 && entry.owner != owner) {
            entry.stop(
                State::Cancelled,
                "Lua 运行时已切换，旧界面的自动化任务未执行",
                now,
            );
            return None;
        }
        entry.owner = owner;
        entry.state = State::Running;
        entry.started = true;
        Some(Work {
            command: entry.submission.command.clone(),
            params: entry.submission.params.clone(),
        })
    }
    fn finish(&mut self, id: u64, outcome: Result<Value>, now: Instant) {
        self.maintain(now);
        let used = self.bytes();
        let Some(entry) = self.jobs.iter_mut().find(|entry| entry.id == id) else {
            return;
        };
        if entry.state != State::Running {
            return;
        }
        match outcome {
            Ok(value) => {
                let size = serde_json::to_vec(&value)
                    .map(|v| v.len())
                    .unwrap_or(usize::MAX);
                if size > MAX_RESULT || used.saturating_add(size) > MAX_STORE_BYTES {
                    entry.stop(
                        State::Error,
                        "自动化结果超过有界存储限制，请缩小查询范围",
                        now,
                    );
                } else {
                    entry.bytes += size;
                    entry.result = Some(value);
                    entry.state = State::Completed;
                    entry.touched = now;
                }
            }
            Err(error) => entry.stop(State::Error, &format!("{error:#}"), now),
        }
    }
    fn select<'a>(&'a mut self, payload: &Value) -> Result<Option<&'a mut Entry>> {
        let fields = payload.as_object().context("任务选择参数必须为对象")?;
        if fields.len() != 1 {
            bail!("请提供唯一的 jobId 或 clientToken");
        }
        if let Some(value) = fields.get("jobId") {
            let id = value
                .as_u64()
                .filter(|id| *id != 0)
                .context("jobId 须为正整数")?;
            Ok(self.jobs.iter_mut().find(|entry| entry.id == id))
        } else if let Some(value) = fields.get("clientToken") {
            let token = token(value)?;
            Ok(self
                .jobs
                .iter_mut()
                .find(|entry| entry.submission.client_token.as_ref() == Some(&token)))
        } else {
            bail!("请提供 jobId 或 clientToken");
        }
    }
    fn control(&mut self, action: &str, payload: Value, now: Instant) -> Result<Value> {
        self.maintain(now);
        let Some(entry) = self.select(&payload)? else {
            return Ok(json!({"state":"not_found","cancelled":false,"started":false}));
        };
        if action == "cancel" && entry.state.active() {
            entry.stop(
                State::Cancelled,
                "调用方取消了任务；已开始的操作不会回滚",
                now,
            );
        }
        Ok(entry.snapshot())
    }
    fn cancel(&mut self, owner: Option<usize>, reason: &str, now: Instant) {
        for entry in &mut self.jobs {
            if entry.state.active() && owner.is_none_or(|owner| entry.owner == owner) {
                entry.stop(State::Cancelled, reason, now);
            }
        }
    }
}
fn store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Store::default()))
}
pub fn submit(submission: Submission, generation: u64, owner: usize) -> Result<Value> {
    store().lock().unwrap_or_else(|p| p.into_inner()).submit(
        submission,
        generation,
        owner,
        Instant::now(),
    )
}
pub fn take(id: u64, generation: u64, owner: usize) -> Option<Work> {
    store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take(id, generation, owner, Instant::now())
}
pub fn finish(id: u64, outcome: Result<Value>) {
    store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .finish(id, outcome, Instant::now());
}
pub fn control(action: &str, payload: Value) -> Result<Value> {
    if !matches!(action, "status" | "cancel") {
        bail!("未知自动化任务操作");
    }
    store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .control(action, payload, Instant::now())
}
pub fn cancel_all(reason: &str) {
    store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .cancel(None, reason, Instant::now());
}
pub fn cancel_owner(owner: usize) {
    if owner != 0 {
        store().lock().unwrap_or_else(|p| p.into_inner()).cancel(
            Some(owner),
            "Lua 环境已切换，旧界面的待处理任务已取消",
            Instant::now(),
        );
    }
}
