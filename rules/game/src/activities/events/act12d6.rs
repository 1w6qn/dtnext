//! 首期集成战略使用独立于 rlv2 的局内状态与结算契约。

use crate::PlayerEdit;
use std::sync::Arc;
use dtnext_rules_core::prelude::*;
use serde::de::Error as _;
use serde::{Deserialize, Serialize};

mod battle;
mod dungeon;
mod progress;
mod records;
mod recruit;

pub const ID: &str = "act12d6";
const CURRENT: &[&str] = &["roguelike", "current"];
const STABLE: &[&str] = &["roguelike", "stable"];
const META: &[&str] = &["dnExt", ID, "run"];
const RECEIPT: &[&str] = &["dnExt", ID, "settlement"];
const LAST_PASSED: &[&str] = &["dnExt", ID, "lastPassedZone"];

const NONE: &str = "NONE";
const FIRST_RELIC: &str = "GAME_REWARD_RELIC";
const FIRST_SCENE: &str = "GAME_REWARD_SCENE";
const FIRST_RECRUIT: &str = "GAME_REWARD_RECRUIT";
const MOVE: &str = "MOVE_WAIT";
const SHOP: &str = "BUY_WAIT";
const CHOICE: &str = "CHOICE_WAIT";
const REWARD: &str = "REWARD_WAIT";
const BATTLE: &str = "BATTLE_WAIT_START";
const IN_BATTLE: &str = "BATTLE_WAIT_END";
const ENDED: &str = "GAME_END";

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Position {
    x: i64,
    y: i64,
}

impl TryFrom<Value> for Position {
    type Error = ();

    fn try_from(value: Value) -> Result<Self, Self::Error> {
        Ok(Self {
            x: value["x"].as_i64().ok_or(())?,
            y: value["y"].as_i64().ok_or(())?,
        })
    }
}

#[derive(Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
struct RunMeta {
    rng: u64,
    next_item: u32,
    active_ticket: Option<String>,
    battle: Option<battle::ActiveBattle>,
    last_battle: Option<battle::BattleReceipt>,
    full_unlock: bool,
    counters: Value,
}

struct Run<'a> {
    content: &'a Value,
    now: i64,
    current: Value,
    stable: Value,
    meta: RunMeta,
    write_back: bool,
}

impl Run<'_> {
    fn phase(&self) -> &str {
        let value = &self.current["status"]["cursor"]["state"];
        value.as_str().unwrap_or_else(|| match value.as_i64() {
            Some(1) => FIRST_RELIC,
            Some(2) => FIRST_SCENE,
            Some(3) => FIRST_RECRUIT,
            Some(4) => MOVE,
            Some(5) => SHOP,
            Some(6) => CHOICE,
            Some(7) => REWARD,
            Some(8) => BATTLE,
            Some(9) => IN_BATTLE,
            Some(10) => ENDED,
            _ => NONE,
        })
    }

    fn set_phase(&mut self, phase: &str) {
        self.current["status"]["cursor"]["state"] = json!(phase);
    }

    fn require(&self, phase: &str) -> RuleResult {
        RuleError::reject_if(self.phase() != phase, "当前探险阶段不能执行该操作")?;
        Ok(())
    }

    fn sample(&mut self, len: usize) -> usize {
        crate::random::index(&mut self.meta.rng, len)
    }

    fn choose<T>(&mut self, pool: Vec<T>, count: usize) -> Vec<T> {
        crate::activities::sample_without_replacement(pool, count, |n| self.sample(n)).collect()
    }
}

struct LegacyContent(RuleResult<Value>);

fn content(package: &Package) -> Arc<LegacyContent> {
    package.cached_projection(|| LegacyContent(parse_content(package)))
}

fn parse_content(package: &Package) -> RuleResult<Value> {
    let bytes = package
        .table("roguelike_table").and_then(|table| table.json()).or_internal("缺少 roguelike_table")?;
    let table: Value = dtnext_json::from_slice(bytes)
        .map_err(|err| RuleError::internal(format!("读取 roguelike_table：{err}")))?;
    for field in [
        "constTable",
        "itemTable",
        "stages",
        "zones",
        "choices",
        "modes",
        "endings",
    ] {
        if !table[field].is_object() {
            return Err(RuleError::internal(format!("roguelike_table 缺少 {field}")));
        }
    }
    Ok(table)
}

fn number(value: &Value) -> i64 {
    value.i64_or_zero()
}

fn inc(value: &mut Value, by: i64) {
    *value = json!(
        number(value)
            .saturating_add(by)
            .clamp(0, i64::from(i32::MAX))
    );
}

