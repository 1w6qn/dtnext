mod battle;
mod content;
pub(crate) mod economy;

use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use crate::PlayerEdit;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use crate::activities::shared::sidestory::stage_cleared as stage_clear;
use crate::grant::{grant_activity_potential, grant_rewards_with_chars};
use content::{Content, Gain, Logic, Ring, Task, TaskKind, Unlock};

pub(in crate::activities) use battle::STAGES;
pub(crate) use battle::{
    complete_escort, escort_stage, escort_task, on_public_stage_clear,
};

pub(crate) const ORIGINAL: &str = "act21side";
pub(crate) const RERUN: &str = "act21sre";
const RETRO: &str = "permanent_sidestory_17_Il_Siracusano";
const MAP: &str = "siracusaMap";
const ENTRY_STAGE: &str = "main_01-10";

const DOING: i64 = 1;
const DONE: i64 = 2;
const CLAIMED: i64 = 3;

pub(crate) fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    crate::activities::shared::window::edition_at(package, now, reward_period, [RERUN, ORIGINAL])
}

pub use battle::stage_belongs;

fn retro_available(package: &Package, now: i64) -> bool {
    crate::activities::shared::sidestory::archive_open(package, RETRO, now)
}

fn retro_unlocked(state: &mut PlayerState) -> bool {
    crate::activities::shared::sidestory::archive_unlocked(state, RETRO)
}

fn context(state: &mut PlayerState, package: &Package, now: i64) -> Option<&'static str> {
    if !stage_clear(state, ENTRY_STAGE) {
        return None;
    }
    edition_at(package, now, true)
        .or_else(|| (retro_available(package, now) && retro_unlocked(state)).then_some(RETRO))
}

fn task_path<'a>(card: &'a str, ring: &'a str, task: &'a str, field: &'a str) -> [&'a str; 8] {
    [MAP, "card", card, "taskRing", ring, "task", task, field]
}

fn task_status(state: &mut PlayerState, card: &str, ring: &str, task: &str) -> i64 {
    state.get_i64_or_zero(&[MAP, "card", card, "taskRing", ring, "task", task, "state"])
}

fn ring_status(state: &mut PlayerState, card: &str, ring: &str) -> i64 {
    state.get_i64_or_zero(&[MAP, "card", card, "taskRing", ring, "state"])
}

fn task_done(state: &mut PlayerState, data: &Content<'_>, id: &str) -> bool {
    data.tasks
        .get(id)
        .is_some_and(|task| task_status(state, data.rings[task.ring].card, task.ring, id) == DONE)
}

fn area_prerequisite(state: &mut PlayerState, data: &Content<'_>, task: &Task<'_>) -> bool {
    data.points
        .get(task.point)
        .and_then(|area| data.areas.get(area))
        .is_none_or(|area| {
            area.unlock == Unlock::Task || area.stage.is_none_or(|stage| stage_clear(state, stage))
        })
}

fn unlock_area(state: &mut PlayerState, area: &str) -> RuleResult {
    let path = [MAP, "area", area];
    if state.get_i64_or_zero(&path) == 0 {
        state.set_i64(&path, 1)?;
        crate::system_push::enqueue(state, "siracusaMapAreaUnlock", json!({"areaId":area}))?;
    }
    Ok(())
}

