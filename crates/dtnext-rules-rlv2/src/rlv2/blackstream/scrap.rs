//! 黑流树海零件箱：内容定义、实例、载具耐久与事件估价。
use super::super::*;
use std::collections::BTreeSet;

const THEME: &str = "rogue_6";
const SCRAP_PATH: &[&str] = &["rlv2", "current", "module", "scrap"];
const SECRET_SHOP: i64 = 2_097_152;
const BATTLE_MASK: i64 = 134_217_735;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::rlv2) enum Kind {
    Move,
    Goods,
    Passive,
}

pub(in crate::rlv2) fn module_definition(pkg: &Package) -> Option<Record<'_>> {
    pkg.record(RLV2_TABLE, RLV2_MODULES, THEME)?.table("Scrap")
}

fn entry<'a>(data: &Record<'a>, list: &str, id: &str) -> Option<Record<'a>> {
    data.list(list)?.find_by_str("Key", id)
}

pub(crate) fn row<'a>(data: &Record<'a>, list: &str, id: &str) -> Option<Record<'a>> {
    data.dict_record(list, id)
}

fn kind_from_entry(row: Record<'_>) -> Option<Kind> {
    match row.i64("Value")? {
        1 => Some(Kind::Move),
        2 => Some(Kind::Goods),
        3 => Some(Kind::Passive),
        _ => None,
    }
}

pub(in crate::rlv2) fn kind(pkg: &Package, id: &str) -> Option<Kind> {
    kind_from_entry(entry(&module_definition(pkg)?, "ScrapItemToType", id)?)
}

pub(in crate::rlv2) fn move_definition<'a>(pkg: &'a Package, id: &str) -> Option<Record<'a>> {
    row(&module_definition(pkg)?, "MoveScrapData", id)
}

pub(in crate::rlv2) fn seed_id(pkg: &Package) -> Option<&str> {
    module_definition(pkg)?
        .table("ModuleConsts")?
        .str("IdentifyScrapId")
}

fn read_scrap(current: &Value) -> Option<&Value> {
    current
        .pointer("/module/scrap")
        .filter(|value| value.is_object())
}

fn scrap_mut(current: &mut Value) -> Result<&mut Value, RuleError> {
    current
        .pointer_mut("/module/scrap")
        .filter(|value| value.is_object())
        .ok_or_else(|| RuleError::bad_request("当前探索没有零件箱"))
}

fn inventory(current: &Value) -> Option<&Map<String, Value>> {
    read_scrap(current)?.get("inventory")?.as_object()
}

pub(in crate::rlv2) fn has_instance(current: &Value, id: &str) -> bool {
    inventory(current).is_some_and(|rows| {
        rows.values()
            .any(|v| v.get("id").and_then(Value::as_str) == Some(id))
    })
}

pub(in crate::rlv2) fn count_by_prefix(current: &Value, prefix: &str) -> i64 {
    inventory(current)
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter(|v| {
            v.get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| id.starts_with(prefix))
        })
        .count() as i64
}

fn broke(id: &str) -> Value {
    push::message("rlv2ScrapBreak", json!({"idList":[id]}))
}

fn vehicle_change() -> Value {
    push::empty("rlv2VehicleChange")
}

fn base_value(data: &Record<'_>, id: &str, kind: Kind) -> i64 {
    let table = match kind {
        Kind::Move => "MoveScrapData",
        Kind::Goods => "GoodsScrapData",
        Kind::Passive => "PassiveScrapData",
    };
    row(data, table, id)
        .and_then(|row| row.i64("SellPrice"))
        .unwrap_or(0)
}

fn relic_ids(current: &Value) -> impl Iterator<Item = &str> {
    current
        .pointer("/inventory/relic")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(|rows| rows.values())
        .filter_map(|v| v.get("id")?.as_str())
}

fn effective_buffs(pkg: &Package, current: &Value, key: &str) -> Vec<RelicBuff> {
    let mut ids: BTreeSet<_> = relic_ids(current).collect();
    if let Some(id) = current.pointer("/game/relic/id").and_then(Value::as_str) {
        ids.insert(id);
    }
    ids.into_iter()
        .flat_map(|id| relic_buffs(pkg, THEME, id).unwrap_or_default())
        .filter(|buff| buff.key == key)
        .collect()
}

pub(in crate::rlv2) fn has_relic_buff(pkg: &Package, current: &Value, key: &str) -> bool {
    !effective_buffs(pkg, current, key).is_empty()
}

pub(in crate::rlv2) fn candidates(pkg: &Package, filter: impl Fn(Kind) -> bool) -> Vec<String> {
    let Some(list) = module_definition(pkg).and_then(|module| module.list("ScrapItemToType"))
    else {
        return Vec::new();
    };
    (0..list.len())
        .filter_map(|i| {
            let row = list.table(i)?;
            filter(kind_from_entry(row)?).then(|| row.str("Key").unwrap_or_default().to_string())
        })
        .filter(|id| {
            !id.is_empty()
                && (kind(pkg, id) != Some(Kind::Move) || move_definition(pkg, id).is_some())
        })
        .collect()
}

pub(in crate::rlv2) fn random_id(
    pkg: &Package,
    filter: impl Fn(Kind) -> bool,
    now: i64,
    salt: &str,
) -> Option<String> {
    let ids = candidates(pkg, filter);
    let mut rng = SeededRng::new(seed(now, THEME, salt));
    ids.get(rng_below(&mut rng, ids.len())).cloned()
}

fn weighted_candidates(
    pkg: &Package,
    detail: &Record<'_>,
    code: &str,
) -> Vec<(String, usize)> {
    use super::reward_pools;
    let Some(pool) = reward_pools::scrap(code) else { return Vec::new() };
    pool.members.iter().filter_map(|suffix| {
        let id = format!("rogue_6_scrap_{suffix}");
        let group = match kind(pkg, &id)? {
            Kind::Move if move_definition(pkg, &id).is_some() => 0,
            Kind::Move => return None,
            Kind::Goods => 1,
            Kind::Passive => 2,
        };
        let item = row(detail, "Items", &id)?;
        let weight = reward_pools::rarity_weight(&pool.weights[group], item.i64("Rarity").unwrap_or(0));
        Some((id, weight))
    }).collect()
}

pub(in crate::rlv2) fn draw_scrap_pool(
    state: &mut PlayerState,
    pkg: &Package,
    pool: &str,
    now: i64,
    salt: &str,
) -> Option<String> {
    if !super::reward_pools::uses_rarity(state) {
        return draw_legacy_scrap_pool(pkg, pool, now, salt);
    }
    let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)?;
    let (items, weights): (Vec<_>, Vec<_>) = weighted_candidates(pkg, &detail, pool).into_iter().unzip();
    let mut rng = SeededRng::new(seed(now, THEME, salt));
    let slot = super::reward_pools::index(&mut rng, &weights)?;
    items.into_iter().nth(slot)
}

