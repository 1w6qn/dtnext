mod base;
mod battle;
mod combat;
mod daily;
mod growth;
pub(crate) mod plan;
mod roguelike;
mod simulation;
mod skland;
pub(crate) use skland::sync_profile;
mod tower;

use crate::{
    config::{Account, StateFile},
    protocol::{self, Session},
};
use anyhow::{bail, ensure, Result};
use chrono::Utc;
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Task {
    pub id: &'static str,
    pub label: &'static str,
    pub description: &'static str,
    pub config_flag: &'static str,
    #[serde(skip)]
    run: fn(&mut Context) -> Result<String>,
}

macro_rules! task {
    ($id:literal, $name:literal, $desc:literal, $flag:literal, $run:path) => {
        Task {
            id: $id,
            label: $name,
            description: $desc,
            config_flag: $flag,
            run: $run,
        }
    };
}
pub(crate) static TASKS:&[Task]=&[
    task!("checkin", "签到与活动", "每日签到、限时活动奖励领取", "enableCheckin", daily::checkin),
    task!("mail", "邮件", "收取系统/普通邮件附件", "enableMail", daily::mail),
    task!("gacha", "每日免费单抽", "使用每日免费寻访", "enableFreeGacha", daily::gacha),
    task!("recruit", "公开招募", "按标签决策招募并领取结果", "enableRecruit", daily::recruit),
    task!("potential", "干员升潜", "使用干员专属信物逐级升潜，优先中坚信物，每轮最多 30 次", "enablePotential", daily::potential),
    task!("tokenExchange", "信物兑换", "将满潜干员的全部剩余普通和中坚专属信物兑换成凭证，无法撤销", "enableTokenExchange", daily::token_exchange),
    task!("building", "基建", "收取产物、交付订单、换班与无人机", "enableBuilding", base::building),
    task!("assistRotation", "基建副手轮换", "用低信赖干员替换已满信赖的基建副手，保留空槽", "enableAssistRotation", base::assist_rotation),
    task!("social", "社交与线索", "收取/赠送线索、自动上板、开启交流、访问好友", "enableSocial", base::social),
    task!("shop", "信用商店", "按优先级购买信用商店商品", "enableShop", daily::shop),
    task!("activityShop", "活动商店", "按优先级兑换活动代币商品，默认关闭", "enableActivityShop", daily::activity_shop),
    task!("growth", "养成规划", "按养成目标算材料缺口与刷取关卡（只读）", "enableGrowthPlan", growth::growth),
    task!("campaign", "剿灭作战", "剿灭每周合成玉上限扫荡", "enableCampaign", combat::campaign),
    task!("sanity", "理智作战", "按理智作战计划刷关卡", "enableBattle", combat::sanity),
    task!("stockCraft", "库存合成", "理智作战后按库存目标在加工站自动合成缺失材料（默认关闭，只合成不养成）", "battlePlan.stockCraft", growth::stock_craft),
    task!("growthApply", "养成执行", "按养成目标自动升级/精英化/技能/专精/加工站合成（会消耗材料、龙门币与作战记录）", "battlePlan.growth.execute.enabled", growth::growth_apply),
    task!("roguelike", "集成战略", "按主题开局、探索、投资、模拟战斗、结算并领取等级奖励", "enableRoguelike", roguelike::roguelike),
    task!("tower", "保全派驻", "领取层首通和赛季任务，可选模拟作战并在判胜后结算", "enableTower", tower::tower),
    task!("mission", "任务奖励", "日常/周常任务奖励领取（放在作战与信用购物之后）", "enableMission", daily::mission),
    task!("progressRewards", "进度奖励", "补领主线、支线、见习任务、长期签到和势力信赖奖励，使用剩余任务点数兑换日常和周常档位（官服/B服）", "enableProgressRewards", daily::progress_rewards),
    task!("skland", "森空岛签到", "明日方舟与终末地每日签到，支持自动获取令牌", "skland.enable", skland::skland),
];