fn sync_card(
    state: &mut PlayerState,
    data: &Content<'_>,
    card_id: &str,
    card: &content::Card<'_>,
) -> RuleResult {
    let card_path = [MAP, "card", card_id, "state"];
    let status = state.get_i64_or_zero(&card_path);
    if status == 0 {
        let unlocked = !card.params.is_empty()
            && card.params.iter().all(|id| match card.gain {
                Gain::Stage => stage_clear(state, id),
                Gain::Task => task_done(state, data, id),
                Gain::Ring => data
                    .rings
                    .get(id)
                    .is_some_and(|ring| ring_status(state, ring.card, id) >= DONE),
            });
        if !unlocked {
            return Ok(());
        }
        state.set_i64(&card_path, 1)?;
        crate::system_push::enqueue(state, "siracusaMapCardState",
            json!({"cardId":card_id,"state":1}))?;
        state.set_if_missing(&[MAP, "card", card_id, "item"], || json!({}))?;
    }
    let mut previous_claimed = true;
    for &ring_id in &card.rings {
        let ring = &data.rings[ring_id];
        let old = ring_status(state, card_id, ring_id);
        if old == CLAIMED {
            continue;
        }
        let done = |state: &mut PlayerState, id| task_status(state, card_id, ring_id, id) == DONE;
        let earned = match ring.logic {
            Logic::Or => ring.tasks.iter().any(|&id| done(state, id)),
            Logic::And | Logic::Linear => ring.tasks.iter().all(|&id| done(state, id)),
        };
        let ring_state = if earned {
            DONE
        } else if previous_claimed {
            DOING
        } else {
            0
        };
        state.set_i64(
            &[MAP, "card", card_id, "taskRing", ring_id, "state"],
            ring_state,
        )?;
        let mut earlier_done = true;
        for &id in &ring.tasks {
            let task = &data.tasks[id];
            let old = task_status(state, card_id, ring_id, id);
            let open = previous_claimed
                && (ring.logic != Logic::Linear || earlier_done)
                && area_prerequisite(state, data, task);
            let status = if old == DONE {
                DONE
            } else if open {
                DOING
            } else {
                0
            };
            state.set_i64(&task_path(card_id, ring_id, id, "state"), status)?;
            match task.kind {
                TaskKind::Avg { .. } => {
                    state.set_if_missing(&task_path(card_id, ring_id, id, "option"), || json!([]))?;
                }
                TaskKind::Battle { .. } => {
                    state.set_if_missing(&task_path(card_id, ring_id, id, "progress"), || {
                        json!({"value": i64::from(status == DONE), "target": 1})
                    })?;
                }
            }
            if open {
                if let Some(&area_id) = data.points.get(task.point) {
                    unlock_area(state, area_id)?;
                }
            }
            earlier_done &= status == DONE;
        }
        previous_claimed = false;
    }
    if previous_claimed && status != CLAIMED {
        state.set_i64(&card_path, CLAIMED)?;
        crate::system_push::enqueue(state, "siracusaMapCardState",
            json!({"cardId":card_id,"state":CLAIMED}))?;
    }
    Ok(())
}

fn sync_map(
    state: &mut PlayerState,
    package: &Package,
    data: &Content<'_>,
    mode: &str,
    now: i64,
) -> RuleResult {
    state.set_if_missing(&[MAP, "select"], || Value::Null)?;
    state.set_if_missing(&[MAP, "card"], || json!({}))?;
    state.set_if_missing(&[MAP, "area"], || json!({}))?;
    state.set_if_missing(&[MAP, "opera", "like"], || json!({}))?;
    state.set_if_missing(&[MAP, "opera", "release"], || json!({}))?;

    let maximum = data.cards.len() as i64;
    let total = if mode == ORIGINAL {
        let start = package
            .record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, ORIGINAL)
            .and_then(|row| row.i64("StartTime")).or_internal("缺少叙拉古人首开时间")?;
        let days = crate::reset::game_day_key(now) - crate::reset::game_day_key(start) + 1;
        days.saturating_mul(data.opera_daily_num).clamp(0, maximum)
    } else {
        maximum
    };
    let previous = state.get_i64_or_zero(&[MAP, "opera", "total"]);
    state.set_i64(&[MAP, "opera", "total"], previous.max(total))?;
    let all_released = mode != ORIGINAL || now >= data.opera_all_unlock_time;
    let show = if all_released {
        None
    } else {
        data.operas
            .iter()
            .filter(|(_, opera)| now >= opera.unlock_time)
            .max_by_key(|(_, opera)| opera.unlock_time)
            .map(|(&id, _)| id)
    };
    for (&id, opera) in &data.operas {
        let release = if all_released || show == Some(id) {
            1
        } else if now >= opera.unlock_time {
            2
        } else {
            0
        };
        state.set_i64(&[MAP, "opera", "release", id], release)?;
    }
    state.set_value(&[MAP, "opera", "show"], json!(show))?;

    for (&id, area) in &data.areas {
        if area.unlock == Unlock::Stage && area.stage.is_none_or(|stage| stage_clear(state, stage))
        {
            unlock_area(state, id)?;
        }
    }
    // 人物事项可能解锁另一张卡。先更新已开放人物的事项，第二轮再投影由完成状态解锁的新人物。
    for (&id, card) in &data.cards {
        if card.gain != Gain::Ring {
            sync_card(state, data, id, card)?;
        }
    }
    for (&id, card) in &data.cards {
        if card.gain == Gain::Ring {
            sync_card(state, data, id, card)?;
        }
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if stage_clear(state, ENTRY_STAGE) {
        economy::sync_activity(state, package, now)?;
    }
    let mode = some_or!(context(state, package, now), return Ok(()));
    battle::seed_stage_entries(state, package, mode, now)?;
    let data = content::load(package)?;
    sync_map(state, package, &data, mode, now)?;
    crate::activities::missions::refresh_siracusano(state, package, now)?;
    settle_activity_medals(state, package, now, ActivityScope::Siracusano)?;
    Ok(())
}

