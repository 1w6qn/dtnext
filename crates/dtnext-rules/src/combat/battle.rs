use std::collections::BTreeSet;
use dtnext_rules_core::prelude::*;
use dtnext_state::DungeonStageField;
use super::stage_progress;
pub(crate) use dtnext_rules_core::stage::stage_conditions_satisfied;
pub use dtnext_rules_core::stage::{paradox_meta, resolve_stage, UNLOCK_RANK_ENUM};
pub use dtnext_rules_core::squad::squad_char_stats;
use crate::act32side;
use crate::act3d0::battle as obsidian;
use crate::ext::{ext_get, ext_set, EXT};
use crate::grant::grant_rewards;

mod admission;
use admission::stage;
mod finish;
use finish::battle_finish_checked;
mod start;
mod replays;
use replays::replay;
pub use crate::activities::shared::stages::stage_not_open_yet;
pub(crate) use crate::activities::shared::stages::{
    resolve_player_stage_at, resolve_stage_at, stage_record_at,
};
use stage::stage_start_cond;
pub use start::{
    BattleStartOptions, battle_start, campaign_battle_start,
    paradox_battle_start, six_star_battle_start,
};
pub(crate) use start::start_interlock;
use start::{ApMode, battle_fee, quest_start};
pub(crate) use replay::retire_replay;
pub use replay::{BATTLE_REPLAYS, LAST_BATTLE, load_battle_replay, replay_stage_for_battle, save_battle_replay};

pub(crate) mod activity;
pub mod continuous;

use admission::policy;
use admission::compatibility;

struct CompleteGainBonus(Option<f64>);

pub(super) fn complete_gain_bonus(package: &Package) -> RuleResult<f64> {
    package.cached_projection(|| {
        let value = dtnext_rules_core::gamedata::root(package)
            .and_then(|row| row.f32("CompleteGainBonus"))
            .filter(|value| value.is_finite() && *value > 0.0)
            // Preserve the authored f32's shortest decimal in the wider wire number.
            .and_then(|value| value.to_string().parse::<f64>().ok());
        CompleteGainBonus(value)
    }).0.or_bad_request("当前原包缺少三星作战基础结算倍率（CompleteGainBonus）")
}
pub use policy::battle_policy_diagnostics;
pub mod drop_patterns;
pub use replays::archive;
pub mod journey;

pub use obsidian::{BattleEdition as ObsidianEdition, BattleEntry as ObsidianBattleEntry};

pub use dtnext_rules_core::stage::{STAGE_TABLE, STAGES_CONTAINER};
pub use dtnext_rules_core::reward::ITEM_TYPE_ENUM;
pub const STAGE_START_CONDS_CONTAINER: &str = "StageStartConds";
pub const AP_PROTECT_ZONE_CONTAINER: &str = "ApProtectZoneInfo";
// 为保留历史活动的可玩性，StageValidInfo 仅拦截尚未开放的关卡。
pub use dtnext_rules_core::stage::STAGE_VALID_INFO_CONTAINER;
pub use dtnext_rules_core::character::GAME_DATA_TABLE;
pub use dtnext_rules_core::character::{PLAYER_EXP_MAP, PLAYER_AP_MAP};
/// 干员密录表（悖论模拟 mem_ 关卡不在 stage_table，只在这里收录）。
pub use dtnext_rules_core::tables::{HANDBOOK_TABLE, HANDBOOK_STAGE_CONTAINER};
pub use dtnext_rules_core::tables::DATA_UNLOCK_TYPE_ENUM;
pub use dtnext_rules_core::stage::DUNGEON;
pub use dtnext_rules_core::ext::PENDING_BATTLE;
pub use dtnext_rules_core::item::{GOLD_ID, GOLD_TYPE};
pub const CAMPAIGN_DIAMOND_ID: &str = "4003";
pub const CAMPAIGN_DIAMOND_TYPE: &str = "DIAMOND_SHD";
pub use dtnext_rules_core::stage::{COMPLETE_STATE, FAIL_STATE, ParadoxMeta, StageDropEntry, StandardBattleStage};
pub(crate) use dtnext_rules_core::random::seeded_stage_drop;

#[derive(Debug, Clone, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct StandardBattleStartOutcome {
    pub result: i64,
    pub stage_id: String,
    pub battle_id: String,
    pub ap_charged: i64,
    pub practice_cost: i64,
    pub login_time: i64,
    pub ap_fail_return: i64,
    pub is_ap_protect: i64,
    pub in_ap_protect_period: bool,
    pub notify_power_score_not_enough_if_failed: bool,
    pub obsidian_entry: Option<ObsidianBattleEntry>,
}

impl StandardBattleStartOutcome {
    pub(crate) fn rejected() -> Self {
        Self { result: 1, ..Self::default() }
    }
}

