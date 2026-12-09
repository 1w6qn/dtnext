//! 集成战略 V2 招募券发放与招募生命周期。

use super::*;
use crate::char_growth::{official_skills, GAME_DATA_CLASS, GAME_DATA_TABLE};
use crate::equip::catalog::char_equips;
use crate::char_ops::{CHARACTER_TABLE, CHAR_PATCH_TABLE, CHARS_CONTAINER, PATCH_INFOS_CONTAINER};
use dtnext_data::List;
use std::collections::{BTreeMap, BTreeSet};

// ---------------------------------------------------------------------------
// 招募券
// ---------------------------------------------------------------------------

/// 中文职业 → 招募券 id 里的英文职业名（RecruitTickets 的键后缀）。
const PROFESSIONS: [(&str, &str); 8] = [
    ("先锋", "pioneer"),
    ("近卫", "warrior"),
    ("重装", "tank"),
    ("狙击", "sniper"),
    ("术师", "caster"),
    ("医疗", "medic"),
    ("辅助", "support"),
    ("特种", "special"),
];

/// 随机组优先用的三张券（参考实现：5star + quad_melee + quad_ranged 都在包里才用）。
const RANDOM_TICKETS: [&str; 3] = ["5star", "quad_melee", "quad_ranged"];
const RL06_RANDOM_TICKET: &str = "rogue_6_recruit_ticket_5star";
const RL06_GROUND_TICKETS: [&str; 4] = ["pioneer", "warrior", "tank", "special"];
const RL06_RANGED_TICKETS: [&str; 4] = ["sniper", "caster", "support", "medic"];
pub(super) const RETIRED_TROOP_INST: &[&str] = &["rlv2", "run", "retiredTroopInst"];
const RECRUIT_EFFECT_STATE: &[&str] = &["rlv2", "run", "recruitEffects"];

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

fn ticket_pool(detail: &Record<'_>, theme: &str) -> Vec<String> {
    let Some(tickets) = detail.list("RecruitTickets") else {
        return Vec::new();
    };
    let prefix = format!("{theme}_recruit_ticket_");
    let mut out = Vec::new();
    for i in 0..tickets.len() {
        let Some(entry) = tickets.table(i) else {
            continue;
        };
        let Some(key) = entry.str("Key") else {
            continue;
        };
        if let Some(rest) = key.strip_prefix(&prefix) {
            if rest.chars().any(|c| c.is_ascii_alphabetic()) {
                out.push(rest.to_string());
            }
        }
    }
    out.sort();
    out
}

pub(super) fn battle_recruit_ticket_pool(detail: &Record<'_>, theme: &str) -> Vec<String> {
    ticket_pool(detail, theme)
        .into_iter()
        .filter(|suffix| {
            PROFESSIONS
                .iter()
                .any(|(_, profession)| suffix == profession)
                || matches!(suffix.as_str(), "all" | "quad_melee" | "quad_ranged")
                || matches!(
                    suffix.as_str(),
                    "double_1" | "double_2" | "double_3" | "double_4"
                )
                || matches!(
                    suffix.as_str(),
                    "all_discount" | "quad_melee_discount" | "quad_ranged_discount"
                )
        })
        .map(|suffix| ticket_id(theme, &suffix))
        .collect()
}

fn ticket_id(theme: &str, suffix: &str) -> String {
    format!("{theme}_recruit_ticket_{suffix}")
}

/// 招募组的 Desc（中文说明是唯一线索：RecruitGrps 只有 Name/Desc/IconId，没有职业字段）。
fn recruit_group_desc(detail: &Record<'_>, group: &str) -> Option<String> {
    let rows = detail.list("RecruitGrps")?;
    for i in 0..rows.len() {
        let entry = rows.table(i)?;
        if entry.str("Key") != Some(group) {
            continue;
        }
        return entry.table("Value")?.str("Desc").map(str::to_string);
    }
    None
}

