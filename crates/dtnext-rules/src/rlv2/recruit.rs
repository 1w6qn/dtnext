//! 集成战略 V2 招募券发放与招募生命周期。

use super::*;
use crate::char_growth::{GAME_DATA_CLASS, GAME_DATA_TABLE};
use crate::char_ops::{CHARACTER_TABLE, CHARS_CONTAINER};
use dtnext_data::List;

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
    let desc = recruit_group_desc(detail, select).unwrap_or_default();
    if desc.is_empty() {
        return pick_pool_n(rng_seed, &base_pool, 3, pool_config, PoolKind::RecruitTicket);
    }
    if desc.contains("随机") {
        if select.starts_with("recruit_group_m") || game_mode == "MONTH_TEAM" {
            return pick_pool_n(rng_seed, &base_pool, 2, pool_config, PoolKind::RecruitTicket);
        }
        let preferred: Vec<String> = RANDOM_TICKETS
            .iter()
            .map(|suffix| ticket_id(theme, suffix))
            .filter(|id| pool.iter().any(|suffix| ticket_id(theme, suffix) == *id))
            .collect();
        if preferred.len() == RANDOM_TICKETS.len() && pool_config.is_none() {
            return preferred;
        }
        return pick_pool_n(rng_seed, &preferred, 3, pool_config, PoolKind::RecruitTicket);
    }
    // 按中文职业名在 Desc 里出现的先后顺序取券。
    let mut hits: Vec<(usize, String)> = Vec::new();
    for (cn, en) in PROFESSIONS {
        if let Some(pos) = desc.find(cn) {
            let id = ticket_id(theme, en);
            if pool.iter().any(|suffix| ticket_id(theme, suffix) == id)
                && pool_config
                    .and_then(|config| config.weight(PoolKind::RecruitTicket, &id))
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
        return pick_pool_n(rng_seed, &base_pool, 3, pool_config, PoolKind::RecruitTicket);
    }
    out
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
    let Some(recruit_index) = pending
        .iter()
        .position(|e| e.get("type").and_then(Value::as_str) == Some("GAME_INIT_RECRUIT"))
    else {
        return Ok(());
    };
    let tickets_empty = pending[recruit_index]
        .get("content")
        .and_then(|c| c.get("initRecruit"))
        .and_then(|c| c.get("tickets"))
        .and_then(Value::as_array)
        .map(|t| t.is_empty())
        .unwrap_or(false);
    if !tickets_empty {
        return Ok(());
    }
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let picked = pick_recruit_tickets(
        pkg,
        &theme,
        &detail,
        select,
        &game_mode,
        now,
        pool_config.as_ref(),
    );

    let mut inventory = state
        .get(&["rlv2", "current", "inventory"])
        .unwrap_or_else(|| json!({ "relic": {}, "recruit": {} }));
    let mut recruit_map = inventory
        .get("recruit")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut tickets = Vec::new();
    for ticket in &picked {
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
                "mustExtra": 0,
                "needAssist": true,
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
                }
                rest.push(event);
            } else if e.get("type").and_then(Value::as_str) != Some("GAME_INIT_RECRUIT_SET") {
                rest.push(e.clone());
            }
        }
        obj.insert("pending".into(), Value::Array(rest));
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    Ok(())
}

/// 招募券入账到 inventory.recruit 的槽位 t_1/t_2/...（不生成 pending）。
///
/// 商店购买与战斗奖励共用同一槽位规则；调用方决定随后是否直接激活候选
/// （商店）或只插入 RECRUIT 待办（战斗奖励）。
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

