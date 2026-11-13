//! /rlv2/buyGoods 与 /rlv2/leaveShop（切片 188）。
//!
//! 官方客户端 2.7.71 实际 wire 是 /rlv2/shopAction（请求 {buy:[],recycle:[],leave:0|1}）；
//! 本切片按任务要求先落两个便于单测的细分端点：
//! - /rlv2/buyGoods：{select:["N"],leave:0}，逐件校验/扣费/发货；
//! - /rlv2/leaveShop：{}，清 BATTLE_SHOP 后走 checkZoneEnd（层末进下一层）。
//! 抓包证据见 docs/research/rlv2-shop-data.md §4.1-§4.4 与
//! docs/research/rlv2-recruit-dice-shop.md §2.3。
//!
//! 证据取舍：
//! - 购买后官方把 goods[i].count 1→0、价格字段保留，shop._done 仍 false（不另写 _done）；
//! - 二次购买本实现返回 400（任务验收要求；官方抓包是静默 no-op，见 NOTES W1）；
//! - 招募券按官方形状直接 active（state=1 + list + 前插 RECRUIT），复用 rlv2::active_recruit_ticket；
//! - r2 扣 property.gold（withdrawMethod=exchange 只是银行口径，抓包 gold 23→15 已证实）；
//! - 层末离店：cursor.x 已是本层最后一列 → 进下一层并按主题生成 PREDICT(r3)/DICE(r2)；
//!   未到最后一列 → WAIT_MOVE；10 份 leaveShop 抓包（6 PREDICT/2 DICE/2 WAIT_MOVE）支持该条件。
//!
//! WEAK：bank put/withdraw、recycle、refreshShop、gift_on_buy buff、runProgress.shopBuys、
//! 佣兵店 buyLimit、traderReturn 未实现（不在本切片范围）；层末 DICE 的
//! result.mutation 未生成（官方 response180 带 mutation，配置来源未解码），
//! rerollCount 按抓包固定为 1。

use dtnext_data::{Package, Record};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use crate::workshop_synth::{SeededRng, WorkshopRng};
use crate::RuleError;

const RLV2_TABLE: &str = "roguelike_topic_table";
const RLV2_DETAILS: &str = "Details";
const RLV2_MODULES: &str = "Modules";
const RLV2_ITEM_TYPE_ENUM: &str = "enum__Torappu_RoguelikeGameItemType";

/// 商品计价货币：r2/r3/r4 抓包均为 property.gold；r5 的 HP 商店按 priceId 后缀识别。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Currency {
    Gold,
    Hp,
}

struct BuyPlan {
    position: usize,
    price: i64,
    currency: Currency,
    item_id: String,
}