/// 按 select 决定发哪几张招募券。
///
/// - 含「随机」的组：month_team_N → 随机 2 张职业券；其余随机组 → 5star/quad_melee/
///   quad_ranged（三张都在包内时），否则随机 3 张职业券；
/// - 写明「X、Y招募券各一张」的组：按职业映射各一张；
/// - 写明「各两张」的组（rogue_1 challenge 的 c4/c5）：每个职业两张；
/// - 都不命中：随机 3 张职业券（官方兜底行为）。
fn pick_recruit_tickets(
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    select: &str,
    game_mode: &str,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Vec<String> {
    let _ = pkg;
    if theme == super::sarkaz_mechanics::THEME {
        if let Some(tickets) = super::sarkaz_challenge::initial_tickets(select) {
            return tickets.into_iter().map(str::to_owned).collect();
        }
    }
    let pool = ticket_pool(detail, theme);
    let base_pool: Vec<String> = {
        let mut base: Vec<String> = PROFESSIONS
            .iter()
            .map(|(_, en)| ticket_id(theme, en))
            .filter(|id| pool.iter().any(|suffix| ticket_id(theme, suffix) == *id))
            .collect();
        base.sort();
        base
    };
    let rng_seed = seed(now, theme, select);
    if theme == "rogue_1" {
        let challenge_professions = match select {
            "recruit_group_c4" => Some(["sniper", "caster"]),
            "recruit_group_c5" => Some(["warrior", "tank"]),
            _ => None,
        };
        if let Some(professions) = challenge_professions {
            return professions.into_iter()
                .flat_map(|profession| [ticket_id(theme, profession), ticket_id(theme, &format!("{profession}_sp"))])
                .collect();
        }
        if select == "recruit_group_random" {
            let melee = ["pioneer", "warrior", "tank", "special"];
            let ranged = ["sniper", "caster", "medic", "support"];
            let advanced = melee.into_iter().chain(ranged).map(|profession| ticket_id(theme, &format!("{profession}_sp"))).collect::<Vec<_>>();
            let mut out = pick_pool_n(rng_seed, &advanced, 1, pool_config, PoolKind::RecruitTicket);
            for (kind, professions) in [("melee", melee), ("ranged", ranged)] {
                let ids = professions.into_iter().map(|profession| ticket_id(theme, profession)).collect::<Vec<_>>();
                out.extend(pick_pool_n(seed(now, theme, kind), &ids, 1, pool_config, PoolKind::RecruitTicket));
            }
            return out;
        }
    }
    let desc = recruit_group_desc(detail, select).unwrap_or_default();
    if desc.is_empty() {
        return pick_pool_n(
            rng_seed,
            &base_pool,
            3,
            pool_config,
            PoolKind::RecruitTicket,
        );
    }
    if desc.contains("随机") {
        if select.starts_with("recruit_group_m") || game_mode == "MONTH_TEAM" {
            return pick_pool_n(
                rng_seed,
                &base_pool,
                2,
                pool_config,
                PoolKind::RecruitTicket,
            );
        }
        let preferred: Vec<String> = RANDOM_TICKETS
            .iter()
            .map(|suffix| ticket_id(theme, suffix))
            .filter(|id| pool.iter().any(|suffix| ticket_id(theme, suffix) == *id))
            .collect();
        if preferred.len() == RANDOM_TICKETS.len() && pool_config.is_none() {
            return preferred;
        }
        return pick_pool_n(
            rng_seed,
            &preferred,
            3,
            pool_config,
            PoolKind::RecruitTicket,
        );
    }
    // 按中文职业名在 Desc 里出现的先后顺序取券。
    let mut hits: Vec<(usize, String)> = Vec::new();
    for (cn, en) in PROFESSIONS {
        if let Some(pos) = desc.find(cn) {
            let id = ticket_id(theme, en);
            if pool.iter().any(|suffix| ticket_id(theme, suffix) == id)
                && pool_config.and_then(|config| config.weight(PoolKind::RecruitTicket, &id))
                    != Some(0)
            {
                hits.push((pos, id));
            }
        }
    }
    hits.sort_by_key(|(pos, _)| *pos);
    let repeat = if desc.contains("各两张") { 2 } else { 1 };
    let mut out = Vec::new();
    for (_, id) in hits {
        for _ in 0..repeat {
            out.push(id.clone());
        }
    }
    if out.is_empty() {
        return pick_pool_n(
            rng_seed,
            &base_pool,
            3,
            pool_config,
            PoolKind::RecruitTicket,
        );
    }
    out
}

fn initial_recruit_bonus_tickets(
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    current: &Value,
    now: i64,
    group: &str,
    pool_config: Option<&RunPoolConfig>,
) -> Vec<String> {
    let Some(relics) = current
        .pointer("/inventory/relic")
        .and_then(Value::as_object)
    else {
        return Vec::new();
    };
    let mut entries: Vec<_> = relics.iter().collect();
    entries.sort_by(|left, right| left.0.cmp(right.0));
    let mut out = Vec::new();
    for (slot, item) in entries {
        if item["used"].as_bool() == Some(true) {
            continue;
        }
        let Some(id) = item["id"].as_str() else {
            continue;
        };
        let Some(buffs) = relic_buffs(pkg, theme, id) else {
            continue;
        };
        for buff in buffs
            .into_iter()
            .filter(|buff| buff.key == "initial_recruit_reward")
        {
            let Some(reward) = buff.text("id") else {
                continue;
            };
            let count = buff.num("count").unwrap_or(1.0).max(0.0).min(10.0) as usize;
            if count == 0 {
                continue;
            }
            if let Some(pool_suffix) = reward.strip_prefix("pool_init_recruit_random_") {
                if !matches!(pool_suffix, "sp" | "vip" | "spband") {
                    continue;
                }
                let mut pool: Vec<String> = ticket_pool(detail, theme)
                    .into_iter()
                    .map(|suffix| ticket_id(theme, &suffix))
                    .filter(|ticket| {
                        let ticket_class = if pool_suffix == "spband" {
                            "sp"
                        } else {
                            pool_suffix
                        };
                        ticket.ends_with(&format!("_{ticket_class}"))
                    })
                    .collect();
                pool.sort();
                out.extend(pick_pool_n(
                    seed(
                        now,
                        theme,
                        &format!("initial-recruit|{group}|{slot}|{reward}"),
                    ),
                    &pool,
                    count,
                    pool_config,
                    PoolKind::RecruitTicket,
                ));
            } else if recruit_ticket_info(detail, &reward).is_some() {
                out.extend(std::iter::repeat_n(reward, count));
            }
        }
    }
    out
}

fn blackstream_initial_tickets(
    state: &mut PlayerState,
    current: &Value,
    detail: &Record<'_>,
    group: &str,
    monthly: bool,
    pool_config: Option<&RunPoolConfig>,
) -> Result<Vec<String>, RuleError> {
    let fixed = match group {
        "recruit_group_1" => Some(["pioneer", "sniper", "special"]),
        "recruit_group_2" => Some(["tank", "caster", "sniper"]),
        "recruit_group_3" => Some(["warrior", "support", "medic"]),
        "recruit_group_4" => Some(["pioneer", "support", "special"]),
        "recruit_group_5" => Some(["tank", "caster", "medic"]),
        _ => None,
    };
    let missing_ticket = || RuleError::internal("黑流树海开局招募券配置缺失");
    if let Some(fixed) = fixed {
        let tickets: Vec<_> = fixed.map(|role| ticket_id("rogue_6", role)).into();
        if tickets
            .iter()
            .any(|id| recruit_ticket_info(detail, id).is_none())
        {
            return Err(missing_ticket());
        }
        return Ok(tickets);
    }
    let run_seed = super::blackstream_opening::run_seed(state, current);
    let mut tickets = Vec::with_capacity(if monthly { 2 } else { 3 });
    if !monthly {
        if recruit_ticket_info(detail, RL06_RANDOM_TICKET).is_none() {
            return Err(missing_ticket());
        }
        tickets.push(RL06_RANDOM_TICKET.to_owned());
    }
    for (kind, roles) in [
        ("ground", RL06_GROUND_TICKETS),
        ("ranged", RL06_RANGED_TICKETS),
    ] {
        let candidates: Vec<_> = roles
            .map(|role| ticket_id("rogue_6", role))
            .into_iter()
            .filter(|id| recruit_ticket_info(detail, id).is_some())
            .collect();
        let chosen = pick_pool_n(
            seed(
                run_seed as i64,
                "rogue_6",
                &format!("initial-recruit|{group}|{kind}"),
            ),
            &candidates,
            1,
            pool_config,
            PoolKind::RecruitTicket,
        )
        .pop()
        .ok_or_else(missing_ticket)?;
        tickets.push(chosen);
    }
    Ok(tickets)
}

fn show_blackstream_practitioner(
    current: &Value,
    detail: &Record<'_>,
    init: &mut Map<String, Value>,
) {
    let Some(team) = current.pointer("/game/predefined").and_then(Value::as_str) else {
        return;
    };
    let Some(chars) = scrap::row(detail, "MonthSquad", team).and_then(|row| row.list("TeamChars"))
    else {
        return;
    };
    let show = (0..chars.len())
        .filter_map(|index| {
            let row = chars.table(index)?;
            let char_id = row.str("TeamCharId")?;
            Some(json!({
                "charId": char_id,
                "tmplId": row.str("TeamTmplId"),
                "uniEquipIdOfChar": null,
                "type": "MONTHLY",
            }))
        })
        .collect::<Vec<_>>();
    init.insert("showChar".into(), json!(show));
    init.insert("team".into(), json!(team));
}

/// 选择开局招募组合（GAME_INIT_RECRUIT_SET）→ 发 3 张职业招募券。
///
/// 官方顺序：先校验有对局（无局 400 RLV2_NO_ACTIVE_GAME），再判断 RECRUIT pending 不存在
/// 或 tickets 非空时幂等返回；成功时删除 RECRUIT_SET 事件、按 select 发券，
/// 最后把券 index 写回 GAME_INIT_RECRUIT 的 tickets。
pub fn choose_initial_recruit_set(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    select: &str,
) -> Result<(), RuleError> {
    let mut candidate = state.fork();
    if choose_initial_recruit_set_inner(&mut candidate, pkg, now, select)? {
        *state = candidate;
    }
    Ok(())
}

fn choose_initial_recruit_set_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    select: &str,
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let pool_config = active_pool_config(state, &theme)?;
    let Some(game_mode) = state
        .get(&["rlv2", "current", "game", "mode"])
        .and_then(|v| v.as_str().map(str::to_string))
    else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = state.get(&["rlv2", "current", "player"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let is_blackstream = theme == "rogue_6";
    let is_monthly = game_mode == "MONTH_TEAM";
    let Some(first) = pending.first() else {
        return Ok(false);
    };
    if player["state"].as_str() != Some("INIT")
        || first["type"].as_str() != Some("GAME_INIT_RECRUIT_SET")
        || !first
            .pointer("/content/initRecruitSet/option")
                        .and_then(Value::as_array)
                        .is_some_and(|options| options.iter().any(|value| value.as_str() == Some(select)))
    {
        return Ok(false);
    }
    if is_blackstream
        && select == "recruit_group_random"
        && !super::blackstream_opening::random_group_unlocked(state)
    {
        return Ok(false);
    }
    let Some(recruit_index) = pending
        .iter()
        .position(|e| e.get("type").and_then(Value::as_str) == Some("GAME_INIT_RECRUIT"))
    else {
        return Ok(false);
    };
    let tickets_empty = pending[recruit_index]
        .get("content")
        .and_then(|c| c.get("initRecruit"))
        .and_then(|c| c.get("tickets"))
        .and_then(Value::as_array)
        .map(|t| t.is_empty())
        .unwrap_or(false);
    if !tickets_empty {
        return Ok(false);
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
    let mut picked = if theme == "rogue_5" && is_monthly {
        super::jiyuan_progress::monthly_tickets(&theme, select, now, pool_config.as_ref())
    } else if is_blackstream {
        blackstream_initial_tickets(
            state,
            &current,
            &detail,
            select,
            is_monthly,
            pool_config.as_ref(),
        )?
    } else if theme == "rogue_2" && is_monthly {
        super::caerula_modes::monthly_tickets(&theme, select, now, pool_config.as_ref())
    } else {
        pick_recruit_tickets(
            pkg,
            &theme,
            &detail,
            select,
            &game_mode,
            now,
            pool_config.as_ref(),
        )
    };
    let regular_count = picked.len();
    picked.extend(initial_recruit_bonus_tickets(
        pkg,
        &theme,
        &detail,
        &current,
        now,
        select,
        pool_config.as_ref(),
    ));
    if picked.is_empty() {
        return Err(RuleError::internal("开局招募组合没有可用招募券"));
    }

    let mut inventory = state
        .get(&["rlv2", "current", "inventory"])
        .unwrap_or_else(|| json!({ "relic": {}, "recruit": {} }));
    let mut recruit_map = inventory
        .get("recruit")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut tickets = Vec::new();
    for (order, ticket) in picked.iter().enumerate() {
        let index = next_slot_index(recruit_map.keys(), "t_", 1);
        recruit_map.insert(
            index.clone(),
            json!({
                "index": index,
                "id": ticket,
                "state": 0,
                "list": [],
                "result": null,
                "ts": now,
                "from": "initial",
                "mustExtra": i64::from((is_blackstream && ticket == RL06_RANDOM_TICKET) || (theme == "rogue_1" && ticket.ends_with("_sp"))),
                "needAssist": theme != "rogue_1" || order < regular_count,
            }),
        );
        tickets.push(json!(index));
    }
    if let Some(obj) = inventory.as_object_mut() {
        obj.insert("recruit".into(), Value::Object(recruit_map));
    }

    if let Some(obj) = player.as_object_mut() {
        let mut rest: Vec<Value> = Vec::new();
        for (i, e) in pending.iter().enumerate() {
            if i == recruit_index {
                let mut event = e.clone();
                if let Some(init) = event
                    .get_mut("content")
                    .and_then(|c| c.get_mut("initRecruit"))
                    .and_then(Value::as_object_mut)
                {
                    init.insert("tickets".into(), Value::Array(tickets.clone()));
                    if (is_blackstream || theme == "rogue_5") && is_monthly {
                        show_blackstream_practitioner(&current, &detail, init);
                    }
                }
                rest.push(event);
            } else if e.get("type").and_then(Value::as_str) != Some("GAME_INIT_RECRUIT_SET") {
                rest.push(e.clone());
            }
        }
        obj.insert("pending".into(), Value::Array(rest));
    }
    if is_blackstream {
        crate::ext::ext_set(
            state,
            &["rlv2", "run", "initialRecruitGroup"],
            json!(select),
        )?;
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    Ok(true)
}

fn has_recruit_pending(player: &Value, ticket_index: &str) -> bool {
    player
        .get("pending")
        .and_then(Value::as_array)
        .is_some_and(|pending| {
            pending.iter().any(|event| {
                event["type"].as_str() == Some("RECRUIT")
                    && event
                        .pointer("/content/recruit/ticket")
                        .and_then(Value::as_str)
                        == Some(ticket_index)
            })
        })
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
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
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

fn unavailable_once_relics(state: &mut PlayerState, ticket_index: &str) -> Vec<String> {
    let effects = crate::ext::ext_get(state, RECRUIT_EFFECT_STATE).unwrap_or_else(|| json!({}));
    let mut slots = effects["onceSpent"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if let Some(reservations) = effects["onceReserved"].as_object() {
        for (reserved_ticket, reserved_slots) in reservations {
            if reserved_ticket == ticket_index {
                continue;
            }
            slots.extend(
                reserved_slots
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned),
            );
        }
    }
    slots.sort();
    slots.dedup();
    slots
}

fn reserved_limited_direct_tickets(state: &mut PlayerState, ticket_index: &str) -> i64 {
    crate::ext::ext_get(state, RECRUIT_EFFECT_STATE)
        .and_then(|effects| {
            effects
                .get("limitedDirect")
                .and_then(Value::as_object)
                .map(|tickets| {
                    tickets
                        .iter()
                        .filter(|(ticket, options)| {
                            ticket.as_str() != ticket_index
                                && options
                                    .as_array()
                                    .is_some_and(|options| !options.is_empty())
                        })
                        .count() as i64
                })
        })
        .unwrap_or(0)
}

fn save_ticket_recruit_effects(
    state: &mut PlayerState,
    ticket_index: &str,
    once_slots_by_option: &BTreeMap<String, Vec<String>>,
    limited_direct_options: &[String],
    replace_prefix: Option<&str>,
) -> Result<bool, RuleError> {
    if replace_prefix.is_none()
        && once_slots_by_option.is_empty()
        && limited_direct_options.is_empty()
    {
        return Ok(false);
    }
    let mut effects = crate::ext::ext_get(state, RECRUIT_EFFECT_STATE).unwrap_or_else(|| {
        json!({
            "onceSpent": [],
            "onceReserved": {},
            "onceOptions": {},
            "limitedDirect": {},
        })
    });
    let before = effects.clone();
    let mut once_options = effects["onceOptions"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut ticket_options = once_options
        .get(ticket_index)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(prefix) = replace_prefix {
        ticket_options.retain(|option, _| !option.starts_with(prefix));
    }
    for (option, slots) in once_slots_by_option {
        let mut option_slots = ticket_options
            .get(option)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for slot in slots {
            if !option_slots
                .iter()
                .any(|value| value.as_str() == Some(slot))
            {
                option_slots.push(json!(slot));
            }
        }
        ticket_options.insert(option.clone(), Value::Array(option_slots));
    }
    let mut reserved_slots = BTreeSet::new();
    for slots in ticket_options.values().filter_map(Value::as_array) {
        reserved_slots.extend(slots.iter().filter_map(Value::as_str).map(str::to_owned));
    }
    if ticket_options.is_empty() {
        once_options.remove(ticket_index);
    } else {
        once_options.insert(ticket_index.to_owned(), Value::Object(ticket_options));
    }
    effects["onceOptions"] = Value::Object(once_options);

    let mut reservations = effects["onceReserved"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    if reserved_slots.is_empty() {
        reservations.remove(ticket_index);
    } else {
        reservations.insert(
            ticket_index.to_owned(),
            Value::Array(reserved_slots.into_iter().map(Value::String).collect()),
        );
    }
    effects["onceReserved"] = Value::Object(reservations);

    let mut limited_direct = effects["limitedDirect"]
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut options = limited_direct
        .get(ticket_index)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(prefix) = replace_prefix {
        options.retain(|value| {
            !value
                .as_str()
                .is_some_and(|option| option.starts_with(prefix))
        });
    }
    for option in limited_direct_options {
        if !options.iter().any(|value| value.as_str() == Some(option)) {
            options.push(json!(option));
        }
    }
    if options.is_empty() {
        limited_direct.remove(ticket_index);
    } else {
        limited_direct.insert(ticket_index.to_owned(), Value::Array(options));
    }
    effects["limitedDirect"] = Value::Object(limited_direct);
    if before == effects {
        return Ok(false);
    }
    crate::ext::ext_set(state, RECRUIT_EFFECT_STATE, effects)?;
    Ok(true)
}

fn finish_ticket_recruit_effects(
    state: &mut PlayerState,
    ticket_index: &str,
    option_id: Option<&str>,
    recruited: bool,
) -> Result<(), RuleError> {
    let Some(mut effects) = crate::ext::ext_get(state, RECRUIT_EFFECT_STATE) else {
        return Ok(());
    };
    let once_slots = option_id
        .and_then(|option| {
            effects["onceOptions"]
                .get(ticket_index)
                .and_then(|options| options.get(option))
        })
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut once_spent = effects["onceSpent"].as_array().cloned().unwrap_or_default();
    if recruited {
        for slot in once_slots {
            if !once_spent.iter().any(|value| value == &slot) {
                once_spent.push(slot);
            }
        }
        effects["onceSpent"] = Value::Array(once_spent);
    }
    if let Some(reservations) = effects["onceReserved"].as_object_mut() {
        reservations.remove(ticket_index);
    }
    if let Some(options) = effects["onceOptions"].as_object_mut() {
        options.remove(ticket_index);
    }
    let limited_direct = effects["limitedDirect"]
        .get(ticket_index)
        .and_then(Value::as_array)
        .is_some_and(|options| {
            recruited
                && option_id.is_some_and(|option_id| {
                    options
                        .iter()
                        .any(|value| value.as_str() == Some(option_id))
                })
        });
    if let Some(options) = effects["limitedDirect"].as_object_mut() {
        options.remove(ticket_index);
    }
    crate::ext::ext_set(state, RECRUIT_EFFECT_STATE, effects)?;
    if limited_direct {
        let used = crate::ext::ext_get_i64(state, super::blackstream_bands::DIRECT_RECRUITS_USED)
            .unwrap_or(0);
        crate::ext::ext_set_i64(
            state,
            super::blackstream_bands::DIRECT_RECRUITS_USED,
            used.saturating_add(1),
        )?;
    }
    Ok(())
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

fn stash_recruit_pool(detail: &Record<'_>, theme: &str, pool_id: &str) -> Vec<String> {
    let Some(tickets) = detail.list("StashableTickets") else {
        return Vec::new();
    };
    let special_only = matches!(pool_id, "pool_recruit_band_23_2" | "pool_recruit_spband");
    let mut pool = (0..tickets.len())
        .filter_map(|index| tickets.table(index)?.str("Key").map(str::to_owned))
        .filter(|id| id.starts_with(&format!("{theme}_recruit_ticket_")))
        .filter(|id| !special_only || id.ends_with("_sp"))
        .collect::<Vec<_>>();
    pool.sort();
    pool
}

pub(super) fn reward_stashed_recruit_on_floor(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    current: &mut Value,
    zone: i64,
    now: i64,
) -> Result<bool, RuleError> {
    let Some(theme) = current.pointer("/game/theme").and_then(Value::as_str) else {
        return Ok(false);
    };
    if theme != "rogue_5" {
        return Ok(false);
    }
    let mut inventory = current
        .get("inventory")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let Some(relics) = inventory.get("relic").and_then(Value::as_object) else {
        return Ok(false);
    };
    let mut entries: Vec<_> = relics.iter().collect();
    entries.sort_by(|left, right| left.0.cmp(right.0));
    let limit = super::training_effects::stash_limit(detail, theme, &inventory, 0).max(0) as usize;
    let mut stash = inventory
        .get("stashRecruit")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if stash.len() >= limit {
        return Ok(false);
    }
    let pool_config = active_pool_config(state, theme)?;
    let mut changed = false;
    for (slot, relic) in entries {
        if relic["used"].as_bool() == Some(true) {
            continue;
        }
        let Some(id) = relic["id"].as_str() else {
            continue;
        };
        let Some(buffs) = relic_buffs(pkg, theme, id) else {
            continue;
        };
        for (buff_index, buff) in buffs.iter().enumerate() {
            if buff.key != "zone_into_reward_stash_recruit" {
                continue;
            }
            let Some(pool_id) = buff.text("id") else {
                continue;
            };
            let pool = stash_recruit_pool(detail, theme, &pool_id);
            let count = buff
                .num("count")
                .map(|count| {
                    if count.is_finite() {
                        (count.max(0.0) as usize).min(15)
                    } else {
                        0
                    }
                })
                .unwrap_or(1);
            if count == 0 {
                continue;
            }
            for draw in 0..count {
                if stash.len() >= limit {
                    break;
                }
                let Some(ticket_id) = pick_pool_n(
                    seed(
                        now,
                        theme,
                        &format!("floor-stash|{zone}|{slot}|{buff_index}|{draw}"),
                    ),
                    &pool,
                    1,
                    pool_config.as_ref(),
                    PoolKind::RecruitTicket,
                )
                .into_iter()
                .next() else {
                    break;
                };
                let Some(stashed_id) = stashed_ticket_id(detail, &ticket_id) else {
                    continue;
                };
                stash.push(json!(stashed_id));
                changed = true;
            }
        }
    }
    if changed {
        inventory["stashRecruit"] = Value::Array(stash);
        current["inventory"] = inventory;
    }
    Ok(changed)
}

/// 招募链结果（切片 184）：顶层 chars + 是否真的改了档（false = 200 空 delta，不写 WAL）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecruitOutcome {
    /// recruitChar 成功时返回的 chars（官方是完整养成结构的单元素数组）。
    pub chars: Vec<Value>,
    pub pushes: Vec<Value>,
    /// 是否真的写了状态；false 时 shard 不写 WAL。
    pub changed: bool,
}

fn profession_id(profession: &str) -> Option<i64> {
    match profession {
        "WARRIOR" => Some(0),
        "SNIPER" => Some(1),
        "TANK" => Some(2),
        "MEDIC" => Some(3),
        "SUPPORT" => Some(4),
        "CASTER" => Some(5),
        "SPECIAL" => Some(6),
        "PIONEER" => Some(9),
        _ => None,
    }
}

const AMIYA: &str = "char_002_amiya";

/// 多职业券优先保留当前形态；单职业券选择与券一致的已解锁形态。
fn amiya_ticket_form<'a>(
    source: &Value,
    base_matches: bool,
    forms: &'a [super::recruit_effects::HopeProfession<'a>],
    matches: impl Fn(i64) -> bool,
) -> Option<&'a str> {
    let current = source["currentTmpl"].as_str().unwrap_or(AMIYA);
    forms.iter().find(|form| form.template_id == current && matches(form.mask))
        .map(|form| form.template_id)
        .or_else(|| base_matches.then_some(AMIYA))
        .or_else(|| forms.iter().find(|form| matches(form.mask)).map(|form| form.template_id))
}

fn project_amiya_ticket_form(pkg: &Package, source: &Value, form: &str) -> Option<Value> {
    let mut source = source.as_object()?.clone();
    let mut templates = source.get("tmpl").and_then(Value::as_object).cloned().unwrap_or_default();
    for id in [AMIYA, form] {
        if !templates.get(id).is_some_and(Value::is_object) {
            let template = crate::char_ops::initial_template_profile(pkg, &source, AMIYA, id)?;
            templates.insert(id.to_owned(), Value::Object(template));
        }
    }
    source.insert("tmpl".into(), Value::Object(templates));
    source.insert("currentTmpl".into(), json!(form));
    Some(Value::Object(source))
}

fn ticket_allows_profession(info: &Record<'_>, profession: &str) -> bool {
    let Some(id) = profession_id(profession) else {
        return false;
    };
    info.list("ProfessionList")
        .is_some_and(|list| (0..list.len()).any(|index| list.i64(index) == Some(id)))
}

fn ticket_allows_rarity(info: &Record<'_>, rarity: i64) -> bool {
    info.list("RarityList")
        .is_some_and(|rarities| list_contains_i64(&rarities, rarity))
}

fn blackstream_initial_ticket_ready(current: &Value, id: &str) -> bool {
    if current.pointer("/player/state").and_then(Value::as_str) != Some("INIT") {
        return false;
    }
    let Some(events) = current.pointer("/player/pending").and_then(Value::as_array) else {
        return false;
    };
    let Some(tickets) = events.iter().find_map(|event| {
        (event["type"].as_str() == Some("GAME_INIT_RECRUIT"))
            .then(|| {
                event
                    .pointer("/content/initRecruit/tickets")
                    .and_then(Value::as_array)
            })
            .flatten()
    }) else {
        return false;
    };
    tickets.iter().any(|ticket| ticket.as_str() == Some(id))
        && events
            .first()
            .is_some_and(|event| match event["type"].as_str() {
            Some("GAME_INIT_RECRUIT") => true,
                Some("RECRUIT") => event
                    .pointer("/content/recruit/ticket")
                .is_some_and(|front| tickets.contains(front)),
            _ => false,
        })
}

fn ticket_allows_assist(current: &Value, ticket: &Value) -> bool {
    current
        .get("player")
        .and_then(|player| player.get("state"))
        .and_then(Value::as_str)
        == Some("INIT")
        && ticket.get("needAssist").and_then(Value::as_bool) == Some(true)
        && (!matches!(current.pointer("/game/theme").and_then(Value::as_str), Some("rogue_1" | "rogue_6"))
            || ticket["index"]
                .as_str()
                .is_some_and(|id| blackstream_initial_ticket_ready(current, id)))
}

fn stashed_ticket_id(detail: &Record<'_>, ticket_id: &str) -> Option<String> {
    if let Some(tickets) = detail.list("StashableTickets") {
    for index in 0..tickets.len() {
            let Some(entry) = tickets.table(index) else {
                continue;
            };
        if entry.str("Key") != Some(ticket_id) {
            continue;
        }
        let value = entry.table("Value")?;
            if let Some(id) = value
            .str("StashedTicketId")
            .or_else(|| value.str("stashedTicketId"))
            {
                return Some(id.to_string());
    }
        }
    }
    let fallback = format!("{ticket_id}_candle");
    recruit_ticket_info(detail, &fallback).map(|_| fallback)
}

/// 按职业冻结两类助战，后续招募只消费已下发的候选。
pub fn get_ticket_assist_list(
    state: &mut PlayerState,
    pkg: &Package,
    ticket_index: &str,
    profession: &str,
    profiles: &[Value],
) -> Result<(), RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(ticket_id) = state
        .get(&[
            "rlv2",
            "current",
            "inventory",
            "recruit",
            ticket_index,
            "id",
        ])
        .and_then(|value| value.as_str().map(str::to_string))
    else {
        return Ok(());
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(info) = recruit_ticket_info(&detail, &ticket_id) else {
        return Ok(());
    };
    if !ticket_allows_profession(&info, profession) {
        return Ok(());
    }
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(());
    };
    let Some(mut ticket) = current
        .get("inventory")
        .and_then(|value| value.get("recruit"))
        .and_then(|value| value.get(ticket_index))
        .cloned()
    else {
        return Ok(());
    };
    if ticket.get("state").and_then(Value::as_i64) != Some(1)
        || !ticket_allows_assist(&current, &ticket)
    {
        return Ok(());
    }

    let max_levels = pkg
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|record| record.int_lists("MaxLevel"))
        .unwrap_or_default();
    let band_effects = band_recruit_effect(state, pkg, &current);
    let initial = ticket["from"].as_str() == Some("initial");
    let limit = pkg
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|record| record.i64("MaxSquadAssistDisplayNum"))
        .and_then(|limit| usize::try_from(limit).ok())
        .unwrap_or(0);
    let mut normal = Vec::new();
    let mut stars = Vec::new();
    let mut used = BTreeSet::new();
    let mut next_index = 0;
    let mut once_slots_by_option = BTreeMap::new();
    let revision = super::recruit_effects::hope_pricing_revision(state);
    for orig in profiles {
        let Some(uid) = orig.get("uid").and_then(Value::as_str) else {
            continue;
        };
        let list = if orig["isStarFriend"].as_bool() == Some(true) {
            &mut stars
        } else {
            &mut normal
        };
        let Some(slots) = orig["assistCharList"].as_array() else {
            continue;
        };
        for (slot, source) in slots.iter().enumerate() {
            if list.len() >= limit {
                break;
            }
            let Some(char_id) = source["charId"].as_str() else {
                continue;
            };
            if used.contains(char_id) {
                continue;
            }
            if super::mercenary::in_troop(&current, char_id, false) {
                continue;
            }
            let base_matches = crate::quest::char_profession(pkg, char_id).as_deref() == Some(profession);
            let alternative_professions = if revision >= 2 {
                super::recruit_effects::alternative_hope_professions(pkg, char_id, source, None)
            } else {
                Vec::new()
            };
            let projected;
            let source = if revision >= 3 && char_id == AMIYA {
                let Some(mask) = profession_id(profession).map(|id| 1_i64 << id) else { continue; };
                let Some(form) = amiya_ticket_form(source, base_matches, &alternative_professions, |value| value & mask != 0)
                    else { continue; };
                if source["currentTmpl"].as_str().unwrap_or(AMIYA) == form {
                    source
                } else {
                    let Some(adjusted) = project_amiya_ticket_form(pkg, source, form) else { continue; };
                    projected = adjusted;
                    &projected
                }
            } else if base_matches {
                source
            } else {
                continue;
            };
            let rarity = pkg
                .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
                .and_then(|row| row.i64("Rarity"));
            if theme == "rogue_6"
                && !rarity.is_some_and(|rarity| ticket_allows_rarity(&info, rarity))
            {
                continue;
            }
            let Some(mut recruit) =
                build_assist_recruit_candidate(pkg, &theme, next_index, source, &max_levels)
            else {
                continue;
            };
            if let Some(rarity) = rarity {
                let new_pricing = revision >= 2;
                let best_profession_only = revision >= 3 && char_id == AMIYA;
                let base = recruit_population_for(&theme, rarity)
                    + if new_pricing { super::sarkaz_mechanics::tinman_recruit_hope_delta(&theme, source) } else { 0 };
                let base = base + difficulty_hope_delta(pkg, &current, rarity, initial);
                let effects = candidate_effects(
                    state,
                    pkg,
                    &current,
                    char_id,
                    &alternative_professions,
                    best_profession_only,
                    false,
                    0,
                    ticket_index,
                    &format!("assist:{profession}:{uid}:{char_id}"),
                );
                let effect_key = format!("assist:{profession}:{uid}:{char_id}");
                if !effects.recruit_cost_once_slots.is_empty() {
                    once_slots_by_option
                        .insert(effect_key.clone(), effects.recruit_cost_once_slots);
                }
                if effects.direct_upgrade && source["evolvePhase"].as_i64() == Some(2) {
                    project_direct_upgrade(source, &mut recruit);
                }
                let cost = super::training_effects::hope_cost(
                    state,
                    pkg,
                    &theme,
                    char_id,
                    base + band_effects.hope_delta(pkg, char_id, &alternative_professions, best_profession_only, false) + effects.cost_delta,
                    false,
                );
                recruit["population"] = json!(cost.max(0));
            }
            project_capped_skills(pkg, &mut recruit);
            super::training_effects::project_char(state, &theme, char_id, &mut recruit);
            let mut shown = orig.clone();
            shown["assistSlotIndex"] = json!(slot);
            // 原生候选卡片读取 orig 的对应槽位；实际招募使用同一形态的 recruit。
            shown["assistCharList"][slot] = source.clone();
            list.push(json!({ "orig": shown, "recruit": recruit }));
            used.insert(char_id);
            next_index += 1;
        }
    }

    for (key, entries) in [("assistList", normal), ("starFriendAssistList", stars)] {
        if !ticket[key].is_object() {
            ticket[key] = json!({});
        }
        ticket[key][profession] = Value::Array(entries);
    }
    current["inventory"]["recruit"][ticket_index] = ticket;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].take(),
    )?;
    save_ticket_recruit_effects(
        state,
        ticket_index,
        &once_slots_by_option,
        &[],
        Some(&format!("assist:{profession}:")),
    )?;
    Ok(())
}