/// 招募券入账：inventory.recruit 的槽位 t_1/t_2/...，并前插 RECRUIT pending 事件。
///
/// 官方抓包（chooseBattleReward 2025-01-20T08-26-03）：选到招募券时 inventory.recruit 新增
/// t_N（state=1 且 list 是服务端摇出的候选），pending 头部插入
/// {index:"e_N",type:"RECRUIT",content:{recruit:{ticket:"t_N"}}}。
/// 本实现没有候选生成器（招募流程未实现），只按「开局券」形状写 state=0/list=[]，
/// 由后续招募端点补齐候选（WEAK）。
pub(super) fn gain_recruit_ticket(
    state: &mut PlayerState,
    player: &mut Value,
    current: &mut Value,
    ticket_id: &str,
    now: i64,
) -> Result<(), RuleError> {
    let index = add_recruit_ticket_entry(current, ticket_id, now);
    if let Some(ticket) = current
        .get_mut("inventory")
        .and_then(|inv| inv.get_mut("recruit"))
        .and_then(|recruit| recruit.get_mut(index.as_str()))
    {
        ticket["from"] = json!("battle");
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
            "content": { "recruit": { "ticket": index } },
        }),
    );
    player["pending"] = Value::Array(pending);
    Ok(())
}

/// 招募链结果（切片 184）：顶层 chars + 是否真的改了档（false = 200 空 delta，不写 WAL）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecruitOutcome {
    /// recruitChar 成功时返回的 chars（官方是完整养成结构的单元素数组）。
    pub chars: Vec<Value>,
    /// 是否真的写了状态；false 时 shard 不写 WAL。
    pub changed: bool,
}

impl RecruitOutcome {
    fn empty() -> Self {
        Self {
            chars: Vec::new(),
            changed: false,
        }
    }
}

/// 招募候选的希望在内容包里没有表（report §3 / tmp/s185 NOTES 标 WEAK）：
/// rogue_5/6 是 [0,0,0,0,2,6]，其余主题 [0,0,0,2,3,6]（参考实现 recruit.ts:221-233）。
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

