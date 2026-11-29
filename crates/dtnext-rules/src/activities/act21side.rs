mod battle;
mod content;
pub(crate) mod economy;

use dtnext_data::Package;
use dtnext_state::PlayerState;
use serde_json::{Value, json};

use crate::RuleError;
use crate::grant::{grant_activity_potential, grant_rewards_with_chars};

use content::{Content, Gain, Logic, Ring, Task, TaskKind, Unlock};

pub(crate) use battle::{
    complete_escort, escort_stage, escort_task, on_public_stage_clear, player_stage_open,
    retro_stage, stage_open,
};

pub(crate) const ORIGINAL: &str = "act21side";
pub(crate) const RERUN: &str = "act21sre";
const RETRO: &str = "permanent_sidestory_17_Il_Siracusano";
const MAP: &str = "siracusaMap";
const ENTRY_STAGE: &str = "main_01-10";

const DOING: i64 = 1;
const DONE: i64 = 2;
const CLAIMED: i64 = 3;

pub enum Command {
    CardSelect {
        card_id: String,
    },
    AvgOptionSelect {
        task_id: String,
        option_id: String,
    },
    AvgTaskFinish {
        task_id: String,
    },
    AvgItemCardGain {
        task_id: String,
        item_card_id: String,
    },
    OperaCommentLike {
        opera_id: String,
        comment_id: String,
    },
    TaskRingGainReward {
        task_ring_id: String,
    },
}

pub(crate) fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    let end_field = if reward_period {
        "RewardEndTime"
    } else {
        "EndTime"
    };
    [RERUN, ORIGINAL].into_iter().find(|id| {
        package
            .record("activity_table", "BasicInfo", id)
            .is_some_and(|row| {
                matches!((row.i64("StartTime"), row.i64(end_field)),
                (Some(start), Some(end)) if start > 0 && (start..=end).contains(&now))
            })
    })
}

pub fn stage_belongs(id: &str) -> bool {
    id.starts_with("act21side_")
}

fn retro_available(package: &Package, now: i64) -> bool {
    package
        .record("retro_table", "RetroActList", RETRO)
        .and_then(|row| row.i64("StartTime"))
        .is_some_and(|start| start > 0 && now >= start)
}

fn retro_unlocked(state: &mut PlayerState) -> bool {
    let path = ["retro", "block", RETRO, "open"];
    state
        .get(&path)
        .is_some_and(|open| open == true || open == 1)
}

fn context(state: &mut PlayerState, package: &Package, now: i64) -> Option<&'static str> {
    if !stage_clear(state, ENTRY_STAGE) {
        return None;
    }
    edition_at(package, now, true)
        .or_else(|| (retro_available(package, now) && retro_unlocked(state)).then_some(RETRO))
}

fn stage_clear(state: &mut PlayerState, stage: &str) -> bool {
    state
        .get_i64(&["dungeon", "stages", stage, "state"])
        .unwrap_or(0)
        >= 2
}

fn ensure(state: &mut PlayerState, path: &[&str], default: Value) -> Result<(), RuleError> {
    if !state.contains(path) {
        state.set_value(path, default)?;
    }
    Ok(())
}

fn task_path<'a>(card: &'a str, ring: &'a str, task: &'a str, field: &'a str) -> [&'a str; 8] {
    [MAP, "card", card, "taskRing", ring, "task", task, field]
}

fn task_status(state: &mut PlayerState, card: &str, ring: &str, task: &str) -> i64 {
    state
        .get_i64(&[MAP, "card", card, "taskRing", ring, "task", task, "state"])
        .unwrap_or(0)
}

