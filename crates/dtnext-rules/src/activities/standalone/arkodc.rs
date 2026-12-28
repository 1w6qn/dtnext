//! 直到大地变成一颗酸橙及安洁莉娜的旅行小记。

mod activity;
mod content;
mod story;

pub(crate) use activity::{
    adjust_drops, entered, favor_bonus, on_stage_clear, record_campaign,
    stage_open, standard_stage, WALLET,
};
pub use activity::{rewarding, stage_belongs};

use crate::PlayerEdit;
use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::{stage_cleared, stage_state};
use dtnext_state::DungeonStageField;
use serde::{Deserialize, Serialize};
use crate::activities::shared::battle::{BattleSlot, Report};
use crate::activities::shared::stages;
use crate::ext::{ext_get_i64, ext_remove, ext_set_i64};
use crate::grant::grant_rewards_with_chars;
use content::{Activity, Actor, Content, Operation};

pub const ACTIVITY_ID: &str = "act53side";
const ACTIVITY_TYPE: &str = "TYPE_ACT53SIDE";
pub const MAIN_STAGE: &str = "main_01-10";
pub(crate) const SHOP_ID: &str = "shop_act53side";
const COIN_PATH: [&str; 4] = ["activity", ACTIVITY_TYPE, ACTIVITY_ID, "actCoin"];
const ROOT: &str = "arkodc";
const SLOT: BattleSlot<'static> = BattleSlot::new([ROOT, "pending"], [ROOT, "receipt"]);
const FIRST_BATTLE: &str = "act53side_sp01";
const SECOND_BATTLE: &str = "act53side_sp02";
pub const GUIDE_STORY_ID: &str = "activities/act53side/ark_odc_act53side_guide";

#[derive(Serialize, Deserialize)]
struct Battle {
    id: String,
    group_id: String,
    topic_id: String,
    stage_id: String,
    login_time: i64,
    started_at: i64,
    origins: Vec<BattleOrigin>,
}

#[derive(Serialize, Deserialize)]
struct BattleOrigin {
    actor_id: String,
    operation_id: String,
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if !rewarding(package, now) || !entered(state) {
        return Ok(());
    }
    let activity = some_or!(Activity::load(package, ACTIVITY_ID), return Ok(()));
    activity::initialize(state, package)?;
    if stage_cleared(state, &activity.entry_stage_id) {
        initialize_topic(state, &activity)?;
    }
    crate::activities::missions::refresh_arkodc_missions(state, package, now, &activity.id, &activity.topic_id)?;
    Ok(())
}

fn initialize_topic(state: &mut PlayerState, activity: &Activity) -> RuleResult {
    for (field, value) in [
        ("varSeqs", json!({})),
        ("rewards", json!({})),
        ("position", Value::Null),
    ] {
        let path = [ROOT, "topics", &activity.topic_id, field];
        if state.get(&path).is_none() {
            state.set_value(&path, value)?;
        }
    }
    for stage in &activity.battle_stage_ids {
        let path = [ROOT, &activity.topic_id, "best", stage];
        if let Some(rank) = ext_get_i64(state, &path) {
            let progress = ["dungeon", "stages", stage, "state"];
            if rank > state.get_i64_or_zero(&progress) {
                let mut entry = state.dungeon_stage_entry_with_defaults(stage)?;
                entry.set(DungeonStageField::State, rank);
                state.put_dungeon_stage_entry(entry)?;
            }
            ext_remove(state, &path)?;
        }
    }
    Ok(())
}

fn open(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
    topic_id: &str,
) -> RuleResult<Activity> {
    let activity = Activity::load(package, group_id)
        .filter(|activity| activity.id == ACTIVITY_ID && activity.topic_id == topic_id)
        .or_bad_request("未知的旅行小记活动或主题")?;
    if !(activity.start_ts..=activity.end_ts).contains(&now)
        || !entered(state)
        || !stage_cleared(state, &activity.entry_stage_id)
    {
        return Err(RuleError::bad_request("旅行小记尚未开放"));
    }
    initialize_topic(state, &activity)?;
    Ok(activity)
}

fn content(package: &Package, topic: &str) -> RuleResult<Content> {
    Content::load(package, topic).or_internal("旅行小记内容不可用")
}