fn empty_current() -> Value {
    json!({
        "status":{"cursor":{"zoneIndex":0,"position":{"x":0,"y":0},"state":NONE}},
        "initialRewards":{"relic":{"items":[]},"scene":{"choices":{}},"recruit":{"items":[]}},
        "map":{"zones":{}},"inventory":{},"chars":{},"record":{"unlockRelic":[],"unlockMode":[]}
    })
}

fn empty_stable() -> Value {
    json!({"outBuff":{},"relic":{},"stages":{},"ending":{},"mode":{},"stats":{
        "enemy_kill":{},"gain_resource":{},"scene_count":{},"choice_count":{}
    }})
}

fn save_changed<'a>(
    state: &mut PlayerState,
    path: &mut Vec<&'a str>,
    old: &'a Value,
    next: &'a Value,
) -> RuleResult {
    if old == next {
        return Ok(());
    }
    if let (Some(old), Some(next)) = (old.as_object(), next.as_object()) {
        for key in old.keys() {
            if !next.contains_key(key) {
                path.push(key);
                state.remove_value_with_delta(path)?;
                path.pop();
            }
        }
        for (key, value) in next {
            path.push(key);
            save_changed(state, path, old.get(key).unwrap_or(&Value::Null), value)?;
            path.pop();
        }
    } else {
        state.set_value(path, next)?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let Some(config) = progress::Config::load(package) else { return Ok(()) };
    progress::refresh(state, &config, now)?;
    if let Some(current) = state.get(CURRENT) {
        if !config.playing(now) {
            save_changed(state, &mut CURRENT.to_vec(), &current, &empty_current())?;
            state.remove_value(META)?;
        }
    } else if config.playing(now) && config.entered(state, now) {
        state.set_value(CURRENT, empty_current())?;
        if !state.contains(STABLE) {
            state.set_value(STABLE, empty_stable())?;
        }
    }
    Ok(())
}

fn reward_config<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
    activity_id: &str,
) -> RuleResult<progress::Config<'a>> {
    let config = progress::Config::load(package).or_bad_request("当前内容包未提供灰蕈迷境活动")?;
    RuleError::reject_if(activity_id != ID || !config.rewarding(now), "灰蕈迷境活动未开放")?;
    progress::refresh(state, &config, now)?;
    Ok(config)
}

fn with_run<T>(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    activity_id: &str,
    apply: impl FnOnce(&mut Run<'_>, &mut PlayerState, &progress::Config<'_>) -> RuleResult<T>,
) -> RuleResult<T> {
    let state = player.state;
    let config = reward_config(state, package, now, activity_id)?;
    RuleError::reject_if(!config.playing(now) || !config.entered(state, now), "灰蕈迷境冒险未开放或前置关卡未通关")?;
    let table = content(package);
    let content = table.0.as_ref().map_err(Clone::clone)?;
    let prior = state.get(CURRENT).unwrap_or(Value::Null);
    let stable = state.get(STABLE).unwrap_or(Value::Null);
    let mut run = Run {
        content,
        write_back: true,
        now,
        current: prior
            .as_object()
            .map_or_else(empty_current, |_| prior.clone()),
        stable: stable
            .as_object()
            .map_or_else(empty_stable, |_| stable.clone()),
        meta: state
            .get(META)
            .map(serde_json::from_value)
            .transpose()
            .map_err(|err| RuleError::internal(format!("读取灰蕈迷境对局状态：{err}")))?
            .unwrap_or_default(),
    };
    if config.full_unlock(now) {
        run.meta.full_unlock = true;
    }
    let playing = !matches!(run.phase(), NONE | ENDED);
    let response = apply(&mut run, state, &config)?;
    if !run.write_back {
        return Ok(response);
    }
    if playing && matches!(run.phase(), NONE | ENDED) {
        state.set_i64(progress::LAST_TS, now)?;
    }
    save_changed(state, &mut CURRENT.to_vec(), &prior, &run.current)?;
    save_changed(state, &mut STABLE.to_vec(), &stable, &run.stable)?;
    if run.phase() == NONE {
        state.remove_value(META)?;
    } else {
        state.set_value(META, json!(run.meta))?;
    }
    Ok(response)
}

#[derive(Default)]
pub struct Updated {
    pub push_message: Option<Vec<Value>>,
}

pub struct Items<T = Value> {
    pub items: Vec<T>,
    pub push_message: Option<Vec<Value>>,
}

impl<T> Items<T> {
    fn new(items: Vec<T>) -> Self {
        Self { items, push_message: None }
    }
}

pub struct CreateGame {
    pub activity_id: String,
    pub mode: String,
}

pub fn create_game(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: CreateGame,
    nonce: String,
) -> RuleResult<Updated> {
    with_run(player, package, now, &command.activity_id, |run, state, config| {
        run.require(NONE)?;
        progress::check_cooldown(state, config, now)?;
        dungeon::create(run, &command.mode, &nonce, state.get_i64_or_zero(LAST_PASSED))?;
        state.remove_value(RECEIPT)?;
        Ok(Updated::default())
    })
}