fn ring_status(state: &mut PlayerState, card: &str, ring: &str) -> i64 {
    state
        .get_i64(&[MAP, "card", card, "taskRing", ring, "state"])
        .unwrap_or(0)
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

fn unlock_area(state: &mut PlayerState, area: &str) -> Result<(), RuleError> {
    let path = [MAP, "area", area];
    if state.get_i64(&path).unwrap_or(0) == 0 {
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
) -> Result<(), RuleError> {
    let card_path = [MAP, "card", card_id, "state"];
    let status = state.get_i64(&card_path).unwrap_or(0);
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
        ensure(state, &[MAP, "card", card_id, "item"], json!({}))?;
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
                    ensure(state, &task_path(card_id, ring_id, id, "option"), json!([]))?
                }
                TaskKind::Battle { .. } => {
                    ensure(
                        state,
                        &task_path(card_id, ring_id, id, "progress"),
                        json!({"value": i64::from(status == DONE), "target": 1}),
                    )?;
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
) -> Result<(), RuleError> {
    ensure(state, &[MAP, "select"], Value::Null)?;
    ensure(state, &[MAP, "card"], json!({}))?;
    ensure(state, &[MAP, "area"], json!({}))?;
    ensure(state, &[MAP, "opera", "like"], json!({}))?;
    ensure(state, &[MAP, "opera", "release"], json!({}))?;

    let maximum = data.cards.len() as i64;
    let total = if mode == ORIGINAL {
        let start = package
            .record("activity_table", "BasicInfo", ORIGINAL)
            .and_then(|row| row.i64("StartTime"))
            .ok_or_else(|| RuleError::internal("缺少叙拉古人首开时间"))?;
        let days = crate::open_server::day_key(now) - crate::open_server::day_key(start) + 1;
        days.saturating_mul(data.opera_daily_num).clamp(0, maximum)
    } else {
        maximum
    };
    let previous = state.get_i64(&[MAP, "opera", "total"]).unwrap_or(0);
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

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    if stage_clear(state, ENTRY_STAGE) {
        economy::sync_activity(state, package, now)?;
    }
    let Some(mode) = context(state, package, now) else {
        return Ok(());
    };
    battle::seed_stage_entries(state, package, mode, now)?;
    let data = content::load(package)?;
    sync_map(state, package, &data, mode, now)?;
    crate::mission::refresh_siracusano(state, package, now)?;
    crate::medal_progress::settle_siracusano_medals(state, package, now)?;
    Ok(())
}

fn actionable_task<'a>(
    state: &mut PlayerState,
    data: &'a Content<'a>,
    id: &str,
) -> Result<(&'a Task<'a>, &'a Ring<'a>, i64), RuleError> {
    let task = data
        .tasks
        .get(id)
        .ok_or_else(|| RuleError::bad_request("未知个人事项"))?;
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

pub fn execute(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    group_id: &str,
    command: Command,
) -> Result<Vec<Value>, RuleError> {
    let mode = context(state, package, now)
        .filter(|mode| *mode == group_id)
        .ok_or_else(|| RuleError::bad_request("叙拉古人尚未开放"))?;
    if mode != RETRO
        && edition_at(package, now, false).is_none()
        && !matches!(&command, Command::TaskRingGainReward { .. })
    {
        return Err(RuleError::bad_request("个人行动已结束"));
    }

    let data = content::load(package)?;
    sync_map(state, package, &data, mode, now)?;
    let mut items = Vec::new();
    match command {
        Command::CardSelect { card_id } => {
            if card_id.is_empty() {
                state.set_value(&[MAP, "select"], Value::Null)?;
            } else {
                let path = [MAP, "card", &card_id, "state"];
                let status = state.get_i64(&path).unwrap_or(0);
                if status == 0 || !data.cards.contains_key(card_id.as_str()) {
                    return Err(RuleError::bad_request("该人物视角尚未解锁"));
                }
                if status == 1 {
                    state.set_i64(&path, 2)?;
                    crate::system_push::enqueue(state, "siracusaMapCardState",
                        json!({"cardId":card_id,"state":2}))?;
                }
                state.set_value(&[MAP, "select"], json!(card_id))?;
            }
        }
        Command::AvgOptionSelect { task_id, option_id } => {
            let (task, ring, status) = actionable_task(state, &data, &task_id)?;
            let TaskKind::Avg { script } = task.kind else {
                return Err(RuleError::bad_request("该事项不是对话"));
            };
            let option = data
                .options
                .get(option_id.as_str())
                .filter(|option| is_task_script(script, option.script))
                .ok_or_else(|| RuleError::bad_request("该事项没有这个选项"))?;
            let path = task_path(ring.card, task.ring, &task_id, "option");
            let mut options = state
                .get(&path)
                .and_then(|value| value.as_array().cloned())
                .unwrap_or_default();
            if status != DONE && !script_reached(&data, script, option.script, &options) {
                return Err(RuleError::bad_request("尚未进入该对话分支"));
            }
            if status != DONE && !option.leave {
                if option.need_comment_like && !state.contains(&[MAP, "opera", "like", ring.card]) {
                    return Err(RuleError::bad_request("需要先为该角色的评论点赞"));
                }
                if option.require_card.is_some_and(|card| {
                    state
                        .get_i64(&[MAP, "card", ring.card, "item", card])
                        .unwrap_or(0)
                        == 0
                }) {
                    return Err(RuleError::bad_request("缺少对话所需道具卡"));
                }
                if !options.iter().any(|id| id == &option_id) {
                    options.push(json!(option_id));
                    state.set_value(&path, json!(options))?;
                }
            }
        }
        Command::AvgTaskFinish { task_id } => {
            let (task, ring, status) = actionable_task(state, &data, &task_id)?;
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
                        && script_reached(&data, script, option.script, choices)
                }) {
                    let chosen = choices.iter().filter_map(Value::as_str).any(|id| {
                        data.options.get(id).is_some_and(|selected| {
                            !selected.leave && selected.script == option.script
                        })
                    });
                    if !chosen {
                        return Err(RuleError::bad_request("对话尚未完成"));
                    }
                }
                state.set_i64(&task_path(ring.card, task.ring, &task_id, "state"), DONE)?;
            }
        }
        Command::AvgItemCardGain {
            task_id,
            item_card_id,
        } => {
            let (task, ring, _) = actionable_task(state, &data, &task_id)?;
            let TaskKind::Avg { script } = task.kind else {
                return Err(RuleError::bad_request("该事项不是对话"));
            };
            let item = data
                .item_cards
                .get(item_card_id.as_str())
                .filter(|item| is_task_script(script, item.script))
                .ok_or_else(|| RuleError::bad_request("该事项没有这张道具卡"))?;
            let options = state.get(&task_path(ring.card, task.ring, &task_id, "option"));
            let choices = options
                .as_ref()
                .and_then(Value::as_array)
                .map_or(&[][..], Vec::as_slice);
            if !script_reached(&data, script, item.script, choices) {
                return Err(RuleError::bad_request("尚未进入该对话分支"));
            }
            let path = [MAP, "card", ring.card, "item", &item_card_id];
            if state.get_i64(&path).unwrap_or(0) == 0 {
                state.set_i64(&path, 1)?;
            }
        }
        Command::OperaCommentLike {
            opera_id,
            comment_id,
        } => {
            let comment = data
                .comments
                .get(comment_id.as_str())
                .filter(|row| row.opera == opera_id)
                .ok_or_else(|| RuleError::bad_request("剧目没有这条评论"))?;
            if state.get_i64(&[MAP, "opera", "release", &opera_id]) != Some(1) {
                return Err(RuleError::bad_request("该剧目尚未上映"));
            }
            let path = [MAP, "opera", "like", comment.card];
            if !state.contains(&path) {
                let used = state
                    .object_keys(&[MAP, "opera", "like"])
                    .map_or(0, |keys| keys.len()) as i64;
                let total = state.get_i64(&[MAP, "opera", "total"]).unwrap_or(0);
                if used >= total {
                    return Err(RuleError::bad_request("今日无可用点赞次数"));
                }
                state.set_value(&path, json!(opera_id))?;
            }
        }
        Command::TaskRingGainReward { task_ring_id } => {
            let ring = data
                .rings
                .get(task_ring_id.as_str())
                .ok_or_else(|| RuleError::bad_request("未知待办事项"))?;
            match ring_status(state, ring.card, &task_ring_id) {
                CLAIMED => return Ok(items),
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
                if items.is_empty() {
                    return Err(RuleError::internal("个人事项奖励未入账"));
                }
            }
            state.set_i64(
                &[MAP, "card", ring.card, "taskRing", &task_ring_id, "state"],
                CLAIMED,
            )?;
        }
    }
    sync_map(state, package, &data, mode, now)?;
    crate::medal_progress::settle_siracusano_medals(state, package, now)?;
    Ok(items)
}