fn draw_legacy_scrap_pool(pkg: &Package, pool: &str, now: i64, salt: &str) -> Option<String> {
    // 路标档案馆 2026-08-17 观测池；百分比转换为整数权重，成员仍需存在于当前内容包。
    const MOVE: &[u64] = &[2164, 2345, 2221, 467, 896, 439, 582, 296, 210, 315, 57, 10];
    const REGION: &[u64] = &[1260, 1164, 1326, 229, 372, 315, 496, 219, 372, 515, 48, 57];
    const PASSIVE: &[u64] = &[1002, 954, 1002, 191, 248, 229];
    let entries = match pool {
        "pool_scrap_3" | "pool_scrap_6" => {
            let mut rows = Vec::new();
            let move_weights = if pool == "pool_scrap_3" { MOVE } else { REGION };
            for (i, weight) in move_weights.iter().enumerate() {
                rows.push((format!("rogue_6_scrap_M_{:02}", i + 1), *weight));
            }
            if pool == "pool_scrap_6" {
                rows.extend(
                    PASSIVE
                        .iter()
                        .enumerate()
                        .map(|(i, weight)| (format!("rogue_6_scrap_P_{:02}", i + 1), *weight)),
                );
            }
            rows
        }
        "pool_scrap_7" => (9..=11)
            .map(|i| (format!("rogue_6_scrap_G_{i:02}"), 1))
            .collect(),
        "pool_scrap_8" => [1, 2, 3, 4, 5, 7]
            .into_iter()
            .map(|i| (format!("rogue_6_scrap_M_{i:02}"), 1))
            .collect(),
        "pool_scrap_9" => (2..=7)
            .map(|i| (format!("rogue_6_scrap_G_{i:02}"), 1))
            .collect(),
        _ => return None,
    };
    let mut rng = SeededRng::new(seed(now, THEME, salt));
    let entries = entries
        .into_iter()
        .filter(|(id, _)| kind(pkg, id).is_some())
        .collect::<Vec<_>>();
    let total = entries.iter().map(|(_, w)| *w).sum::<u64>();
    let mut roll = rng_below(&mut rng, total as usize) as u64;
    for (id, w) in entries {
        if roll < w {
            return Some(id);
        }
        roll -= w;
    }
    None
}

pub(in crate::rlv2) fn initialise(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    detail: &Record<'_>,
    mode: &str,
    grade: i64,
    now: i64,
) -> Result<(), RuleError> {
    let seed = seed_id(pkg).ok_or_else(|| RuleError::internal("缺少黑流树海种子配置"))?;
    let capacity_delta = super::super::blackstream_difficulty::DifficultyEffects::for_mode(
        pkg, *detail, mode, grade,
    ).scrap_capacity_delta;
    adjust_limit(current, capacity_delta)?;
    let unlocked = state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]);
    let bonus = ["rogue_6_outbuff_25", "rogue_6_outbuff_35"]
        .into_iter()
        .filter(|id| buff_unlocked(unlocked.as_ref(), id))
        .count();
    for _ in 0..(2 + bonus) {
        gain(state, pkg, current, seed, now)?;
    }
    Ok(())
}

pub(in crate::rlv2) fn adjust_limit(current: &mut Value, delta: i64) -> Result<Vec<Value>, RuleError> {
    let scrap = scrap_mut(current)?;
    let before = scrap.get("limit").and_then(Value::as_i64).unwrap_or(10);
    let after = before.saturating_add(delta).max(0);
    if before == after {
        return Ok(Vec::new());
    }
    scrap["limit"] = json!(after);
    // Fragment weight toasts belong to RL04; RL06 reads the capacity from delta.
    Ok((after < before && overloaded(current))
        .then(push::scrap_limit)
        .into_iter()
        .collect())
}

pub(in crate::rlv2) fn overloaded(current: &Value) -> bool {
    read_scrap(current).is_some_and(|scrap| {
        let limit = scrap
            .get("limit")
            .and_then(Value::as_i64)
            .unwrap_or(10)
            .max(0);
        scrap
            .get("inventory")
            .and_then(Value::as_object)
            .is_some_and(|items| items.len() as i64 > limit)
    })
}

pub(in crate::rlv2) fn gain(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    id: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let definition =
        module_definition(pkg).ok_or_else(|| RuleError::internal("黑流树海零件定义缺失"))?;
    let kind = kind(pkg, id).ok_or_else(|| RuleError::bad_request("未知零件"))?;
    let extra_value = 0;
    let mut pushes = Vec::new();
    let bonus = if id == "rogue_6_scrap_G_07" { 3 } else { 0 };
    for next in std::iter::once(id).chain(std::iter::repeat_n("rogue_6_scrap_G_08", bonus)) {
        let candidate_kind = if next == id { kind } else { Kind::Goods };
        let items = scrap_mut(current)?
            .get_mut("inventory")
            .and_then(Value::as_object_mut)
            .ok_or_else(|| RuleError::internal("零件箱实例表缺失"))?;
        let seq_path = ["rlv2", "run", "scrapSeq"];
        let mut slot = crate::ext::ext_get_i64(state, &seq_path)
            .unwrap_or(1)
            .max(1);
        // 现有实例给出下界，已删除的编号由局内序号保留。
        for key in items.keys() {
            if let Some(n) = key.strip_prefix("s_").and_then(|n| n.parse::<i64>().ok()) {
                slot = slot.max(n.saturating_add(1));
            }
        }
        let inst = format!("s_{slot}");
        if items.contains_key(&inst) {
            return Err(RuleError::internal("零件实例编号已耗尽"));
        }
        let value = base_value(&definition, next, candidate_kind).saturating_add(extra_value);
        items.insert(
            inst.clone(),
            json!({"instId":inst,"id":next,"value":value,"useCnt":0,"ts":now}),
        );
        for item in items.values_mut() {
            let delta = match item.get("id").and_then(Value::as_str) {
                Some("rogue_6_scrap_G_07") => 1,
                Some("rogue_6_scrap_G_09") => 4,
                _ => continue,
            };
            add_value(item, delta);
        }
        crate::ext::ext_set_i64(
            state,
            &seq_path,
            slot.checked_add(1)
                .ok_or_else(|| RuleError::internal("零件实例编号已耗尽"))?,
        )?;
        crate::ext::ext_set_i64(state, &["rlv2", "run", "scrapDiscovered", next], 1)?;
        count_exploration_item(state, THEME, 1);
        pushes.push(push::message("rlv2GotRandScrap", json!({"idList":[next]})));
    }
    super::super::training::scraps_gained(state, current, pushes.len() as i64)?;
    if overloaded(current) {
        pushes.push(push::scrap_limit());
    }
    Ok(pushes)
}

