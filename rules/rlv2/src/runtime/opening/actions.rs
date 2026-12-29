use dtnext_rules_core::prelude::*;

use crate::*;

use crate::runtime::{pending::PendingQueue, profile::Topic, Decision, RunTxn};

pub fn create_game(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    args: &CreateGameArgs,
    map_config: Option<&crate::map::RunMapConfig>,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Vec<Value>> {
    runtime::opening::create(state, pkg, now, args, map_config, pool_config)
}

pub fn choose_initial_relic(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    select: &str,
) -> RuleResult<Vec<Value>> {
    runtime::opening::choose_band(state, pkg, now, select)
}

/// select 是已下发 initExploreTool.items 的键，选取时不得重读内容或推进事件序号。
pub fn choose_initial_explore_tool(
    state: &mut PlayerState,
    now: i64,
    select: &str,
) -> RuleResult<bool> {
    RunTxn::decide(state, |candidate| {
        choose_explore_tool(candidate, now, select).map(|changed| {
            if changed {
                Decision::Commit(true)
            } else {
                Decision::Unchanged(false)
            }
        })
    })
}

fn choose_explore_tool(state: &mut PlayerState, now: i64, select: &str) -> RuleResult<bool> {
    let mut current = some_or!(state.get(&["rlv2", "current"]), return Ok(false));
    let mut player = some_or!(current.get("player").cloned(), return Ok(false));
    let mut pending = PendingQueue::from_player(&player);
    let Some((position, offer)) = pending.find_kind("GAME_INIT_EXPLORE_TOOL") else {
        return Ok(false);
    };
    let Some((item_id, count)) = offer
        .get("content")
        .and_then(|content| content.get("initExploreTool"))
        .and_then(|event| event.get("items"))
        .and_then(Value::as_object)
        .and_then(|items| items.get(select))
        .and_then(|item| {
            let id = item.get("id")?.as_str()?.to_string();
            let count = item.field_i64("count").unwrap_or(1);
            Some((id, count))
        })
    else {
        return Ok(false);
    };
    pending.remove_at(position);
    let tools = current["game"]["theme"]
        .as_str()
        .and_then(Topic::parse)
        .map(|topic| topic.profile().opening.tool)
        .unwrap_or_default();
    if player["cursor"]["zone"].i64_or_zero() > 0
        || (pending.is_empty() && !tools.keep_initial_state_on_ground)
    {
        pending.resume(&mut player);
    } else {
        pending.publish(&mut player);
    }
    current["player"] = player.clone();
    if let Some(grant) = tools
        .challenge_grant
        .filter(|_| current["game"]["mode"] == "CHALLENGE")
    {
        grant(state, &mut current, &item_id, count, now)?;
    } else {
        add_explore_tool(state, &mut current, &item_id, count, now)?;
    }
    state.save_part("player", player)?;
    state.save_present(&current, &["inventory"])?;
    Ok(true)
}

pub fn give_up_game(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<GiveUpOutcome> {
    RunTxn::decide(state, |candidate| {
        let result = give_up(candidate, pkg, now)?;
        Ok(if matches!(result, GiveUpOutcome::Cleared) {
            Decision::Commit(result)
        } else {
            Decision::Unchanged(result)
        })
    })
}

fn give_up(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult<GiveUpOutcome> {
    let theme = some_or!(current_theme(state), return Ok(GiveUpOutcome::NoRun));
    // 请求可能在上一场战斗结算已入队后重发；不能把待领取的胜利改成放弃。
    if state
        .get(&["rlv2", "current", "player", "pending"])
        .as_ref()
        .and_then(Value::as_array)
        .is_some_and(|events| {
            events
                .iter()
                .any(|event| event.field_str("type") == Some("GAME_SETTLE"))
        })
    {
        return Ok(GiveUpOutcome::AlreadySettling);
    }
    let in_preparation = state
        .get_str(&["rlv2", "current", "player", "state"])
        .as_deref()
        == Some("INIT");
    if in_preparation {
        if let Some(abort) = Topic::parse(&theme).and_then(|topic| topic.profile().abort_opening) {
            abort(state)?;
            return Ok(GiveUpOutcome::Cleared);
        }
    }
    if in_preparation
        && state
            .get_str(&["rlv2", "current", "game", "mode"])
            .as_deref()
            == Some("NORMAL")
    {
        // Native Init lists available starts, not whether this initiation may be
        // discarded without a settlement. Do not clear or settle the save by guessing.
        return Err(RuleError::bad_request(
            "当前原包未标明该主题准备阶段的取消规则；可继续本次探索",
        ));
    }
    let summary = crate::settle::build_summary(state, pkg, now, 0)?;
    let event_index = next_event_index(state)?;
    let event = summary.event(state, event_index)?;
    state.set_value(&["rlv2", "current", "player", "pending"], json!([event]))?;
    state.set_value(&["rlv2", "current", "player", "state"], json!("PENDING"))?;
    summary.save_brief(state)?;
    Ok(GiveUpOutcome::Cleared)
}

/// 置顶保存在全局 rlv2.pinned，取消时须写 JSON null。
pub fn set_pinned(state: &mut PlayerState, pkg: &Package, id: Option<&str>) -> RuleResult<bool> {
    let target = match id {
        None | Some("") => Value::Null,
        Some(theme) => {
            if pkg.rogue_detail(theme).is_none() {
                return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
            }
            json!(theme)
        }
    };
    let before = state.get(&["rlv2", "pinned"]).unwrap_or(Value::Null);
    if before == target {
        return Ok(false);
    }
    state.set_value(&["rlv2", "pinned"], target)?;
    Ok(true)
}
