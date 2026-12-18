//! 集成战略 V2 招募券发放与招募生命周期。

use super::*;
use dtnext_rules_core::character::{official_skills, GAME_DATA_CLASS, GAME_DATA_TABLE};
use dtnext_rules_core::equipment::char_equips;
use dtnext_rules_core::character::{CHARACTER_TABLE, CHAR_PATCH_TABLE, CHARS_CONTAINER, PATCH_INFOS_CONTAINER};
use dtnext_data::List;
use std::collections::{BTreeMap, BTreeSet};

mod activation;
mod assist;
mod candidate;
mod effects;
mod initial;
mod stash;

use initial::{blackstream_initial_ticket_ready, RL06_RANDOM_TICKET};
pub(super) use initial::{
    battle_recruit_ticket_pool, initial_tickets_processed, require_initial_tickets,
};
pub use initial::choose_initial_recruit_set;
use effects::{
    finish_ticket_recruit_effects, reserved_limited_direct_tickets, save_ticket_recruit_effects,
    unavailable_once_relics,
};
pub(super) use stash::{reward_stashed_recruit_on_floor, stashed_ticket_count};
pub use stash::{stash_recruit_ticket, use_stashed_ticket};
pub use assist::{get_ticket_assist_list, recruit_assist_char};
use candidate::{
    AMIYA, amiya_ticket_form, band_recruit_effect, base_hope, candidate_effects,
    difficulty_hope_delta, list_contains_i64, mark_candle_ticket, profession_id,
    profession_mask, project_amiya_ticket_form, recruit_ticket_info, temporary_chance,
    temporary_pool, temporary_recruit_candidate, temporary_recruit_char,
    ticket_allows_profession, ticket_allows_rarity, ticket_definition, value_round_i64,
};
pub(super) use candidate::{
    build_recruit_candidate, owned_operator, project_capped_skills, project_direct_upgrade,
    upgrade_source,
};
pub use candidate::repair_recruit_skills;
pub use activation::active_recruit_ticket;
use activation::activate_recruit_ticket_in_current;
pub use activation::repair_pending_reward_tickets;

pub(super) const RETIRED_TROOP_INST: &[&str] = &["rlv2", "run", "retiredTroopInst"];

pub(super) fn next_troop_inst(
    state: &mut PlayerState,
    chars: &Map<String, Value>,
) -> Result<i64, RuleError> {
    let retired = crate::ext::ext_get(state, RETIRED_TROOP_INST)
        .and_then(|value| value.as_i64())
        .unwrap_or(0);
    chars
        .keys()
        .filter_map(|key| key.parse::<i64>().ok())
        .fold(retired, i64::max)
        .checked_add(1)
        .ok_or_else(|| RuleError::internal("对局干员实例编号已耗尽"))
}

pub(super) fn pending_ticket_index(event: &Value) -> Option<&str> {
    if event["type"] != "RECRUIT" {
        return None;
    }
    event.pointer("/content/recruit/ticket")?.as_str()
}

fn has_recruit_pending(player: &Value, ticket_index: &str) -> bool {
    common::pending_slice(player)
        .iter()
        .any(|event| pending_ticket_index(event) == Some(ticket_index))
}

fn remove_recruit_pending(player: &mut Value, id: &str) -> bool {
    let Some(events) = player["pending"].as_array_mut() else {
        return false;
    };
    let before = events.len();
    events.retain(|event| pending_ticket_index(event) != Some(id));
    if events.len() == before {
        return false;
    }
    if events.is_empty() && player["state"] == "PENDING" {
        player["state"] = json!("WAIT_MOVE");
    }
    true
}

fn ensure_recruit_pending(
    state: &mut PlayerState,
    player: &mut Value,
    ticket_index: &str,
) -> Result<bool, RuleError> {
    if has_recruit_pending(player, ticket_index) {
        return Ok(false);
    }
    let event_index = next_event_index(state)?;
    let mut pending = common::pending_events(&player);
    pending.insert(
        0,
        json!({
            "index": format!("e_{event_index}"),
            "type": "RECRUIT",
            "content": { "recruit": { "ticket": ticket_index } },
        }),
    );
    player["pending"] = Value::Array(pending);
    Ok(true)
}