/// 仅随本次候选态交给分片，不进入客户端响应或连续代理的累计奖励。
#[derive(Debug, Clone, Default)]
pub struct BattleEvidence {
    pub rules: Vec<&'static str>,
    pub runs: i64,
    pub ap_spent: Option<i64>,
    pub trial_points: Option<crate::RewardBundle>,
}

impl BattleEvidence {
    fn hit(&mut self, rule: &'static str) {
        if !self.rules.contains(&rule) {
            self.rules.push(rule);
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct StandardBattleFinishOutcome {
    pub evidence: BattleEvidence,
    pub act24side: crate::act24side::BattleRewards,
    pub interlock: crate::multiplayer::interlock::TrialDrops,
    pub act36side_entered: bool,
    pub act36side_unlock: crate::act36side::HandbookUnlock,
    pub trap_unlocks: Vec<act32side::TrapUnlock>,
    pub snow_trap_unlocks: Vec<act32side::TrapUnlock>,
    pub applied: bool,
    pub year5_settled: bool,
    pub fifth_anniv_settled: bool,
    pub result: i64,
    pub stage_id: Option<String>,
    pub complete_state: i64,
    pub is_practice: bool,
    pub campaign: bool,
    pub ap_fail_return: i64,
    pub item_return: Option<RewardBundle>,
    pub exp_scale: f64,
    pub gold_scale: f64,
    pub exp_gain: i64,
    pub gold_gain: i64,
    pub first_clear: bool,
    pub state_after: i64,
    pub complete_times_delta: i64,
    pub no_cost_cnt: Option<i64>,
    pub first_rewards: Vec<RewardBundle>,
    pub drop_coverage: Option<drop_patterns::DropCoverage>,
    pub drop_rewards: Vec<RewardBundle>,
    pub unusual_rewards: Vec<RewardBundle>,
    pub additional_rewards: Vec<RewardBundle>,
    pub furniture_rewards: Vec<RewardBundle>,
    pub rewards: Vec<RewardBundle>,
    pub favor_gain: i64,
    pub mainline_bp: bool,
    pub main_buff: bool,
    pub mainss: bool,
    pub kills: i64,
    pub campaign_gained: i64,
    pub campaign_fee_before: i64,
    pub campaign_fee_after: i64,
    pub campaign_kind: Option<i64>,
    pub enemies: Vec<String>,
    pub write_dex: bool,
    pub squad: Value,
    pub medals: Vec<String>,
    pub equip_missions: Vec<crate::equipment_mission::EquipMissionAdvance>,
    pub unlock_stages: Vec<String>,
    pub carving_unlock: Option<String>,
    pub informant_unlock: Option<String>,
    pub firework_unlocks: crate::act38side::Unlocks,
    pub activity_push: Vec<Value>,
    pub newspaper_unlocks: crate::act55side::Unlocks,
    pub tarot: crate::act54side::Update,
    pub story_collection: bool,
    pub act45side_push: Vec<Value>,
    pub arkodc_push: Option<Value>,
    pub tuning_unlock: Option<String>,
    pub six_star_gain: i64,
    pub six_star_extra: Option<Value>,
    pub assist_friend: bool,
    pub is_replay: bool,
    pub auto_replay_cancelled: bool,
    pub changed: bool,
}

impl StandardBattleFinishOutcome {
    pub fn rejected() -> Self {
        Self { result: 1, ..Self::default() }
    }

    fn record_incomplete_stage(
        &mut self,
        state: &mut PlayerState,
        stage: &str,
        use_no_cost: bool,
    ) -> RuleResult {
        let mut entry = state.dungeon_stage_entry_with_defaults(stage)?;
        if entry.get(DungeonStageField::State) == 0 {
            entry.set(DungeonStageField::State, FAIL_STATE);
        }
        self.state_after = entry.get(DungeonStageField::State);
        let no_cost = entry.get(DungeonStageField::NoCostCount);
        if use_no_cost && no_cost > 0 {
            entry.set(DungeonStageField::NoCostCount, no_cost - 1);
            self.no_cost_cnt = Some(no_cost - 1);
        }
        state.put_dungeon_stage_entry(entry)?;
        self.changed = true;
        Ok(())
    }
}

pub struct StartWrites<'a> {
    pub stage_id: &'a str,
    pub battle_id: &'a str,
    pub is_practice: bool,
    pub ap_charged: i64,
    pub ap_fail_return: i64,
    pub practice_cost: i64,
    pub login_time: i64,
    pub squad: &'a Value,
    pub ts: i64,
    pub assist_friend: Option<&'a str>,
    pub is_replay: bool,
    pub obsidian_entry: Option<ObsidianBattleEntry>,
    pub escort_task: Option<&'a str>,
}

// 预设编队可省略，null 保留槽位。重复干员会导致出战信赖重复累计。
fn standard_squad_valid(state: &mut PlayerState, squad: &Value, predefined: bool) -> bool {
    if squad.is_null() {
        return predefined;
    }
    let model = some_or!(squad.as_object(), return false);
    for field in ["squadId", "name"] {
        if model
            .get(field)
            .is_some_and(|value| !value.is_null() && !value.is_string())
        {
            return false;
        }
    }
    let slots = match model.get("slots") {
        None | Some(Value::Null) => return predefined,
        Some(slots) => slots,
    };
    let Ok(slots) = dtnext_rules_core::squad::parse_slots(slots) else {
        return false;
    };
    let mut instances = BTreeSet::new();
    for slot in slots.into_iter().flatten() {
        let inst = slot.char_inst_id;
        if inst <= 0
            || !instances.insert(inst)
            || !state.contains(&["troop", "chars", &inst.to_string()])
        {
            return false;
        }
    }
    predefined || !instances.is_empty()
}

pub(crate) fn grant_player_exp(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    amount: i64,
) -> RuleResult {
    if amount <= 0 { return Ok(()); }
    let authored = dtnext_rules_core::gamedata::player_levels(package);
    let curve = authored.as_ref().as_ref().or_internal("内容包缺少有效的博士等级和理智曲线")?;
    let previous_level = state.get_i64(&["status", "level"]).unwrap_or(1).max(1);
    if previous_level > curve.max() { return Ok(()); }
    let saved_exp = state.get_i64_or_zero(&["status", "exp"]).max(0);
    let mut level = previous_level;
    let mut exp = saved_exp.saturating_add(amount);
    while level < curve.max() {
        let need = curve.exp_to_next(level).or_internal("内容包缺少有效的博士经验曲线")?;
        if exp < need { break; }
        exp -= need;
        level += 1;
    }
    if level == curve.max() {
        let saved_at_cap = if previous_level == level { saved_exp } else { 0 };
        exp = curve.terminal_exp().map_or(saved_at_cap, |cap| exp.min(cap).max(saved_at_cap));
    }

    if level != previous_level {
        let max_ap = curve.ap(level).or_internal("新博士等级没有对应的理智上限")?;
        let available = dtnext_rules_core::item::current_ap(state, Some(package), now);
        if available < max_ap {
            dtnext_rules_core::item::grant_ap(state, Some(package), now, max_ap - available)?;
        }
        state.set_i64(&["status", "maxAp"], max_ap)?;
        state.set_i64(&["status", "level"], level)?;
    }
    state.set_i64(&["status", "exp"], exp)?;
    Ok(())
}

/// 悖论结算不能消费普通关卡的开战凭证。
pub fn paradox_battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    data: &str,
) -> RuleResult<StandardBattleFinishOutcome> {
    let stage_id = ext_get(state, &["battle", PENDING_BATTLE, "stageId"]);
    if !stage_id.as_ref().and_then(Value::as_str)
        .is_some_and(|id| package.and_then(|p| paradox_meta(p, id)).is_some())
    {
        return Ok(StandardBattleFinishOutcome::rejected());
    }
    battle_finish(state, package, now, data, None, None)
}

pub fn battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    data: &str,
    battle_data: Option<&Value>,
    drop_patterns: Option<&drop_patterns::DropPatterns>,
) -> RuleResult<StandardBattleFinishOutcome> {
    battle_finish_checked(state, package, now, false, battle_data, drop_patterns, &|login_time| {
        decode_finish_report(data, login_time)
    })
}

// 异类凭证不能被剿灭结算消耗。
pub fn campaign_battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    data: &str,
) -> RuleResult<StandardBattleFinishOutcome> {
    campaign_finish_with_decoder(state, package, now, &|login_time| {
        decode_finish_report(data, login_time)
    })
}

fn decode_finish_report(data: &str, login_time: i64) -> RuleResult<Value> {
    dtnext_rules_core::report::decrypt_battle_data(data, login_time)
        .map_err(|_| RuleError::bad_request("战斗数据解密失败：载荷格式非法"))
}

fn campaign_finish_with_decoder(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    decode: &dyn Fn(i64) -> RuleResult<Value>,
) -> RuleResult<StandardBattleFinishOutcome> {
    let mut draft = state.fork();
    let outcome = battle_finish_checked(&mut draft, package, now, true, None, None, decode)?;
    if outcome.applied {
        // 更新前已开战的凭证也可能带悬空的旧录像标记。
        if !outcome.is_practice {
            if let Some(stage_id) = outcome.stage_id.as_deref() {
                replay::clear_missing_replay_flag(&mut draft, stage_id)?;
            }
        }
        *state = draft;
    }
    Ok(outcome)
}