pub struct ArkOdcSavePosition {
    pub group_id: String,
    pub topic_id: String,
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

pub fn ark_odc_save_position(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ArkOdcSavePosition,
) -> RuleResult {
    let state = player.state;
    let topic_id = command.topic_id.as_str();
    let position = [command.x, command.y, command.z];
    open(state, package, now, &command.group_id, topic_id)?;
    RuleError::reject_if(position.iter().any(|value| !(*value as f32).is_finite()), "旅行小记坐标无效")?;
    let [x, y, z] = position;
    state.set_value(
        &[ROOT, "topics", topic_id, "position"],
        json!({ "x": x, "y": y, "z": z }),
    )?;
    Ok(())
}

fn variable(state: &mut PlayerState, topic_id: &str, key: &str) -> i64 {
    state.get_i64_or_zero(&[ROOT, "topics", topic_id, "varSeqs", key])
}

fn has_reward(state: &mut PlayerState, topic_id: &str, id: &str) -> bool {
    state.get_i64_or_zero(&[ROOT, "topics", topic_id, "rewards", id])
        > 0
}

fn visible(state: &mut PlayerState, topic_id: &str, actor: &Actor) -> bool {
    actor.conditions.iter().all(|condition| {
        if !matches!(
            condition.kind.as_str(),
            "VARSEQ" | "ARKODC_REWARD" | "STAGE"
        ) {
            return false;
        }
        let total = condition.keys.iter().fold(0i64, |total, key| {
            let value = match condition.kind.as_str() {
                "VARSEQ" => variable(state, topic_id, key),
                "ARKODC_REWARD" => i64::from(has_reward(state, topic_id, key)),
                _ => stage_state(state, key),
            };
            total.saturating_add(value)
        });
        condition.matches(total)
    })
}

fn operations(actor: &Actor) -> impl Iterator<Item = &Operation> {
    actor.operations.values().flatten()
}

fn set_variables(
    state: &mut PlayerState,
    topic_id: &str,
    content: &Content,
    values: &[(&str, i64)],
) -> RuleResult {
    if let Some((key, _)) = values
        .iter()
        .find(|(key, _)| !content.variables.contains(*key))
    {
        return Err(RuleError::internal(format!("旅行小记缺少场景变量 {key}")));
    }
    for (key, value) in values {
        state.set_i64(&[ROOT, "topics", topic_id, "varSeqs", key], *value)?;
    }
    Ok(())
}

pub struct ArkOdcTriggerInteraction {
    pub group_id: String,
    pub topic_id: String,
    pub operation_id: Option<String>,
    pub actor_id: Option<String>,
    pub avg_id: Option<String>,
    pub award_id: Option<String>,
}

pub struct InteractionRewards {
    pub items: Vec<Value>,
}

pub fn ark_odc_trigger_interaction(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ArkOdcTriggerInteraction,
) -> RuleResult<InteractionRewards> {
    let state = player.state;
    let group_id = command.group_id.as_str();
    let topic_id = command.topic_id.as_str();
    let operation_id = command.operation_id.as_deref().unwrap_or_default();
    let actor_id = command.actor_id.as_deref().unwrap_or_default();
    let avg_id = command.avg_id.as_deref().filter(|id| !id.is_empty());
    let award_id = command.award_id.as_deref().filter(|id| !id.is_empty());
    open(state, package, now, group_id, topic_id)?;
    let content = content(package, topic_id)?;
    let actor = content
        .actors
        .get(actor_id).or_bad_request("未知的旅行小记场景角色")?;
    let (template, param_key, param) = match (avg_id, award_id) {
        (Some(avg), None) => ("SubmitArkodcAVG", "avgId", avg),
        (None, Some(award)) => ("ReceiveArkodcAward", "awardId", award),
        _ => return Err(RuleError::bad_request("旅行小记互动类型无效")),
    };
    if !operations(actor).any(|operation| {
        operation.id.as_deref() == Some(operation_id)
            && operation.template == template
            && operation.params.get(param_key).map(String::as_str) == Some(param)
    }) {
        return Err(RuleError::bad_request("旅行小记互动与场景配置不匹配"));
    }

    let effects = story::interaction_effects(actor_id).or_internal("缺少旅行小记互动规则")?;
    let claimed = award_id.is_some_and(|award| has_reward(state, topic_id, award));
    if !visible(state, topic_id, actor) {
        let effects_applied = effects
            .iter()
            .all(|(key, value)| variable(state, topic_id, key) >= *value);
        if claimed || (award_id.is_none() && effects_applied) {
            return Ok(InteractionRewards { items: Vec::new() });
        }
        return Err(RuleError::bad_request("旅行小记互动条件未满足"));
    }
    if let Some(stage) = story::reward_stage(actor_id) {
        RuleError::reject_if(stage_state(state, stage) < 3, "物资箱需三星通关对应的剧情作战")?;
    }
    let rewards = award_id
        .map(|award| {
            content
                .rewards
                .get(award).or_internal("旅行小记奖励组缺失")
        })
        .transpose()?;
    set_variables(state, topic_id, &content, effects)?;
    let items = match (award_id, rewards) {
        (Some(award), Some(rewards)) if !claimed => {
            let items = grant_rewards_with_chars(state, package, now, rewards)?.reward_items;
            state.set_i64(&[ROOT, "topics", topic_id, "rewards", award], 1)?;
            crate::activities::missions::refresh_arkodc_missions(state, package, now, group_id, topic_id)?;
            items
        }
        _ => Vec::new(),
    };
    let medals = settle_activity_medals(state, package, now, ActivityScope::ArkOdc(topic_id))?;
    crate::system_push::enqueue_medals(state, medals)?;
    Ok(InteractionRewards { items })
}

pub struct ArkOdcRestart {
    pub group_id: String,
    pub topic_id: String,
}

pub fn ark_odc_restart(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ArkOdcRestart,
) -> RuleResult {
    let state = player.state;
    let topic_id = command.topic_id.as_str();
    open(state, package, now, &command.group_id, topic_id)?;
    let content = content(package, topic_id)?;
    if !content.reset_ids.iter().any(|id| {
        content
            .actors
            .get(id)
            .is_some_and(|actor| visible(state, topic_id, actor))
    }) {
        return Err(RuleError::bad_request("完成全部故事后才能重置旅行小记"));
    }
    let path = [ROOT, "topics", topic_id, "varSeqs"];
    if let Some(Value::Object(variables)) = state.get(&path) {
        for key in variables.keys() {
            state.remove_value_with_delta(&[ROOT, "topics", topic_id, "varSeqs", key])?;
        }
    }
    state.set_value(&[ROOT, "topics", topic_id, "position"], Value::Null)?;
    state.remove_value_with_delta(&["status", "flags", GUIDE_STORY_ID])?;
    ext_remove(state, &[ROOT, "pending"])?;
    ext_remove(state, &[ROOT, "receipt"])?;
    Ok(())
}

pub fn finish_guide(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    let activity = Activity::load(package, ACTIVITY_ID).or_internal("旅行小记活动内容不可用")?;
    let topic_id = &activity.topic_id;
    open(state, package, now, ACTIVITY_ID, topic_id)?;
    if variable(state, topic_id, "bool_end_guide_done") > 0 {
        return Ok(());
    }
    let content = content(package, topic_id)?;
    let tutorial = content
        .actors
        .get("logic_game_end_p1").or_internal("旅行小记教程配置缺失")?;
    RuleError::reject_if(!visible(state, topic_id, tutorial), "旅行小记教程尚未解锁")?;
    set_variables(state, topic_id, &content, &[("bool_end_guide_done", 1)])
}

pub struct ArkOdcBattleStart {
    pub group_id: String,
    pub topic_id: String,
    pub stage_id: String,
}

#[derive(Default)]
pub struct BattleStarted {
    pub result: i64,
    pub battle_id: String,
    pub is_ap_protect: bool,
    pub ap_fail_return: i64,
    pub notify_power_score_not_enough_if_failed: bool,
    pub in_ap_protect_period: bool,
}

pub fn ark_odc_battle_start(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ArkOdcBattleStart,
    uid: &str,
) -> RuleResult<BattleStarted> {
    let state = player.state;
    let group_id = command.group_id.as_str();
    let topic_id = command.topic_id.as_str();
    let stage_id = command.stage_id.as_str();
    let activity = open(state, package, now, group_id, topic_id)?;
    RuleError::reject_if(!activity.battle_stage_ids.iter().any(|id| id == stage_id), "未知的旅行小记战斗关卡")?;
    let content = content(package, topic_id)?;
    let mut origins = Vec::new();
    for (actor_id, actor) in &content.actors {
        if actor_id == "board_p1"
            && !story::replay_condition(stage_id)
                .is_some_and(|(key, min)| variable(state, topic_id, key) >= min)
        {
            continue;
        }
        for operation in operations(actor).filter(|operation| {
            operation.template == "StartArkodcBattle"
                && operation.params.get("stageId").map(String::as_str) == Some(stage_id)
        }) {
            if visible(state, topic_id, actor) {
                origins.push(BattleOrigin {
                    actor_id: actor_id.clone(),
                    operation_id: operation.id.clone().unwrap_or_default(),
                });
            }
        }
    }
    RuleError::reject_if(origins.is_empty(), "旅行小记战斗尚未解锁")?;
    let sequence = ext_get_i64(state, &[ROOT, "sequence"])
        .unwrap_or(0).checked_add(1).or_internal("旅行小记战斗序号已耗尽")?;
    let mut hasher = DefaultHasher::new();
    (ROOT, uid, topic_id, now, sequence).hash(&mut hasher);
    let low = hasher.finish();
    let serial = sequence as u64;
    let id = format!(
        "{:08x}-{:04x}-{:04x}-{:04x}-{:012x}",
        serial >> 28 & 0xffff_ffff,
        serial >> 12 & 0xffff,
        serial & 0x0fff | 0x4000,
        low >> 48 & 0x3fff | 0x8000,
        low & 0xffff_ffff_ffff,
    );
    let battle = Battle {
        id: id.clone(),
        group_id: group_id.to_owned(),
        topic_id: topic_id.to_owned(),
        stage_id: stage_id.to_owned(),
        login_time: dtnext_rules_core::report::login_time_of(state),
        started_at: now,
        origins,
    };
    stages::record_start(state, stage_id)?;
    SLOT.start(state, &battle)?;
    ext_set_i64(state, &[ROOT, "sequence"], sequence)?;
    Ok(BattleStarted { battle_id: id, ..BattleStarted::default() })
}

fn battle_origin<'a>(battle: &'a Battle, actor: &str, operation: &str) -> Option<&'a BattleOrigin> {
    battle.origins.iter().find(|origin| {
        (origin.actor_id == actor || (actor.is_empty() && origin.actor_id == "board_p1"))
            && origin.operation_id == operation
    })
}

