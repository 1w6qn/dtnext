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

// ---------------------------------------------------------------------------
// 切片 191：/rlv2/refreshShop、/rlv2/shopAction、/rlv2/shopBattleStart、
// /rlv2/bankPut、/rlv2/bankWithdraw、/rlv2/confirmTraderReturn。
//
// 抓包口径（docs/research/rlv2-recruit-dice-shop.md §2 / tmp/s192 证据）：
// - refreshShop：r2 扣 1 个 module.dice.count、refreshCnt 1→0、货架不变但前插
//   DICE(rogue_2_dicegroup_5)；diceChoice LEAVE 的同一请求里直接换货。
//   其它主题直接换货、不扣费、无 DICE；refreshCnt 归 0。
// - shopAction 是官方真实路由（{buy,recycle,leave}），buy/leave 与 buyGoods/leaveShop
//   共用实现；recycle 按抓包卖 module.fragment 里的思绪（gold += value、
//   totalWeight -= weight、货架 recycleGoods 删同名）。
// - shopBattleStart：前插 BATTLE(state 0 + addExcludeList=当前货架 itemId)。
// - bankPut：扣 1 gold、current/totalPut/record/show/status.bankPut 更新，按
//   details.<theme>.bankRewards 门槛解锁 reward（UNLOCK_ITEM 发对应内容包物品）。
// - bankWithdraw：r2 withdrawMethod=exchange 1:1（cost 后置=withdraw，按抓包）；
//   其它主题沿用参考实现费率（第 n 次 n 点、单次上限 7，余额不足截断）。
// - confirmTraderReturn：只消费 player.status.traderReturn（leaveShop 不生成，
//   全抓包 0 命中，生成侧 WEAK），逐件 grant 后清空并回 WAIT_MOVE。
// ---------------------------------------------------------------------------

/// r2 商店刷新骰的规则组（与 rlv2.rs 同值；dicegroup_5 只有 9/10/11 三个事件）。
const SHOP_REFRESH_DICE_GROUP: &str = "rogue_2_dicegroup_5";
/// dnExt 序号：[rlv2,shopRefreshSeq]，仅非 r2 直接换货使用；随快照/WAL 持久化。
const SHOP_REFRESH_SEQ: &[&str] = &["rlv2", "shopRefreshSeq"];