impl Task {
    fn enabled(&self, ctx: &Context) -> bool {
        let c = &ctx.config;
        let growth = &c["battlePlan"]["growth"];
        let training = growth["goals"].as_array().is_some_and(|a| !a.is_empty())
            || growth["autoTraining"]["enabled"] == true;
        match self.id {
            "checkin" => c["enableCheckin"] == true || c["enableActivity"] == true,
            "campaign" => c["enableCampaign"] == true && c["campaign"]["enable"] != false,
            "growth" => training,
            "growthApply" => training && growth["execute"]["enabled"] == true,
            "stockCraft" => {
                c["battlePlan"]["stockCraft"] == true
                    && c["battlePlan"]["stockTarget"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty())
            }
            "skland" => {
                let sk = &c["skland"];
                (sk["enable"] == true
                    || std::env::var("SKLAND_TOKEN").is_ok_and(|s| !s.trim().is_empty()))
                    && (sk["games"]["arknights"] != false || sk["games"]["endfield"] != false)
            }
            _ => c[self.config_flag] == true,
        }
    }
}

#[derive(Default)]
struct Pending {
    request: Option<Value>,
    answer: Option<bool>,
}

#[derive(Default)]
pub(crate) struct Control {
    cancelled: AtomicBool,
    logs: Mutex<VecDeque<String>>,
    pending: Mutex<Pending>,
    wake: Condvar,
    pub interactive: bool,
}