/// 招募券入账到 inventory.recruit 的槽位 t_1/t_2/...（不生成 pending）。
///
/// 商店购买与奖励共用同一槽位规则。调用方在客户端要打开招募时激活。
pub(super) fn add_recruit_ticket_entry(current: &mut Value, ticket_id: &str, now: i64) -> String {
    let mut inv = inventory_obj(current);
    let mut recruit = inv
        .get("recruit")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(recruit.keys(), "t_", 1);
    recruit.insert(
        index.clone(),
        json!({
            "index": index,
            "id": ticket_id,
            "state": 0,
            "list": [],
            "result": null,
            "ts": now,
            "from": "shop",
            "mustExtra": 0,
            "needAssist": false,
        }),
    );
    inv["recruit"] = Value::Object(recruit);
    current["inventory"] = inv;
    index
}

/// 招募券入账：inventory.recruit 的槽位 t_1/t_2/...，并确保存在对应 RECRUIT pending。
///
/// 官方抓包（chooseBattleReward 2025-01-20T08-26-03）：选到招募券时 inventory.recruit 新增
/// t_N（state=1 且 list 载有冻结候选）和 RECRUIT 待办随同一回包下发。
pub(super) fn gain_recruit_ticket(
    state: &mut PlayerState,
    pkg: &Package,
    player: &mut Value,
    current: &mut Value,
    ticket_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let index = add_recruit_ticket_entry(current, ticket_id, now);
    current["inventory"]["recruit"][&index]["from"] = json!("battle");
    ensure_recruit_pending(state, player, &index)?;
    current["player"] = player.clone();
    if !activate_recruit_ticket_in_current(state, pkg, now, &index, current)? {
        return Err(RuleError::internal("奖励招募券缺少候选配置"));
    }
    *player = current["player"].clone();
    Ok(())
}

/// 招募结果。未改档时返回空 delta。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecruitOutcome {
    /// recruitChar 成功时返回的 chars（官方是完整养成结构的单元素数组）。
    pub chars: Vec<Value>,
    pub pushes: Vec<Value>,
    pub changed: bool,
}

fn record_recruit(
    state: &mut PlayerState,
    current: &Value,
    ticket: &Value,
    result: &Value,
    cost: i64,
) -> Result<(), RuleError> {
    super::settle::record_recruit(state, current, ticket, result, cost)?;
    let upgrade = result["isUpgrade"] == true;
    if upgrade {
        run_counter_add(state, &["upgradeChar"], 1);
    }
    if matches!(current["game"]["theme"].as_str(), Some("rogue_4" | "rogue_5" | "rogue_6")) {
        run_counter_add(state, &["hopeSpent"], cost);
        if !upgrade {
            run_counter_add(state, &["hiredChars"], 1);
            if result["type"] == "ASSIST" {
                run_counter_add(state, &["assistRecruits"], 1);
            }
            if matches!(result["type"].as_str(), Some("FREE" | "THIRD")) || ticket["id"].as_str().is_some_and(|id| id.contains("_temp_")) {
                run_counter_add(state, &["tempRecruits"], 1);
            }
        }
    }
    Ok(())
}

struct RecruitEntry {
    player: Value,
    cost: i64,
    troop: Value,
    troop_chars: Map<String, Value>,
}

fn prepare_recruit(current: &Value, result: &Value) -> Result<RecruitEntry, RuleError> {
    let mut player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let cost = result["population"].as_i64().unwrap_or(0).max(0);
    add_recruit_population(&mut player, cost)?;
    let mut troop = current.get("troop").cloned().unwrap_or_else(|| json!({}));
    let troop_chars = match troop.get_mut("chars").map(Value::take) {
        Some(Value::Object(chars)) => chars,
        _ => Map::new(),
    };
    Ok(RecruitEntry { player, cost, troop, troop_chars })
}