/// /rlv2/refreshShop：刷新当前 BATTLE_SHOP 货架。
pub fn refresh_shop(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<bool, RuleError> {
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
    let Some(pos) = shop_event_position(&pending) else {
        return Err(RuleError::bad_request("当前不在商店"));
    };
    let refresh_cnt = pending[pos]
        .get("content")
        .and_then(|content| content.get("battleShop"))
        .and_then(|shop| shop.get("refreshCnt"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if refresh_cnt <= 0 {
        // 抓包没有二次刷新的样本；官方对无效操作多为静默 no-op，这里按 no-op 处理。
        return Ok(false);
    }
    if theme_number(&theme) == 2 {
        // r2：先扣骰子并推出 DICE，货架在 diceChoice LEAVE 时换（官方两段式）。
        let mut module = current.get("module").cloned().unwrap_or_else(|| json!({}));
        let dice_count = module
            .get("dice")
            .and_then(|dice| dice.get("count"))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if dice_count <= 0 {
            return Ok(false);
        }
        if let Some(dice) = module.get_mut("dice").and_then(Value::as_object_mut) {
            dice.insert("count".into(), json!(dice_count - 1));
        }
        if let Some(shop) = pending[pos]
            .get_mut("content")
            .and_then(|content| content.get_mut("battleShop"))
            .and_then(Value::as_object_mut)
        {
            shop.insert("refreshCnt".into(), json!(0));
        }
        let event_seq = next_event_index(state)?;
        let content = shop_refresh_dice_content(pkg, &theme, now, event_seq, &current);
        let mut events: Vec<Value> = Vec::with_capacity(pending.len() + 1);
        events.push(json!({
            "index": format!("e_{event_seq}"),
            "type": "DICE",
            "content": content,
        }));
        events.extend(pending);
        player["state"] = json!("PENDING");
        player["pending"] = Value::Array(events);
        current["player"] = player;
        current["module"] = module;
        let player_out = current.get("player").cloned().unwrap_or_else(|| json!({}));
        let module_out = current.get("module").cloned().unwrap_or_else(|| json!({}));
        state.set_value(&["rlv2", "current", "player"], player_out)?;
        state.set_value(&["rlv2", "current", "module"], module_out)?;
        return Ok(true);
    }
    // 其它主题：直接重建货架；bank 的 withdraw/cost 是本次商店访问的动态字段，保留。
    let Some((zone_key, node)) = cursor_node(&current) else {
        return Ok(false);
    };
    let zone = zone_key.parse::<i64>().unwrap_or(0);
    let reward_keys = state
        .get(&["rlv2", "outer", theme.as_str(), "bank", "reward"])
        .as_ref()
        .and_then(Value::as_object)
        .map(|reward| reward.keys().cloned().collect::<Vec<String>>())
        .unwrap_or_default();
    let event_index = pending[pos]
        .get("index")
        .and_then(Value::as_str)
        .and_then(|index| index.strip_prefix("e_"))
        .and_then(|digits| digits.parse::<i64>().ok())
        .unwrap_or(0);
    let seq = crate::ext::ext_get_i64(state, SHOP_REFRESH_SEQ).unwrap_or(0);
    let mut new_shop = crate::rlv2::build_shop_content(
        &detail,
        &theme,
        zone,
        &node,
        &reward_keys,
        now,
        event_index,
    );
    if let (Some(old_bank), Some(new_bank)) = (
        pending[pos]
            .get("content")
            .and_then(|content| content.get("battleShop"))
            .and_then(|shop| shop.get("bank")),
        new_shop.get_mut("bank"),
    ) {
        for key in ["withdraw", "cost"] {
            if let Some(value) = old_bank.get(key) {
                new_bank[key] = value.clone();
            }
        }
    }
    new_shop["refreshCnt"] = json!(0);
    new_shop["showRefresh"] = json!(true);
    pending[pos]["content"]["battleShop"] = new_shop;
    player["pending"] = Value::Array(pending);
    current["player"] = player;
    let player_out = current.get("player").cloned().unwrap_or_else(|| json!({}));
    state.set_value(&["rlv2", "current", "player"], player_out)?;
    crate::ext::ext_set_i64(state, SHOP_REFRESH_SEQ, seq.saturating_add(1))?;
    Ok(true)
}

/// 官方 /rlv2/shopAction：{buy,recycle,leave} 三选一，复用 buyGoods/recycle/leaveShop。
pub fn shop_action(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    buy: &[String],
    recycle: &[String],
    leave: i64,
) -> Result<bool, RuleError> {
    if !buy.is_empty() {
        return buy_goods(state, pkg, now, buy);
    }
    if !recycle.is_empty() {
        return sell_fragments(state, recycle);
    }
    if leave != 0 {
        return leave_shop(state, pkg, now);
    }
    Err(RuleError::bad_request("未指定商店操作"))
}

struct SellPlan {
    index: String,
    value: i64,
    weight: i64,
}

/// r4 思绪回收（shopAction.recycle）：按抓包改 module.fragment / property.gold /
/// shop.recycleGoods，delta 由调用方统一 take_delta_part。
fn sell_fragments(state: &mut PlayerState, recycle: &[String]) -> Result<bool, RuleError> {
    let Some(mut current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    if is_idle(&player) {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(pos) = shop_event_position(&pending) else {
        return Err(RuleError::bad_request("当前不在商店"));
    };
    let mut plans: Vec<SellPlan> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in recycle {
        let index = raw.trim();
        if index.is_empty() || !seen.insert(index.to_string()) {
            continue;
        }
        let Some(entry) = current
            .get("module")
            .and_then(|module| module.get("fragment"))
            .and_then(|fragment| fragment.get("fragments"))
            .and_then(|fragments| fragments.get(index))
        else {
            return Err(RuleError::bad_request(format!("思绪不存在：{index}")));
        };
        if entry
            .get("used")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Err(RuleError::bad_request(format!("思绪已使用：{index}")));
        }
        plans.push(SellPlan {
            index: index.to_string(),
            value: entry.get("value").and_then(Value::as_i64).unwrap_or(0),
            weight: entry.get("weight").and_then(Value::as_i64).unwrap_or(0),
        });
    }
    if plans.is_empty() {
        return Err(RuleError::bad_request("未选择任何思绪"));
    }
    let mut module = current.get("module").cloned().unwrap_or_else(|| json!({}));
    let total_weight: i64 = plans.iter().map(|plan| plan.weight).sum();
    let total_gold: i64 = plans.iter().map(|plan| plan.value).sum();
    if let Some(fragment) = module.get_mut("fragment").and_then(Value::as_object_mut) {
        if let Some(fragments) = fragment
            .get_mut("fragments")
            .and_then(Value::as_object_mut)
        {
            for plan in &plans {
                fragments.remove(&plan.index);
            }
        }
        let weight = fragment
            .get("totalWeight")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        fragment.insert(
            "totalWeight".into(),
            json!(weight.saturating_sub(total_weight).max(0)),
        );
    }
    add_property_i64(&mut player, "gold", total_gold);
    let mut pending = pending;
    if let Some(goods) = pending[pos]
        .get_mut("content")
        .and_then(|content| content.get_mut("battleShop"))
        .and_then(|shop| shop.get_mut("recycleGoods"))
        .and_then(Value::as_array_mut)
    {
        goods.retain(|good| {
            let index = good.get("index").and_then(Value::as_str).unwrap_or("");
            !plans.iter().any(|plan| plan.index == index)
        });
    }
    player["pending"] = Value::Array(pending);
    current["player"] = player;
    current["module"] = module;
    let player_out = current.get("player").cloned().unwrap_or_else(|| json!({}));
    let module_out = current.get("module").cloned().unwrap_or_else(|| json!({}));
    state.set_value(&["rlv2", "current", "player"], player_out)?;
    state.set_value(&["rlv2", "current", "module"], module_out)?;
    Ok(true)
}

/// /rlv2/shopBattleStart：前插 BATTLE 事件（state 0，addExcludeList=当前货架）。
pub fn shop_battle_start(
    state: &mut PlayerState,
    _pkg: &Package,
    _now: i64,
) -> Result<bool, RuleError> {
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
    let Some(pos) = shop_event_position(&pending) else {
        return Err(RuleError::bad_request("当前不在商店"));
    };
    if pending.iter().any(|event| {
        event.get("type").and_then(Value::as_str) == Some("BATTLE")
    }) {
        return Ok(false);
    }
    let exclude: Vec<String> = pending[pos]
        .get("content")
        .and_then(|content| content.get("battleShop"))
        .and_then(|shop| shop.get("goods"))
        .and_then(Value::as_array)
        .map(|goods| {
            goods
                .iter()
                .filter_map(|good| good.get("itemId").and_then(Value::as_str))
                .filter(|item| !item.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let event_seq = next_event_index(state)?;
    pending.insert(
        0,
        json!({
            "index": format!("e_{event_seq}"),
            "type": "BATTLE",
            "content": { "battle": { "state": 0, "addExcludeList": exclude } },
        }),
    );
    player["state"] = json!("PENDING");
    player["pending"] = Value::Array(pending);
    current["player"] = player;
    let player_out = current.get("player").cloned().unwrap_or_else(|| json!({}));
    state.set_value(&["rlv2", "current", "player"], player_out)?;
    Ok(true)
}

/// /rlv2/bankPut：每次投 1 gold，按 details.<theme>.bankRewards 解锁档位。
pub fn bank_put(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<bool, RuleError> {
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
    let Some(mut bank) = state.get(&["rlv2", "outer", theme.as_str(), "bank"]) else {
        return Ok(false);
    };
    if !bank.is_object() {
        return Ok(false);
    }
    let gold = player
        .get("property")
        .and_then(|property| property.get("gold"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if gold < 1 {
        return Ok(false);
    }
    add_property_i64(&mut player, "gold", -1);
    let current_put = bank.get("current").and_then(Value::as_i64).unwrap_or(0);
    let total_put = bank
        .get("totalPut")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .saturating_add(1);
    let record = bank
        .get("record")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(current_put.saturating_add(1));
    bank["current"] = json!(current_put.saturating_add(1));
    bank["totalPut"] = json!(total_put);
    bank["record"] = json!(record);
    bank["show"] = json!(true);
    if let Some(status) = player.get_mut("status").and_then(Value::as_object_mut) {
        let puts = status.get("bankPut").and_then(Value::as_i64).unwrap_or(0);
        status.insert("bankPut".into(), json!(puts.saturating_add(1)));
    } else {
        player["status"] = json!({ "bankPut": 1 });
    }
    let inventory_before = current.get("inventory").cloned();
    let module_before = current.get("module").cloned();
    let mut tickets: Vec<String> = Vec::new();
    if let Some(rows) = detail.list("BankRewards") {
        let mut unlocked: Vec<(String, i64, String, String)> = Vec::new();
        for i in 0..rows.len() {
            let Some(row) = rows.table(i) else { continue };
            let (Some(reward_id), Some(threshold)) = (
                row.str("RewardId").or_else(|| row.str("rewardId")),
                row.i64("UnlockGoldCnt").or_else(|| row.i64("unlockGoldCnt")),
            ) else {
                continue;
            };
            // 2.7.71 内容包里 RewardType 是 FBS 数字枚举（1 UNLOCK_ITEM / 2 ADD_SHOP_POS /
            // 3 UNLOCK_WITHDRAW / 4 UNLOCK_SHOP_BATTLE），参考实现的字符串来自 Excel 层；
            // 两种形态都接受，避免真实包只写 reward 不发货。
            let reward_type = row
                .str("RewardType")
                .or_else(|| row.str("rewardType"))
                .map(str::to_string)
                .or_else(|| {
                    row.i64("RewardType").map(|code| {
                        match code {
                            1 => "UNLOCK_ITEM",
                            2 => "ADD_SHOP_POS",
                            3 => "UNLOCK_WITHDRAW",
                            4 => "UNLOCK_SHOP_BATTLE",
                            _ => "",
                        }
                        .to_string()
                    })
                })
                .unwrap_or_default();
            let desc = row
                .str("Desc")
                .or_else(|| row.str("desc"))
                .unwrap_or("");
            unlocked.push((reward_id.to_string(), threshold, reward_type.to_string(), desc.to_string()));
        }
        unlocked.sort_by_key(|(_, threshold, _, _)| *threshold);
        if !bank.get("reward").map(Value::is_object).unwrap_or(false) {
            bank["reward"] = json!({});
        }
        for (reward_id, threshold, reward_type, desc) in unlocked {
            if total_put < threshold {
                continue;
            }
            if bank
                .get("reward")
                .and_then(|reward| reward.get(&reward_id))
                .is_some()
            {
                continue;
            }
            bank["reward"][reward_id.as_str()] = json!(1);
            if reward_type == "UNLOCK_ITEM" {
                if let Some(item_id) = item_id_from_desc(&detail, &desc) {
                    grant_shop_item(
                        pkg,
                        &detail,
                        &theme,
                        &mut current,
                        &mut player,
                        &item_id,
                        1,
                        now,
                        &mut tickets,
                    )?;
                }
            }
        }
    }
    state.set_value(&["rlv2", "outer", theme.as_str(), "bank"], bank)?;
    state.set_value(&["rlv2", "current", "player"], player)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    if current.get("module") != module_before.as_ref() {
        if let Some(module) = current.get("module").cloned() {
            state.set_value(&["rlv2", "current", "module"], module)?;
        }
    }
    for ticket_index in tickets {
        let _ = crate::rlv2::active_recruit_ticket(state, pkg, now, &ticket_index);
    }
    Ok(true)
}

/// /rlv2/bankWithdraw：取回存款（r2 exchange 1:1；其它主题 fee_add 阶梯费率）。
pub fn bank_withdraw(
    state: &mut PlayerState,
    pkg: &Package,
    _now: i64,
    count: Option<i64>,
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
    let Some(mut bank) = state.get(&["rlv2", "outer", theme.as_str(), "bank"]) else {
        return Ok(false);
    };
    if !bank.is_object() {
        return Ok(false);
    }
    let bank_current = bank.get("current").and_then(Value::as_i64).unwrap_or(0);
    if bank_current <= 0 {
        return Ok(false);
    }
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(pos) = shop_event_position(&pending) else {
        return Err(RuleError::bad_request("当前不在商店"));
    };
    let Some(mut shop_bank) = pending[pos]
        .get("content")
        .and_then(|content| content.get("battleShop"))
        .and_then(|shop| shop.get("bank"))
        .cloned()
    else {
        return Ok(false);
    };
    let want = count.unwrap_or(1).max(0).min(bank_current);
    if want <= 0 {
        return Ok(false);
    }
    let draws_before = shop_bank
        .get("withdraw")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let draw_limit = shop_bank
        .get("withdrawLimit")
        .and_then(Value::as_i64)
        .filter(|limit| *limit > 0)
        .unwrap_or(i64::MAX);
    let theme_no = theme_number(&theme);
    let bank_limit = detail
        .table("GameConst")
        .and_then(|consts| consts.i64("BankDrawLimit"))
        .unwrap_or(0);
    let fee_cap = if theme_no == 1 {
        1
    } else if bank_limit > 0 {
        7
    } else {
        1
    };
    let mut taken = 0i64;
    let mut spent = 0i64;
    for k in 0..want {
        if draws_before.saturating_add(k) >= draw_limit {
            break;
        }
        let fee = if theme_no == 2 {
            1
        } else {
            (draws_before + k + 1).clamp(1, fee_cap)
        };
        if bank_current - spent < fee {
            break;
        }
        spent += fee;
        taken += 1;
    }
    if taken <= 0 {
        return Ok(false);
    }
    bank["current"] = json!(bank_current - spent);
    add_property_i64(&mut player, "gold", taken);
    let withdraw_after = draws_before.saturating_add(taken);
    shop_bank["withdraw"] = json!(withdraw_after);
    shop_bank["cost"] = if theme_no == 2 {
        json!(withdraw_after)
    } else {
        json!(withdraw_after.saturating_add(1).clamp(1, fee_cap))
    };
    pending[pos]["content"]["battleShop"]["bank"] = shop_bank;
    player["pending"] = Value::Array(pending);
    current["player"] = player;
    let player_out = current.get("player").cloned().unwrap_or_else(|| json!({}));
    state.set_value(&["rlv2", "current", "player"], player_out)?;
    state.set_value(&["rlv2", "outer", theme.as_str(), "bank"], bank)?;
    Ok(true)
}

/// /rlv2/confirmTraderReturn：消费 status.traderReturn 并发货，清空后回 WAIT_MOVE。
pub fn confirm_trader_return(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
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
    let Some(trader) = player
        .get("status")
        .and_then(|status| status.get("traderReturn"))
        .and_then(Value::as_object)
        .cloned()
    else {
        return Ok(false);
    };
    if trader.is_empty() {
        return Ok(false);
    }
    let inventory_before = current.get("inventory").cloned();
    let module_before = current.get("module").cloned();
    let mut tickets: Vec<String> = Vec::new();
    for item in trader.values() {
        let Some(item_id) = item.get("id").and_then(Value::as_str) else {
            continue;
        };
        let count = item.get("count").and_then(Value::as_i64).unwrap_or(1);
        grant_shop_item(
            pkg,
            &detail,
            &theme,
            &mut current,
            &mut player,
            item_id,
            count,
            now,
            &mut tickets,
        )?;
    }
    if let Some(status) = player.get_mut("status").and_then(Value::as_object_mut) {
        status.remove("traderReturn");
    }
    player["state"] = json!("WAIT_MOVE");
    current["player"] = player;
    let player_out = current.get("player").cloned().unwrap_or_else(|| json!({}));
    state.set_value(&["rlv2", "current", "player"], player_out)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    if current.get("module") != module_before.as_ref() {
        if let Some(module) = current.get("module").cloned() {
            state.set_value(&["rlv2", "current", "module"], module)?;
        }
    }
    for ticket_index in tickets {
        let _ = crate::rlv2::active_recruit_ticket(state, pkg, now, &ticket_index);
    }
    Ok(true)
}

/// 商店刷新骰：从 DiceEvents 里只取 dicegroup_5（max 4/6/12），按档位选事件。
/// 组内 ShowType 全为 0，无 mutation/virtue；seed 由 (now, event_seq) 派生。
fn shop_refresh_dice_content(
    pkg: &Package,
    theme: &str,
    now: i64,
    event_seq: i64,
    current: &Value,
) -> Value {
    let faces = current_dice_faces(pkg, theme, current);
    let mut rng = SeededRng::new(seed(now, theme, &format!("shop-refresh|{event_seq}")));
    let roll = 1 + rng_below(&mut rng, faces.max(1) as usize) as i64;
    let mut best: Option<(i64, String)> = None;
    let mut fallback: Option<(i64, String)> = None;
    if let Some(module) = pkg.record(RLV2_TABLE, RLV2_MODULES, theme) {
        if let Some(dice) = module.table("Dice") {
            if let Some(rows) = dice.list("DiceEvents") {
                for i in 0..rows.len() {
                    let Some(row) = rows.table(i) else { continue };
                    let Some(value) = row.table("Value") else { continue };
                    if value.str("DiceGroupId") != Some(SHOP_REFRESH_DICE_GROUP) {
                        continue;
                    }
                    let Some(event_id) = value.str("DiceEventId") else {
                        continue;
                    };
                    let point_max = value.i64("DicePointMax").unwrap_or(0);
                    if point_max >= roll
                        && best
                            .as_ref()
                            .map(|(max, _)| point_max < *max)
                            .unwrap_or(true)
                    {
                        best = Some((point_max, event_id.to_string()));
                    }
                    if fallback
                        .as_ref()
                        .map(|(max, _)| point_max > *max)
                        .unwrap_or(true)
                    {
                        fallback = Some((point_max, event_id.to_string()));
                    }
                }
            }
        }
    }
    let event_id = best
        .or(fallback)
        .map(|(_, event_id)| event_id)
        .unwrap_or_default();
    json!({
        "dice": {
            "result": {
                "diceRoll": roll,
                "diceEventId": event_id,
                "diceRuleGroupId": SHOP_REFRESH_DICE_GROUP,
            },
            "rerollCount": 0,
            "_isSancheck": false,
            "_done": false,
            "_history": [],
        }
    })
}

/// module.dice.id → Dice.DiceFaceCount（空 id / 读不到回退 6）。
fn current_dice_faces(pkg: &Package, theme: &str, current: &Value) -> i64 {
    let dice_id = current
        .get("module")
        .and_then(|module| module.get("dice"))
        .and_then(|dice| dice.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if dice_id.is_empty() {
        return 6;
    }
    if let Some(module) = pkg.record(RLV2_TABLE, RLV2_MODULES, theme) {
        if let Some(dice) = module.table("Dice") {
            if let Some(rows) = dice.list("Dice") {
                for i in 0..rows.len() {
                    let Some(row) = rows.table(i) else { continue };
                    if row.str("Key") != Some(dice_id) {
                        continue;
                    }
                    if let Some(face) = row
                        .table("Value")
                        .and_then(|value| value.i64("DiceFaceCount"))
                    {
                        if face > 0 {
                            return face;
                        }
                    }
                    break;
                }
            }
        }
    }
    6
}

/// diceChoice LEAVE 的商店换货钩子（由 rlv2::dice_choice 在同一函数内调用）。
/// 只改 pending 里 BATTLE_SHOP 的 battleShop；随机性只用已持久化的 DICE event index，
/// WAL 重放与 live 逐字节一致。
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_shop_refresh_dice(
    _pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    pending: &mut Vec<Value>,
    current: &Value,
    now: i64,
    dice_event_index: &str,
    reward_keys: &[String],
) -> Result<bool, RuleError> {
    let Some(pos) = shop_event_position(pending) else {
        return Ok(false);
    };
    let Some((zone_key, node)) = cursor_node(current) else {
        return Ok(false);
    };
    let zone = zone_key.parse::<i64>().unwrap_or(0);
    let event_index = dice_event_index
        .strip_prefix("e_")
        .and_then(|digits| digits.parse::<i64>().ok())
        .unwrap_or(0);
    let mut new_shop = crate::rlv2::build_shop_content(
        detail,
        theme,
        zone,
        &node,
        reward_keys,
        now,
        event_index,
    );
    let old_bank = pending[pos]
        .get("content")
        .and_then(|content| content.get("battleShop"))
        .and_then(|shop| shop.get("bank"))
        .cloned();
    if let (Some(old_bank), Some(new_bank)) = (old_bank, new_shop.get_mut("bank")) {
        for key in ["withdraw", "cost"] {
            if let Some(value) = old_bank.get(key) {
                new_bank[key] = value.clone();
            }
        }
    }
    // 换货后本次刷新的次数已用尽；抓包换货前后 refreshCnt 均为 0。
    new_shop["refreshCnt"] = json!(0);
    new_shop["showRefresh"] = json!(true);
    pending[pos]["content"]["battleShop"] = new_shop;
    Ok(true)
}

/// 从 bankRewards.desc 的【名称】找内容包 Items 的 Key（UNLOCK_ITEM 用）。
fn item_id_from_desc(detail: &Record<'_>, desc: &str) -> Option<String> {
    let (start, _) = desc.char_indices().find(|(_, ch)| *ch == '【')?;
    let rest = &desc[start + '【'.len_utf8()..];
    let (end, _) = rest.char_indices().find(|(_, ch)| *ch == '】')?;
    let name = &rest[..end];
    if name.is_empty() {
        return None;
    }
    let rows = detail.list("Items")?;
    for i in 0..rows.len() {
        let Some(row) = rows.table(i) else { continue };
        let Some(key) = row.str("Key") else { continue };
        let Some(value) = row.table("Value") else { continue };
        if value.str("Name") == Some(name) || value.str("name") == Some(name) {
            return Some(key.to_string());
        }
    }
    None
}

fn theme_number(theme: &str) -> i64 {
    theme
        .strip_prefix("rogue_")
        .and_then(|rest| rest.parse::<i64>().ok())
        .unwrap_or(0)
}