fn actionable_task<'a>(
    state: &mut PlayerState,
    data: &'a Content<'a>,
    id: &str,
) -> RuleResult<(&'a Task<'a>, &'a Ring<'a>, i64)> {
    let task = data
        .tasks
        .get(id).or_bad_request("未知个人事项")?;
    let ring = &data.rings[task.ring];
    let status = task_status(state, ring.card, task.ring, id);
    if status != DONE
        && (status != DOING
            || ring_status(state, ring.card, task.ring) != DOING
            || state.get_str(&[MAP, "select"]).as_deref() != Some(ring.card))
    {
        return Err(RuleError::bad_request("个人事项尚未开放"));
    }
    Ok((task, ring, status))
}

fn is_task_script(root: &str, script: &str) -> bool {
    let task = root.rsplit_once('_').map_or(root, |(task, _)| task);
    script == root
        || script
            .strip_prefix(task)
            .is_some_and(|tail| tail.starts_with('_'))
}

fn script_reached(data: &Content<'_>, root: &str, script: &str, choices: &[Value]) -> bool {
    let follows_choice = |option: &content::OptionInfo<'_>| {
        !option.leave && is_task_script(root, option.script) && option.next_script == Some(script)
    };
    script == root
        || !data.options.values().any(follows_choice)
        || choices
            .iter()
            .filter_map(Value::as_str)
            .any(|id| data.options.get(id).is_some_and(follows_choice))
}

fn prepare_map<'a>(
    state: &mut PlayerState,
    package: &'a Package,
    now: i64,
    group_id: &str,
    claiming: bool,
) -> RuleResult<(Content<'a>, &'static str)> {
    let mode = context(state, package, now)
        .filter(|mode| *mode == group_id).or_bad_request("叙拉古人尚未开放")?;
    if !claiming && mode != RETRO && edition_at(package, now, false).is_none() {
        return Err(RuleError::bad_request("个人行动已结束"));
    }
    let data = content::load(package)?;
    sync_map(state, package, &data, mode, now)?;
    Ok((data, mode))
}