fn add_value(item: &mut Value, delta: i64) {
    let value = item.get("value").and_then(Value::as_i64).unwrap_or(0);
    item["value"] = json!(value.saturating_add(delta).max(0));
}

fn remove(current: &mut Value, inst: &str) -> Result<(Value, bool), RuleError> {
    let scrap = scrap_mut(current)?;
    let active = scrap
        .pointer("/activeVehicle/instId")
        .and_then(Value::as_str)
        == Some(inst);
    let item = scrap
        .get_mut("inventory")
        .and_then(Value::as_object_mut)
        .and_then(|items| items.remove(inst))
        .ok_or_else(|| RuleError::bad_request("零件实例不存在"))?;
    if active {
        scrap["activeVehicle"] = json!({"isWalk":true});
    }
    Ok((item, active))
}

pub(in crate::rlv2) fn removal_delta(state: &mut PlayerState, current: &Value) -> Result<(), RuleError> {
    let Some(new) = inventory(current) else {
        return Ok(());
    };
    if let Some(Value::Object(old)) =
        state.get(&["rlv2", "current", "module", "scrap", "inventory"])
    {
        for id in old.keys().filter(|id| !new.contains_key(*id)) {
            state.remove_value_with_delta(&[
                "rlv2",
                "current",
                "module",
                "scrap",
                "inventory",
                id,
            ])?;
        }
    }
    let was_driving = state
        .get(&[
            "rlv2",
            "current",
            "module",
            "scrap",
            "activeVehicle",
            "instId",
        ])
        .is_some();
    if was_driving
        && current
            .pointer("/module/scrap/activeVehicle/instId")
            .is_none()
    {
        state.remove_value_with_delta(&[
            "rlv2",
            "current",
            "module",
            "scrap",
            "activeVehicle",
            "instId",
        ])?;
    }
    Ok(())
}

pub(in crate::rlv2) fn save(state: &mut PlayerState, current: &Value) -> Result<(), RuleError> {
    removal_delta(state, current)?;
    state.set_value(
        SCRAP_PATH,
        read_scrap(current)
            .cloned()
            .ok_or_else(|| RuleError::internal("零件箱缺失"))?,
    )?;
    Ok(())
}

fn live(state: &mut PlayerState) -> Result<Value, RuleError> {
    let current = state
        .get(&["rlv2", "current"])
        .ok_or_else(|| RuleError::bad_request("没有进行中的探索"))?;
    if current.pointer("/game/theme").and_then(Value::as_str) != Some(THEME)
        || read_scrap(&current).is_none()
    {
        return Err(RuleError::bad_request("该操作仅适用于黑流树海"));
    }
    let status = current.pointer("/player/state").and_then(Value::as_str);
    let blocked = current
        .pointer("/player/pending")
        .and_then(Value::as_array)
        .is_some_and(|p| {
            p.iter().any(|v| {
                matches!(
                    v.get("type").and_then(Value::as_str),
                    Some("BATTLE" | "GAME_SETTLE")
                )
            })
        });
    if !matches!(status, Some("WAIT_MOVE" | "PENDING")) || blocked {
        return Err(RuleError::bad_request("当前不能整理零件箱"));
    }
    Ok(current)
}

pub fn scrap_change_vehicle(
    state: &mut PlayerState,
    pkg: &Package,
    inst_id: Option<&str>,
) -> Result<Vec<Value>, RuleError> {
    let mut current = live(state)?;
    let target = if let Some(inst) = inst_id {
        let item = inventory(&current)
            .and_then(|items| items.get(inst))
            .ok_or_else(|| RuleError::bad_request("零件实例不存在"))?;
        let def = item
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| move_definition(pkg, id))
            .ok_or_else(|| RuleError::bad_request("只有加工品可以搭载"))?;
        let used = item.get("useCnt").and_then(Value::as_i64).unwrap_or(0);
        if used < 0 || used >= def.i64("Count").unwrap_or(0) {
            return Err(RuleError::bad_request("加工品已耗尽"));
        }
        json!({"instId":inst,"isWalk":false})
    } else {
        json!({"isWalk":true})
    };
    let scrap = scrap_mut(&mut current)?;
    if scrap.get("activeVehicle") == Some(&target) {
        return Ok(Vec::new());
    }
    scrap["activeVehicle"] = target;
    save(state, &current)?;
    Ok(vec![vehicle_change()])
}

fn at_shop(current: &Value) -> Option<(String, String, i64)> {
    let (zone, node, _, _, _, map_node) = cursor_node_with_index(current)?;
    let node_type = map_node.get("type").and_then(Value::as_i64)?;
    let pending = current
        .pointer("/player/pending")
        .and_then(Value::as_array)?;
    if !matches!(node_type, 8 | 4096 | SECRET_SHOP)
        || pending.first().and_then(|event| event["type"].as_str()) != Some("BATTLE_SHOP")
    {
        return None;
    }
    Some((zone, node, node_type))
}