pub struct ArkOdcBattleFinish {
    pub data: String,
    pub battle_data: Value,
    pub operation_id: String,
    pub actor_id: String,
}

#[derive(Default)]
pub struct BattleResult {
    pub result: i64,
    pub ap_fail_return: i64,
    pub exp_scale: f64,
    pub gold_scale: f64,
    pub item_return: &'static [Value],
    pub rewards: &'static [Value],
    pub first_rewards: &'static [Value],
    pub unlock_stages: &'static [Value],
    pub unusual_rewards: &'static [Value],
    pub override_rewards: &'static [Value],
    pub additional_rewards: &'static [Value],
    pub diamond_material_rewards: &'static [Value],
    pub furniture_rewards: &'static [Value],
    pub pry_result: &'static [Value],
    pub alert: &'static [Value],
    pub suggest_friend: bool,
}

impl BattleResult {
    fn settled() -> Self {
        Self { exp_scale: 1.2, gold_scale: 1.2, ..Self::default() }
    }
}

pub fn ark_odc_battle_finish(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: ArkOdcBattleFinish,
) -> RuleResult<BattleResult> {
    let state = player.state;
    let operation_id = command.operation_id.as_str();
    let actor_id = command.actor_id.as_str();
    if command.battle_data.field_str("isCheat")
        .is_some_and(|flag| !flag.is_empty() && flag != "0")
    {
        return Err(RuleError::bad_request("旅行小记战报校验失败"));
    }
    let (battle, report) = match SLOT.resolve(
        state,
        |b: &Battle| dtnext_rules_core::report::match_stage_report(&command.data, b.login_time, &b.id, &b.stage_id),
        |battle| {
            battle_origin(&battle, actor_id, operation_id)?;
            Some((battle, BattleResult::settled()))
        },
    )? {
        Report::Pending(battle, report) => (battle, report),
        Report::Retry(result) => return result.or_bad_request("旅行小记战报与待结算对局不匹配"),
    };
    let activity = Activity::load(package, &battle.group_id)
        .filter(|activity| activity.topic_id == battle.topic_id).or_internal("旅行小记战斗内容不可用")?;
    RuleError::reject_if(now < battle.started_at || now > activity.reward_end_ts, "旅行小记战斗结算已结束")?;
    let origin = battle_origin(&battle, actor_id, operation_id)
        .or_bad_request("旅行小记战报与场景操作不匹配")?;
    let rank = report.field_i64("completeState")
        .filter(|rank| (1..=3).contains(rank)).or_bad_request("旅行小记战报缺少结算评级")?;
    let aborted = ["interrupt", "giveUp"].into_iter().any(|key| {
        report.get(key).is_some_and(|flag| {
            flag.as_bool() == Some(true) || flag.as_i64().is_some_and(|value| value != 0)
        })
    });
    if !aborted {
        initialize_topic(state, &activity)?;
        stages::record_result(state, &battle.stage_id, rank)?;
        if let Some(effect) = story::battle_effect(&origin.actor_id, rank) {
            let (key, before, after) = effect;
            if variable(state, &battle.topic_id, key) == before {
                let content = content(package, &battle.topic_id)?;
                set_variables(state, &battle.topic_id, &content, &[(key, after)])?;
            }
        }
    }
    SLOT.settle(state, battle)?;
    Ok(BattleResult::settled())
}