fn build_assist_recruit_candidate(
    pkg: &Package,
    theme: &str,
    index: usize,
    source: &Value,
    max_levels: &[Vec<i64>],
) -> Option<Value> {
    let char_id = source.get("charId").and_then(Value::as_str)?;
    let character = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)?;
    let rarity = character.i64("Rarity").unwrap_or(-1);
    let source_evolve = source
        .get("evolvePhase")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let mut evolve_phase = source_evolve;
    let mut level = source.get("level").and_then(Value::as_i64).unwrap_or(1);
    if source_evolve == 2 {
        evolve_phase = 1;
        level = max_levels
            .get(usize::try_from(rarity).ok()?)
            .and_then(|row| row.get(1))
            .copied()
            .unwrap_or(1);
    }
    let mut candidate = json!({
        "instId": index.to_string(),
        "type": "ASSIST",
        "population": recruit_population_for(theme, rarity),
        "isUpgrade": false,
        "charId": char_id,
        "evolvePhase": evolve_phase,
        "level": level,
        "exp": 0,
        "favorPoint": source.get("favorPoint").map(value_round_i64).unwrap_or(0),
        "potentialRank": source.get("potentialRank").and_then(Value::as_i64).unwrap_or(0),
        "mainSkillLvl": source.get("mainSkillLvl").and_then(Value::as_i64).unwrap_or(1),
        "skills": source.get("skills").cloned().unwrap_or_else(|| json!([])),
        "defaultSkillIndex": 0,
        "skin": source.get("skinId").cloned().unwrap_or(Value::Null),
        "upgradeLimited": source_evolve == 2,
        "upgradePhase": 0,
        "charBuff": [],
        "isCure": false,
        "troopInstId": "0",
    });
    if let Some(object) = candidate.as_object_mut() {
        for field in ["currentEquip", "equip", "currentTmpl", "tmpl"] {
            if let Some(value) = source.get(field).filter(|value| !value.is_null()) {
                object.insert(field.to_string(), value.clone());
            }
        }
    }
    Some(candidate)
}