fn add_recruit_population(player: &mut Value, cost: i64) -> Result<(), RuleError> {
    let hope = player
        .get("property")
        .and_then(|property| property.get("population"))
        .cloned();
    let max_hope = hope
        .as_ref()
        .and_then(|value| value.get("max"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let used_hope = hope
        .as_ref()
        .and_then(|value| value.get("cost"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let available = max_hope.saturating_sub(used_hope);
    if cost > available {
        return Err(RuleError::bad_request(format!(
            "希望不足：招募需要 {cost}，当前可用 {available}"
        )));
    }
    if cost > 0 {
        let mut hope = hope.unwrap_or_else(|| json!({ "cost": 0, "max": 0 }));
        hope["cost"] = json!(used_hope.saturating_add(cost));
        if let Some(property) = player.get_mut("property").and_then(Value::as_object_mut) {
            property.insert("population".into(), hope);
        }
    }
    Ok(())
}

impl RecruitOutcome {
    fn empty() -> Self {
        Self::default()
    }
}

/// 招募（1 → 2）扣除希望，移除该票的 RECRUIT 并将干员加入队伍。
///
/// 候选已在 active 落档，这里只做选择消费（抓包 res1051）：chars[0] 是候选原样（instId 保留
/// 选项号），troop.chars 用 1 基顺序号新增并去掉 isUpgrade/isCure/population/troopInstId。
pub fn recruit_char(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    ticket_index: &str,
    option_id: &str,
) -> Result<RecruitOutcome, RuleError> {
    let mut candidate = state.fork();
    let outcome = recruit_char_inner(&mut candidate, pkg, now, ticket_index, option_id)?;
    if outcome.changed {
        super::sami_modes::refresh_investigation_tasks(&mut candidate, pkg)?;
        *state = candidate;
    }
    Ok(outcome)
}

fn recruit_char_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    ticket_index: &str,
    option_id: &str,
) -> Result<RecruitOutcome, RuleError> {
    if current_theme(state).is_none() {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let mut current = common::require_current(state)?;
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    let Some(mut ticket) = recruit.get(ticket_index).cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    let ticket_state = ticket.get("state").and_then(Value::as_i64).unwrap_or(0);
    if ticket_state == 2 {
        let result = ticket.get("result").cloned().unwrap_or(Value::Null);
        if result.is_null() {
            return Ok(RecruitOutcome::empty());
        }
        return Ok(RecruitOutcome {
            chars: vec![result],
            ..Default::default()
        });
    }
    if ticket_state != 1 {
        return Ok(RecruitOutcome::empty());
    }
    let is_blackstream = current.pointer("/game/theme").and_then(Value::as_str) == Some("rogue_6");
    if (is_blackstream || current.pointer("/game/theme").and_then(Value::as_str) == Some("rogue_1"))
        && ticket["from"].as_str() == Some("initial")
        && !blackstream_initial_ticket_ready(&current, ticket_index)
    {
        return Ok(RecruitOutcome::empty());
    }
    let Some(list) = ticket.get("list").and_then(Value::as_array) else {
        return Ok(RecruitOutcome::empty());
    };
    let Some(mut result) = list
        .iter()
        .find(|item| item.get("instId").and_then(Value::as_str) == Some(option_id))
        .cloned()
    else {
        return Ok(RecruitOutcome::empty());
    };
    let candle_only = current["game"]["theme"].as_str() == Some("rogue_5")
        && ticket["id"].as_str() == Some(super::jiyuan_mechanics::BORROW_TICKET);
    let cure_only = current["game"]["theme"].as_str() == Some("rogue_2")
        && ticket["id"].as_str() == Some("rogue_2_custom_ticket_purify");
    let custom_only = candle_only || cure_only;
    let upgrade = result["isUpgrade"].as_bool() == Some(true);
    let existing = if cure_only {
        let inst = result["troopInstId"].as_str().unwrap_or_default().to_owned();
        let Some(operator) = current["troop"]["chars"].get(&inst)
            .filter(|operator| operator["charId"] == result["charId"])
        else {
            return Ok(RecruitOutcome::empty());
        };
        result = operator.clone();
        if !super::caerula_combat::purify(&mut result) {
            return Ok(RecruitOutcome::empty());
        }
        result["isCure"] = json!(true);
        result["isUpgrade"] = json!(false);
        result["population"] = json!(0);
        result["troopInstId"] = json!(inst);
        Some(inst)
    } else if candle_only {
        let inst = result["troopInstId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let Some(ch) = current["troop"]["chars"]
            .get(&inst)
            .filter(|ch| ch["charId"] == result["charId"] && !super::jiyuan_mechanics::candled(ch))
        else {
            return Ok(RecruitOutcome::empty());
        };
        result = ch.clone();
        super::jiyuan_mechanics::set_candle(&mut result);
        super::jiyuan_mechanics::borrow_candle(state)?;
        run_counter_add(state, &["candledChars"], 1);
        Some(inst)
    } else if upgrade {
        let inst = result["troopInstId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let Some(ch) = current["troop"]["chars"].get(&inst).filter(|ch| {
            ch["charId"] == result["charId"] && ch["upgradeLimited"].as_bool() == Some(true)
        }) else {
            return Ok(RecruitOutcome::empty());
        };
        let mut buffs = result["charBuff"].as_array().cloned().unwrap_or_default();
        for buff in ch["charBuff"].as_array().into_iter().flatten() {
            if !buffs.contains(buff) {
                buffs.push(buff.clone());
            }
        }
        result["charBuff"] = json!(buffs);
        Some(inst)
    } else {
        // 只有券的 ExtraCharIds 生成 THIRD_LOW 预备干员，同名可多次入队。
        if result["type"] != "THIRD_LOW"
            && result["charId"].as_str().is_some_and(|id| super::mercenary::in_troop(&current, id, false))
        {
            return Ok(RecruitOutcome::empty());
        }
        None
    };
    if current["game"]["theme"].as_str() == Some("rogue_6") && !upgrade {
        let effects = band_recruit_effect(state, pkg, &current);
        if let Some(source) = owned_operator(state, &result) {
            effects.reconcile_direct_recruit(pkg, &source, &mut result);
            if effects.consume_direct_recruit(pkg, &result) {
                effects.project_direct_recruit(pkg, &source, &mut result);
                let key = super::blackstream_bands::DIRECT_RECRUITS_USED;
                let used = crate::ext::ext_get_i64(state, key).unwrap_or(0);
                crate::ext::ext_set_i64(state, key, used.saturating_add(1))?;
            }
        }
    }
    project_capped_skills(pkg, &mut result);
    // 官方 chars[].instId 就是请求的 optionId（候选序号）；防御性补齐。
    result["instId"] = json!(option_id);
    let RecruitEntry { mut player, cost, mut troop, mut troop_chars } =
        prepare_recruit(&current, &result)?;
    let troop_no = match existing {
        Some(inst) => inst,
        None => next_troop_inst(state, &troop_chars)?.to_string(),
    };
    let mut pushes = Vec::new();
    if current["game"]["theme"].as_str() == Some("rogue_6") {
        current["inventory"] = inventory;
        super::blackstream_relics::bind_recruit(
            pkg,
            &mut current,
            ticket["id"].as_str().unwrap_or_default(),
            upgrade,
            &mut result,
            &troop_no,
            &mut pushes,
        );
        inventory = current["inventory"].take();
    }
    let mut troop_char = result.clone();
    if upgrade {
        let origin = &current["troop"]["chars"][&troop_no]["type"];
        if matches!(origin.as_str(), Some("ASSIST" | "FREE" | "THIRD" | "THIRD_LOW")) {
            troop_char["type"] = origin.clone();
        }
    }
    if let Some(object) = troop_char.as_object_mut() {
        for key in ["isUpgrade", "isCure", "population", "troopInstId"] {
            object.remove(key);
        }
        let instance = if cure_only {
            current["troop"]["chars"][&troop_no]["instId"].clone()
        } else {
            json!(troop_no.parse::<i64>().unwrap_or_default())
        };
        object.insert("instId".into(), instance);
    }
    troop_chars.insert(troop_no, troop_char);
    troop["chars"] = Value::Object(troop_chars);
    current["troop"] = troop;
    ticket["state"] = json!(2);
    ticket["list"] = json!([]);
    if !custom_only {
        record_recruit(state, &current, &ticket, &result, cost)?;
    }
    ticket["result"] = result.clone();
    if current.pointer("/game/theme").and_then(Value::as_str) == Some("rogue_2") && !upgrade && !cure_only {
        run_counter_add(state, &["recruits"], 1);
    }
    if current.pointer("/game/theme").and_then(Value::as_str) == Some("rogue_6")
        && ticket["from"].as_str() != Some("initial")
    {
        run_counter_add(state, &["recruits"], 1);
    }
    recruit.insert(ticket_index.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    current["inventory"] = inventory;
    let module_before = current["module"].clone();
    if !custom_only && !upgrade {
        if let Some(id) = result["charId"].as_str() {
            super::caerula_modes::recruit(pkg, &current, &mut player, id);
        }
    }
    if current["game"]["theme"].as_str() == Some("rogue_2") && !cure_only {
        super::caerula_commission::recruited(&mut player, upgrade);
        if upgrade {
            run_counter_add(state, &["caerulaUpgrades"], 1);
        }
        super::caerula_archive::record_roster(state, pkg, &current["troop"]["chars"])?;
    }
    if !custom_only {
        super::training_effects::after_recruit(
            state,
            pkg,
            &mut current,
            &mut player,
            &result,
            now,
            &mut pushes,
        )?;
    }
    if current["game"]["theme"] == "rogue_1" {
        super::phantom_opening::recruit(
            state, pkg, &mut player, result["charId"].as_str().unwrap_or_default(), cost,
            upgrade, false, matches!(result["type"].as_str(), Some("FREE" | "THIRD" | "THIRD_LOW")),
        );
    }
    if current["module"] != module_before {
        state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
    }
    remove_recruit_pending(&mut player, ticket_index);
    current["player"] = player;
    let player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let inventory = current
        .get("inventory")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let troop = current.get("troop").cloned().unwrap_or_else(|| json!({}));
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    state.set_value(&["rlv2", "current", "troop"], troop)?;
    super::sarkaz_mechanics::refresh_troop(state, pkg)?;
    finish_ticket_recruit_effects(state, ticket_index, Some(option_id), true)?;
    if !custom_only && !upgrade {
        scrap::on_recruit(state)?;
        if let Some(id) = result["charId"].as_str() {
            super::collection::recruit(state, pkg, now, id)?;
        }
    }
    let candle = result["charBuff"].as_array().is_some_and(|buffs| {
        buffs
            .iter()
            .any(|buff| buff.as_str() == Some("rogue_5_candle_1"))
    });
    if candle_only {
        if current["game"]["mode"].as_str() == Some("NORMAL") {
            if let Some(id) = result["charId"].as_str() {
                super::training::candle_acquired(state, id)?;
            }
        }
    } else if !cure_only {
        super::training::recruit(state, &current, &result, candle)?;
    }
    Ok(RecruitOutcome {
        chars: vec![result],
        pushes,
        changed: true,
    })
}

/// 放弃招募时保留票据与已产生的招募结果。
pub fn close_recruit_ticket(state: &mut PlayerState, id: &str) -> Result<bool, RuleError> {
    let mut candidate = state.fork();
    let changed = close_recruit_ticket_inner(&mut candidate, id)?;
    if changed {
        *state = candidate;
    }
    Ok(changed)
}

fn close_recruit_ticket_inner(state: &mut PlayerState, id: &str) -> Result<bool, RuleError> {
    if current_theme(state).is_none() {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let mut current = common::require_current(state)?;
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(false);
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(false);
    };
    let Some(mut ticket) = recruit.get(id).cloned() else {
        return Ok(false);
    };
    if matches!(ticket["state"].as_i64(), Some(2 | 3)) {
        if !remove_recruit_pending(&mut current["player"], id) {
            return Ok(false);
        }
        state.set_value(&["rlv2", "current", "player"], current["player"].take())?;
        return Ok(true);
    }
    let theme = current.pointer("/game/theme").and_then(Value::as_str);
    let strict_initial =
        matches!(theme, Some("rogue_1" | "rogue_6")) && ticket["from"].as_str() == Some("initial");
    if strict_initial && !blackstream_initial_ticket_ready(&current, id) {
        return Ok(false);
    }
    ticket["state"] = json!(3);
    ticket["list"] = json!([]);
    recruit.insert(id.to_string(), ticket);
    finish_ticket_recruit_effects(state, id, None, false)?;
    inventory["recruit"] = Value::Object(recruit);
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    if remove_recruit_pending(&mut current["player"], id) {
        state.set_value(&["rlv2", "current", "player"], current["player"].take())?;
    }
    Ok(true)
}