/// 招募券的 ProfessionList 是 ProfessionID 枚举（WARRIOR=0/SNIPER=1/TANK=2/...），
/// 而 character_table.Characters[].Profession 是 ProfessionCategory 位掩码（1<<ProfessionID，
/// 如 CASTER=32）。两者不能直接相等比较，先折成位掩码再按位匹配。
fn profession_mask(list: &List<'_>) -> i64 {
    let mut mask = 0i64;
    for i in 0..list.len() {
        if let Some(id) = list.i64(i) {
            if (0..63).contains(&id) {
                mask |= 1i64 << id;
            }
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

/// 主账号干员 → 招募候选（官方抓包 res1049：候选是源干员字段的裁剪拷贝，
/// 保留 skills/equip/currentEquip，去掉 gainTime/voiceLan/currentTmpl/tmpl）。
fn build_recruit_candidate(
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
    for key in ["master", "equip", "currentEquip"] {
        if let Some(value) = source.get(key) {
            if !value.is_null() {
                obj.insert(key.to_string(), value.clone());
            }
        }
    }
    Value::Object(obj)
}

/// /rlv2/activeRecruitTicket（切片 184）：state0 → 1，生成候选 list 并前插 RECRUIT pending。
///
/// 候选池是主账号 troop.chars（非对局内 troop），按票的 ProfessionList/RarityList 过滤；
/// 随机只有 FREE（extraFreeRarity 命中项里挑一个）与 THIRD_LOW（稀有度第 3 低），
/// 用 now+theme+票号派生 FNV 种子（禁止 rand()；WAL 重放 record.ts 复算一致）。
pub fn active_recruit_ticket(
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
    let Some(current) = state.get(&["rlv2", "current"]) else {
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
    let ticket_state = ticket.get("state").and_then(Value::as_i64).unwrap_or(0);
    if ticket_state != 0 {
        return Ok(false);
    }
    let ticket_id = ticket
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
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
    if let Some(chars) = state
        .get(&["troop", "chars"])
        .and_then(|value| value.as_object().cloned())
    {
        let mut entries: Vec<(i64, String, Value)> = chars
            .into_iter()
            .map(|(key, value)| (key.parse::<i64>().unwrap_or(i64::MAX), key, value))
            .collect();
        entries.sort_by(|left, right| left.0.cmp(&right.0).then(left.1.cmp(&right.1)));
        for (_, _, source) in entries {
            let Some(char_id) = source.get("charId").and_then(Value::as_str) else {
                continue;
            };
            let Some(data) = pkg.record(CHARACTER_TABLE, CHARS_CONTAINER, char_id) else {
                continue;
            };
            let profession = data.i64("Profession").unwrap_or(-1);
            let rarity = data.i64("Rarity").unwrap_or(-1);
            if (profession & professions) == 0 {
                continue;
            }
            if !list_contains_i64(&rarities, rarity) {
                continue;
            }
            let population = recruit_population_for(&theme, rarity);
            let index = rows.len();
            rows.push((
                rarity,
                build_recruit_candidate(&source, index, rarity, population, &max_levels),
            ));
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
            .filter(|(_, (rarity, _))| free_rarities.contains(rarity))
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
    if rows.len() >= 3 {
        let rarities: Vec<i64> = rows.iter().map(|(rarity, _)| *rarity).collect();
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by_key(|index| (rarities[*index], *index));
        let third = order[2];
        rows[third].1["type"] = json!("THIRD_LOW");
    }
    let list: Vec<Value> = rows.into_iter().map(|(_, value)| value).collect();
    ticket["state"] = json!(1);
    ticket["list"] = Value::Array(list);
    ticket["result"] = json!(null);
    recruit.insert(id.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    let mut player = current.get("player").cloned().unwrap_or_else(|| json!({}));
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
            "content": { "recruit": { "ticket": id } },
        }),
    );
    player["pending"] = Value::Array(pending);
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    Ok(true)
}

/// /rlv2/recruitChar（切片 184）：state1 → 2，扣希望、移除该票 RECRUIT、troop.chars 入队。
///
/// 候选已在 active 落档，这里只做选择消费（抓包 res1051）：chars[0] 是候选原样（instId 保留
/// 选项号），troop.chars 用 1 基顺序号新增并去掉 isUpgrade/isCure/population/troopInstId。
pub fn recruit_char(
    state: &mut PlayerState,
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
            changed: false,
        });
    }
    if ticket_state != 1 {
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
    // 官方 chars[].instId 就是请求的 optionId（候选序号）；防御性补齐。
    result["instId"] = json!(option_id);
    let cost = result
        .get("population")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let mut player = current.get("player").cloned().unwrap_or_else(|| json!({}));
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
    let mut troop = current
        .get("troop")
        .cloned()
        .unwrap_or_else(|| json!({ "chars": {} }));
    let mut troop_chars = troop
        .get("chars")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let troop_no = troop_chars.len() as i64 + 1;
    let mut troop_char = result.clone();
    if let Some(object) = troop_char.as_object_mut() {
        for key in ["isUpgrade", "isCure", "population", "troopInstId"] {
            object.remove(key);
        }
        object.insert("instId".into(), json!(troop_no));
    }
    troop_chars.insert(troop_no.to_string(), troop_char);
    troop["chars"] = Value::Object(troop_chars);
    current["troop"] = troop;
    ticket["state"] = json!(2);
    ticket["list"] = json!([]);
    ticket["result"] = result.clone();
    recruit.insert(ticket_index.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    current["inventory"] = inventory;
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
    Ok(RecruitOutcome {
        chars: vec![result],
        changed: true,
    })
}

/// /rlv2/closeRecruitTicket（切片 184）：state≠3 → 3、list=[]；票保留，pending 按参考保留。
pub fn close_recruit_ticket(state: &mut PlayerState, id: &str) -> Result<bool, RuleError> {
    if current_theme(state).is_none() {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let Some(current) = state.get(&["rlv2", "current"]) else {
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
    ticket["state"] = json!(3);
    ticket["list"] = json!([]);
    recruit.insert(id.to_string(), ticket);
    inventory["recruit"] = Value::Object(recruit);
    state.set_value(&["rlv2", "current", "inventory"], inventory)?;
    Ok(true)
}