pub(super) fn project_capped_skills(pkg: &Package, candidate: &mut Value) {
    let Some(phase) = candidate["evolvePhase"].as_i64().filter(|phase| *phase < 2) else {
        return;
    };
    let Some(char_id) = candidate["charId"].as_str().map(str::to_owned) else {
        return;
    };
    let level = candidate["level"].as_i64().unwrap_or(1);
    let base = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, &char_id);
    if let Some(available) = base.as_ref().and_then(|row| row.list("Skills")) {
        cap_skill_profile(pkg, &available, (phase, level), candidate);
    }
    // 升变标识也会用于查找召唤物，只有内容包登记了升变的干员才能使用它。
    if candidate["currentTmpl"] == char_id
        && base.is_some()
        && pkg.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, &char_id).is_none()
        && candidate["tmpl"].as_object().is_some_and(|profiles| {
            profiles.len() == 1 && profiles.contains_key(&char_id)
        })
    {
        if let Some(candidate) = candidate.as_object_mut() {
            candidate.remove("currentTmpl");
            candidate.remove("tmpl");
        }
    }
    if let Some(templates) = candidate.get_mut("tmpl").and_then(Value::as_object_mut) {
        for (id, profile) in templates {
            let definition = if *id == char_id {
                base.clone()
            } else {
                pkg.record(CHAR_PATCH_TABLE, "PatchChars", id)
            };
            if let Some(available) = definition.and_then(|row| row.list("Skills")) {
                cap_skill_profile(pkg, &available, (phase, level), profile);
            }
        }
    }
}

fn cap_skill_profile(
    pkg: &Package,
    available: &List<'_>,
    effective_level: (i64, i64),
    profile: &mut Value,
) {
    let preferred = profile["defaultSkillIndex"]
        .as_i64()
        .and_then(|index| usize::try_from(index).ok());
    let Some(skills) = profile.get_mut("skills").and_then(Value::as_array_mut) else {
        return;
    };
    for (index, skill) in skills.iter_mut().enumerate() {
        let Some(skill) = skill.as_object_mut() else {
            continue;
        };
        let skill_id = skill.get("skillId").and_then(Value::as_str);
        let matches = |row: &Record<'_>| row.str("SkillId") == skill_id;
        let row = available.table(index).filter(matches).or_else(|| {
            (0..available.len()).filter_map(|i| available.table(i)).find(matches)
        });
        if let Some(row) = row {
            let condition = row.table("InitialUnlockCond").or_else(|| row.table("UnlockCond"));
            let required = (
                condition.as_ref().and_then(|row| row.i64("Phase")).unwrap_or(0),
                condition.as_ref().and_then(|row| row.i64("Level")).unwrap_or(0),
            );
            skill.insert("unlock".into(), json!(i64::from(effective_level >= required)));
        }
        skill.insert("specializeLevel".into(), json!(0));
    }
    let unlocked = |skill: &Value| skill["unlock"] == 1 || skill["unlock"] == true;
    let selected = preferred
        .filter(|&index| skills.get(index).is_some_and(unlocked))
        .or_else(|| skills.iter().position(unlocked))
        .map_or(-1, |index| index as i64);
    profile["defaultSkillIndex"] = json!(selected);
    if let Some(equip) = profile["currentEquip"].as_str()
        .and_then(|id| pkg.record("uniequip_table", "EquipDict", id))
    {
        let required = (
            equip.i64("UnlockEvolvePhase").unwrap_or(0),
            equip.i64("UnlockLevel").unwrap_or(0),
        );
        if effective_level < required {
            profile["currentEquip"] = Value::Null;
        }
    }
}

pub(crate) fn repair_recruit_skills(state: &mut PlayerState, pkg: &Package, current: &mut Value) {
    super::training_effects::repair_emergency_machinist(state, pkg, current);
    if let Some(chars) = current.pointer_mut("/troop/chars").and_then(Value::as_object_mut) {
        for operator in chars.values_mut() {
            project_capped_skills(pkg, operator);
        }
    }
    let Some(tickets) = current.pointer_mut("/inventory/recruit").and_then(Value::as_object_mut)
    else {
        return;
    };
    for ticket in tickets.values_mut() {
        if let Some(candidates) = ticket.get_mut("list").and_then(Value::as_array_mut) {
            for candidate in candidates {
                project_capped_skills(pkg, candidate);
            }
        }
        if let Some(result) = ticket.get_mut("result") {
            project_capped_skills(pkg, result);
        }
        for key in ["assistList", "starFriendAssistList"] {
            if let Some(lists) = ticket.get_mut(key).and_then(Value::as_object_mut) {
                for entries in lists.values_mut().filter_map(Value::as_array_mut) {
                    for entry in entries {
                        if let Some(candidate) = entry.get_mut("recruit") {
                            project_capped_skills(pkg, candidate);
                        }
                    }
                }
            }
        }
    }
}

/// 仅从 getTicketAssistList 已落盘的快照中消费助战选择。
pub fn recruit_assist_char(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ticket_index: &str,
    profession: &str,
    assist_uid: &str,
    assist_char_id: &str,
) -> Result<RecruitOutcome, RuleError> {
    let mut candidate = state.fork();
    let outcome = recruit_assist_char_inner(
        &mut candidate,
        pkg,
        now,
        ticket_index,
        profession,
        assist_uid,
        assist_char_id,
    )?;
    if outcome.changed {
        super::sami_modes::refresh_investigation_tasks(&mut candidate, pkg)?;
        *state = candidate;
    }
    Ok(outcome)
}