/// 购买商品（/rlv2/buyGoods）。
///
/// 先完整校验（索引存在/未售出/货币足够/无重复选择），全部通过后才扣费发货，
/// 保证 400 时零变更。成功返回 true，shard 只在 true 时写 WAL。
pub fn buy_goods(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    select: &[String],
) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    if is_idle(&player) {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(event_pos) = shop_event_position(&pending) else {
        return Err(RuleError::bad_request("当前不在商店"));
    };
    let goods = pending[event_pos]
        .get("content")
        .and_then(|content| content.get("battleShop"))
        .and_then(|shop| shop.get("goods"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if select.is_empty() {
        return Err(RuleError::bad_request("未选择任何商品"));
    }
    let mut seen = std::collections::HashSet::new();
    let mut plans: Vec<BuyPlan> = Vec::new();
    for raw in select {
        let index = raw.trim();
        if index.is_empty() {
            return Err(RuleError::bad_request("商品索引为空"));
        }
        if !seen.insert(index.to_string()) {
            return Err(RuleError::bad_request(format!("重复选择商品：{index}")));
        }
        let Some(position) = goods.iter().position(|good| {
            good.get("index").and_then(Value::as_str) == Some(index)
        }) else {
            return Err(RuleError::bad_request(format!("商品不存在：{index}")));
        };
        let count = goods[position]
            .get("count")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if count <= 0 {
            return Err(RuleError::bad_request(format!("商品已售出：{index}")));
        }
        let price = goods[position]
            .get("priceCount")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0);
        let price_id = goods[position]
            .get("priceId")
            .and_then(Value::as_str)
            .unwrap_or("");
        let currency = if price_id.ends_with("_hp") {
            Currency::Hp
        } else {
            Currency::Gold
        };
        let item_id = goods[position]
            .get("itemId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if item_id.is_empty() {
            return Err(RuleError::bad_request(format!("商品缺少 itemId：{index}")));
        }
        plans.push(BuyPlan {
            position,
            price,
            currency,
            item_id,
        });
    }
    let gold_cost: i64 = plans
        .iter()
        .filter(|plan| plan.currency == Currency::Gold)
        .map(|plan| plan.price)
        .sum();
    let hp_cost: i64 = plans
        .iter()
        .filter(|plan| plan.currency == Currency::Hp)
        .map(|plan| plan.price)
        .sum();
    let property = player
        .get("property")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let gold = property.get("gold").and_then(Value::as_i64).unwrap_or(0);
    if gold < gold_cost {
        return Err(RuleError::bad_request(format!(
            "金币不足：需要 {gold_cost}，当前 {gold}"
        )));
    }
    if hp_cost > 0 {
        let hp = player
            .get("property")
            .and_then(|property| property.get("hp"))
            .and_then(|hp| hp.get("current"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if hp <= hp_cost {
            return Err(RuleError::bad_request(format!(
                "生命值不足：需要 {hp_cost}，当前 {hp}"
            )));
        }
    }
    // 校验全部通过后才改档：先售罄、再扣货币、最后发货。
    if let Some(goods) = pending[event_pos]
        .get_mut("content")
        .and_then(|content| content.get_mut("battleShop"))
        .and_then(|shop| shop.get_mut("goods"))
        .and_then(Value::as_array_mut)
    {
        for plan in &plans {
            if let Some(good) = goods.get_mut(plan.position) {
                good["count"] = json!(0);
            }
        }
    }
    if gold_cost > 0 {
        if let Some(property) = player.get_mut("property").and_then(Value::as_object_mut) {
            property.insert("gold".into(), json!(gold.saturating_sub(gold_cost)));
        }
    }
    if hp_cost > 0 {
        if let Some(hp) = player
            .get_mut("property")
            .and_then(Value::as_object_mut)
            .and_then(|property| property.get_mut("hp"))
            .and_then(Value::as_object_mut)
        {
            let current_hp = hp.get("current").and_then(Value::as_i64).unwrap_or(0);
            hp.insert("current".into(), json!(current_hp.saturating_sub(hp_cost)));
        }
    }
    let previous_inventory = current.get("inventory").cloned();
    let previous_module = current.get("module").cloned();
    let mut tickets: Vec<String> = Vec::new();
    for plan in &plans {
        grant_shop_item(
            pkg,
            &detail,
            &theme,
            &mut current,
            &mut player,
            &plan.item_id,
            1,
            now,
            &mut tickets,
        )?;
    }
    player["pending"] = Value::Array(pending);
    current["player"] = player;
    let player_out = current.get("player").cloned().unwrap_or_else(|| json!({}));
    state.set_value(&["rlv2", "current", "player"], player_out)?;
    // 只落真正变过的节，响应 delta 不夹带未变化的 inventory/module。
    let inventory_out = current.get("inventory").cloned();
    if inventory_out != previous_inventory {
        if let Some(inventory) = inventory_out {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    let module_out = current.get("module").cloned();
    if module_out != previous_module {
        if let Some(module) = module_out {
            state.set_value(&["rlv2", "current", "module"], module)?;
        }
    }
    // 招募券购买后官方直接 active（state=1/list/前插 RECRUIT）；候选生成复用切片 184。
    for ticket_index in tickets {
        let _ = crate::rlv2::active_recruit_ticket(state, pkg, now, &ticket_index);
    }
    Ok(true)
}

/// 离开商店（/rlv2/leaveShop）。
///
/// 清 BATTLE_SHOP 后按 cursor 是否位于本层最后一列决定：
/// - 是 → 生成下一层、cursor 移到新层入口、按主题生成 PREDICT(r3)/DICE(r2) 入口事件；
/// - 否 → WAIT_MOVE + pending=[]。
/// 抓包 10 份 leaveShop：6 PREDICT / 2 DICE / 2 WAIT_MOVE（docs/research/rlv2-shop-data.md §4.4）。
pub fn leave_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<bool, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    if is_idle(&player) {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(event_pos) = shop_event_position(&pending) else {
        return Err(RuleError::bad_request("当前不在商店"));
    };
    let shop_event = pending.remove(event_pos);
    let event_index = shop_event
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let Some((zone_key, node)) = cursor_node(&current) else {
        return Err(RuleError::bad_request("当前位置没有节点"));
    };
    let cursor_x = node
        .get("pos")
        .and_then(|pos| pos.get("x"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let last_column = current
        .get("map")
        .and_then(|map| map.get("zones"))
        .and_then(|zones| zones.get(&zone_key))
        .and_then(|zone| zone.get("nodes"))
        .and_then(Value::as_object)
        .map(|nodes| {
            nodes
                .values()
                .filter_map(|node| {
                    node.get("pos")
                        .and_then(|pos| pos.get("x"))
                        .and_then(Value::as_i64)
                })
                .max()
                .unwrap_or(cursor_x)
        })
        .unwrap_or(cursor_x);
    let mut map_changed = false;
    if cursor_x >= last_column {
        let zone = player
            .get("cursor")
            .and_then(|cursor| cursor.get("zone"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let next_zone = zone + 1;
        let map_seed = zone_seed(now, &theme, next_zone, &event_index);
        let generated = crate::rlv2_map::generate_zone(pkg, &theme, next_zone, map_seed)?;
        let mut map = current
            .get("map")
            .cloned()
            .unwrap_or_else(|| json!({ "zones": {} }));
        merge_generated_zones(&mut map, &generated);
        current["map"] = map;
        map_changed = true;
        player["cursor"] = json!({ "zone": next_zone, "position": null });
        let seq = next_event_index(state)?;
        let mut events: Vec<Value> = Vec::new();
        match theme.as_str() {
            "rogue_3" => {
                events.push(json!({
                    "index": format!("e_{seq}"),
                    "type": "PREDICT",
                    "content": { "predict": {} },
                }));
                set_event_seq(state, seq + 1)?;
            }
            "rogue_2" => {
                events.push(json!({
                    "index": format!("e_{seq}"),
                    "type": "DICE",
                    "content": dice_event_content(pkg, &theme, now, seq),
                }));
                set_event_seq(state, seq + 1)?;
            }
            _ => {}
        }
        let pending_state = if events.is_empty() { "WAIT_MOVE" } else { "PENDING" };
        player["state"] = json!(pending_state);
        player["pending"] = Value::Array(events);
    } else {
        player["state"] = json!("WAIT_MOVE");
        player["pending"] = json!([]);
    }
    current["player"] = player;
    let player_out = current.get("player").cloned().unwrap_or_else(|| json!({}));
    state.set_value(&["rlv2", "current", "player"], player_out)?;
    if map_changed {
        if let Some(map) = current.get("map").cloned() {
            state.set_value(&["rlv2", "current", "map"], map)?;
        }
    }
    Ok(true)
}

fn is_idle(player: &Value) -> bool {
    matches!(
        player.get("state").and_then(Value::as_str),
        None | Some("") | Some("NONE")
    )
}

fn shop_event_position(pending: &[Value]) -> Option<usize> {
    pending
        .iter()
        .position(|event| event.get("type").and_then(Value::as_str) == Some("BATTLE_SHOP"))
}

fn current_theme(state: &mut PlayerState) -> Option<String> {
    state
        .get(&["rlv2", "current", "game", "theme"])
        .and_then(|value| value.as_str().map(str::to_string))
        .filter(|theme| !theme.is_empty())
}

/// 一件商品入账；招募券登记到 tickets 由调用方在写档后 active。
#[allow(clippy::too_many_arguments)]
fn grant_shop_item(
    pkg: &Package,
    detail: &Record<'_>,
    theme: &str,
    current: &mut Value,
    player: &mut Value,
    item_id: &str,
    count: i64,
    now: i64,
    tickets: &mut Vec<String>,
) -> Result<(), RuleError> {
    if item_id.is_empty() || count == 0 {
        return Ok(());
    }
    let kind = roguelike_item_type(pkg, detail, item_id).unwrap_or_else(|| "NONE".to_string());
    match kind.as_str() {
        "RECRUIT_TICKET" | "UPGRADE_TICKET" => {
            let index = add_recruit_ticket(current, item_id, now);
            tickets.push(index);
        }
        "RELIC" => add_inventory_relic(current, item_id, now),
        "GOLD" => add_property_i64(player, "gold", count),
        "VISION" => {
            let mut module = current.get("module").cloned().unwrap_or_else(|| json!({}));
            let max = vision_max(pkg, theme);
            let before = vision_value(&module);
            set_vision_value(&mut module, before + count, max);
            current["module"] = module;
        }
        _ => consumable_add(current, item_id, count),
    }
    Ok(())
}

fn roguelike_item_type(
    pkg: &Package,
    detail: &Record<'_>,
    item_id: &str,
) -> Option<String> {
    let list = detail.list("Items")?;
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else { continue };
        if entry.str("Key") != Some(item_id) {
            continue;
        }
        let value = entry.table("Value")?;
        let kind = value.i64("Type").unwrap_or(0);
        return pkg.enum_name(RLV2_ITEM_TYPE_ENUM, kind).map(str::to_string);
    }
    None
}

fn add_property_i64(player: &mut Value, key: &str, amount: i64) {
    if amount == 0 {
        return;
    }
    if let Some(obj) = player.get_mut("property").and_then(Value::as_object_mut) {
        let cur = obj.get(key).and_then(Value::as_i64).unwrap_or(0);
        obj.insert(key.to_string(), json!(cur.saturating_add(amount)));
    }
}

fn inventory_obj(current: &Value) -> Value {
    match current.get("inventory") {
        Some(inv) if inv.is_object() => inv.clone(),
        _ => json!({}),
    }
}

fn next_slot_index<'a>(keys: impl Iterator<Item = &'a String>, prefix: &str, start: i64) -> String {
    let mut max: Option<i64> = None;
    for key in keys {
        let Some(rest) = key.strip_prefix(prefix) else {
            continue;
        };
        let Ok(num) = rest.parse::<i64>() else { continue };
        max = Some(max.map_or(num, |cur: i64| cur.max(num)));
    }
    format!("{prefix}{}", max.map_or(start, |cur| cur + 1))
}

fn add_inventory_relic(current: &mut Value, relic_id: &str, now: i64) {
    if relic_id.is_empty() {
        return;
    }
    let mut inv = inventory_obj(current);
    let mut relics = inv
        .get("relic")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let index = next_slot_index(relics.keys(), "r_", 0);
    relics.insert(
        index.clone(),
        json!({ "index": index, "id": relic_id, "count": 1, "ts": now }),
    );
    inv["relic"] = Value::Object(relics);
    current["inventory"] = inv;
}

fn consumable_add(current: &mut Value, item_id: &str, count: i64) {
    if item_id.is_empty() || count == 0 {
        return;
    }
    let mut inv = inventory_obj(current);
    let mut consumable = inv
        .get("consumable")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let before = consumable.get(item_id).and_then(Value::as_i64).unwrap_or(0);
    consumable.insert(
        item_id.to_string(),
        json!(before.saturating_add(count).max(0)),
    );
    inv["consumable"] = Value::Object(consumable);
    current["inventory"] = inv;
}

/// 招募券入账（官方商店购买形状：state=0，由 active_recruit_ticket 补齐候选与 RECRUIT）。
fn add_recruit_ticket(current: &mut Value, ticket_id: &str, now: i64) -> String {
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
            "needAssist": true,
        }),
    );
    inv["recruit"] = Value::Object(recruit);
    current["inventory"] = inv;
    index
}

fn vision_value(module: &Value) -> i64 {
    module
        .get("vision")
        .and_then(|vision| vision.get("value"))
        .and_then(Value::as_i64)
        .unwrap_or(0)
}

fn vision_max(pkg: &Package, theme: &str) -> Option<i64> {
    let module = pkg.record(RLV2_TABLE, RLV2_MODULES, theme)?;
    let vision = module.table("Vision")?;
    vision.table("ModuleConsts")?.i64("MaxVision")
}

fn set_vision_value(module: &mut Value, value: i64, max: Option<i64>) {
    let Some(vision) = module.get_mut("vision").and_then(Value::as_object_mut) else {
        return;
    };
    let value = value.max(0);
    let value = match max {
        Some(max) => value.min(max.max(0)),
        None => value,
    };
    vision.insert("value".into(), json!(value));
    if let Some(max) = max {
        vision.insert("isMax".into(), json!(value >= max));
    }
}

fn cursor_node(current: &Value) -> Option<(String, Value)> {
    let player = current.get("player")?;
    let cursor = player.get("cursor")?;
    let zone = cursor.get("zone").and_then(Value::as_i64)?;
    let position = cursor.get("position")?;
    let x = position.get("x").and_then(Value::as_i64)?;
    let y = position.get("y").and_then(Value::as_i64)?;
    let zone_key = zone.to_string();
    let nodes = current
        .get("map")?
        .get("zones")?
        .get(&zone_key)?
        .get("nodes")?
        .as_object()?;
    for node in nodes.values() {
        if node.get("pos").and_then(|pos| pos.get("x")).and_then(Value::as_i64) == Some(x)
            && node.get("pos").and_then(|pos| pos.get("y")).and_then(Value::as_i64) == Some(y)
        {
            return Some((zone_key.clone(), node.clone()));
        }
    }
    None
}

fn merge_generated_zones(map: &mut Value, generated: &Value) {
    if map.get("zones").and_then(Value::as_object).is_none() {
        map["zones"] = json!({});
    }
    if let (Some(dst), Some(src)) = (
        map.get_mut("zones").and_then(Value::as_object_mut),
        generated.get("zones").and_then(Value::as_object),
    ) {
        for (key, zone) in src {
            dst.insert(key.clone(), zone.clone());
        }
    }
}

fn next_event_index(state: &mut PlayerState) -> Result<i64, RuleError> {
    let current = match crate::ext::ext_get_i64(state, &["rlv2", "eventSeq"]) {
        Some(value) => value,
        None => event_seq_from_pending(state).unwrap_or(0),
    };
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], current + 1)?;
    Ok(current)
}

fn event_seq_from_pending(state: &mut PlayerState) -> Option<i64> {
    let pending = state.get(&["rlv2", "current", "player", "pending"])?;
    let max = pending
        .as_array()?
        .iter()
        .filter_map(|event| event.get("index").and_then(Value::as_str))
        .filter_map(|index| index.strip_prefix("e_"))
        .filter_map(|digits| digits.parse::<i64>().ok())
        .max()?;
    Some(max + 1)
}

fn set_event_seq(state: &mut PlayerState, value: i64) -> Result<(), RuleError> {
    crate::ext::ext_set_i64(state, &["rlv2", "eventSeq"], value)?;
    Ok(())
}

fn zone_seed(now: i64, theme: &str, next_zone: i64, event_index: &str) -> u64 {
    seed(
        now,
        theme,
        &format!("zone|{next_zone}|{event_index}"),
    )
}

fn seed(now: i64, theme: &str, select: &str) -> u64 {
    let mut hash = 0xCBF2_9CE4_8422_2325u64;
    for bytes in [
        now.to_le_bytes().as_slice(),
        theme.as_bytes(),
        select.as_bytes(),
    ] {
        for byte in bytes {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01B3);
        }
    }
    hash
}

fn rng_below(rng: &mut SeededRng, n: usize) -> usize {
    if n <= 1 {
        0
    } else {
        (rng.next_f64() * n as f64) as usize
    }
}

/// 层末离店生成的 DICE 事件（官方 response180/364：rerollCount=1、_isSancheck=true；
/// 骰面确定性派生，result.mutation 未生成，见模块 WEAK）。
fn dice_event_content(pkg: &Package, theme: &str, now: i64, event_seq: i64) -> Value {
    let mut rng = SeededRng::new(seed(now, theme, &format!("dice|{event_seq}")));
    let mut event_id = String::new();
    let mut group_id = String::new();
    if let Some(module) = pkg.record(RLV2_TABLE, RLV2_MODULES, theme) {
        if let Some(dice) = module.table("Dice") {
            if let Some(rows) = dice.list("DiceEvents") {
                let mut pool: Vec<(String, String)> = Vec::new();
                for i in 0..rows.len() {
                    let Some(row) = rows.table(i) else { continue };
                    let Some(key) = row.str("Key") else { continue };
                    let group = row
                        .table("Value")
                        .and_then(|value| value.str("DiceGroupId"))
                        .unwrap_or_default()
                        .to_string();
                    pool.push((key.to_string(), group));
                }
                if !pool.is_empty() {
                    let pick = rng_below(&mut rng, pool.len());
                    event_id = pool[pick].0.clone();
                    group_id = pool[pick].1.clone();
                }
            }
        }
    }
    let roll = 1 + rng_below(&mut rng, 6) as i64;
    json!({
        "dice": {
            "result": {
                "diceRoll": roll,
                "diceEventId": event_id,
                "diceRuleGroupId": group_id,
            },
            "rerollCount": 1,
            "_isSancheck": true,
            "_done": false,
            "_history": [],
        }
    })
}
