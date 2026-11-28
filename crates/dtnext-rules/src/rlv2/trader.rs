use super::*;

/// 内容包 BankRewards 的字段兼容读取（schema 为 PascalCase，旧包可能 camelCase）。
fn bank_reward_field_str(row: &Record<'_>, pascal: &str, camel: &str) -> Option<String> {
    row.str(pascal)
        .or_else(|| row.str(camel))
        .map(str::to_string)
}

fn bank_reward_field_i64(row: &Record<'_>, pascal: &str, camel: &str) -> Option<i64> {
    row.i64(pascal).or_else(|| row.i64(camel))
}

const RLV2_BANK_REWARD_TYPE_ENUM: &str = "enum__Torappu_RoguelikeTopicBankRewardType";
const PHANTOM_BANK_BROKEN: &[&str] = &["rlv2", "run", "bankBroken"];

pub(super) fn open_phantom_bank(
    state: &mut PlayerState,
    current: &Value,
    detail: &Record<'_>,
    shop: &mut Value,
    now: i64,
    event_index: i64,
) -> Result<(), RuleError> {
    if current["game"]["mode"].as_str() != Some("NORMAL")
        && current["game"]["mode"].as_str() != Some("HARD")
        && current["game"]["mode"].as_str() != Some("EASY")
    {
        return Ok(());
    }
    let mut bank = state
        .get(&["rlv2", "outer", "rogue_1", "bank"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({"show": false, "current": 0, "record": 0, "reward": {}, "totalPut": 0}));
    let mut rng = SeededRng::new(seed(now, "rogue_1", &format!("bank-open|{event_index}")));
    let already_open = bank["show"].as_bool() == Some(true);
    if !already_open && !rng_chance(&mut rng, 0.30) {
        return Ok(());
    }
    if !already_open {
        bank["show"] = json!(true);
        state.set_value(&["rlv2", "outer", "rogue_1", "bank"], bank.clone())?;
    }
    let max = detail.table("GameConst").and_then(|row| row.i64("BankMaxGold")).unwrap_or(999);
    shop["bank"]["open"] = json!(true);
    shop["bank"]["canPut"] = json!(crate::ext::ext_get_i64(state, PHANTOM_BANK_BROKEN) != Some(1)
        && bank["current"].as_i64().unwrap_or(0) < max);
    shop["bank"]["canWithdraw"] = json!(bank["reward"]["bank_reward_3"].as_i64() == Some(1));
    Ok(())
}

fn bank_reward_type(pkg: &Package, row: &Record<'_>) -> String {
    if let Some(value) = bank_reward_field_str(row, "RewardType", "rewardType") {
        if !value.is_empty() {
            return value;
        }
    }
    bank_reward_field_i64(row, "RewardType", "rewardType")
        .and_then(|value| pkg.enum_name(RLV2_BANK_REWARD_TYPE_ENUM, value))
        .unwrap_or_default()
        .to_string()
}

/// 按显示名从 Items 查找物品 id（银行 UNLOCK_ITEM 的 desc 只有名称）。
fn item_id_by_name(detail: &Record<'_>, name: &str) -> Option<String> {
    let list = detail.list("Items")?;
    for i in 0..list.len() {
        let entry = list.table(i)?;
        let value = entry.table("Value")?;
        if value.str("Name") == Some(name) {
            return entry.str("Key").map(str::to_string);
        }
    }
    None
}

/// `/rlv2/bankPut`：每次投入 1 源石锭，累计历史投资并按 BankRewards 解锁。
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
    let mode = current
        .get("game")
        .and_then(|game| game.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    if mode == "MONTH_TEAM"
        || (matches!(theme.as_str(), "rogue_1" | "rogue_2") && mode == "CHALLENGE")
        || (theme == super::sarkaz_mechanics::THEME && mode != "NORMAL")
    {
        return Ok(false);
    }
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if pending_has_battle(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = find_shop_event(&pending) else {
        return Ok(false);
    };
    let event_index = pending[shop_position]
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let Some(mut shop) = shop_content(&pending[shop_position]) else {
        return Err(RuleError::bad_request("商店事件内容缺失"));
    };
    let can_put = shop
        .pointer("/bank/canPut")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let open = shop
        .pointer("/bank/open")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !open || !can_put {
        return Ok(false);
    }
    let gold = player
        .pointer("/property/gold")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if gold < 1 {
        return Ok(false);
    }

    let mut bank = state
        .get(&["rlv2", "outer", theme.as_str(), "bank"])
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({ "show": false, "current": 0, "record": 0, "reward": {} }));
    let bank_max = detail
        .table("GameConst")
        .and_then(|consts| consts.i64("BankMaxGold"))
        .filter(|value| *value > 0)
        .unwrap_or(999);
    let deposited = bank.get("current").and_then(Value::as_i64).unwrap_or(0);
    if deposited >= bank_max {
        return Ok(false);
    }
    let next_current = deposited + 1;
    let total_put = bank.get("totalPut").and_then(Value::as_i64).unwrap_or(0) + 1;
    let record = bank
        .get("record")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(next_current);
    bank["show"] = json!(true);
    bank["current"] = json!(next_current);
    bank["totalPut"] = json!(total_put);
    bank["record"] = json!(record);
    let mut rewards = bank
        .get("reward")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();

    let inventory_before = current.get("inventory").cloned();
    let phantom = theme == "rogue_1";
    let mut can_withdraw = rewards.contains_key(if phantom { "bank_reward_3" } else { "bank_reward_1" });
    let mut can_battle = !phantom && rewards.contains_key("bank_reward_2");
    if let Some(rows) = detail.list("BankRewards") {
        for i in 0..rows.len() {
            let Some(row) = rows.table(i) else { continue };
            let reward_id = bank_reward_field_str(&row, "RewardId", "rewardId").unwrap_or_default();
            let threshold =
                bank_reward_field_i64(&row, "UnlockGoldCnt", "unlockGoldCnt").unwrap_or(i64::MAX);
            let reward_type = bank_reward_type(pkg, &row);
            let relic_unlock = matches!(theme.as_str(), "rogue_2" | "rogue_6") && reward_type == "UNLOCK_ITEM";
            let progress = if relic_unlock || phantom { record } else { total_put };
            if reward_id.is_empty() || progress < threshold || rewards.contains_key(&reward_id) {
                continue;
            }
            rewards.insert(reward_id.clone(), json!(1));
            match reward_type.as_str() {
                "UNLOCK_WITHDRAW" => can_withdraw = true,
                "UNLOCK_SHOP_BATTLE" => can_battle = true,
                "UNLOCK_ITEM" if phantom => {
                    let relic = match reward_id.as_str() {
                        "bank_reward_2" => Some("rogue_1_relic_r13"),
                        "bank_reward_4" => Some("rogue_1_relic_q28"),
                        _ => None,
                    };
                    if let Some(relic) = relic {
                        let path = ["rlv2", "outer", &theme, "collect", "relic", relic];
                        if state.get_i64(&[path[0], path[1], path[2], path[3], path[4], path[5], "state"]).unwrap_or(0) < 1 {
                            state.set_value(&path, json!({"state": 1, "progress": null}))?;
                        }
                    }
                }
                "UNLOCK_ITEM" if !relic_unlock => {
                    let desc = bank_reward_field_str(&row, "Desc", "desc").unwrap_or_default();
                    let name = desc
                        .split_once('【')
                        .and_then(|(_, rest)| rest.split_once('】').map(|(name, _)| name));
                    if let Some(name) = name {
                        if let Some(item_id) = item_id_by_name(&detail, name) {
                            gain_exploration_relic(state, pkg, &mut current, &theme, &item_id, now)?;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    bank["reward"] = Value::Object(rewards);

    if let Some(property) = player.get_mut("property").and_then(Value::as_object_mut) {
        property.insert("gold".into(), json!(gold - 1));
    }
    if theme == "rogue_2" {
        super::caerula_commission::gold_spent(&mut player, 1);
    }
    if let Some(status) = player.get_mut("status").and_then(Value::as_object_mut) {
        let put = status.get("bankPut").and_then(Value::as_i64).unwrap_or(0);
        status.insert("bankPut".into(), json!(put + 1));
    }
    if let Some(bank_view) = shop.get_mut("bank").and_then(Value::as_object_mut) {
        let mut broken = false;
        if phantom {
            let mut rng = SeededRng::new(seed(now, &theme, &format!("bank-put|{event_index}|{total_put}")));
            broken = rng_chance(&mut rng, 0.05);
            if broken {
                crate::ext::ext_set_i64(state, PHANTOM_BANK_BROKEN, 1)?;
            }
        }
        bank_view.insert("canPut".into(), json!(next_current < bank_max && !broken));
        bank_view.insert("canWithdraw".into(), json!(can_withdraw));
    }
    shop["canBattle"] = json!(can_battle);
    if let Some(event) = pending
        .iter_mut()
        .find(|event| event.get("index").and_then(Value::as_str) == Some(event_index.as_str()))
    {
        replace_shop_content(event, shop);
    }
    player["pending"] = Value::Array(pending);
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "outer", theme.as_str(), "bank"], bank)?;
    if theme == "rogue_6" {
        super::blackstream_relic_archive::sync(state, pkg, now)?;
    }
    if theme == "rogue_2" {
        let path = &["rlv2", "outer", theme.as_str()];
        let mut outer = state.get(path).unwrap_or_default();
        super::caerula_archive::project(state, &detail, &mut outer, now);
        state.set_value(path, outer)?;
    }
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    run_counter_add(state, &["bankPut"], 1);
    Ok(true)
}

pub(super) fn sarkaz_withdraw_limit(detail: &Record<'_>, current: &Value) -> i64 {
    if super::sarkaz_upgrade::unlocked(current, "BATTLE_SHOP", "node_update_8") {
        return 20;
    }
    detail.table("GameConst")
        .and_then(|row| bank_reward_field_i64(&row, "BankDrawLimit", "bankDrawLimit"))
        .filter(|limit| *limit > 0)
        .unwrap_or(12)
}

/// 通用递增费率。幻影主题的费用翻倍直至 32。
fn bank_withdraw_fee(theme: &str, draw_number: i64, bank_draw_limit: i64) -> i64 {
    let n = draw_number.max(1);
    if theme == "rogue_1" {
        return 1i64
            .checked_shl((n - 1).min(5) as u32)
            .unwrap_or(32)
            .min(32);
    }
    if bank_draw_limit > 0 {
        n.min(7)
    } else {
        1
    }
}

/// `/rlv2/bankWithdraw`：fee_add 每次换 1 锭并扣除递增余额；exchange 按 count 一换一。
pub fn bank_withdraw(
    state: &mut PlayerState,
    pkg: &Package,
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
    let mode = current
        .get("game")
        .and_then(|game| game.get("mode"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let sarkaz = theme == super::sarkaz_mechanics::THEME;
    if mode == "MONTH_TEAM"
        || (matches!(theme.as_str(), "rogue_1" | "rogue_2") && mode == "CHALLENGE")
        || (sarkaz && mode != "NORMAL")
    {
        return Ok(false);
    }
    let Some(mut player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if pending_has_battle(&pending) {
        return Ok(false);
    }
    let Some(shop_position) = find_shop_event(&pending) else {
        return Ok(false);
    };
    let event_index = pending[shop_position]
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let Some(mut shop) = shop_content(&pending[shop_position]) else {
        return Err(RuleError::bad_request("商店事件内容缺失"));
    };
    let open = shop
        .pointer("/bank/open")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let can_withdraw = shop
        .pointer("/bank/canWithdraw")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !open || !can_withdraw {
        return Ok(false);
    }
    let mut bank = state
        .get(&["rlv2", "outer", theme.as_str(), "bank"])
        .filter(Value::is_object)
        .unwrap_or_else(
            || json!({ "show": false, "current": 0, "record": 0, "reward": {}, "totalPut": 0 }),
        );
    let current_bank = bank
        .get("current")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0);
    let requested = count.unwrap_or(1).max(0);
    if requested <= 0 || current_bank <= 0 {
        return Ok(false);
    }
    let method = shop
        .pointer("/bank/withdrawMethod")
        .and_then(Value::as_str)
        .or_else(|| shop.get("withdrawMethod").and_then(Value::as_str))
        .unwrap_or("fee_add")
        .to_string();
    let exchange_key_cost = if method == "exchange" {
        detail
            .table("GameConst")
            .and_then(|consts| consts.str("bankCostId"))
            .unwrap_or_default()
            .to_string()
    } else {
        String::new()
    };
    if !exchange_key_cost.is_empty() {
        let key_count = current
            .pointer(&format!("/inventory/consumable/{}", exchange_key_cost))
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if key_count < 1 {
            return Ok(false);
        }
    }
    let withdraw_before = shop
        .pointer("/bank/withdraw")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let bank_draw_limit = detail
        .table("GameConst")
        .and_then(|consts| consts.i64("bankDrawLimit"))
        .unwrap_or(0)
        .max(0);
    let withdraw_limit = if sarkaz {
        sarkaz_withdraw_limit(&detail, &current)
    } else {
        shop.pointer("/bank/withdrawLimit")
            .and_then(Value::as_i64)
            .unwrap_or(bank_draw_limit)
    };
    let fee_cap = if super::sarkaz_upgrade::unlocked(&current, "BATTLE_SHOP", "node_update_10") {
        7
    } else {
        12
    };
    let fee = |draw_number: i64| {
        if sarkaz {
            draw_number.clamp(1, fee_cap)
        } else {
            bank_withdraw_fee(&theme, draw_number, bank_draw_limit)
        }
    };
    let total_spent;
    let taken;
    if method == "exchange" {
        taken = requested.min(current_bank);
        total_spent = taken;
    } else {
        let remaining = if withdraw_limit > 0 {
            (withdraw_limit - withdraw_before).max(0)
        } else {
            requested
        };
        let loops = requested.min(remaining);
        let mut spent = 0i64;
        let mut got = 0i64;
        for k in 0..loops {
            let fee = fee(withdraw_before + k + 1);
            if current_bank - spent < fee {
                break;
            }
            spent += fee;
            got += 1;
        }
        total_spent = spent;
        taken = got;
    }
    if taken <= 0 {
        return Ok(false);
    }
    let inventory_before = current.get("inventory").cloned();
    let mission_before = (theme == "rogue_2").then(|| super::caerula_commission::resource(&player, &current)).flatten();
    if !exchange_key_cost.is_empty() {
        if let Some(consumable) = current
            .get_mut("inventory")
            .and_then(|inventory| inventory.get_mut("consumable"))
            .and_then(Value::as_object_mut)
        {
            let key_count = consumable
                .get(&exchange_key_cost)
                .and_then(Value::as_i64)
                .unwrap_or(0);
            consumable.insert(exchange_key_cost.clone(), json!(key_count - 1));
        }
    }
    bank["show"] = json!(true);
    bank["current"] = json!(current_bank - total_spent);
    if theme == "rogue_2" {
        super::caerula_commission::resources(&mut player, &current, mission_before);
    }
    if let Some(property) = player.get_mut("property").and_then(Value::as_object_mut) {
        let gold = property.get("gold").and_then(Value::as_i64).unwrap_or(0);
        property.insert("gold".into(), json!(gold.saturating_add(taken)));
    }
    let withdraw_after = withdraw_before + taken;
    if let Some(bank_view) = shop.get_mut("bank").and_then(Value::as_object_mut) {
        bank_view.insert("withdraw".into(), json!(withdraw_after));
        let next_cost = if method == "exchange" {
            withdraw_after.max(1)
        } else {
            fee(withdraw_after + 1)
        };
        bank_view.insert("cost".into(), json!(next_cost));
        if sarkaz {
            bank_view.insert("withdrawLimit".into(), json!(withdraw_limit));
        }
    }
    if let Some(event) = pending
        .iter_mut()
        .find(|event| event.get("index").and_then(Value::as_str) == Some(event_index.as_str()))
    {
        replace_shop_content(event, shop);
    }
    player["pending"] = Value::Array(pending);
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    state.set_value(&["rlv2", "outer", theme.as_str(), "bank"], bank)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    run_counter_add(state, &["bankWithdraw"], taken);
    Ok(true)
}

/// `/rlv2/confirmTraderReturn`：发放 leaveShop 预置的商人返回礼物并回 WAIT_MOVE。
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
    let inventory_before = current.get("inventory").cloned();
    let troop_before = current.get("troop").cloned();
    let buff_before = current.get("buff").cloned();
    let module_before = current.get("module").cloned();
    let rewards = player
        .pointer("/status/traderReturn")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut changed = false;
    let mut reward_items = Vec::new();
    for reward in rewards.values() {
        match reward {
            Value::Array(items) => reward_items.extend(items.iter().cloned()),
            Value::Object(_) => reward_items.push(reward.clone()),
            _ => {}
        }
    }
    for reward in reward_items {
        let id = reward.get("id").and_then(Value::as_str).unwrap_or_default();
        if id.is_empty() {
            continue;
        }
        let item = json!({
            "id": id,
            "type": "ITEM",
            "count": reward.get("count").and_then(Value::as_i64).unwrap_or(1),
        });
        grant_reward_item(
            state,
            pkg,
            &theme,
            &detail,
            &mut player,
            &mut current,
            &item,
            now,
        )?;
        changed = true;
    }
    if let Some(status) = player.get_mut("status").and_then(Value::as_object_mut) {
        if status.get("traderReturn") != Some(&Value::Null) {
            status.insert("traderReturn".into(), Value::Null);
            changed = true;
        }
    }
    if player.get("state").and_then(Value::as_str) != Some("WAIT_MOVE") {
        player["state"] = json!("WAIT_MOVE");
        changed = true;
    }
    current["player"] = player.clone();
    state.set_value(&["rlv2", "current", "player"], player)?;
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    if current.get("troop") != troop_before.as_ref() {
        if let Some(troop) = current.get("troop").cloned() {
            state.set_value(&["rlv2", "current", "troop"], troop)?;
        }
    }
    if current.get("buff") != buff_before.as_ref() {
        if let Some(buff) = current.get("buff").cloned() {
            state.set_value(&["rlv2", "current", "buff"], buff)?;
        }
    }
    if current.get("module") != module_before.as_ref() {
        if let Some(module) = current.get("module").cloned() {
            state.set_value(&["rlv2", "current", "module"], module)?;
        }
    }
    Ok(changed)
}