fn recruit_assist_char_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    ticket_index: &str,
    profession: &str,
    assist_uid: &str,
    assist_char_id: &str,
) -> Result<RecruitOutcome, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    let Some(mut ticket) = recruit.get(ticket_index).cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    if ticket.get("state").and_then(Value::as_i64) == Some(2) {
        let result = ticket.get("result").cloned().unwrap_or(Value::Null);
        return Ok(if result.is_null() {
            RecruitOutcome::empty()
        } else {
            RecruitOutcome {
                chars: vec![result],
                ..Default::default()
            }
        });
    }
    if ticket.get("state").and_then(Value::as_i64) != Some(1) {
        return Ok(RecruitOutcome::empty());
    }
    if !ticket_allows_assist(&current, &ticket) {
        return Ok(RecruitOutcome::empty());
    }
    let ticket_id = ticket.get("id").and_then(Value::as_str).unwrap_or_default();
    let Some(info) = recruit_ticket_info(&detail, ticket_id) else {
        return Ok(RecruitOutcome::empty());
    };
    if !ticket_allows_profession(&info, profession) {
        return Ok(RecruitOutcome::empty());
    }
    let Some(cached) = ["starFriendAssistList", "assistList"]
        .into_iter()
        .filter_map(|key| ticket[key][profession].as_array())
        .flatten()
        .find(|entry| {
            entry
                .get("orig")
                .and_then(|orig| orig.get("uid"))
                .and_then(Value::as_str)
                == Some(assist_uid)
                && entry
                    .get("recruit")
                    .and_then(|recruit| recruit.get("charId"))
                    .and_then(Value::as_str)
                    == Some(assist_char_id)
        })
    else {
        return Ok(RecruitOutcome::empty());
    };
    let Some(mut result) = cached.get("recruit").cloned() else {
        return Ok(RecruitOutcome::empty());
    };
    let matching_profession = if super::recruit_effects::hope_pricing_revision(state) >= 3
        && assist_char_id == AMIYA
    {
        let form = result["currentTmpl"].as_str().unwrap_or(AMIYA);
        if form == AMIYA {
            crate::quest::char_profession(pkg, AMIYA).as_deref() == Some(profession)
        } else {
            result["tmpl"][form].is_object()
                && super::recruit_effects::alternative_hope_professions(pkg, AMIYA, &result, None)
                    .iter()
                    .any(|candidate| candidate.template_id == form && candidate.profession == Some(profession))
        }
    } else {
        crate::quest::char_profession(pkg, assist_char_id).as_deref() == Some(profession)
    };
    if super::mercenary::in_troop(&current, assist_char_id, false)
        || !matching_profession
        || (theme == "rogue_6"
            && !pkg
                .record(CHARACTER_TABLE, CHARS_CONTAINER, assist_char_id)
                .and_then(|row| row.i64("Rarity"))
                .is_some_and(|rarity| ticket_allows_rarity(&info, rarity)))
    {
        return Ok(RecruitOutcome::empty());
    }
    let candle = mark_candle_ticket(&mut result, pkg, &theme, ticket_id);
    result["favorPoint"] = json!(crate::intimacy::load_max_favor(pkg));
    super::training_effects::project_char(state, &theme, assist_char_id, &mut result);
    project_capped_skills(pkg, &mut result);
    let mut player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let cost = result
        .get("population")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    add_recruit_population(&mut player, cost)?;

    let mut troop = current
        .get("troop")
        .cloned()
        .unwrap_or_else(|| json!({ "chars": {} }));
    let mut troop_chars = troop
        .get("chars")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let troop_index = next_troop_inst(state, &troop_chars)?;
    let mut pushes = Vec::new();
    if current["game"]["theme"].as_str() == Some("rogue_6") {
        current["inventory"] = inventory;
        let upgrade = result["isUpgrade"].as_bool() == Some(true);
        super::blackstream_relics::bind_recruit(
            pkg,
            &mut current,
            ticket["id"].as_str().unwrap_or_default(),
            upgrade,
            &mut result,
            &troop_index.to_string(),
            &mut pushes,
        );
        inventory = current["inventory"].take();
    }
    let mut troop_char = result.clone();
    if let Some(object) = troop_char.as_object_mut() {
        for key in [
            "population",
            "troopInstId",
            "isUpgrade",
            "isCure",
            "currentEquip",
            "equip",
        ] {
            object.remove(key);
        }
        object.insert("instId".into(), json!(troop_index.to_string()));
    }
    troop_chars.insert(troop_index.to_string(), troop_char);
    troop["chars"] = Value::Object(troop_chars);

    ticket["state"] = json!(2);
    ticket["list"] = json!([]);
    ticket["assistList"] = json!({});
    ticket["starFriendAssistList"] = json!({});
    let upgrade = result["isUpgrade"].as_bool() == Some(true);
    if theme == "rogue_6" {
        run_counter_add(state, &["hopeSpent"], cost);
        if upgrade {
            run_counter_add(state, &["upgradedChars"], 1);
        } else {
            run_counter_add(state, &["hiredChars"], 1);
        }
        if result["type"].as_str() == Some("FREE")
            || ticket["id"]
                .as_str()
                .is_some_and(|id| id.contains("_temp_"))
        {
            run_counter_add(state, &["tempRecruits"], 1);
        }
    }
    ticket["result"] = result.clone();
    if theme == "rogue_2" && !upgrade {
        run_counter_add(state, &["recruits"], 1);
    }
    if theme == "rogue_6" && ticket["from"].as_str() != Some("initial") {
        run_counter_add(state, &["recruits"], 1);
    }
    recruit.insert(ticket_index.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    current["inventory"] = inventory;
    current["troop"] = troop;
    let module_before = current["module"].clone();
    if theme == "rogue_1" {
        super::phantom_opening::recruit(
            state,
            pkg,
            &mut player,
            assist_char_id,
            cost,
            false,
            true,
            false,
        );
    }
    if !upgrade {
        super::caerula_modes::recruit(pkg, &current, &mut player, assist_char_id);
    }
    if theme == "rogue_2" {
        super::caerula_commission::recruited(&mut player, upgrade);
        if upgrade {
            run_counter_add(state, &["caerulaUpgrades"], 1);
        }
        super::caerula_archive::record_roster(state, pkg, &current["troop"]["chars"])?;
    }
    super::training_effects::after_recruit(state, pkg, &mut current, &mut player, &result, now, &mut pushes)?;
    if current["module"] != module_before {
        state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
    }

    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    pending.retain(|event| {
        let is_recruit = event.get("type").and_then(Value::as_str) == Some("RECRUIT");
        let same_ticket = event
            .get("content")
            .and_then(|content| content.get("recruit"))
            .and_then(|recruit| recruit.get("ticket"))
            .and_then(Value::as_str)
            == Some(ticket_index);
        !(is_recruit && same_ticket)
    });
    player["pending"] = Value::Array(pending);
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].clone(),
    )?;
    state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
    super::sarkaz_mechanics::refresh_troop(state, pkg)?;
    scrap::on_recruit(state)?;
    super::training::recruit(state, &current, &result, candle)?;
    super::collection::recruit(state, pkg, now, assist_char_id)?;
    super::common::run_counter_add(state, &["assistRecruits"], 1);
    finish_ticket_recruit_effects(
        state,
        ticket_index,
        Some(&format!(
            "assist:{profession}:{assist_uid}:{assist_char_id}"
        )),
        true,
    )?;
    Ok(RecruitOutcome {
        chars: vec![result],
        pushes,
        changed: true,
    })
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

pub(super) fn stashed_ticket_count(current: &Value) -> usize {
    current
        .pointer("/inventory/stashRecruit")
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

/// 将未使用的非初始招募券收纳到后续对局可用的存票区。
pub fn stash_recruit_ticket(
    state: &mut PlayerState,
    pkg: &Package,
    ticket_index: &str,
) -> Result<bool, RuleError> {
    let mut candidate = state.fork();
    let changed = stash_recruit_ticket_inner(&mut candidate, pkg, ticket_index)?;
    if changed {
        *state = candidate;
    }
    Ok(changed)
}

fn stash_recruit_ticket_inner(
    state: &mut PlayerState,
    pkg: &Package,
    ticket_index: &str,
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(false);
    };
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(false);
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(false);
    };
    let Some(mut ticket) = recruit.get(ticket_index).cloned() else {
        return Ok(false);
    };
    let state_value = ticket.get("state").and_then(Value::as_i64).unwrap_or(0);
    if state_value >= 2 || ticket.get("from").and_then(Value::as_str) == Some("initial") {
        return Ok(false);
    }
    let ticket_id = ticket.get("id").and_then(Value::as_str).unwrap_or_default();
    let Some(stashed_id) = stashed_ticket_id(&detail, ticket_id) else {
        return Ok(false);
    };
    if ticket["from"].as_str() == Some("stash") {
        return Ok(false);
    }
    let limit = if matches!(theme.as_str(), "rogue_5" | "rogue_6") {
        super::training_effects::stash_limit(&detail, &theme, &inventory, 0)
    } else {
        detail
            .table("GameConst")
            .and_then(|row| row.i64("RecruitStashMaxNum"))
            .unwrap_or(0)
    }
    .max(0) as usize;
    let mut stash = inventory
        .get("stashRecruit")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if limit == 0 || stash.len() >= limit {
        return Ok(false);
    }
    stash.push(json!(stashed_id));
    inventory["stashRecruit"] = Value::Array(stash);
    ticket["state"] = json!(3);
    ticket["list"] = json!([]);
    recruit.insert(ticket_index.to_string(), ticket);
    finish_ticket_recruit_effects(state, ticket_index, None, false)?;
    inventory["recruit"] = Value::Object(recruit);
    current["inventory"] = inventory;
    let mut player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    pending.retain(|event| {
        event.get("type").and_then(Value::as_str) != Some("RECRUIT")
            || event
                .get("content")
                .and_then(|content| content.get("recruit"))
                .and_then(|recruit| recruit.get("ticket"))
                .and_then(Value::as_str)
                != Some(ticket_index)
    });
    player["pending"] = Value::Array(pending);
    current["player"] = player;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].clone(),
    )?;
    state.set_value(&["rlv2", "current", "player"], current["player"].clone())?;
    Ok(true)
}

/// 取出一张存票并立即激活；候选使用业务时间确定性生成。
pub fn use_stashed_ticket(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<bool, RuleError> {
    let mut candidate = state.fork();
    let changed = use_stashed_ticket_inner(&mut candidate, pkg, now, id)?;
    if changed {
        *state = candidate;
    }
    Ok(changed)
}

fn use_stashed_ticket_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Ok(false);
    };
    let pending_use = if matches!(theme.as_str(), "rogue_5" | "rogue_6") {
        let Some(events) = current
            .pointer_mut("/player/pending")
            .and_then(Value::as_array_mut)
        else {
            return Ok(false);
        };
        if events.first().and_then(|event| event["type"].as_str()) != Some("USE_STASHED_TICKET") {
            return Ok(false);
        }
        if id.is_empty() {
            events.remove(0);
            let has_pending = !events.is_empty();
            current["player"]["state"] = json!(if has_pending { "PENDING" } else { "WAIT_MOVE" });
            state.set_value(&["rlv2", "current", "player"], current["player"].take())?;
            return Ok(true);
        }
        let count = events[0]["content"]["useStashedTicket"]["count"]
            .as_i64()
            .unwrap_or(0);
        if count <= 0 {
            return Ok(false);
        }
        Some(count)
    } else {
        None
    };
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(false);
    };
    let stash = inventory
        .get("stashRecruit")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let (stored_id, position) =
        if let Some(position) = stash.iter().position(|ticket| ticket.as_str() == Some(id)) {
        (id.to_string(), position)
    } else {
        let Some(ticket) = inventory
            .get("recruit")
            .and_then(|value| value.get(id))
            .and_then(Value::as_object)
        else {
            return Ok(false);
        };
        let ticket_id = ticket.get("id").and_then(Value::as_str).unwrap_or_default();
        let Some(mapped_id) = stashed_ticket_id(&detail, ticket_id) else {
            return Ok(false);
        };
            let Some(position) = stash
                .iter()
                .position(|ticket| ticket.as_str() == Some(&mapped_id))
        else {
            return Ok(false);
        };
        (mapped_id, position)
    };
    let Some(info) = recruit_ticket_info(&detail, &stored_id) else {
        return Ok(false);
    };
    let can_activate = info
        .list("ProfessionList")
        .is_some_and(|list| !list.is_empty() && profession_mask(&list) != 0)
        && info.list("RarityList").is_some();
    if !can_activate {
        return Ok(false);
    }
    let mut remaining = stash;
    remaining.remove(position);
    if let Some(count) = pending_use {
        let events = current["player"]["pending"]
            .as_array_mut()
            .expect("用券事件已校验");
        if count <= 1 || remaining.is_empty() {
            events.remove(0);
        } else {
            events[0]["content"]["useStashedTicket"]["count"] = json!(count - 1);
        }
        state.set_value(&["rlv2", "current", "player"], current["player"].clone())?;
    }
    inventory["stashRecruit"] = Value::Array(remaining);
    current["inventory"] = inventory;
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].clone(),
    )?;

    let ticket_index = add_recruit_ticket_entry(&mut current, &stored_id, now);
    if let Some(ticket) = current
        .get_mut("inventory")
        .and_then(|value| value.get_mut("recruit"))
        .and_then(|value| value.get_mut(&ticket_index))
    {
        ticket["from"] = json!("stash");
        ticket["needAssist"] = json!(theme != "rogue_5");
    }
    state.set_value(
        &["rlv2", "current", "inventory"],
        current["inventory"].clone(),
    )?;
    active_recruit_ticket(state, pkg, now, &ticket_index)
}