pub(in crate::rlv2) fn sell(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    inst_id: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let price = inventory(current)
        .and_then(|items| items.get(inst_id))
        .and_then(|item| item.get("value"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let price = super::super::blackstream_mechanics::scrap_sale_value(current, price);
    let (item, active) = remove(current, inst_id)?;
    let mut pushes = Vec::new();
    let id = item.get("id").and_then(Value::as_str).unwrap_or_default();
    add_property_i64(player, "gold", price);
    if active {
        pushes.push(broke(id));
        pushes.push(vehicle_change());
    }
    if price >= 50 && kind(pkg, id) == Some(Kind::Goods) {
        if let Some(passive) = first_instance(current, "rogue_6_scrap_P_08") {
            let detail = pkg
                .record(RLV2_TABLE, RLV2_DETAILS, THEME)
                .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
            let pool = super::super::blackstream_relics::random_pool(state, &detail, current)
                .into_iter()
                .filter(|id| row(&detail, "Items", id).and_then(|r| r.i64("Rarity")) == Some(4))
                .collect::<Vec<_>>();
            if !pool.is_empty() {
                remove(current, &passive)?;
                pushes.push(broke("rogue_6_scrap_P_08"));
                for id in pick_n(
                    seed(now, THEME, &format!("premium-sale|{inst_id}")),
                    &pool,
                    2,
                ) {
                    pushes.extend(super::super::blackstream_relics::gain(state, pkg, &detail, current, player, &id, now)?);
                }
            }
        }
    }
    if let Some((zone, node, _)) = at_shop(current) {
        let path = [
            "rlv2",
            "run",
            "scrapSoldAtShop",
            zone.as_str(),
            node.as_str(),
        ];
        let count = crate::ext::ext_get_i64(state, &path)
            .unwrap_or(0)
            .saturating_add(1);
        for buff in effective_buffs(pkg, current, "shop_recycle_reward") {
            let threshold = buff.num("sell_count").unwrap_or(3.) as i64;
            if count == threshold {
                add_property_i64(player, "gold", buff.num("count").unwrap_or(8.) as i64);
            }
        }
        crate::ext::ext_set_i64(state, &path, count)?;
        run_counter_add(state, &["soldScraps"], 1);
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn consume_named(current: &mut Value, id: &str) -> Result<(), RuleError> {
    let inst =
        first_instance(current, id).ok_or_else(|| RuleError::bad_request("持有的零件不足"))?;
    remove(current, &inst)?;
    Ok(())
}

fn first_instance(current: &Value, id: &str) -> Option<String> {
    inventory(current)?.iter().find_map(|(inst, item)| {
        (item.get("id").and_then(Value::as_str) == Some(id)).then(|| inst.clone())
    })
}

pub(in crate::rlv2) fn sale_refreshes_shop(current: &Value, inst: &str) -> bool {
    at_shop(current).is_some_and(|(_, _, ty)| matches!(ty, 8 | 4096))
        && inventory(current)
            .and_then(|rows| rows.get(inst))
            .and_then(|v| v.get("id"))
            .and_then(Value::as_str)
            == Some("rogue_6_scrap_G_18")
}

pub fn scrap_discard(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    inst_id: &str,
) -> Result<Vec<Value>, RuleError> {
    let mut current = live(state)?;
    let mut player = current["player"].clone();
    let unlocked = state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]);
    let shop = at_shop(&current).filter(|(_, _, ty)| {
        *ty == SECRET_SHOP || buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_11")
    });
    if shop.as_ref().is_some_and(|(_, _, ty)| *ty != SECRET_SHOP)
        && player["pending"][0]["content"]["battleShop"]["hasBoss"] != true
    {
        return Err(RuleError::bad_request("行商已停业，无法出售零件"));
    }
    let refresh = shop.is_some() && sale_refreshes_shop(&current, inst_id);
    let mut pushes = if shop.is_some() {
        sell(state, pkg, &mut current, &mut player, inst_id, now)?
    } else {
        let (item, active) = remove(&mut current, inst_id)?;
        let value = item["value"].as_i64().unwrap_or(0).max(0);
        for buff in super::super::blackstream_relics::buffs(pkg, &current, "scrap_discard_reward") {
            if buff.text("id").as_deref() == Some("rogue_6_gold") {
                add_property_i64(&mut player, "gold", (value as f64 * buff.num("ratio_value").unwrap_or(0.)).ceil() as i64);
            }
        }
        if active {
            vec![
                broke(item.get("id").and_then(Value::as_str).unwrap_or_default()),
                vehicle_change(),
            ]
        } else {
            Vec::new()
        }
    };
    if let Some((zone, node, _)) = shop {
        let detail = pkg
            .record(RLV2_TABLE, RLV2_DETAILS, THEME)
            .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
        if let Some(pending) = player.get_mut("pending").and_then(Value::as_array_mut) {
            if let Some(index) = super::super::shop::find_shop_event(pending) {
                let seq = pending[index]
                    .get("index")
                    .and_then(Value::as_str)
                    .and_then(|s| s.strip_prefix("e_"))
                    .and_then(|s| s.parse().ok());
                if let Some(shop) = pending[index].pointer_mut("/content/battleShop") {
                    if refresh {
                        let seq = seq.ok_or_else(|| RuleError::internal("商店事件缺少 index"))?;
                        if super::super::shop::refresh_rl06_shelf(
                            state, pkg, &current, &detail, shop, now, seq,
                        )? {
                            super::super::shop::project_rl06_shelf(&mut current, &zone, &node, shop);
                            state.set_value(
                                &["rlv2", "current", "module", "gridZone"],
                                current["module"]["gridZone"].clone(),
                            )?;
                        }
                    }
                    super::super::shop::sync_rl06_scrap_recycle(shop, &current, &detail);
                }
            }
        }
    }
    if overloaded(&current) {
        pushes.push(push::scrap_limit());
    }
    save(state, &current)?;
    if player != current["player"] {
        state.set_value(&["rlv2", "current", "player"], player)?;
    }
    if current["inventory"].is_object() {
        state.set_value(&["rlv2", "current", "inventory"], current["inventory"].clone())?;
    }
    Ok(pushes)
}

#[derive(Default)]
pub struct ScrapIdentifyOutcome {
    pub scrap: Vec<Value>,
    pub legacy: Vec<Value>,
    pub push_messages: Vec<Value>,
}

pub fn scrap_identify(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<ScrapIdentifyOutcome, RuleError> {
    let mut current = live(state)?;
    if at_shop(&current).is_none_or(|(_, _, kind)| kind != SECRET_SHOP) {
        return Err(RuleError::bad_request("仅可在秘境行商培育种子"));
    }
    if !(1..=3).contains(&count) {
        return Err(RuleError::bad_request("每次只能培育 1 至 3 枚种子"));
    }
    let seed_item = seed_id(pkg).ok_or_else(|| RuleError::internal("种子配置缺失"))?;
    let mut seeds = inventory(&current)
        .into_iter()
        .flat_map(|items| items.iter())
        .filter(|(_, item)| item.get("id").and_then(Value::as_str) == Some(seed_item))
        .map(|(inst, item)| {
            (
                item.get("ts").and_then(Value::as_i64).unwrap_or(0),
                inst.clone(),
            )
        })
        .collect::<Vec<_>>();
    seeds.sort_unstable();
    if seeds.len() < count as usize {
        return Err(RuleError::bad_request("种子不足"));
    }
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("黑流树海内容缺失"))?;
    let mut pool = candidates(pkg, |_| true)
        .into_iter()
        .filter(|id| id != seed_item)
        .map(|id| (id, false))
        .collect::<Vec<_>>();
    if let Some(rows) = detail.list("LegacyItems") {
        for row in rows.records() {
            let (Some(id), Some(data)) = (row.str("Key"), row.table("Value")) else {
                continue;
            };
            if data.bool("HideLegacyItem") != Some(true) && find_relic(pkg, THEME, id).is_some() {
                pool.push((id.to_string(), true));
            }
        }
    }
    if pool.is_empty() {
        return Err(RuleError::internal("种子培育奖池为空"));
    }
    let mut result = ScrapIdentifyOutcome::default();
    let mut player = current["player"].clone();
    let unlocked = state.get(&["rlv2", "outer", THEME, "buff", "unlocked"]);
    let bonus = buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_61");
    let mut rng = SeededRng::new(seed(
        now,
        THEME,
        &format!("scrap-identify|{:?}", &seeds[..count as usize]),
    ));
    for (_, inst_id) in seeds.into_iter().take(count as usize) {
        remove(&mut current, &inst_id)?;
        let (id, is_legacy) = &pool[rng_below(&mut rng, pool.len())];
        if *is_legacy {
            if !relic_ids(&current).any(|owned| owned == id) {
                add_inventory_relic(&mut current, id, now);
            }
            if bonus {
                add_property_i64(&mut player, "gold", 2);
            }
            result.legacy.push(json!({"id":id,"count":1}));
        } else {
            result
                .push_messages
                .extend(gain(state, pkg, &mut current, id, now)?);
            result.scrap.push(json!({"id":id,"count":1}));
        }
    }
    run_counter_add(state, &["seedsGrown"], count);
    save(state, &current)?;
    if !result.legacy.is_empty() {
        state.set_value(
            &["rlv2", "current", "inventory", "relic"],
            current["inventory"]["relic"].clone(),
        )?;
    }
    if let Some(shop) = player.pointer_mut("/pending/0/content/battleShop") {
        super::super::shop::sync_rl06_scrap_recycle(shop, &current, &detail);
    }
    if player != current["player"] {
        state.set_value(&["rlv2", "current", "player"], player)?;
    }
    Ok(result)
}

pub(in crate::rlv2) fn consume_by_kind(
    pkg: &Package,
    current: &mut Value,
    required: Kind,
    count: usize,
    now: i64,
    salt: Option<&str>,
) -> Result<Option<Value>, RuleError> {
    let mut ids = inventory(current)
        .into_iter()
        .flat_map(|rows| rows.iter())
        .filter(|(_, row)| {
            row.get("id")
                .and_then(Value::as_str)
                .and_then(|id| kind(pkg, id))
                == Some(required)
        })
        .map(|(inst, row)| {
            (
                row.get("value").and_then(Value::as_i64).unwrap_or(0),
                inst.clone(),
            )
        })
        .collect::<Vec<_>>();
    if ids.len() < count {
        return Err(RuleError::bad_request("可用零件不足"));
    }
    ids.sort_unstable();
    if let Some(salt) = salt {
        let mut rng = SeededRng::new(seed(now, THEME, salt));
        for i in 0..count {
            let j = i + rng_below(&mut rng, ids.len() - i);
            ids.swap(i, j);
        }
    }
    let mut active_removed = false;
    for (_, inst) in ids.into_iter().take(count) {
        active_removed |= remove(current, &inst)?.1;
    }
    Ok(active_removed.then(vehicle_change))
}

pub(in crate::rlv2) fn apply_leak_penalty(current: &Value, player: &mut Value, leaked: i64) -> (i64, i64) {
    let copies = inventory(current)
        .into_iter()
        .flat_map(|items| items.values())
        .filter(|item| item.get("id").and_then(Value::as_str) == Some("rogue_6_scrap_G_17"))
        .count() as i64;
    let extra = leaked.max(0).saturating_mul(copies);
    let shield = extra.min(
        player
            .pointer("/property/shield")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0),
    );
    let hp = (extra - shield).min(
        player
            .pointer("/property/hp/current")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0),
    );
    if shield > 0 {
        add_property_i64(player, "shield", -shield);
    }
    if hp > 0 {
        add_hp(player, "current", -hp);
    }
    (shield, hp)
}