pub struct GiveUpGame {
    pub activity_id: String,
}

pub fn give_up_game(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: GiveUpGame,
) -> RuleResult<Updated> {
    with_run(player, package, now, &command.activity_id, |run, state, _| {
        match run.phase() {
            IN_BATTLE => battle::abort(run)?,
            ENDED => return Err(RuleError::bad_request("请先结算已结束的探险")),
            NONE => {}
            _ => {
                state.set_i64(LAST_PASSED, number(&run.current["record"]["passedZone"]))?;
                run.current = empty_current();
                run.meta = RunMeta::default();
            }
        }
        Ok(Updated::default())
    })
}

pub struct FinishGame {
    pub activity_id: String,
}

pub struct Settlement {
    pub buff_token: i64,
    pub milestone_token: i64,
    pub unlock_relic_buff_token: i64,
    pub unlock_relic_milestone_token: i64,
    pub push_message: Option<Vec<Value>>,
}

// 存档回执缺少响应字段属于编码错误，沿用分片的 HTTP 500 响应体。
fn receipt_number(receipt: &Value, key: &str) -> serde_json::Result<i64> {
    receipt[key].as_i64().ok_or_else(|| {
        serde_json::Error::custom(format!("灰蕈迷境 requires an integer {key}"))
    })
}

impl Settlement {
    fn from_receipt(receipt: Value) -> serde_json::Result<Self> {
        Ok(Self {
            buff_token: receipt_number(&receipt, "buffToken")?,
            milestone_token: receipt_number(&receipt, "milestoneToken")?,
            unlock_relic_buff_token: receipt_number(&receipt, "unlockRelicBuffToken")?,
            unlock_relic_milestone_token: receipt_number(&receipt, "unlockRelicMilestoneToken")?,
            push_message: None,
        })
    }
}

pub fn finish_game(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: FinishGame,
) -> RuleResult<serde_json::Result<Settlement>> {
    with_run(player, package, now, &command.activity_id, |run, state, config| {
        if run.phase() == NONE {
            if let Some(receipt) = state.get(RECEIPT) {
                run.write_back = false;
                return Ok(receipt);
            }
        }
        run.require(ENDED)?;
        records::settle(run)?;
        let record = &run.current["record"];
        let unlocked = record["unlockRelic"].as_array().map_or(0, Vec::len) as i64;
        let receipt = progress::settle(state, config, number(&record["totalScore"]), unlocked, now)?;
        state.set_i64(LAST_PASSED, number(&record["passedZone"]))?;
        run.current = empty_current();
        run.meta = RunMeta::default();
        state.set_value(RECEIPT, &receipt)?;
        Ok(receipt)
    }).map(Settlement::from_receipt)
}

pub struct UpgradeOutBuff {
    pub activity_id: String,
    pub buff_id: String,
}

pub struct Upgraded {
    pub result: &'static str,
    pub push_message: Option<Vec<Value>>,
}

pub fn upgrade_out_buff(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: UpgradeOutBuff,
) -> RuleResult<Upgraded> {
    with_run(player, package, now, &command.activity_id, |run, state, config| {
        run.require(NONE)?;
        run.write_back = false;
        progress::upgrade(state, config, &command.buff_id)
    })
}

pub struct MilestoneReward {
    pub activity_id: String,
    pub mid: String,
}

pub fn milestone_reward(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: MilestoneReward,
) -> RuleResult<Items<crate::RewardBundle>> {
    let config = reward_config(player.state, package, now, &command.activity_id)?;
    progress::claim(player.state, package, now, &config, Some(&command.mid))
}

pub struct MilestoneRewardTryBest {
    pub activity_id: String,
}

pub fn milestone_reward_try_best(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: MilestoneRewardTryBest,
) -> RuleResult<Items<crate::RewardBundle>> {
    let config = reward_config(player.state, package, now, &command.activity_id)?;
    progress::claim(player.state, package, now, &config, None)
}

pub struct ChooseInitialRelic {
    pub select: String,
}

pub fn choose_initial_relic(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ChooseInitialRelic,
) -> RuleResult<Items> {
    with_run(player, package, now, ID, |run, _, _| {
        dungeon::initial_reward(run, FIRST_RELIC, "relic", &command.select)
    })
}

pub struct ChooseInitialScene {
    pub choice_id: String,
}

pub fn choose_initial_scene(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ChooseInitialScene,
) -> RuleResult<Items> {
    with_run(player, package, now, ID, |run, _, _| {
        dungeon::initial_scene(run, &command.choice_id)
    })
}

pub struct ChooseInitialRecruit {
    pub select: String,
}