impl RecruitOutcome {
    fn empty() -> Self {
        Self::default()
    }
}

/// 招募候选的希望在内容包里没有表（report §3 / tmp/s185 NOTES 标 WEAK）：
/// rogue_5/6 是 [0,0,0,0,2,6]，其余主题 [0,0,0,2,3,6]（参考实现 recruit.ts:221-233）。
fn band_recruit_effect(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
) -> super::blackstream_bands::RecruitEffects {
    let used =
        crate::ext::ext_get_i64(state, super::blackstream_bands::DIRECT_RECRUITS_USED).unwrap_or(0);
    super::blackstream_bands::recruit_effect(pkg, current, used)
}

pub(super) fn owned_operator(state: &mut PlayerState, result: &Value) -> Option<Value> {
    let id = result["charId"].as_str()?;
    state
        .get(&["troop", "chars"])?
        .as_object()?
        .values()
        .find(|ch| ch["charId"].as_str() == Some(id))
        .cloned()
}

fn difficulty_hope_delta(pkg: &Package, current: &Value, rarity: i64, initial: bool) -> i64 {
    if super::caerula_difficulty::grade(current) >= 4 {
        return i64::from(rarity >= 2);
    }
    if current["game"]["theme"].as_str() == Some("rogue_3")
        && current["game"]["mode"].as_str() == Some("NORMAL")
        && current["game"]["modeGrade"].as_i64().unwrap_or(0) >= 6
    {
        return i64::from(rarity >= 3);
    }
    if initial {
        0
    } else if current["game"]["theme"] == "rogue_1" {
        i64::from(current["game"]["mode"] == "NORMAL"
            && current["game"]["modeGrade"].as_i64().unwrap_or(0) >= 9
            && current["player"]["cursor"]["zone"].as_i64().unwrap_or(0) >= 4
            && rarity == 5)
    } else {
        super::blackstream_difficulty::recruit_hope_surcharge(pkg, current, rarity)
    }
}

fn recruit_zone_id(current: &Value) -> Option<String> {
    let zone = current.pointer("/player/cursor/zone")?;
    if let Some(zone) = zone.as_str() {
        if zone.starts_with("zone_") || zone.starts_with("portal_zone_") {
            return Some(zone.to_owned());
        }
        return zone.parse::<i64>().ok().map(|zone| format!("zone_{zone}"));
    }
    zone.as_i64().map(|zone| format!("zone_{zone}"))
}

fn candidate_effects(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    char_id: &str,
    alternative_professions: &[super::recruit_effects::HopeProfession<'_>],
    best_profession_only: bool,
    upgrading: bool,
    now: i64,
    ticket_index: &str,
    candidate_key: &str,
) -> super::recruit_effects::CandidateEffects {
    let theme = current
        .pointer("/game/theme")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if theme == "rogue_6" {
        return super::recruit_effects::CandidateEffects::default();
    }
    let excluded_once_slots = unavailable_once_relics(state, ticket_index);
    let limited_direct_used =
        crate::ext::ext_get_i64(state, super::blackstream_bands::DIRECT_RECRUITS_USED)
            .unwrap_or(0)
            .saturating_add(reserved_limited_direct_tickets(state, ticket_index));
    super::recruit_effects::candidate_effects(
        pkg,
        current,
        char_id,
        alternative_professions,
        best_profession_only,
        upgrading,
        recruit_zone_id(current).as_deref(),
        seed(
            now,
            theme,
            &format!("recruit-effect|{ticket_index}|{candidate_key}"),
        ),
        limited_direct_used,
        &excluded_once_slots,
    )
}

pub(super) fn project_direct_upgrade(source: &Value, candidate: &mut Value) {
    for field in ["evolvePhase", "level", "exp"] {
        if let Some(value) = source.get(field) {
            candidate[field] = value.clone();
        }
    }
    if let Some(operator) = candidate.as_object_mut() {
        for field in ["skills", "defaultSkillIndex", "currentEquip", "equip", "currentTmpl", "tmpl"] {
            if let Some(value) = source.get(field) {
                operator.insert(field.into(), value.clone());
            } else if matches!(field, "currentTmpl" | "tmpl") {
                operator.remove(field);
            }
        }
    }
    candidate["upgradeLimited"] = json!(false);
    candidate["upgradePhase"] = json!(1);
}

fn recruit_population_for(theme: &str, rarity_idx: i64) -> i64 {
    let table = if theme == "rogue_5" || theme == "rogue_6" {
        [0, 0, 0, 0, 2, 6]
    } else {
        [0, 0, 0, 2, 3, 6]
    };
    if rarity_idx < 0 {
        return 0;
    }
    table.get(rarity_idx as usize).copied().unwrap_or(0)
}

/// RecruitTickets / UpgradeTickets 的条目（都是 dict<string, Data>，dtnext-data 只暴露 list 视图）。
fn recruit_ticket_info<'a>(detail: &Record<'a>, ticket_id: &str) -> Option<Record<'a>> {
    for field in ["RecruitTickets", "UpgradeTickets"] {
        let Some(list) = detail.list(field) else {
            continue;
        };
        for i in 0..list.len() {
            let Some(entry) = list.table(i) else { continue };
            if entry
                .str("Key")
                .map(|key| key == ticket_id)
                .unwrap_or(false)
            {
                return entry.table("Value");
            }
        }
    }
    None
}

fn list_contains_i64(list: &List<'_>, value: i64) -> bool {
    for i in 0..list.len() {
        if list.i64(i) == Some(value) {
            return true;
        }
    }
    false
}

fn mark_candle_ticket(result: &mut Value, pkg: &Package, theme: &str, ticket: &str) -> bool {
    let Some(buff) = super::training::candle_buff_for_ticket(pkg, theme, ticket) else {
        return false;
    };
    let mut buffs = result["charBuff"].as_array().cloned().unwrap_or_default();
    if !buffs.iter().any(|value| value.as_str() == Some(buff)) {
        buffs.push(json!(buff));
        result["charBuff"] = json!(buffs);
    }
    true
}

/// ProfessionCategory is the mask of ProfessionID; PIONEER uses bit 9.
fn profession_mask(list: &List<'_>) -> i64 {
    let mut mask = 0i64;
    for i in 0..list.len() {
        if let Some(id) = list.i64(i).filter(|id| (0..=9).contains(id)) {
            mask |= 1 << id;
        }
    }
    mask
}

/// 存档里的数值可能是整数或浮点（favorPoint 历史数据有过小数）；客户端只接受 int。
fn value_round_i64(value: &Value) -> i64 {
    value
        .as_i64()
        .or_else(|| value.as_f64().map(|number| number.round() as i64))
        .unwrap_or(0)
}

fn value_to_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

/// 主账号干员 → 招募候选。技能在直升和其它招募效果确定最终精英阶段后投影。
pub(super) fn build_recruit_candidate(
    source: &Value,
    index: usize,
    rarity_idx: i64,
    population: i64,
    max_levels: &[Vec<i64>],
) -> Value {
    let source_evolve = source
        .get("evolvePhase")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let mut evolve_phase = source_evolve;
    let mut level = source.get("level").and_then(Value::as_i64).unwrap_or(1);
    let mut exp = source.get("exp").and_then(Value::as_i64).unwrap_or(0);
    // 首次招募精二干员：官方降为精一满级（参考实现 recruit.ts:424-431；抓包 res1049 候选 26）。
    if source_evolve == 2 {
        evolve_phase = 1;
        exp = 0;
        if rarity_idx >= 0 {
            level = max_levels
                .get(rarity_idx as usize)
                .and_then(|row| row.get(1))
                .copied()
                .unwrap_or(1);
        }
    }
    let mut obj = Map::new();
    obj.insert("instId".into(), json!(index.to_string()));
    obj.insert(
        "charId".into(),
        json!(source.get("charId").and_then(Value::as_str).unwrap_or("")),
    );
    obj.insert("type".into(), json!("NORMAL"));
    obj.insert(
        "favorPoint".into(),
        json!(source.get("favorPoint").map(value_round_i64).unwrap_or(0)),
    );
    obj.insert(
        "potentialRank".into(),
        json!(source
            .get("potentialRank")
            .and_then(Value::as_i64)
            .unwrap_or(0)),
    );
    obj.insert(
        "mainSkillLvl".into(),
        json!(source
            .get("mainSkillLvl")
            .and_then(Value::as_i64)
            .unwrap_or(1)),
    );
    obj.insert(
        "skin".into(),
        json!(source.get("skin").and_then(Value::as_str).unwrap_or("")),
    );
    obj.insert("level".into(), json!(level));
    obj.insert("exp".into(), json!(exp));
    obj.insert("evolvePhase".into(), json!(evolve_phase));
    obj.insert(
        "defaultSkillIndex".into(),
        json!(source
            .get("defaultSkillIndex")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0)),
    );
    obj.insert(
        "skills".into(),
        source.get("skills").cloned().unwrap_or_else(|| json!([])),
    );
    obj.insert("upgradeLimited".into(), json!(true));
    obj.insert("upgradePhase".into(), json!(0));
    obj.insert("isUpgrade".into(), json!(false));
    obj.insert("isCure".into(), json!(false));
    obj.insert("population".into(), json!(population.max(0)));
    obj.insert(
        "charBuff".into(),
        source.get("charBuff").cloned().unwrap_or_else(|| json!([])),
    );
    obj.insert(
        "troopInstId".into(),
        json!(source
            .get("instId")
            .map(value_to_string)
            .unwrap_or_default()),
    );
    for key in ["master", "equip", "currentEquip", "currentTmpl", "tmpl"] {
        if let Some(value) = source.get(key) {
            if !value.is_null() {
                obj.insert(key.to_string(), value.clone());
            }
        }
    }
    Value::Object(obj)
}

fn temporary_recruit_char(
    pkg: &Package,
    current: &Value,
    rarity: i64,
    professions: i64,
    rng_seed: u64,
) -> Option<String> {
    let mut pool = pkg
        .keys(CHARACTER_TABLE, CHARS_CONTAINER)
        .unwrap_or_default()
        .into_iter()
        .filter(|id| {
            id.starts_with("char_")
                && !id.contains("amiya")
            && !super::mercenary::in_troop(current, id, false)
                && pkg
                    .record(CHARACTER_TABLE, CHARS_CONTAINER, id)
                    .is_some_and(|ch| {
                ch.i64("Rarity") == Some(rarity)
                            && ch
                                .i64("Profession")
                                .is_some_and(|profession| profession & professions != 0)
                    && ch.bool("IsNotObtainable") != Some(true)
                    })
        })
        .collect::<Vec<_>>();
    pool.sort_unstable();
    pick_n(rng_seed, &pool, 1).pop()
}