pub(in crate::rlv2) fn appreciate_natural(pkg: &Package, current: &mut Value, amount: i64) -> Result<(), RuleError> {
    if amount == 0 { return Ok(()); }
    if let Some(items) = scrap_mut(current)?.get_mut("inventory").and_then(Value::as_object_mut) {
        for item in items.values_mut() {
            let natural = item.get("id").and_then(Value::as_str).and_then(|id| kind(pkg, id)) == Some(Kind::Goods);
            if natural { add_value(item, amount); }
        }
    }
    Ok(())
}

pub(in crate::rlv2) fn on_battle(current: &mut Value, perfect: bool) -> Result<Vec<Value>, RuleError> {
    let mut destroyed = Vec::new();
    if let Some(items) = scrap_mut(current)?
        .get_mut("inventory")
        .and_then(Value::as_object_mut)
    {
        for (inst, item) in items {
            match item.get("id").and_then(Value::as_str) {
                Some("rogue_6_scrap_G_02") => add_value(item, 2),
                Some("rogue_6_scrap_G_17") => add_value(item, 6),
                Some("rogue_6_scrap_G_06") if perfect => add_value(item, 4),
                Some("rogue_6_scrap_G_06") => destroyed.push(inst.clone()),
                _ => {}
            }
        }
    }
    let mut pushes = Vec::new();
    for inst in destroyed {
        remove(current, &inst)?;
        pushes.push(broke("rogue_6_scrap_G_06"));
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn on_recruit(state: &mut PlayerState) -> Result<(), RuleError> {
    let mut current = match state.get(&["rlv2", "current"]) {
        Some(value) if read_scrap(&value).is_some() => value,
        _ => return Ok(()),
    };
    if let Some(items) = scrap_mut(&mut current)?
        .get_mut("inventory")
        .and_then(Value::as_object_mut)
    {
        for item in items
            .values_mut()
            .filter(|item| item.get("id").and_then(Value::as_str) == Some("rogue_6_scrap_G_04"))
        {
            add_value(item, 3);
        }
    }
    save(state, &current)
}

pub(in crate::rlv2) fn on_new_floor(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let expired = inventory(current)
        .into_iter()
        .flat_map(|items| items.iter())
        .filter_map(|(inst, item)| {
            let id = item.get("id")?.as_str()?;
            let def = move_definition(pkg, id)?;
            def.str("ScrapDesc")?
                .contains("无法被携带至下一区域")
                .then(|| inst.clone())
        })
        .collect::<Vec<_>>();
    let seeds = inventory(current)
        .into_iter()
        .flat_map(|items| items.values())
        .filter(|item| item.get("id").and_then(Value::as_str) == Some("rogue_6_scrap_G_19"))
        .count();
    let mut pushes = Vec::new();
    for inst in expired {
        let (item, active) = remove(current, &inst)?;
        if let Some(id) = item.get("id").and_then(Value::as_str) {
            pushes.push(broke(id));
        }
        if active {
            pushes.push(vehicle_change());
        }
    }
    if let Some(id) = seed_id(pkg) {
        for _ in 0..seeds {
            pushes.extend(gain(state, pkg, current, id, now)?);
        }
    }
    let floor = current.pointer("/player/cursor/zone").and_then(Value::as_i64).unwrap_or(0);
    pushes.extend(grant_floor_scrap(state, pkg, current, floor, now)?);
    Ok(pushes)
}

pub(in crate::rlv2) fn grant_floor_scrap(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    floor: i64,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let mut pushes = Vec::new();
    for buff in effective_buffs(pkg, current, "zone_into_reward") {
        if buff.text("id").as_deref() != Some("pool_scrap_6") {
            continue;
        }
        if let Some(id) = draw_scrap_pool(state, pkg, "pool_scrap_6", now, &format!("floor-scrap|{floor}"))
        {
            pushes.extend(gain(state, pkg, current, &id, now)?);
        }
    }
    Ok(pushes)
}

fn matches_node(filter: i64, kind: i64) -> bool {
    // EVENTS excludes combat; the content enum includes multiple higher bits.
    match filter {
        536_739_583 => true,
        402_521_848 => kind & BATTLE_MASK == 0,
        mask => mask & kind != 0,
    }
}

pub(in crate::rlv2) fn movement_effects(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    current: &mut Value,
    player: &mut Value,
    now: i64,
    node_kind: i64,
    distance: i64,
    reveals: i64,
    vehicle: Option<&str>,
) -> Result<Vec<Value>, RuleError> {
    let data = module_definition(pkg).ok_or_else(|| RuleError::internal("零件定义缺失"))?;
    let mut pushes = Vec::new();
    let mut rng = SeededRng::new(seed(
        now,
        THEME,
        &format!(
            "scrap-move|{distance}|{node_kind}|{}",
            player
                .get("trace")
                .and_then(Value::as_array)
                .map_or(0, Vec::len)
        ),
    ));
    let battling = node_kind & BATTLE_MASK != 0;
    if let Some(items) = scrap_mut(current)?
        .get_mut("inventory")
        .and_then(Value::as_object_mut)
    {
        for item in items.values_mut() {
            let delta = match item.get("id").and_then(Value::as_str) {
                Some("rogue_6_scrap_G_03") => reveals,
                Some("rogue_6_scrap_G_05") if distance > 0 => rng_below(&mut rng, 15) as i64 - 6,
                Some("rogue_6_scrap_G_10") if distance > 0 => -2,
                Some("rogue_6_scrap_G_14")
                    if distance > 0 && player
                        .pointer("/property/gold")
                        .and_then(Value::as_i64)
                        .unwrap_or(0)
                        > 0 =>
                {
                    if player.pointer("/property/gold").and_then(Value::as_i64).unwrap_or(0) > 0 {
                        add_property_i64(player, "gold", -1);
                        run_counter_add(state, &["goldSpent"], 1);
                    }
                    3
                }
                Some("rogue_6_scrap_G_15") if !battling => 2,
                Some("rogue_6_scrap_G_16") => distance,
                Some("rogue_6_scrap_G_18") if matches!(node_kind, 8 | 4096 | SECRET_SHOP) => 10,
                _ => continue,
            };
            add_value(item, delta);
        }
    }
    if matches!(node_kind, 8 | 4096 | SECRET_SHOP) {
        for buff in effective_buffs(pkg, current, "node_into_reward") {
            if buff.text("node").as_deref() == Some("BATTLE_SHOP,SCRAP_SHOP") {
                if let Some(id) = buff.text("id").filter(|id| kind(pkg, id).is_some()) {
                    pushes.extend(gain(state, pkg, current, &id, now)?);
                }
            }
        }
    }
    let Some(inst) = vehicle else {
        return Ok(pushes);
    };
    let active = inventory(current)
        .and_then(|items| items.get(inst))
        .ok_or_else(|| RuleError::bad_request("所选加工品已不存在"))?;
    let id = active
        .get("id")
        .and_then(Value::as_str)
        .ok_or_else(|| RuleError::internal("加工品实例缺少 id"))?
        .to_string();
    let def =
        move_definition(pkg, &id).ok_or_else(|| RuleError::bad_request("加工品定义不存在"))?;
    let used = active.get("useCnt").and_then(Value::as_i64).unwrap_or(0);
    let count = def.i64("Count").unwrap_or(0);
    if used < 0 || used >= count {
        return Err(RuleError::bad_request("加工品已耗尽"));
    }
    match id.as_str() {
        "rogue_6_scrap_M_09" => {
            let max = player
                .pointer("/property/population/max")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            player["property"]["population"]["max"] = json!(max.saturating_add(2));
        }
        "rogue_6_scrap_M_10" => add_property_i64(player, "gold", 4),
        "rogue_6_scrap_M_12" => {
            let remaining = current
                .pointer("/module/gridZone/stepRemain")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            current["module"]["gridZone"]["stepRemain"] = json!(remaining.saturating_add(3));
        }
        _ => {}
    }
    if used + 1 == count || has_relic_buff(pkg, current, "scrap_broken_on_use") {
        remove(current, inst)?;
        pushes.push(broke(&id));
        pushes.push(vehicle_change());
        for effect in effective_buffs(pkg, current, "immediate_reward_on_vehicle_broken") {
            let Some(pool_id) = effect.text("id") else {
                continue;
            };
            for n in 0..(effect.num("count").unwrap_or(1.) as i64).clamp(0, 32) {
                let reward = if kind(pkg, &pool_id).is_some() {
                    Some(pool_id.clone())
                } else if pool_id.starts_with("pool_scrap_") {
                    draw_scrap_pool(state, pkg, &pool_id, now, &format!("broken|{inst}|{n}|{pool_id}"))
                } else {
                    None
                };
                if let Some(reward) = reward {
                    pushes.extend(gain(state, pkg, current, &reward, now)?);
                }
            }
        }
    } else {
        scrap_mut(current)?["inventory"][inst]["useCnt"] = json!(used + 1);
    }
    run_counter_add(state, &["scrapMoves"], 1);
    if node_kind == 67_108_864 {
        if let Some(passive) = first_instance(current, "rogue_6_scrap_P_07") {
            remove(current, &passive)?;
            let zone = player
                .pointer("/cursor/zone")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let mut revealed = Vec::new();
            if let Some(nodes) = current
                .pointer_mut(&format!("/map/zones/{zone}/nodes"))
                .and_then(Value::as_object_mut)
            {
                for (id, node) in nodes {
                    if node.get("visibility").and_then(Value::as_i64) != Some(0) {
                        node["visibility"] = json!(0);
                        revealed.push(id.clone());
                    }
                }
            }
            if let Some(items) = scrap_mut(current)?
                .get_mut("inventory")
                .and_then(Value::as_object_mut)
            {
                for item in items.values_mut().filter(|item| {
                    item.get("id").and_then(Value::as_str) == Some("rogue_6_scrap_G_03")
                }) {
                    add_value(item, revealed.len() as i64);
                }
            }
            pushes.push(broke("rogue_6_scrap_P_07"));
        }
    }
    if node_kind == EV_REST && first_instance(current, "rogue_6_scrap_P_09").is_some() {
        if let Some(id) = draw_scrap_pool(state, pkg, "pool_scrap_3", now, &format!("passive-rest|{inst}"))
        {
            pushes.extend(gain(state, pkg, current, &id, now)?);
        }
    }
    let mut activated = BTreeSet::new();
    let mut effects = Vec::new();
    let mut expire = Vec::new();
    for (inst, item) in inventory(current)
        .into_iter()
        .flat_map(|items| items.iter())
    {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(def) = row(&data, "PassiveScrapData", id) else {
            continue;
        };
        let filter = def.i64("Node").unwrap_or(0);
        if !matches_node(filter, node_kind) || !activated.insert(id.to_string()) {
            continue;
        }
        let feature = id.replacen("rogue_6_scrap_", "rogue_6_feature_scrap_", 1);
        let Some(buffs) = relic_buffs(pkg, THEME, &feature) else {
            continue;
        };
        effects.extend(buffs.into_iter().map(|buff| (feature.clone(), buff)));
        if matches!(
            id,
            "rogue_6_scrap_P_01" | "rogue_6_scrap_P_02" | "rogue_6_scrap_P_03"
        ) {
            expire.push((inst.clone(), id.to_string()));
        }
    }
    for (inst, id) in expire {
        remove(current, &inst)?;
        pushes.push(broke(&id));
    }
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
    for (feature, buff) in effects {
        match buff.key.as_str() {
            "immediate_reward" => {
                if let Some(id) = buff.text("id") {
                    let count = buff.num("count").unwrap_or(1.) as i64;
                    pushes.extend(super::super::blackstream_relics::grant_effect(
                        state, pkg, &detail, current, player, &id, count, now, &format!("passive|{inst}|{feature}"),
                    )?);
                }
            }
            "battle_extra_drop" if battling => {
                crate::ext::ext_set_i64(
                    state,
                    &["rlv2", "battle", "scrapExtraRelics"],
                    buff.num("count").unwrap_or(1.) as i64,
                )?;
            }
            "char_attribute_add" if battling => {
                if let Some(atk) = buff.num("attack_speed") {
                    if let Some(pending) = player
                        .get_mut("pending")
                        .and_then(Value::as_array_mut)
                        .and_then(|p| {
                            p.iter_mut()
                                .find(|e| e.get("type").and_then(Value::as_str) == Some("BATTLE"))
                        })
                    {
                        if let Some(list) = pending
                            .pointer_mut("/content/battle/unKeepBuff")
                            .and_then(Value::as_array_mut)
                        {
                            list.push(json!({
                                "key":"char_attribute_add",
                                "blackboard":[{"key":"attack_speed","value":atk}],
                            }));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn apply_band(
    state: &mut PlayerState,
    pkg: &Package,
    current: &mut Value,
    id: &str,
    now: i64,
) -> Result<Vec<Value>, RuleError> {
    let Some(buffs) = relic_buffs(pkg, THEME, id) else {
        return Ok(Vec::new());
    };
    let mut pushes = Vec::new();
    for buff in buffs
        .into_iter()
        .filter(|buff| buff.key == "immediate_reward")
    {
        let Some(reward) = buff.text("id") else {
            continue;
        };
        let count = (buff.num("count").unwrap_or(1.) as i64).clamp(0, 32);
        if reward == "rogue_6_max_weight" {
            pushes.extend(adjust_limit(current, count)?);
        } else if reward.starts_with("pool_scrap_") || kind(pkg, &reward).is_some() {
            for i in 0..count {
                let next = if reward.starts_with("pool_scrap_") {
                    let salt = format!("band|{id}|{reward}|{i}");
                    draw_scrap_pool(state, pkg, &reward, now, &salt).or_else(|| {
                        let detail = pkg.record(RLV2_TABLE, RLV2_DETAILS, THEME)?;
                        let pool = candidates(pkg, |kind| kind == Kind::Move)
                            .into_iter()
                            .filter(|id| {
                                row(&detail, "Items", id)
                                    .and_then(|r| r.i64("Rarity"))
                                    .is_some_and(|rarity| rarity >= 3)
                            })
                            .collect::<Vec<_>>();
                        pick_n(seed(now, THEME, &salt), &pool, 1).pop()
                    })
                } else {
                    Some(reward.clone())
                };
                if let Some(next) = next {
                    pushes.extend(gain(state, pkg, current, &next, now)?);
                }
            }
        }
    }
    Ok(pushes)
}

pub(in crate::rlv2) fn apply_legacy_choices(
    pkg: &Package,
    ids: &[String],
    choices: &mut Value,
    detail: &Record<'_>,
) -> i64 {
    let Some(choices) = choices.as_object_mut() else {
        return 0;
    };
    let mut extra = 0_i64;
    for id in ids {
        for buff in relic_buffs(pkg, THEME, id).unwrap_or_default() {
            match buff.key.as_str() {
                "force_add_choice" => {
                    if let Some(id) = buff
                        .text("choice_id")
                        .filter(|id| entry(detail, "Choices", id).is_some())
                    {
                        choices.insert(id, json!(1));
                    }
                }
                "init_support_multi_chance" => {
                    extra = extra.saturating_add(buff.num("add").unwrap_or(0.) as i64)
                }
                _ => {}
            }
        }
    }
    extra.clamp(0, (choices.len() as i64 - 1).max(0))
}

pub(in crate::rlv2) fn legacy_mode_gifts(
    pkg: &Package,
    ids: &[String],
    mode: &str,
    grade: i64,
) -> Vec<Value> {
    ids.iter()
        .flat_map(|id| relic_buffs(pkg, THEME, id).unwrap_or_default())
        .filter_map(|buff| {
            if buff.key != "init_mode_relic"
                || buff.text("cond_mode").as_deref() != Some(mode)
                || !buff
                    .text("cond_mode_grade")?
                    .split(',')
                    .any(|n| n.parse::<i64>().ok() == Some(grade))
            {
                return None;
            }
            Some(json!({"id":buff.text("id")?,"count":1}))
        })
        .collect()
}

pub(in crate::rlv2) fn battle_rewards(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    now: i64,
    battle: &Value,
    source: Option<&str>,
) -> Vec<Value> {
    let mut rng = SeededRng::new(seed(
        now,
        THEME,
        &format!(
            "scrap-reward|{}",
            battle
                .get("battleId")
                .and_then(Value::as_str)
                .unwrap_or_default()
        ),
    ));
    let mut rewards = Vec::new();
    {
        use super::reward_pools;
        let extra = state
            .get(&["rlv2", "outer", THEME, "buff", "unlocked"])
            .as_ref()
            .is_some_and(|unlocked| buff_unlocked(Some(unlocked), "rogue_6_outbuff_36"));
        let count = if extra { 3 } else { 2 };
        let seed = seed(now, THEME, &format!("battle-scrap|{}", battle));
        let calibrated = source.filter(|_| reward_pools::uses_rarity(state)).map(|code| weighted_candidates(pkg, detail, code)).unwrap_or_default();
        let picks = if calibrated.is_empty() {
            pick_n(seed, &candidates(pkg, |_| true), count)
        } else {
            let (items, weights): (Vec<_>, Vec<_>) = calibrated.into_iter().unzip();
            reward_pools::picks(&mut SeededRng::new(seed), weights, count)
                .into_iter().map(|index| items[index].clone()).collect()
        };
        let items: Vec<_> = picks
            .into_iter()
            .enumerate()
            .map(|(i, id)| json!({"id":id,"count":1,"sub":i}))
            .collect();
        if !items.is_empty() {
            rewards.push(json!({"index":0,"done":0,"items":items}));
        }
    }
    let extra = battle
        .get("scrapExtraRelics")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .clamp(0, 9);
    let current = state.get(&["rlv2","current"]).unwrap_or_default();
    let mut relics = super::super::blackstream_relics::random_pool(state, detail, &current);
    for _ in 0..extra {
        let id = (!relics.is_empty()).then(|| { let i = rng_below(&mut rng, relics.len()); relics.swap_remove(i) })
            .or_else(|| super::super::blackstream_relics::fallback(&current));
        if let Some(id) = id {
            let index = rewards.len();
            rewards.push(json!({"index":index,"done":0,"items":[{"id":id,"count":1,"sub":0}]}));
        }
    }
    rewards
}

pub fn scrap_sacrifice_choice(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    choice: Option<&str>,
    leave: bool,
) -> Result<Vec<Value>, RuleError> {
    match current_theme(state).as_deref() {
        Some(super::super::sarkaz_mechanics::THEME) => return super::super::sarkaz_mechanics::resolve_exchange(state, pkg, now, choice, leave),
        Some("rogue_5") => return super::super::jiyuan_copper::relic_exchange::resolve(state, pkg, now, choice, leave),
        Some("rogue_2") => return super::super::caerula_events::resolve_exchange(state, pkg, now, choice, leave),
        Some(super::super::sami_story::THEME) => return super::super::sami_exchange::resolve(state, pkg, now, choice, leave),
        _ => {}
    }
    let mut current = live(state)?;
    let mut player = current["player"].clone();
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .ok_or_else(|| RuleError::bad_request("当前不在失与得"))?;
    let index = pending
        .iter()
        .position(|e| {
            e.get("type").and_then(Value::as_str) == Some("SACRIFICE")
                && (super::super::blackstream_relic_exchange::is_relic(e)
                    || e.pointer("/content/sacrifice/type")
                        .is_some_and(|t| t.as_i64() == Some(3) || t.as_str() == Some("SCRAP")))
        })
        .ok_or_else(|| RuleError::bad_request("当前没有可结算的失与得交换"))?;
    if super::super::blackstream_relic_exchange::is_relic(&pending[index]) {
        return super::super::blackstream_relic_exchange::resolve(
            state, pkg, &current, index, now, choice, leave,
        );
    }
    let mut pending = pending.clone();
    let event_id = pending[index]
        .get("index")
        .and_then(Value::as_str)
        .ok_or_else(|| RuleError::internal("零件交换事件缺少编号"))?
        .to_string();
    let exchanges = ["rlv2", "run", "scrapExchangeRemaining", event_id.as_str()];
    if leave {
        let mut pushes = Vec::new();
        crate::ext::ext_remove(state, &exchanges)?;
        pending.remove(index);
        player["state"] = json!(if pending.is_empty() {
            "WAIT_MOVE"
        } else {
            "PENDING"
        });
        player["pending"] = Value::Array(pending);
        if super::super::blackstream_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)? {
            state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
            state.set_value(&["rlv2", "current", "map"], current["map"].take())?;
        }
        state.set_value(&["rlv2", "current", "player"], player)?;
        return Ok(pushes);
    }
    let inst = choice
        .filter(|id| !id.is_empty())
        .ok_or_else(|| RuleError::bad_request("未选择要交换的零件"))?;
    let remaining = crate::ext::ext_get_i64(state, &exchanges).unwrap_or(0);
    if remaining <= 0 {
        return Err(RuleError::bad_request("本次交换次数已耗尽"));
    }
    let owned = inventory(&current)
        .and_then(|rows| rows.get(inst))
        .and_then(|v| v.get("id"))
        .and_then(Value::as_str)
        .ok_or_else(|| RuleError::bad_request("待交换零件不存在"))?;
    let detail = pkg
        .record(RLV2_TABLE, RLV2_DETAILS, THEME)
        .ok_or_else(|| RuleError::internal("黑流树海主题缺失"))?;
    let rarity = row(&detail, "Items", owned)
        .and_then(|v| v.i64("Rarity"))
        .ok_or_else(|| RuleError::bad_request("待交换零件没有稀有度"))?;
    // 引擎配件目录的禁止产出与高稀有度专属产出；稀有度本身从 Items 读取。
    let pool = candidates(pkg, |_| true)
        .into_iter()
        .filter(|id| match id.as_str() {
            "rogue_6_scrap_G_01" | "rogue_6_scrap_G_08" | "rogue_6_scrap_G_12" => false,
            "rogue_6_scrap_M_08" | "rogue_6_scrap_P_04" | "rogue_6_scrap_P_05"
            | "rogue_6_scrap_P_06" => rarity == 4,
            _ if owned == "rogue_6_scrap_G_13" => {
                kind(pkg, id) == Some(Kind::Goods)
                    && row(&detail, "Items", id)
                        .and_then(|v| v.i64("Rarity"))
                        .is_some_and(|r| r > rarity)
            }
            _ => row(&detail, "Items", id).and_then(|v| v.i64("Rarity")) == Some(rarity),
        })
        .collect::<Vec<_>>();
    let mut rng = SeededRng::new(seed(now, THEME, &format!("sacrifice-scrap|{inst}")));
    let reward = pool
        .get(rng_below(&mut rng, pool.len()))
        .ok_or_else(|| RuleError::bad_request("本稀有度没有可交换的零件"))?;
    let (_, active) = remove(&mut current, inst)?;
    let mut pushes = gain(state, pkg, &mut current, reward, now)?;
    if active {
        pushes.push(vehicle_change());
    }
    if remaining == 1 {
        crate::ext::ext_remove(state, &exchanges)?;
    } else {
        crate::ext::ext_set_i64(state, &exchanges, remaining - 1)?;
    }
    save(state, &current)?;
    if remaining == 1 {
        pending.remove(index);
        player["state"] = json!(if pending.is_empty() {
            "WAIT_MOVE"
        } else {
            "PENDING"
        });
        player["pending"] = Value::Array(pending);
        if super::super::blackstream_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut pushes)? {
            state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
            state.set_value(&["rlv2", "current", "map"], current["map"].take())?;
        }
        state.set_value(&["rlv2", "current", "player"], player)?;
    }
    run_counter_add(state, &["scrapExchanges"], 1);
    Ok(pushes)
}