fn update_map(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    group_id: &str,
    action: impl FnOnce(&mut PlayerState, &Content<'_>) -> RuleResult,
) -> RuleResult {
    let state = player.state;
    let (data, mode) = prepare_map(state, package, now, group_id, false)?;
    action(state, &data)?;
    sync_map(state, package, &data, mode, now)?;
    settle_activity_medals(state, package, now, ActivityScope::Siracusano)?;
    Ok(())
}

pub struct SiracusaMapCardSelect {
    pub group_id: String,
    pub card_id: Option<String>,
}

pub fn siracusa_map_card_select(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SiracusaMapCardSelect,
) -> RuleResult {
    let SiracusaMapCardSelect { group_id, card_id } = command;
    let card_id = card_id.unwrap_or_default();
    update_map(player, package, now, &group_id, |state, data| {
        if card_id.is_empty() {
            state.set_value(&[MAP, "select"], Value::Null)?;
        } else {
            let path = [MAP, "card", &card_id, "state"];
            let status = state.get_i64_or_zero(&path);
            RuleError::reject_if(status == 0 || !data.cards.contains_key(card_id.as_str()), "该人物视角尚未解锁")?;
            if status == 1 {
                state.set_i64(&path, 2)?;
                crate::system_push::enqueue(state, "siracusaMapCardState",
                    json!({"cardId":card_id,"state":2}))?;
            }
            state.set_value(&[MAP, "select"], json!(card_id))?;
        }
        Ok(())
    })
}

pub struct SiracusaMapAvgOptionSelect {
    pub group_id: String,
    pub task_id: String,
    pub option_id: String,
}

pub fn siracusa_map_avg_option_select(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SiracusaMapAvgOptionSelect,
) -> RuleResult {
    let SiracusaMapAvgOptionSelect { group_id, task_id, option_id } = command;
    update_map(player, package, now, &group_id, |state, data| {
        let (task, ring, status) = actionable_task(state, data, &task_id)?;
        let TaskKind::Avg { script } = task.kind else {
            return Err(RuleError::bad_request("该事项不是对话"));
        };
        let option = data
            .options
            .get(option_id.as_str())
            .filter(|option| is_task_script(script, option.script))
            .or_bad_request("该事项没有这个选项")?;
        let path = task_path(ring.card, task.ring, &task_id, "option");
        let mut options = state
            .get(&path)
            .and_then(|value| value.as_array().cloned())
            .unwrap_or_default();
        if status != DONE && !script_reached(data, script, option.script, &options) {
            return Err(RuleError::bad_request("尚未进入该对话分支"));
        }
        if status != DONE && !option.leave {
            if option.need_comment_like && !state.contains(&[MAP, "opera", "like", ring.card]) {
                return Err(RuleError::bad_request("需要先为该角色的评论点赞"));
            }
            if option.require_card.is_some_and(|card| {
                state.get_i64_or_zero(&[MAP, "card", ring.card, "item", card])
                    == 0
            }) {
                return Err(RuleError::bad_request("缺少对话所需道具卡"));
            }
            if !options.iter().any(|id| id == &option_id) {
                options.push(json!(option_id));
                state.set_value(&path, json!(options))?;
            }
        }
        Ok(())
    })
}

pub struct SiracusaMapAvgTaskFinish {
    pub group_id: String,
    pub task_id: String,
}

pub fn siracusa_map_avg_task_finish(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SiracusaMapAvgTaskFinish,
) -> RuleResult {
    let SiracusaMapAvgTaskFinish { group_id, task_id } = command;
    update_map(player, package, now, &group_id, |state, data| {
        let (task, ring, status) = actionable_task(state, data, &task_id)?;
        let TaskKind::Avg { script } = task.kind else {
            return Err(RuleError::bad_request("该事项不是对话"));
        };
        if status != DONE {
            let options = state.get(&task_path(ring.card, task.ring, &task_id, "option"));
            let choices = options
                .as_ref()
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            for option in data.options.values().filter(|option| {
                !option.leave
                    && option.need_comment_like
                    && is_task_script(script, option.script)
                    && script_reached(data, script, option.script, choices)
            }) {
                let chosen = choices.iter().filter_map(Value::as_str).any(|id| {
                    data.options.get(id).is_some_and(|selected| {
                        !selected.leave && selected.script == option.script
                    })
                });
                RuleError::reject_if(!chosen, "对话尚未完成")?;
            }
            state.set_i64(&task_path(ring.card, task.ring, &task_id, "state"), DONE)?;
        }
        Ok(())
    })
}

pub struct SiracusaMapAvgItemCardGain {
    pub group_id: String,
    pub task_id: String,
    pub item_card_id: String,
}

pub fn siracusa_map_avg_item_card_gain(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SiracusaMapAvgItemCardGain,
) -> RuleResult {
    let SiracusaMapAvgItemCardGain { group_id, task_id, item_card_id } = command;
    update_map(player, package, now, &group_id, |state, data| {
        let (task, ring, _) = actionable_task(state, data, &task_id)?;
        let TaskKind::Avg { script } = task.kind else {
            return Err(RuleError::bad_request("该事项不是对话"));
        };
        let item = data
            .item_cards
            .get(item_card_id.as_str())
            .filter(|item| is_task_script(script, item.script)).or_bad_request("该事项没有这张道具卡")?;
        let options = state.get(&task_path(ring.card, task.ring, &task_id, "option"));
        let choices = options
            .as_ref()
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice);
        RuleError::reject_if(!script_reached(data, script, item.script, choices), "尚未进入该对话分支")?;
        let path = [MAP, "card", ring.card, "item", &item_card_id];
        if state.get_i64_or_zero(&path) == 0 {
            state.set_i64(&path, 1)?;
        }
        Ok(())
    })
}