fn temporary_recruit_candidate(
    pkg: &Package,
    char_id: &str,
    index: usize,
    rarity: i64,
    direct_upgrade: bool,
    max_levels: &[Vec<i64>],
) -> Option<Value> {
    let source = super::mercenary::character(pkg, char_id, 0)?;
    let mut candidate = if direct_upgrade {
        source
    } else {
        let mut candidate = build_recruit_candidate(&source, index, rarity, 0, max_levels);
        candidate["skin"] = json!(format!("{char_id}#1"));
        candidate
    };
    let phase = candidate["evolvePhase"].as_i64().unwrap_or(1);
    for (skill, (_, unlock)) in candidate["skills"]
        .as_array_mut()?
        .iter_mut()
        .zip(official_skills(pkg, char_id))
    {
        skill["unlock"] = json!(i64::from(unlock <= phase));
        skill["specializeLevel"] = json!(if phase == 2 && unlock <= phase { 3 } else { 0 });
    }
    let equips = char_equips(pkg, char_id);
    if let Some(equip) = equips.last() {
        candidate["currentEquip"] = json!(equip.id);
        candidate["equip"] = Value::Object(
            equips
                .iter()
                .map(|equip| {
                    (
                        equip.id.clone(),
                        json!({"hide":0,"locked":0,"level":if equip.free_unlock() { 1 } else { 3 }}),
                    )
                })
                .collect(),
        );
    }
    let potential = pkg
        .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
        .and_then(|row| row.i64("MaxPotentialLevel"))
        .unwrap_or(6);
    candidate["instId"] = json!(index.to_string());
    candidate["type"] = json!("FREE");
    candidate["favorPoint"] = json!(crate::intimacy::load_max_favor(pkg));
    candidate["potentialRank"] = json!(potential.saturating_sub(1));
    candidate["population"] = json!(0);
    candidate["isUpgrade"] = json!(false);
    candidate["isCure"] = json!(false);
    candidate["troopInstId"] = json!("0");
    Some(candidate)
}

/// /rlv2/activeRecruitTicket（切片 184）：state0 → 1，生成候选 list 并前插 RECRUIT pending。
///
/// 候选池由主账号 troop.chars 和票配置 ExtraCharIds 组成，账号干员按 ProfessionList/RarityList 过滤；
/// 随机只有 FREE（extraFreeRarity 命中项里挑一个）与 THIRD_LOW（稀有度第 3 低），
/// 用 now+theme+票号派生 FNV 种子（禁止 rand()；WAL 重放 record.ts 复算一致）。
pub fn active_recruit_ticket(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<bool, RuleError> {
    let mut candidate = state.fork();
    let changed = active_recruit_ticket_inner(&mut candidate, pkg, now, id)?;
    if changed {
        *state = candidate;
    }
    Ok(changed)
}

fn active_recruit_ticket_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
) -> Result<bool, RuleError> {
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let changed = activate_recruit_ticket_in_current(state, pkg, now, id, &mut current)?;
    if changed {
        state.set_value(&["rlv2", "current", "player"], current["player"].take())?;
        state.set_value(&["rlv2", "current", "inventory"], current["inventory"].take())?;
    }
    Ok(changed)
}

