//! 首期集成战略使用独立于 rlv2 的局内状态与结算契约。

use std::sync::{Arc, Mutex, OnceLock};

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::RuleError;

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

#[derive(Debug)]
pub enum Command {
    Create {
        mode: String,
    },
    GiveUp,
    Finish,
    Upgrade {
        buff_id: String,
    },
    Claim {
        milestone_id: String,
    },
    ClaimAll,
    ChooseInitialRelic {
        select: String,
    },
    ChooseInitialScene {
        choice_id: String,
    },
    ChooseInitialRecruit {
        select: String,
    },
    MoveTo {
        x: i64,
        y: i64,
    },
    FinishNode,
    BuyGoods {
        select: Vec<String>,
    },
    SelectReward {
        select: Value,
    },
    SelectChoice {
        choice: String,
    },
    ActivateTicket {
        ticket_index: String,
    },
    RecruitChar {
        ticket_index: String,
        inst_id: String,
    },
    UpgradeChar {
        ticket_index: String,
        inst_id: String,
    },
    BattleStart {
        x: i64,
        y: i64,
        stage_id: String,
        squad: Value,
    },
    BattleEnd {
        data: String,
        battle_data: Value,
        battle_log: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
struct Position {
    x: i64,
    y: i64,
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

    fn require(&self, phase: &str) -> Result<(), RuleError> {
        if self.phase() != phase {
            return Err(RuleError::bad_request("当前探险阶段不能执行该操作"));
        }
        Ok(())
    }

    fn sample(&mut self, len: usize) -> usize {
        self.meta.rng = self.meta.rng.wrapping_add(0x9e3779b97f4a7c15);
        let mut hash = self.meta.rng;
        hash = (hash ^ (hash >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        hash = (hash ^ (hash >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((hash ^ (hash >> 31)) % len as u64) as usize
    }

    fn choose<T>(&mut self, mut pool: Vec<T>, count: usize) -> Vec<T> {
        (0..count.min(pool.len()))
            .map(|_| {
                let index = self.sample(pool.len());
                pool.swap_remove(index)
            })
            .collect()
    }
}

fn content(package: &Package) -> Result<Arc<Value>, RuleError> {
    type Tables = std::collections::BTreeMap<String, Arc<Value>>;
    static CACHE: OnceLock<Mutex<Tables>> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(Mutex::default)
        .lock()
        .map_err(|_| RuleError::internal("灰蕈迷境内容索引不可用"))?;
    if let Some(table) = cache.get(&package.content_hash) {
        return Ok(table.clone());
    }
    let bytes = package
        .tables
        .get("roguelike_table")
        .and_then(|table| table.json.as_deref())
        .ok_or_else(|| RuleError::internal("缺少 roguelike_table"))?;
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
    let table = Arc::new(table);
    cache.insert(package.content_hash.clone(), table.clone());
    Ok(table)
}

fn number(value: &Value) -> i64 {
    value.as_i64().unwrap_or_default()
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

fn save_changed(
    state: &mut PlayerState,
    path: &[&str],
    old: &Value,
    next: &Value,
) -> Result<(), RuleError> {
    if old == next {
        return Ok(());
    }
    if let (Some(old), Some(next)) = (old.as_object(), next.as_object()) {
        for key in old.keys() {
            if !next.contains_key(key) {
                let mut leaf = path.to_vec();
                leaf.push(key);
                state.remove_value_with_delta(&leaf)?;
            }
        }
        for (key, value) in next {
            let mut leaf = path.to_vec();
            leaf.push(key);
            save_changed(state, &leaf, old.get(key).unwrap_or(&Value::Null), value)?;
        }
    } else {
        state.set_value(path, next.clone())?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    progress::refresh(state, package, now)?;
    if let Some(current) = state.get(CURRENT) {
        if !progress::playing(package, now) {
            save_changed(state, CURRENT, &current, &empty_current())?;
            state.remove_value(META)?;
        }
    } else if progress::playing(package, now) && progress::entered(state, now) {
        state.set_value(CURRENT, empty_current())?;
        if !state.contains(STABLE) {
            state.set_value(STABLE, empty_stable())?;
        }
    }
    Ok(())
}

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    activity_id: &str,
    command: Command,
    nonce: &str,
) -> Result<Value, RuleError> {
    if activity_id != ID || !progress::rewarding(package, now) {
        return Err(RuleError::bad_request("灰蕈迷境活动未开放"));
    }
    progress::refresh(state, package, now)?;
    match command {
        Command::Claim { milestone_id } => {
            return progress::claim(state, package, now, Some(&milestone_id));
        }
        Command::ClaimAll => return progress::claim(state, package, now, None),
        _ => {}
    }
    if !progress::playing(package, now) || !progress::entered(state, now) {
        return Err(RuleError::bad_request("灰蕈迷境冒险未开放或前置关卡未通关"));
    }
    let table = content(package)?;
    let prior = state.get(CURRENT).unwrap_or(Value::Null);
    let stable = state.get(STABLE).unwrap_or(Value::Null);
    let mut run = Run {
        content: &table,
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
    if progress::full_unlock(now) {
        run.meta.full_unlock = true;
    }
    let response = match command {
        Command::Create { mode } => {
            run.require(NONE)?;
            dungeon::create(
                &mut run,
                &mode,
                nonce,
                state.get_i64(LAST_PASSED).unwrap_or_default(),
            )?;
            progress::start(state, now)?;
            state.remove_value(RECEIPT)?;
            json!({})
        }
        Command::GiveUp => {
            match run.phase() {
                IN_BATTLE => battle::abort(&mut run)?,
                ENDED => return Err(RuleError::bad_request("请先结算已结束的探险")),
                NONE => {}
                _ => {
                    state.set_i64(LAST_PASSED, number(&run.current["record"]["passedZone"]))?;
                    run.current = empty_current();
                    run.meta = RunMeta::default();
                }
            }
            json!({})
        }
        Command::Finish => {
            if run.phase() == NONE {
                if let Some(receipt) = state.get(RECEIPT) {
                    return Ok(receipt);
                }
            }
            run.require(ENDED)?;
            records::settle(&mut run)?;
            let record = &run.current["record"];
            let unlocked = record["unlockRelic"].as_array().map_or(0, Vec::len) as i64;
            let response = progress::settle(state, number(&record["totalScore"]), unlocked, now)?;
            state.set_i64(LAST_PASSED, number(&record["passedZone"]))?;
            run.current = empty_current();
            run.meta = RunMeta::default();
            state.set_value(RECEIPT, response.clone())?;
            response
        }
        Command::ChooseInitialRelic { select } => {
            dungeon::initial_reward(&mut run, FIRST_RELIC, "relic", &select)?
        }
        Command::ChooseInitialScene { choice_id } => dungeon::initial_scene(&mut run, &choice_id)?,
        Command::ChooseInitialRecruit { select } => {
            dungeon::initial_reward(&mut run, FIRST_RECRUIT, "recruit", &select)?
        }
        Command::MoveTo { x, y } => dungeon::move_to(&mut run, Position { x, y })?,
        Command::FinishNode => dungeon::finish_node(&mut run)?,
        Command::BuyGoods { select } => dungeon::buy(&mut run, &select)?,
        Command::SelectReward { select } => dungeon::select_reward(&mut run, &select)?,
        Command::SelectChoice { choice } => dungeon::select_choice(&mut run, &choice)?,
        Command::ActivateTicket { ticket_index } => {
            recruit::activate(&mut run, state, package, &ticket_index)?
        }
        Command::RecruitChar {
            ticket_index,
            inst_id,
        } => recruit::select(&mut run, state, package, &ticket_index, &inst_id, false)?,
        Command::UpgradeChar {
            ticket_index,
            inst_id,
        } => recruit::select(&mut run, state, package, &ticket_index, &inst_id, true)?,
        Command::BattleStart {
            x,
            y,
            stage_id,
            squad,
        } => battle::start(
            &mut run,
            package,
            Position { x, y },
            &stage_id,
            &squad,
            nonce,
            dtnext_rules_core::report::login_time_of(state),
        )?,
        Command::BattleEnd {
            data,
            battle_data,
            battle_log,
        } => battle::end(&mut run, &data, &battle_data, battle_log.as_deref())?,
        Command::Upgrade { buff_id } => {
            run.require(NONE)?;
            return progress::upgrade(state, &buff_id);
        }
        Command::Claim { .. } | Command::ClaimAll => unreachable!(),
    };
    save_changed(state, CURRENT, &prior, &run.current)?;
    save_changed(state, STABLE, &stable, &run.stable)?;
    if run.phase() == NONE {
        state.remove_value(META)?;
    } else {
        state.set_value(META, json!(run.meta))?;
    }
    Ok(response)
}