pub struct SiracusaMapOperaCommentLike {
    pub group_id: String,
    pub opera_id: String,
    pub comment_id: String,
}

pub fn siracusa_map_opera_comment_like(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SiracusaMapOperaCommentLike,
) -> RuleResult {
    let SiracusaMapOperaCommentLike { group_id, opera_id, comment_id } = command;
    update_map(player, package, now, &group_id, |state, data| {
        let comment = data
            .comments
            .get(comment_id.as_str())
            .filter(|row| row.opera == opera_id).or_bad_request("剧目没有这条评论")?;
        RuleError::reject_if(state.get_i64(&[MAP, "opera", "release", &opera_id]) != Some(1), "该剧目尚未上映")?;
        let path = [MAP, "opera", "like", comment.card];
        if !state.contains(&path) {
            let used = state
                .object_keys(&[MAP, "opera", "like"])
                .map_or(0, |keys| keys.len()) as i64;
            let total = state.get_i64_or_zero(&[MAP, "opera", "total"]);
            RuleError::reject_if(used >= total, "今日无可用点赞次数")?;
            state.set_value(&path, json!(opera_id))?;
        }
        Ok(())
    })
}

pub struct SiracusaMapTaskRingGainReward {
    pub group_id: String,
    pub task_ring_id: String,
}

pub struct TaskRingReward {
    pub items: Vec<Value>,
}