fn activate_recruit_ticket_in_current(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    id: &str,
    current: &mut Value,
) -> Result<bool, RuleError> {
    let Some(theme) = current["game"]["theme"]
        .as_str()
        .filter(|theme| !theme.is_empty())
        .map(str::to_owned)
    else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(false);
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(false);
    };
    let Some(mut ticket) = recruit.get(id).cloned() else {
        return Ok(false);
    };
    let ticket_state = ticket.get("state").and_then(Value::as_i64).unwrap_or(0);
    let initial = ticket["from"].as_str() == Some("initial");
    if matches!(theme.as_str(), "rogue_1" | "rogue_6") && initial && !blackstream_initial_ticket_ready(&current, id) {
        return Ok(false);
    }
    if ticket_state == 1 {
        return ensure_recruit_pending(state, &mut current["player"], id);
    }
    if ticket_state != 0 {
        return Ok(false);
    }
    let ticket_id = ticket
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if theme == "rogue_2" && ticket_id == "rogue_2_custom_ticket_purify" {
        ticket["state"] = json!(1);
        ticket["list"] = json!(super::caerula_combat::purify_candidates(&current));
        ticket["result"] = Value::Null;
        current["inventory"]["recruit"][id] = ticket;
        ensure_recruit_pending(state, &mut current["player"], id)?;
        return Ok(true);
    }
    if theme == "rogue_5" && ticket_id == super::jiyuan_mechanics::BORROW_TICKET {
        let choices = super::jiyuan_mechanics::candle_candidates(&current);
        ticket["state"] = json!(1);
        ticket["list"] = json!(choices);
        ticket["result"] = Value::Null;
        current["inventory"]["recruit"][id] = ticket;
        return Ok(true);
    }
    let Some(info) = recruit_ticket_info(&detail, &ticket_id) else {
        return Ok(false);
    };
    let Some(professions) = info.list("ProfessionList") else {
        return Ok(false);
    };
    if professions.is_empty() {
        return Ok(false);
    }
    let Some(rarities) = info.list("RarityList") else {
        return Ok(false);
    };
    let professions = profession_mask(&professions);
    if professions == 0 {
        return Ok(false);
    }
    let max_levels = pkg
        .root_record(GAME_DATA_TABLE, GAME_DATA_CLASS)
        .and_then(|record| record.int_lists("MaxLevel"))
        .unwrap_or_default();
    let mut rows: Vec<(i64, Value)> = Vec::new();
    let mut once_slots_by_option = BTreeMap::new();
    let mut limited_direct_options = Vec::new();
    let tactical_upgrades = super::recruit_effects::caerula_tactical_upgrades(state, pkg, &current)?;
    let effects = band_recruit_effect(state, pkg, &current);
    let mut owned = std::collections::BTreeMap::new();
    let can_promote = matches!(theme.as_str(), "rogue_1" | "rogue_2" | "rogue_5" | "rogue_6");
    let candle_discount = if theme == "rogue_5" && ticket["from"].as_str() == Some("stash") {
        2
    } else {
        0
    };
    let temporary = ticket_id.contains("_recruit_ticket_temp_");
    let selected_totem_temp = if theme == "rogue_3" && !initial && !temporary {
        super::sami_totem::temporary_recruit_rarities(pkg, &current)
            .into_iter()
            .filter(|&rarity| list_contains_i64(&rarities, rarity))
            .filter_map(|rarity| {
                let seed = seed(now, &theme, &format!("totem-temp|{id}|{rarity}"));
                temporary_recruit_char(pkg, &current, rarity, professions, seed)
                    .map(|char_id| (rarity, char_id))
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    let totem_index = rng_below(
        &mut SeededRng::new(seed(now, &theme, &format!("totem-rarity|{id}"))),
        selected_totem_temp.len(),
    );
    let totem_temp = selected_totem_temp.into_iter().nth(totem_index);
    let sarkaz_temporary = super::sarkaz_challenge::guaranteed_temporary(&current, initial, &ticket_id);
    let phantom_advanced = theme == "rogue_1" && ticket_id.ends_with("_sp");
    let phantom_red = theme == "rogue_1" && ticket_id.ends_with("_red");
    let guaranteed = (theme == "rogue_6" && initial && ticket_id == RL06_RANDOM_TICKET)
        || sarkaz_temporary || phantom_advanced || phantom_red;
    let temp_rarity = if let Some((rarity, _)) = &totem_temp {
        *rarity
    } else if phantom_red {
        5
    } else if phantom_advanced || sarkaz_temporary {
        3
    } else if guaranteed {
        4
    } else {
        rarities.i64(0).unwrap_or(5)
    };
    let direct_temporary = theme == "rogue_6" && temporary && ticket_id.ends_with("_up");
    let temp_char = if let Some((_, char_id)) = totem_temp {
        Some(char_id)
    } else if temporary || guaranteed {
        let run_seed = if theme == "rogue_6" {
            super::blackstream_opening::run_seed(state, &current) as i64
        } else {
            now
        };
        Some(
            temporary_recruit_char(
                pkg,
                &current,
                temp_rarity,
                professions,
                seed(run_seed, &theme, &format!("recruit-temp|{id}")),
            )
            .ok_or_else(|| RuleError::bad_request("没有符合条件的临时干员"))?,
        )
    } else if !initial && matches!(super::caerula_modes::investigation(&current), Some(9..=12)) {
        // 条目公布临时招募出现率提高，概率未公开。按招募券实例固定抽样。
        let start = current["game"]["start"].as_i64().unwrap_or(now);
        let pick_seed = seed(start, &theme, &format!("investigation-temp|{id}"));
        let mut rng = SeededRng::new(pick_seed);
        rng_chance(&mut rng, 0.3).then(|| temporary_recruit_char(pkg, &current, temp_rarity, professions, pick_seed)).flatten()
    } else {
        None
    };
    if let Some(mut chars) = (!temporary)
        .then(|| state.get(&["troop", "chars"]))
        .flatten()
        .and_then(|value| value.as_object().cloned())
    {
        if theme == "rogue_2" && current["game"]["mode"].as_str() == Some("MONTH_TEAM") {
            if let Some(mapped) = current["troop"]["chars"].as_object().and_then(|troop| {
                troop.values().find(|member| member["type"].as_str() == Some("MONTHLY"))
            }) {
                chars.retain(|_, character| character["charId"] != mapped["charId"]);
                chars.insert("mapped".into(), mapped.clone());
            }
        }
        let mut entries: Vec<(i64, String, Value)> = chars
            .into_iter()
            .map(|(key, value)| (key.parse::<i64>().unwrap_or(i64::MAX), key, value))
            .collect();
        entries.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        let revision = super::recruit_effects::hope_pricing_revision(state);
        for (_, _, source) in entries {
            let Some(char_id) = source.get("charId").and_then(Value::as_str) else {
                continue;
            };
            if temp_char.as_deref() == Some(char_id) {
                continue;
            }
            let Some(data) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
                continue;
            };
            let profession = data.i64("Profession").unwrap_or(-1);
            let rarity = data.i64("Rarity").unwrap_or(-1);
            if !list_contains_i64(&rarities, rarity) {
                continue;
            }
            let new_pricing = revision >= 2;
            let best_profession_only = revision >= 3 && char_id == AMIYA;
            let alternative_professions = if new_pricing {
                super::recruit_effects::alternative_hope_professions(pkg, char_id, &source, Some(state))
            } else {
                Vec::new()
            };
            let base_matches = (profession & professions) != 0;
            let source = if revision >= 3 && char_id == AMIYA {
                let Some(form) = amiya_ticket_form(&source, base_matches, &alternative_professions, |value| value & professions != 0)
                    else { continue; };
                if source["currentTmpl"].as_str().unwrap_or(AMIYA) == form {
                    source
                } else {
                    let Some(adjusted) = project_amiya_ticket_form(pkg, &source, form) else { continue; };
                    adjusted
                }
            } else if base_matches {
                source
            } else {
                continue;
            };
            let Some(char_id) = source["charId"].as_str() else { continue; };
            if let Some((inst, existing)) =
                current["troop"]["chars"].as_object().and_then(|chars| {
                    chars.iter().find(|(_, ch)| {
                        ch["charId"].as_str() == Some(char_id)
                            && ch["type"].as_str() != Some(super::mercenary::STATE)
                    })
                })
            {
                if can_promote
                    && existing["upgradeLimited"].as_bool() == Some(true)
                    && source["evolvePhase"].as_i64() == Some(2)
                {
                    let costs = if matches!(theme.as_str(), "rogue_1" | "rogue_6") {
                        [0, 0, 0, 1, 2, 3]
                    } else {
                        [0, 0, 0, 1, 1, 3]
                    };
                    let base = if ticket_id.contains("_upgrade_ticket_") {
                        0
                    } else {
                        costs.get(rarity as usize).copied().unwrap_or(0)
                    };
                    let recruit_effects = candidate_effects(
                        state,
                        pkg,
                        &current,
                        char_id,
                        &alternative_professions,
                        best_profession_only,
                        true,
                        now,
                        id,
                        &format!("upgrade:{char_id}"),
                    );
                    let base =
                        base + effects.hope_delta(pkg, char_id, &alternative_professions, best_profession_only, true) + recruit_effects.cost_delta
                            + super::sarkaz_challenge::upgrade_hope(&current, true);
                    let cost =
                        super::training_effects::hope_cost(state, pkg, &theme, char_id, base, true);
                    let mut result = build_recruit_candidate(
                        &source,
                        rows.len(),
                        rarity,
                        cost.saturating_sub(candle_discount).max(0),
                        &max_levels,
                    );
                    for field in ["evolvePhase", "level", "exp"] {
                        result[field] = source[field].clone();
                    }
                    result["charBuff"] = existing["charBuff"]
                        .as_array()
                        .cloned()
                        .map(Value::Array)
                        .unwrap_or_else(|| json!([]));
                    result["upgradeLimited"] = json!(false);
                    result["upgradePhase"] = json!(1);
                    result["isUpgrade"] = json!(true);
                    result["troopInstId"] = json!(inst);
                    result["type"] = if theme == "rogue_2" && existing["type"].as_str() == Some("MONTHLY") {
                        json!("MONTHLY")
                    } else {
                        json!("UPGRADE")
                    };
                    super::training_effects::project_char(state, &theme, char_id, &mut result);
                    mark_candle_ticket(&mut result, pkg, &theme, &ticket_id);
                    rows.push((rarity, result));
                }
                continue;
            }
            if ticket_id.contains("_upgrade_ticket_") && can_promote {
                continue;
            }
            let index = rows.len();
            let recruit_effects = candidate_effects(
                state,
                pkg,
                &current,
                char_id,
                &alternative_professions,
                best_profession_only,
                false,
                now,
                id,
                &format!("operator:{char_id}"),
            );
            if !recruit_effects.recruit_cost_once_slots.is_empty() {
                once_slots_by_option.insert(
                    index.to_string(),
                    recruit_effects.recruit_cost_once_slots.clone(),
                );
            }
            let base = recruit_population_for(&theme, rarity)
                + if new_pricing { super::sarkaz_mechanics::tinman_recruit_hope_delta(&theme, &source) } else { 0 };
            let base = base
                + effects.hope_delta(pkg, char_id, &alternative_professions, best_profession_only, false)
                + recruit_effects.cost_delta
                + difficulty_hope_delta(pkg, &current, rarity, initial);
            let population =
                super::training_effects::hope_cost(state, pkg, &theme, char_id, base, false);
            let mut result = build_recruit_candidate(
                &source,
                index,
                rarity,
                population.saturating_sub(candle_discount).max(0),
                &max_levels,
            );
            super::training_effects::project_char(state, &theme, char_id, &mut result);
            let tactical_upgrade = source["evolvePhase"].as_i64() == Some(2)
                && result["upgradeLimited"].as_bool() == Some(true)
                && tactical_upgrades.contains(char_id);
            if recruit_effects.direct_upgrade || tactical_upgrade {
                project_direct_upgrade(&source, &mut result);
            }
            if recruit_effects.limited_direct_upgrade && !tactical_upgrade {
                limited_direct_options.push(index.to_string());
            }
            mark_candle_ticket(&mut result, pkg, &theme, &ticket_id);
            if theme == "rogue_6" {
                owned.insert(char_id.to_owned(), source);
            }
            rows.push((rarity, result));
        }
    }
    if let Some(char_id) = temp_char {
        let mut candidate = temporary_recruit_candidate(
            pkg,
            &char_id,
            rows.len(),
            temp_rarity,
            direct_temporary,
            &max_levels,
        )
            .ok_or_else(|| RuleError::internal("临时招募干员养成数据缺失"))?;
        super::training_effects::project_char(state, &theme, &char_id, &mut candidate);
        rows.push((temp_rarity, candidate));
    }
    if let Some(extras) = info.list("ExtraCharIds") {
        for char_id in (0..extras.len()).filter_map(|index| extras.str(index)) {
            if theme != "rogue_6" && super::mercenary::in_troop(&current, char_id, false) {
                continue;
            }
            if rows
                .iter()
                .any(|(_, candidate)| candidate["charId"].as_str() == Some(char_id))
            {
                    continue;
                }
            let Some(rarity) = pkg
                .record(CHARACTER_TABLE, CHARS_CONTAINER, char_id)
                .and_then(|row| row.i64("Rarity"))
            else {
                continue;
            };
            let Some(source) = super::mercenary::character(pkg, char_id, 0) else {
                continue;
            };
            let mut candidate =
                build_recruit_candidate(&source, rows.len(), rarity, 0, &max_levels);
                candidate["type"] = json!("THIRD_LOW");
                candidate["favorPoint"] = json!(crate::intimacy::load_max_favor(pkg));
                candidate["mainSkillLvl"] = json!(7);
                candidate["upgradeLimited"] = json!(false);
                super::training_effects::project_char(state, &theme, char_id, &mut candidate);
                rows.push((rarity, candidate));
            }
        }
    // FREE：extraFreeRarity 命中的候选中按确定性 rng 挑一个（参考实现用 random()，这里不能）。
    let free_rarities: Vec<i64> = info
        .list("ExtraFreeRarity")
        .map(|list| {
            (0..list.len())
                .filter_map(|i| list.i64(i))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if !free_rarities.is_empty() {
        let candidates: Vec<usize> = rows
            .iter()
            .enumerate()
            .filter(|(_, (rarity, result))| {
                free_rarities.contains(rarity) && result["isUpgrade"].as_bool() != Some(true)
            })
            .map(|(index, _)| index)
            .collect();
        if !candidates.is_empty() {
            let mut rng = SeededRng::new(seed(now, &theme, &format!("recruit-active|{id}")));
            let pick = (rng.next_f64() * candidates.len() as f64) as usize;
            let picked = candidates[pick.min(candidates.len() - 1)];
            rows[picked].1["type"] = json!("FREE");
            rows[picked].1["population"] = json!(0);
        }
    }
    // THIRD_LOW：按稀有度升序第 3 个（稳定排序，同稀有度保持候选顺序）。
    if theme != "rogue_6" && rows.len() >= 3 {
        let rarities: Vec<i64> = rows.iter().map(|(rarity, _)| *rarity).collect();
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by_key(|index| (rarities[*index], *index));
        let third = order[2];
        if rows[third].1["isUpgrade"].as_bool() != Some(true) {
                rows[third].1["type"] = json!("THIRD_LOW");
            }
    }
    let list: Vec<Value> = rows
        .into_iter()
        .map(|(_, mut value)| {
            if let Some(source) = value["charId"].as_str().and_then(|id| owned.get(id)) {
                effects.project_direct_recruit(pkg, source, &mut value);
            }
            project_capped_skills(pkg, &mut value);
            value
        })
        .collect();
    ticket["state"] = json!(1);
    ticket["list"] = Value::Array(list);
    ticket["result"] = json!(null);
    recruit.insert(id.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    ensure_recruit_pending(state, &mut current["player"], id)?;
    save_ticket_recruit_effects(
        state,
        id,
        &once_slots_by_option,
        &limited_direct_options,
        None,
    )?;
    current["inventory"] = inventory;
    Ok(true)
}

/// 补齐已有战后招募待办里尚未冻结的候选，沿用原发券时间。
pub(crate) fn repair_pending_reward_tickets(
    state: &PlayerState,
    pkg: &Package,
    current: &mut Value,
) -> Result<Option<Value>, RuleError> {
    let tickets = current["player"]["pending"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|event| event["type"] == "RECRUIT")
        .filter_map(|event| {
            let id = event.pointer("/content/recruit/ticket")?.as_str()?;
            let ticket = &current["inventory"]["recruit"][id];
            if ticket["state"] == 0 && ticket["from"] == "battle" {
                Some((id.to_owned(), ticket["ts"].as_i64()?))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    if tickets.is_empty() {
        return Ok(None);
    }
    let mut candidate = state.fork();
    let mut changed = false;
    for (id, now) in tickets {
        changed |= activate_recruit_ticket_in_current(&mut candidate, pkg, now, &id, current)?;
    }
    Ok(if changed { candidate.get(&["dnExt"]) } else { None })
}

/// /rlv2/recruitChar（切片 184）：state1 → 2，扣希望、移除该票 RECRUIT、troop.chars 入队。
///
/// 候选已在 active 落档，这里只做选择消费（抓包 res1051）：chars[0] 是候选原样（instId 保留
/// 选项号），troop.chars 用 1 基顺序号新增并去掉 isUpgrade/isCure/population/troopInstId。
pub fn recruit_char(
    state: &mut PlayerState,
    pkg: &Package,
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
    pkg: &Package,
    now: i64,
    ticket_index: &str,
    option_id: &str,
) -> Result<RecruitOutcome, RuleError> {
    if current_theme(state).is_none() {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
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
        if let Some(char_id) = result["charId"].as_str() {
            if super::mercenary::in_troop(&current, char_id, false) {
                let reserve = is_blackstream
                    && ticket["id"]
                        .as_str()
                    .and_then(|id| {
                        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, "rogue_6")?;
                        recruit_ticket_info(&detail, id)?.list("ExtraCharIds")
                    })
                        .is_some_and(|reserves| {
                            (0..reserves.len()).any(|index| reserves.str(index) == Some(char_id))
                        });
                if !reserve {
                    return Ok(RecruitOutcome::empty());
                }
            }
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
    let mut player = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let cost = result
        .get("population")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    add_recruit_population(&mut player, cost)?;
    let mut troop = current
        .get("troop")
        .cloned()
        .unwrap_or_else(|| json!({ "chars": {} }));
    let mut troop_chars = troop
        .get("chars")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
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
    if current.pointer("/game/theme").and_then(Value::as_str) == Some("rogue_6") {
        let upgraded = result["isUpgrade"].as_bool() == Some(true);
        run_counter_add(state, &["hopeSpent"], cost);
        if upgraded {
            run_counter_add(state, &["upgradedChars"], 1);
        } else {
            run_counter_add(state, &["hiredChars"], 1);
        }
        if result["type"].as_str() == Some("FREE")
            || ticket["id"]
                .as_str()
                .is_some_and(|id| id.contains("_temp_"))
        {
            run_counter_add(state, &["tempRecruits"], 1);
        }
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
            upgrade, false, matches!(result["type"].as_str(), Some("FREE" | "THIRD_LOW")),
        );
    }
    if current["module"] != module_before {
        state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
    }
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    pending.retain(|event| {
        let is_recruit = event.get("type").and_then(Value::as_str) == Some("RECRUIT");
        let same_ticket = event
            .get("content")
            .and_then(|content| content.get("recruit"))
            .and_then(|recruit| recruit.get("ticket"))
            .and_then(Value::as_str)
            == Some(ticket_index);
        !(is_recruit && same_ticket)
    });
    player["pending"] = Value::Array(pending);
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
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut inventory) = current.get("inventory").cloned() else {
        return Ok(false);
    };
    let Some(mut recruit) = inventory.get("recruit").and_then(Value::as_object).cloned() else {
        return Ok(false);
    };
    let Some(mut ticket) = recruit.get(id).cloned() else {
        return Ok(false);
    };
    if ticket.get("state").and_then(Value::as_i64) == Some(3) {
        return Ok(false);
    }
    let theme = current.pointer("/game/theme").and_then(Value::as_str);
    let strict_initial =
        matches!(theme, Some("rogue_1" | "rogue_6")) && ticket["from"].as_str() == Some("initial");
    if strict_initial && !blackstream_initial_ticket_ready(&current, id) {
        return Ok(false);
    }
    let stashed = ticket["from"].as_str() == Some("stash");
    ticket["state"] = json!(3);
    ticket["list"] = json!([]);
    recruit.insert(id.to_string(), ticket);
    finish_ticket_recruit_effects(state, id, None, false)?;
    inventory["recruit"] = Value::Object(recruit);
    let borrowed = inventory["recruit"][id]["id"].as_str() == Some(super::jiyuan_mechanics::BORROW_TICKET);
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    if strict_initial
        || (stashed && matches!(theme, Some("rogue_5" | "rogue_6")))
        || (borrowed && theme == Some("rogue_5"))
    {
        if let Some(pending) = current
            .pointer_mut("/player/pending")
            .and_then(Value::as_array_mut)
        {
            pending.retain(|event| {
                event["type"].as_str() != Some("RECRUIT")
                    || event
                        .pointer("/content/recruit/ticket")
                        .and_then(Value::as_str)
                        != Some(id)
            });
            state.set_value(&["rlv2", "current", "player"], current["player"].take())?;
        }
    }
    Ok(true)
}