impl Control {
    pub(crate) fn interactive() -> Self {
        Self {
            interactive: true,
            ..Self::default()
        }
    }
    pub(crate) fn cancel(&self) {
        let _guard = self.pending.lock().unwrap();
        self.cancelled.store(true, Ordering::Release);
        self.wake.notify_all();
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    pub(crate) fn lines(&self) -> Vec<String> {
        self.logs.lock().unwrap().iter().cloned().collect()
    }
    fn log(&self, message: String) {
        let mut logs = self.logs.lock().unwrap();
        if logs.len() >= 300 {
            logs.pop_front();
        }
        logs.push_back(message);
    }
    pub(crate) fn approval(&self) -> Option<Value> {
        self.pending.lock().unwrap().request.clone()
    }
    pub(crate) fn answer(&self, id: &str, answer: bool) -> Result<()> {
        let mut pending = self.pending.lock().unwrap();
        ensure!(
            pending.request.as_ref().is_some_and(|v| v["id"] == id) && pending.answer.is_none(),
            "审批已过期"
        );
        pending.answer = Some(answer);
        self.wake.notify_all();
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Step {
    pub id: &'static str,
    pub task: &'static str,
    pub status: &'static str,
    enabled: bool,
    pub summary: String,
    pub details: Vec<String>,
    data: Value,
    duration_ms: u128,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Report {
    pub account: String,
    pub account_id: String,
    pub account_key: String,
    pub steps: Vec<Step>,
    pub highlights: Vec<String>,
    pub before: Value,
    pub after: Value,
    pub logs: Vec<String>,
    #[serde(skip)]
    pub completed_goals: Vec<usize>,
    #[serde(skip)]
    pub profile: Value,
}

impl Report {
    pub(crate) fn failure(account: &Account, message: String) -> Self {
        Self {
            account: account.label.clone(),
            account_id: account.id.clone(),
            account_key: account.key.clone(),
            steps: vec![Step {
                id: "session",
                task: "账号会话",
                status: "failed",
                enabled: true,
                summary: message,
                details: vec![],
                data: json!({}),
                duration_ms: 0,
            }],
            before: Value::Null,
            after: Value::Null,
            highlights: vec![],
            logs: vec![],
            completed_goals: vec![],
            profile: Value::Null,
        }
    }
    pub(crate) fn failed(&self) -> bool {
        self.steps.iter().any(|s| s.status == "failed")
    }
}

pub(crate) struct Context {
    pub data: Value,
    pub config: Value,
    pub state: Value,
    pub plan: Value,
    pub metrics: Value,
    pub dry: bool,
    pub region: String,
    pub account: Arc<Account>,
    pub control: Arc<Control>,
    battle_replays: Value,
    session: Option<Session>,
    fixed_time: Option<i64>,
    details: Vec<String>,
    highlights: Vec<String>,
    calls: usize,
}

impl Context {
    pub(crate) fn open(
        account: Arc<Account>,
        state: Value,
        control: Arc<Control>,
        dry: bool,
        snapshot: Option<Value>,
        fixed_time: Option<i64>,
    ) -> Result<Self> {
        let mut ctx = Self {
            config: account.config.clone(),
            region: account.region().into(),
            plan: account.config["battlePlan"].clone(),
            account,
            data: json!({}),
            state,
            metrics: json!({}),
            dry,
            control,
            battle_replays: Value::Null,
            session: None,
            fixed_time,
            details: vec![],
            highlights: vec![],
            calls: 0,
        };
        ctx.checkpoint()?;
        if let Some(mut input) = snapshot {
            ensure!(dry, "离线快照仅支持演练");
            if let Some(replays) = input.get_mut("battleReplays") {
                ensure!(replays.is_object(), "battleReplays 必须按关卡 ID 存放录像");
                ctx.battle_replays = replays.take();
            }
            ctx.data = if input["user"].is_object() {
                input["user"].take()
            } else {
                input
            };
            ensure!(ctx.data.is_object(), "快照需要 user 对象");
            ctx.recover_ap();
        } else {
            let device = protocol::devices(&mut ctx.state, &ctx.account.key, &ctx.account.salt);
            ctx.session = Some(Session::login(&ctx.account, device)?);
            ctx.sync()?;
        }
        if !matches!(ctx.region.as_str(), "cn" | "bilibili") {
            ctx.highlight("外服为实验性支持，内置关卡和活动表来自国服。");
        }
        Ok(ctx)
    }

    pub(crate) fn offline(&self) -> bool {
        self.session.is_none()
    }
    pub(crate) fn now(&self) -> i64 {
        self.fixed_time.unwrap_or_else(|| Utc::now().timestamp())
    }

    pub(crate) fn checkpoint(&self) -> Result<()> {
        ensure!(!self.control.cancelled(), "任务已取消");
        Ok(())
    }

    pub(crate) fn wait(&self, seconds: u64) -> Result<()> {
        self.checkpoint()?;
        if self.dry {
            return Ok(());
        }
        let lock = self.control.pending.lock().unwrap();
        let _result = self
            .control
            .wake
            .wait_timeout_while(lock, Duration::from_secs(seconds), |_| {
                !self.control.cancelled()
            })
            .unwrap();
        self.checkpoint()
    }

    pub(crate) fn approve(&self, request: Value, seconds: u64) -> Result<bool> {
        self.checkpoint()?;
        if self.dry || !self.control.interactive {
            return Ok(false);
        }
        let mut guard = self.control.pending.lock().unwrap();
        let timeout = seconds.clamp(30, 3600);
        guard.request = Some(
            json!({"id":format!("{:032x}",rand::random::<u128>()),"request":request,"expires":self.now()+timeout as i64}),
        );
        guard.answer = None;
        let (mut guard, _) = self
            .control
            .wake
            .wait_timeout_while(guard, Duration::from_secs(timeout), |p| {
                p.answer.is_none() && !self.control.cancelled()
            })
            .unwrap();
        guard.request = None;
        self.checkpoint()?;
        Ok(guard.answer.take().unwrap_or(false))
    }

    fn recover_ap(&mut self) {
        let now = self.now();
        let s = &mut self.data["status"];
        if let (Some(ap), Some(max), Some(last)) = (
            s["ap"].as_i64(),
            s["maxAp"].as_i64(),
            s["lastApAddTime"].as_i64(),
        ) {
            if ap < max && last > 0 && now > last {
                s["ap"] = json!((ap + (now - last) / 360).min(max));
            }
        }
    }
    pub(crate) fn sync(&mut self) -> Result<()> {
        if self.offline() {
            return Ok(());
        }
        self.read("/account/syncData", json!({"platform":1}))?;
        self.recover_ap();
        Ok(())
    }

    pub(crate) fn read(&mut self, path: &str, body: Value) -> Result<Value> {
        ensure!(protocol::read_only(path), "禁止以只读方式调用 {path}");
        self.call(path, &body, true, true)
    }
    pub(crate) fn restore_manufacture(
        &mut self,
        slot: &str,
        formula: &str,
        count: i64,
    ) -> Result<()> {
        // 临时换产后即使接到取消，也要尝试恢复原来的制造方案。
        if self.dry {
            return Ok(());
        }
        if let Some(session) = self.session.as_mut() {
            let response = session.post(
                "/building/changeManufactureSolution",
                &json!({
                    "roomSlotId":slot,"targetFormulaId":formula,"solutionCount":count
                }),
                &mut self.data,
            )?;
            ensure!(
                response["result"].as_i64().unwrap_or_default() == 0
                    && self.data["building"]["rooms"]["MANUFACTURE"][slot]["formulaId"] == formula,
                "制造站 {slot} 未能恢复配方 {formula}"
            );
        }
        Ok(())
    }
    pub(crate) fn raw(&mut self, path: &str, body: Value) -> Result<Value> {
        self.call(path, &body, false, false)
    }
    pub(crate) fn post(&mut self, path: &str, body: Value) -> Result<Value> {
        self.call(path, &body, false, true)
    }
    fn call(&mut self, path: &str, body: &Value, read: bool, check: bool) -> Result<Value> {
        self.checkpoint()?;
        if self.dry && !read {
            return Ok(json!({}));
        }
        let Some(session) = self.session.as_mut() else {
            return Ok(json!({}));
        };
        self.calls += 1;
        let result = session.post(path, body, &mut self.data)?;
        if check {
            if let Some(code) = result["result"].as_i64().filter(|n| *n != 0) {
                bail!("{path} 业务失败（result={code}）");
            }
        }
        Ok(result)
    }

    pub(crate) fn detail(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        self.control.log(msg.clone());
        self.details.push(msg);
    }
    pub(crate) fn highlight(&mut self, msg: impl Into<String>) {
        self.highlights.push(msg.into());
    }

    pub(crate) fn preview(&self) -> Value {
        roguelike::preview(self)
    }

    pub(crate) fn planning_data(&self) -> Value {
        let mut status = self.snapshot();
        for key in [
            "androidDiamond",
            "buyApRemainTimes",
            "diamondShard",
            "classicShard",
            "apBuyCount",
        ] {
            status[key] = self.data["status"][key].clone();
        }
        json!({"syncedAt":Utc::now().to_rfc3339(),"uid":self.data["status"]["uid"],"user":{"status":status,
            "troop":{"chars":self.data["troop"]["chars"],"squads":self.data["troop"]["squads"]},
            "dexNav":{"character":self.data["dexNav"]["character"],"formula":self.data["dexNav"]["formula"]},
            "building":self.data["building"],"inventory":self.data["inventory"],
            "dungeon":{"stages":self.data["dungeon"]["stages"]},"consumable":self.data["consumable"]}})
    }

    pub(crate) fn snapshot(&self) -> Value {
        let s = &self.data["status"];
        let mut result = json!({"diamond":s["diamondShard"].as_i64().unwrap_or(0)});
        for field in [
            "level",
            "exp",
            "ap",
            "maxAp",
            "gold",
            "socialPoint",
            "lggShard",
            "hggShard",
            "recruitLicense",
        ] {
            result[field] = s[field].clone();
        }
        result
    }

    pub(crate) fn execute(
        &mut self,
        entries: &[plan::Entry],
        store: Option<&StateFile>,
    ) -> Result<Report> {
        let before = self.snapshot();
        let mut stopped = false;
        let mut steps = Vec::new();
        for entry in entries {
            let t = entry.task;
            let enabled = t.enabled(self);
            let start = Instant::now();
            self.metrics = json!({});
            let (status, summary) = if self.control.cancelled() {
                ("skipped", "任务已取消".into())
            } else if stopped {
                ("skipped", "前序任务失败，已停止后续任务".into())
            } else if !enabled {
                ("skipped", "未启用".into())
            } else if !plan::condition(&entry.when, None, &steps)? {
                ("skipped", format!("条件不满足，{}", entry.when))
            } else {
                self.control
                    .log(format!("{} · 开始{}", self.account.label, t.label));
                let outcome = (t.run)(self);
                if let Some(file) = store.filter(|_| !self.dry) {
                    file.store(&self.account.state_key, &self.state)?;
                }
                match outcome {
                    Ok(msg) => ("ok", msg),
                    Err(e) => {
                        stopped = entry.stop;
                        ("failed", format!("{e:#}"))
                    }
                }
            };
            self.control.log(format!("{} · {summary}", t.label));
            steps.push(Step {
                id: t.id,
                task: t.label,
                status,
                enabled,
                summary,
                details: std::mem::take(&mut self.details),
                data: self.metrics.take(),
                duration_ms: start.elapsed().as_millis(),
            });
        }
        let completed_goals = if !self.dry
            && !self.control.cancelled()
            && !self.config["battlePlan"]["growth"]["goals"].is_null()
        {
            growth::completed(self)
        } else {
            vec![]
        };
        Ok(Report {
            completed_goals,
            profile: Value::Null,
            account: self.account.label.clone(),
            account_id: self.account.id.clone(),
            account_key: self.account.key.clone(),
            before,
            after: self.snapshot(),
            steps,
            highlights: std::mem::take(&mut self.highlights),
            logs: self.control.lines(),
        })
    }

    pub(crate) fn live_action(&mut self, request: &Value, store: &StateFile) -> Result<Report> {
        let action = request["action"].as_str().unwrap_or_default();
        self.config = self.account.config.clone();
        self.plan = self.config["battlePlan"].clone();
        self.details.clear();
        self.highlights.clear();
        self.metrics = json!({});
        if action == "sync" || action == "manual" {
            let before = self.snapshot();
            let start = Instant::now();
            let (id, name, result) = if action == "sync" {
                (
                    "sync",
                    "同步状态",
                    self.sync().map(|_| "已同步玩家状态".to_string()),
                )
            } else {
                ensure!(!self.dry, "手动肉鸽操作需明确确认正式执行");
                (
                    "roguelike",
                    "手动集成战略",
                    roguelike::manual(self, &request["request"]),
                )
            };
            store.store(&self.account.state_key, &self.state)?;
            let (status, summary) = match result {
                Ok(v) => ("ok", v),
                Err(e) => ("failed", format!("{e:#}")),
            };
            let step = Step {
                id,
                task: name,
                summary,
                status,
                enabled: true,
                details: std::mem::take(&mut self.details),
                data: self.metrics.take(),
                duration_ms: start.elapsed().as_millis(),
            };
            return Ok(Report {
                completed_goals: vec![],
                profile: Value::Null,
                account: self.account.label.clone(),
                account_id: self.account.id.clone(),
                account_key: self.account.key.clone(),
                steps: vec![step],
                highlights: std::mem::take(&mut self.highlights),
                before,
                after: self.snapshot(),
                logs: self.control.lines(),
            });
        }
        if action == "roguelike" {
            if request["options"].is_object() {
                crate::config::merge(&mut self.config["roguelike"], &request["options"]);
            }
            self.config["enableRoguelike"] = json!(true);
            self.config["roguelike"]["battleApproval"] = json!(request["approveBattles"] == true);
        }
        let ids = if action == "all" {
            [
                "checkin", "mail", "gacha", "recruit", "building", "social", "shop", "mission",
                "skland",
            ]
            .map(String::from)
            .to_vec()
        } else {
            vec![action.to_owned()]
        };
        let entries = plan::resolve(&self.config["taskPipeline"], &ids)?;
        self.execute(&entries, Some(store))
    }
}