pub fn siracusa_map_task_ring_gain_reward(
    player: PlayerEdit<'_>,
    package: &Package,
    now: i64,
    command: SiracusaMapTaskRingGainReward,
) -> RuleResult<TaskRingReward> {
    let SiracusaMapTaskRingGainReward { group_id, task_ring_id } = command;
    let state = player.state;
    let (data, mode) = prepare_map(state, package, now, &group_id, true)?;
    let mut items = Vec::new();
    let ring = data
        .rings
        .get(task_ring_id.as_str()).or_bad_request("未知待办事项")?;
    match ring_status(state, ring.card, &task_ring_id) {
        CLAIMED => return Ok(TaskRingReward { items }),
        DONE => (),
        _ => return Err(RuleError::bad_request("待办事项尚未完成")),
    }
    if mode != RETRO {
        items = if ring.reward.item_type == "ACTIVITY_POTENTIAL" {
            vec![grant_activity_potential(state, package, now, &ring.reward)?]
        } else {
            grant_rewards_with_chars(
                state,
                package,
                now,
                std::slice::from_ref(&ring.reward),
            )?
            .reward_items
        };
        RuleError::internal_if(items.is_empty(), "个人事项奖励未入账")?;
    }
    state.set_i64(
        &[MAP, "card", ring.card, "taskRing", &task_ring_id, "state"],
        CLAIMED,
    )?;
    sync_map(state, package, &data, mode, now)?;
    settle_activity_medals(state, package, now, ActivityScope::Siracusano)?;
    Ok(TaskRingReward { items })
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;

    pub(crate) struct SiracusanoBattle<'a> {
        pub stage: &'a str,
        pub rank: i64,
        pub enemy_stats: &'a Value,
        pub extra_info: &'a Value,
        pub char_stats: &'a Value,
        pub squad: &'a Value,
    }

    pub(crate) fn unlocked(state: &mut PlayerState) -> bool {
        stage_cleared(state, "main_01-10")
    }

    pub fn refresh_siracusano(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
        let edition = some_or!(crate::act21side::edition_at(pkg, now, true), return Ok(()));
        if !unlocked(state) {
            return Ok(());
        }
        for meta in activity_definitions(pkg, edition, false) {
            if state_of(state, ACTIVITY_MISSION_TYPE, &meta.id) == 0
                && conditions_met(state, pkg, &meta)
            {
                set_node(state, &meta, MISSION_STATE_ACTIVE, target_of(&meta), 0)?;
            }
        }
        Ok(())
    }

    fn combat_count(rows: &Value, id_field: &str, id: &str, counter: &str) -> i64 {
        rows.array_items()
            .filter_map(|row| {
                let key = row.get("Key")?;
                (key.get(id_field)?.as_str()? == id && key.get("counterType")?.as_str()? == counter)
                    .then(|| dtnext_rules_core::medal::stat_number(row.get("Value")).max(0))
            })
            .fold(0, i64::saturating_add)
    }

    fn extra_count(stats: &Value, enemy: &str, counter: &str) -> Option<i64> {
        if enemy.is_empty() || counter.is_empty() {
            return None;
        }
        Some(
            stats
                .as_object()?
                .iter()
                .filter_map(|(key, value)| {
                    let parts = key.split(',');
                    if !parts.clone().any(|part| part == counter)
                        || parts.clone().any(|part| part.starts_with("enemy_"))
                            && !parts.clone().any(|part| part == enemy)
                    {
                        return None;
                    }
                    Some(dtnext_rules_core::medal::stat_number(Some(value)).max(0))
                })
                .fold(0, i64::saturating_add),
        )
    }

    fn deployed_owned_char(
        state: &mut PlayerState,
        battle: &SiracusanoBattle<'_>,
        char_id: &str,
    ) -> i64 {
        let deployment = combat_count(battle.char_stats, "charId", char_id, "SPAWN");
        if deployment == 0 {
            return 0;
        }
        let own = battle
            .squad.field_array("slots")
            .into_iter()
            .flatten()
            .filter_map(|slot| slot.get("charInstId")?.as_i64().filter(|id| *id > 0))
            .any(|id| {
                state
                    .object_row(&["troop", "chars", &id.to_string()])
                    .and_then(|row| row.get_str("charId")).as_deref()
                    == Some(char_id)
            });
        if own { deployment } else { 0 }
    }

    fn matches_battle(
        state: &mut PlayerState,
        meta: &MissionDef,
        battle: &SiracusanoBattle<'_>,
    ) -> bool {
        let number = |index| param_at(meta, index).parse::<i64>().ok();
        let stages = || {
            param_at(meta, 1)
                .split('^')
                .any(|stage| stage == battle.stage)
        };
        let branch = param_at(meta, 0);
        match (meta.template.as_str(), branch) {
            ("CompleteAnyStage", "0") => stages() && number(2).is_some_and(|rank| battle.rank >= rank),
            ("CompleteStageAct", "0") => stages(),
            ("CompleteStageAct", "1") => stages() && number(3).is_some_and(|rank| battle.rank >= rank),
            ("CompleteStageCondition", _)
                if param_at(meta, 2) == battle.stage
                    && number(1).is_some_and(|rank| battle.rank >= rank) =>
            {
                let target_id = param_at(meta, 3);
                let counter = param_at(meta, 4);
                match branch {
                    "8" | "9" => {
                        let enemy_counter = if counter == "killed" {
                            "HP_ZERO"
                        } else {
                            counter
                        };
                        let count = [
                            extra_count(battle.extra_info, target_id, counter),
                            battle.enemy_stats.is_array().then(|| {
                                combat_count(battle.enemy_stats, "enemyId", target_id, enemy_counter)
                            }),
                        ]
                        .into_iter()
                        .flatten()
                        .max();
                        number(5).zip(count).is_some_and(|(target, count)| {
                            if branch == "8" {
                                count >= target
                            } else {
                                count <= target
                            }
                        })
                    }
                    "13" => number(4)
                        .is_some_and(|count| deployed_owned_char(state, battle, target_id) >= count),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    pub(crate) fn record_siracusano_battle(
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        battle: &SiracusanoBattle<'_>,
    ) -> RuleResult {
        let edition = some_or!(crate::act21side::edition_at(pkg, started_at, false), return Ok(()));
        if !matches!(battle.rank, 2 | 3) || !unlocked(state) {
            return Ok(());
        }
        for meta in activity_definitions(pkg, edition, false) {
            if !mission_active(state, pkg, &meta) || !matches_battle(state, &meta, battle) {
                continue;
            }
            let prior = saved_value(state, &meta);
            set_node(
                state,
                &meta,
                MISSION_STATE_ACTIVE,
                target_of(&meta),
                prior.saturating_add(1),
            )?;
        }
        Ok(())
    }
}
