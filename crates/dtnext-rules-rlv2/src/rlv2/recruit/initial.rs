//! 开局招募组、主题奖励与初始券处理条件。

use super::*;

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
pub(super) const RL06_RANDOM_TICKET: &str = "rogue_6_recruit_ticket_5star";
const RL06_GROUND_TICKETS: [&str; 4] = ["pioneer", "warrior", "tank", "special"];
const RL06_RANGED_TICKETS: [&str; 4] = ["sniper", "caster", "support", "medic"];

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

pub(in crate::rlv2) fn battle_recruit_ticket_pool(detail: &Record<'_>, theme: &str) -> Vec<String> {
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
    if theme == crate::rlv2::sarkaz_mechanics::THEME {
        if let Some(tickets) = crate::rlv2::sarkaz_challenge::initial_tickets(select) {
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
    let run_seed = crate::rlv2::blackstream_opening::run_seed(state, current);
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
    let theme = common::require_theme(state)?;
    let pool_config = active_pool_config(state, &theme)?;
    let Some(game_mode) = state
        .get(&["rlv2", "current", "game", "mode"])
        .and_then(|v| v.as_str().map(str::to_string))
    else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let mut player = common::require_player(state)?;
    let pending = common::pending_slice(&player);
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
        && !crate::rlv2::blackstream_opening::random_group_unlocked(state)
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
    let detail = common::theme_detail(pkg, &theme)?;
    let current = state.get(&["rlv2", "current"]).unwrap_or(Value::Null);
    let mut picked = if theme == "rogue_5" && is_monthly {
        crate::rlv2::jiyuan_progress::monthly_tickets(&theme, select, now, pool_config.as_ref())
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
        crate::rlv2::caerula_modes::monthly_tickets(&theme, select, now, pool_config.as_ref())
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

    if let Some(events) = player["pending"].as_array_mut() {
        if let Some(init) = events[recruit_index]
            .pointer_mut("/content/initRecruit")
            .and_then(Value::as_object_mut)
        {
            init.insert("tickets".into(), Value::Array(tickets));
            if (is_blackstream || theme == "rogue_5") && is_monthly {
                show_blackstream_practitioner(&current, &detail, init);
            }
        }
        events.retain(|event| event["type"] != "GAME_INIT_RECRUIT_SET");
    }
    if theme != "rogue_2" {
        crate::rlv2::settle::record_opening(state, &inventory, select)?;
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    Ok(true)
}

pub(in crate::rlv2) fn initial_tickets_processed(pending: &[Value], current: &Value) -> bool {
    let Some(tickets) = pending
        .iter()
        .find_map(|event| event.pointer("/content/initRecruit/tickets"))
        .and_then(Value::as_array)
        .filter(|tickets| !tickets.is_empty())
    else {
        return false;
    };
    let resolved = |id: &str| {
        matches!(current["inventory"]["recruit"][id]["state"].as_i64(), Some(2 | 3))
    };
    tickets.iter().all(|id| id.as_str().is_some_and(resolved))
        && pending.iter().all(|event| {
            event["type"] == "GAME_INIT_RECRUIT"
                || pending_ticket_index(event).is_some_and(resolved)
        })
}

pub(in crate::rlv2) fn require_initial_tickets(pending: &[Value], current: &Value) -> Result<(), RuleError> {
    if initial_tickets_processed(pending, current) {
        Ok(())
    } else {
        Err(RuleError::bad_request("请先完成初始招募"))
    }
}

pub(super) fn blackstream_initial_ticket_ready(current: &Value, id: &str) -> bool {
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