pub fn choose_initial_recruit(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ChooseInitialRecruit,
) -> RuleResult<Items> {
    with_run(player, package, now, ID, |run, _, _| {
        dungeon::initial_reward(run, FIRST_RECRUIT, "recruit", &command.select)
    })
}

pub struct MoveTo {
    pub to: Position,
}

pub fn move_to(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: MoveTo,
) -> RuleResult<Updated> {
    with_run(player, package, now, ID, |run, _, _| {
        dungeon::move_to(run, command.to)
    })
}

pub struct FinishNode {}

pub fn finish_node(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    _: FinishNode,
) -> RuleResult<Updated> {
    with_run(player, package, now, ID, |run, _, _| dungeon::finish_node(run))
}

pub struct BuyGoods {
    pub select: Vec<String>,
}

pub fn buy_goods(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: BuyGoods,
) -> RuleResult<Items> {
    with_run(player, package, now, ID, |run, _, _| dungeon::buy(run, &command.select))
}

pub struct SelectReward {
    pub select: Value,
}

pub fn select_reward(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SelectReward,
) -> RuleResult<Items> {
    with_run(player, package, now, ID, |run, _, _| dungeon::select_reward(run, &command.select))
}

pub struct SelectChoice {
    pub choice: String,
}

pub fn select_choice(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SelectChoice,
) -> RuleResult<Items> {
    with_run(player, package, now, ID, |run, _, _| dungeon::select_choice(run, &command.choice))
}

pub struct ActivateTicket {
    pub ticket_index: String,
}

pub fn activate_ticket(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ActivateTicket,
) -> RuleResult<Updated> {
    with_run(player, package, now, ID, |run, state, _| {
        recruit::activate(run, state, package, &command.ticket_index)
    })
}

pub struct RecruitChar {
    pub ticket_index: String,
    pub inst_id: String,
}

pub struct Characters {
    pub chars: Vec<Value>,
    pub push_message: Option<Vec<Value>>,
}

pub fn recruit_char(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: RecruitChar,
) -> RuleResult<Characters> {
    with_run(player, package, now, ID, |run, state, _| {
        recruit::select(run, state, package, &command.ticket_index, &command.inst_id, false)
    })
}

pub struct UpgradeChar {
    pub ticket_index: String,
    pub inst_id: String,
}

pub fn upgrade_char(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: UpgradeChar,
) -> RuleResult<Characters> {
    with_run(player, package, now, ID, |run, state, _| {
        recruit::select(run, state, package, &command.ticket_index, &command.inst_id, true)
    })
}

pub struct BattleStart {
    pub to: Position,
    pub stage_id: String,
    pub squad: Value,
}

pub struct Started {
    pub result: i64,
    pub battle_id: String,
    pub chest_enemy: i64,
    pub push_message: Option<Vec<Value>>,
}

pub fn battle_start(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: BattleStart,
    nonce: String,
) -> RuleResult<Started> {
    with_run(player, package, now, ID, |run, state, _| {
        battle::start(
            run,
            package,
            command.to,
            &command.stage_id,
            &command.squad,
            &nonce,
            dtnext_rules_core::report::login_time_of(state),
        )
    })
}

pub struct BattleEnd {
    pub data: String,
    pub battle_data: Value,
    pub battle_log: Option<String>,
}

pub struct BattleResult {
    pub result: i64,
    pub ap_fail_return: i64,
    pub rewards: Value,
    pub unusual_rewards: Value,
    pub additional_rewards: Value,
    pub diamond_material_rewards: Value,
    pub furniture_rewards: Value,
    pub push_message: Option<Vec<Value>>,
}

impl BattleResult {
    fn from_receipt(mut receipt: Value) -> serde_json::Result<Self> {
        let result = receipt_number(&receipt, "result")?;
        let ap_fail_return = receipt_number(&receipt, "apFailReturn")?;
        let mut field = |key: &str| {
            receipt.get_mut(key).map(Value::take)
                .ok_or_else(|| serde_json::Error::custom(format!("灰蕈迷境响应缺少 {key}")))
        };
        Ok(Self {
            result,
            ap_fail_return,
            rewards: field("rewards")?,
            unusual_rewards: field("unusualRewards")?,
            additional_rewards: field("additionalRewards")?,
            diamond_material_rewards: field("diamondMaterialRewards")?,
            furniture_rewards: field("furnitureRewards")?,
            push_message: None,
        })
    }
}

pub fn battle_end(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: BattleEnd,
) -> RuleResult<serde_json::Result<BattleResult>> {
    with_run(player, package, now, ID, |run, _, _| {
        battle::end(run, &command.data, &command.battle_data, command.battle_log.as_deref())
    }).map(BattleResult::from_receipt)
}
