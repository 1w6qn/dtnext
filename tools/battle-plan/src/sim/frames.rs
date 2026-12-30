use super::*;
use crate::{Catalog, context::BattleContext, coverage};
use serde_json::{Value, json};
use std::{collections::BTreeSet, io::Write};

mod assessment;
mod journal;
pub(crate) use journal::{JournalLog, ReplayClock, run_journal};
mod sensitivity;
mod snapshot;
mod timing;
pub use assessment::Assessment;
pub(super) use assessment::{Flag, Triggered};
pub use sensitivity::sensitivity;
pub use timing::{input_timing, skill_timing};

pub const INPUT_HELP: &str = r#"输入 JSON 使用战斗种子和生效逻辑帧，同帧内严格按 orders 的数组顺序执行。阵容取自全局 --roster。
{"stage":"main_01-07","battle_seed":123,"context":{},"orders":[{"kind":"deploy","tick":330,"operator":"char_002_amiya","row":2,"col":3,"facing":"right"},{"kind":"skill","tick":1500,"operator":"char_002_amiya"},{"kind":"withdraw","tick":1520,"operator":"char_002_amiya"}]}
示例只解释格式。部署格、费用和技能条件取决于实际输入。预置装置使用 {"kind":"device","tick":500,"row":2,"col":3}。放置、撤回障碍物使用同样的 tick、row、col，kind 分别取 place_crate 和 withdraw_crate。导出输入包含 identity，复用时核对全部内容标识。编辑种子或局内条件时需相应更新 identity，或去掉该字段以重新绑定。
input_hash 是紧凑 JSON 数组 [release,package,version,stage,asset,level_hash,roster_hash,battle_seed,context,orders] 的 UTF-8 SHA-256，按导出 JSON 的字段顺序序列化，不含模拟结果。
roster_hash 取紧凑 JSON {"maxBase":false,"maxed":false,"members":[]} 的 UTF-8 SHA-256，填入实际模式和按 id 排序的全部成员。成员字段依次为 id、phase、level、skill_level、skill、potential_rank、module、favor_points，缺少 skill_level 写 null，其余可选项缺省时省略。module 按 id、level 顺序。"#;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Order {
    Deploy(Deploy),
    Skill(Activation),
    Withdraw { tick: u32, operator: String },
    PlaceCrate { tick: u32, row: i16, col: i16 },
    WithdrawCrate { tick: u32, row: i16, col: i16 },
    Device { tick: u32, row: i16, col: i16 },
}
impl Order {
    pub fn tick(&self) -> u32 {
        match self {
            Self::Deploy(a) => a.tick,
            Self::Skill(a) => a.tick,
            Self::PlaceCrate { tick, .. }
            | Self::WithdrawCrate { tick, .. }
            | Self::Withdraw { tick, .. }
            | Self::Device { tick, .. } => *tick,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<Identity>,
    pub stage: String,
    pub battle_seed: i32,
    #[serde(default)]
    pub context: BattleContext,
    pub orders: Vec<Order>,
}

pub(crate) fn plan_orders(plan: &Plan) -> Vec<Order> {
    let mut orders = plan
        .deployments()
        .cloned()
        .map(Order::Deploy)
        .chain(plan.activations().cloned().map(Order::Skill))
        .collect::<Vec<_>>();
    orders.sort_by_key(Order::tick);
    orders
}

impl Input {
    pub fn from_plan(plan: &Plan) -> Result<Self> {
        let obs = &plan.observation;
        ensure!(
            !obs.has_current_correction()
                && obs
                    .history
                    .iter()
                    .all(|x| x.dp.is_none() && x.operator_hp.is_empty() && x.enemy_hp.is_empty()),
            "含状态修正的方案不能作为独立战斗输入"
        );
        ensure!(
            obs.disabled.is_empty() && obs.blocked_tiles.is_empty(),
            "请将禁用干员或禁用地块绑定到开局条件"
        );
        let orders = plan_orders(plan);
        Ok(Self {
            identity: Some(plan.identity.clone()),
            stage: plan.identity.stage.clone(),
            battle_seed: plan
                .identity
                .battle_seed
                .context("方案缺少战斗种子，请指定 --battle-seed 求解")?,
            context: plan.identity.context.clone(),
            orders,
        })
    }

    pub fn load(&self, c: &Catalog, b: &Budget) -> Result<Stage> {
        ensure!(
            c.battle_seed.is_none_or(|seed| seed == self.battle_seed),
            "battle_seed_mismatch"
        );
        let stage = Stage::load_battle(
            c,
            c.stage(&self.stage)?,
            b,
            None,
            Some(self.battle_seed),
            &self.context,
        )?;
        ensure!(
            c.context.is_empty() || c.context.resolved(&c.pkg)? == stage.identity.context,
            "battle_context_mismatch"
        );
        ensure!(
            self.identity
                .as_ref()
                .is_none_or(|identity| identity == &stage.identity),
            "input_identity_mismatch"
        );
        Ok(stage)
    }
}

#[derive(Debug, Serialize)]
pub struct Simulation {
    pub identity: Identity,
    pub input_hash: String,
    pub outcome: Outcome,
    pub assessment: Assessment,
    pub draws: Vec<crate::variants::Draw>,
}

pub(crate) fn hash(id: &Identity, orders: &[Order]) -> Result<String> {
    Ok(sha256(&serde_json::to_vec(&(
        &id.release,
        &id.package,
        &id.version,
        &id.stage,
        &id.asset,
        &id.level_hash,
        &id.roster_hash,
        id.battle_seed,
        &id.context,
        orders,
    ))?))
}

/// 借用不可变关卡和操作历史，克隆后可从完全相同的前缀继续。
#[derive(Clone)]
pub struct Battle<'a> {
    stage: &'a Stage,
    orders: &'a [Order],
    world: World,
    cursor: timeline::Cursor,
    end: Option<End>,
    failed: bool,
}

impl<'a> Battle<'a> {
    pub fn new(stage: &'a Stage, orders: &'a [Order], trace: bool) -> Result<Self> {
        ensure!(
            stage.identity.battle_seed.is_some() && stage.identity.variant.is_none(),
            "battle_seed_required"
        );
        ensure!(
            orders.windows(2).all(|w| w[0].tick() <= w[1].tick()),
            "non_monotonic_order"
        );
        ensure!(
            orders
                .last()
                .is_none_or(|a| a.tick() <= stage.rules.timeout.min(MAX_TIME)),
            "order_after_timeout"
        );
        let mut world = World::initial(stage);
        world.journal = trace.then(Vec::new);
        world.rng.log = trace.then(Vec::new);
        Ok(Self {
            stage,
            orders,
            world,
            cursor: timeline::Cursor::default(),
            end: None,
            failed: false,
        })
    }
    pub fn tick(&self) -> Option<u32> {
        self.world.events.checked_sub(1)
    }
    pub fn applied_orders(&self) -> usize {
        self.cursor.actions
    }
    pub fn assessment(&self) -> Assessment {
        Assessment::new(self.stage, &self.world)
    }
    pub fn step(&mut self, b: &Budget) -> Result<Option<End>> {
        ensure!(!self.failed, "battle_interrupted");
        ensure!(self.end.is_none(), "battle_already_ended");
        self.failed = true;
        self.end = self.world.step_commands(
            self.stage,
            Commands::Ordered(self.orders),
            &mut self.cursor,
            b,
        )?;
        self.failed = false;
        Ok(self.end)
    }
    pub fn advance_to(&mut self, tick: u32, b: &Budget) -> Result<Option<End>> {
        ensure!(
            !self.failed && self.tick().is_none_or(|n| n <= tick),
            "invalid_prefix"
        );
        while self.world.events <= tick && self.end.is_none() {
            self.step(b)?;
        }
        Ok(self.end)
    }
    pub fn finish(&mut self, b: &Budget) -> Result<Simulation> {
        while self.end.is_none() {
            self.step(b)?;
        }
        let stage = self.stage;
        Ok(Simulation {
            identity: stage.identity.clone(),
            input_hash: hash(&stage.identity, self.orders)?,
            outcome: self
                .world
                .outcome(stage, self.end.context("missing_result")?),
            assessment: self.assessment(),
            draws: stage.draws.clone(),
        })
    }
}

fn line(out: &mut impl Write, row: &Value) -> Result<()> {
    serde_json::to_writer(&mut *out, row)?;
    out.write_all(b"\n")?;
    Ok(())
}

pub fn write_trace(
    out: &mut impl Write,
    stage: &Stage,
    orders: &[Order],
    client_version: Option<&str>,
    simulation: &Simulation,
    b: &Budget,
) -> Result<()> {
    ensure!(
        simulation.identity == stage.identity
            && simulation.input_hash == hash(&stage.identity, orders)?,
        "trace_input_mismatch"
    );
    let a = &simulation.assessment;
    line(
        out,
        &json!({"type":"meta","format":"dtnext-frames-v1","source":"simulation",
            "identity":stage.identity,"client_version":client_version,"map_seed":stage.map_seed,"fps":FPS,
            "phase":"end_of_tick","start_tick":0,"input_hash":simulation.input_hash,
            "dependencies":a.dependencies,"mechanisms":a.mechanisms,"gaps":a.gaps,"independent":true,
            "assumptions":a.assumptions,"evidence_status":a.status
        }),
    )?;
    let mut detailed = Battle::new(stage, orders, true)?;
    loop {
        let end = detailed.step(b)?;
        line(out, &detailed.snapshot()?)?;
        if end.is_some() {
            break;
        }
    }
    let verified = detailed.finish(b)?;
    ensure!(
        simulation.outcome == verified.outcome && simulation.assessment == verified.assessment,
        "trace_diverged"
    );
    let result = verified.outcome;
    line(
        out,
        &json!({"type":"end","tick":result.tick,"frames":result.events,"end":result.end,
            "expected":result.expected,"spawned":result.spawned,"kills":result.kills,"required_kills":result.required_kills,"leaked":result.leaked,
            "required_total":result.required_total,"resolved_required":result.resolved_required,"unharmful_exits":result.unharmful_exits,
            "civilian_casualties":result.civilian_casualties,"civilian_life_lost":result.civilian_life_lost,
            "lives":result.lives,"deaths":result.deaths,"dp":result.dp,"random_draws":result.random_draws,"complete":result.end.terminal(),"applied_orders":detailed.applied_orders()
        }),
    )?;
    out.flush()?;
    Ok(())
}
