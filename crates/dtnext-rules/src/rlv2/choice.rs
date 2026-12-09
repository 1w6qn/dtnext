//! 集成战略 V2 场景选项结算与层推进。

use super::exploration::{generate_run_zone, node_position_is, refresh_cursor_fog};
use super::*;

/// 内容包 RoguelikeGameChoiceType 的枚举值（schema enum__Torappu_RoguelikeGameChoiceType）。
const CHOICE_LEAVE: i64 = 1;
const CHOICE_TELEPORT: i64 = 7;
const CHOICE_EXPEDITION: i64 = 8;
const CHOICE_WISH: i64 = 9;
const CHOICE_WISH_ALL: i64 = 12;
pub(super) const CHOICE_USE_STASHED_TICKET: i64 = 14;
const CHOICE_EXPEDITION_ALL: i64 = 15;
const CHOICE_EXPEDITION_RETURN_ALL: i64 = 16;
const CHOICE_JUMP_PROB: i64 = 22;
const CHOICE_JUMP: i64 = 23;
const CHOICE_ZONE_END: i64 = 24;

/// /rlv2/selectChoice 的规则层结果：本次实际发放的道具（响应顶层 items 数组）。
#[derive(Debug, Clone, Default)]
pub struct SelectChoiceOutcome {
    pub items: Vec<Value>,
    pub push_messages: Vec<Value>,
}

/// 内容包 Choices 一行的结算字段。
struct ChoiceData {
    ty: i64,
    next_scene: String,
    func_icon: String,
    item_id: String,
    description: String,
}

/// 按 id 从当主题内容包 Choices 里取一行。
fn find_choice(detail: &Record<'_>, id: &str) -> Option<ChoiceData> {
    let list = detail.list("Choices")?;
    for i in 0..list.len() {
        let Some(entry) = list.table(i) else {
            continue;
        };
        if entry.str("Key") != Some(id) {
            continue;
        }
        let Some(value) = entry.table("Value") else {
            continue;
        };
        let display = value.table("DisplayData");
        return Some(ChoiceData {
            ty: value.i64("Type").unwrap_or(0),
            next_scene: value.str("NextSceneId").unwrap_or_default().to_string(),
            func_icon: display
                .as_ref()
                .and_then(|display| display.str("FuncIconId"))
                .unwrap_or_default()
                .to_string(),
            item_id: display
                .as_ref()
                .and_then(|display| display.str("ItemId"))
                .unwrap_or_default()
                .to_string(),
            description: value.str("Description").unwrap_or_default().to_string(),
        });
    }
    None
}

/// 描述里 `<@roX.get>N</>` 的数量（官方发奖计数）；无数字（如「特别」）按 1。
pub(super) fn description_get_count(description: &str) -> i64 {
    let mut offset = 0;
    while let Some(relative) = description[offset..].find("get>") {
        let start = offset + relative + 4;
        let end = description[start..]
            .find("</>")
            .map(|relative| start + relative)
            .unwrap_or(description.len());
        let text = description[start..end].trim();
        if let Ok(value) = text.parse::<i64>() {
            return value.max(0);
        }
        if let Some(digits) = text
            .strip_prefix("+")
            .filter(|digits| digits.chars().all(|character| character.is_ascii_digit()))
        {
            if let Ok(value) = digits.parse::<i64>() {
                return value.max(0);
            }
        }
        offset = end.saturating_add(3).min(description.len());
    }
    1
}

fn description_get_effects(description: &str) -> Vec<(String, String)> {
    let mut effects = Vec::new();
    let mut offset = 0;
    while let Some(relative) = description[offset..].find("get>") {
        let start = offset + relative + 4;
        let Some(relative_end) = description[start..].find("</>") else {
            break;
        };
        let end = start + relative_end;
        let context_end = description[end + 3..]
            .find("<@")
            .map(|relative| end + 3 + relative)
            .unwrap_or(description.len());
        effects.push((
            description[start..end].trim().to_string(),
            description[end + 3..context_end].to_string(),
        ));
        offset = context_end;
    }
    effects
}

fn add_choice_reward(rewards: &mut Vec<(String, i64)>, id: String, count: i64) {
    if let Some((_, existing)) = rewards.iter_mut().find(|(existing, _)| existing == &id) {
        *existing = existing.saturating_add(count);
    } else {
        rewards.push((id, count));
    }
}

/// 内容包 Items（dict<string, RoguelikeGameItemData>）里是否存在该 id。
fn item_exists(detail: &Record<'_>, item_id: &str) -> bool {
    let Some(list) = detail.list("Items") else {
        return false;
    };
    (0..list.len()).any(|i| {
        list.table(i)
            .and_then(|entry| entry.str("Key"))
            .map(|key| key == item_id)
            .unwrap_or(false)
    })
}

/// 确定性发奖：DisplayData.ItemId 或 FuncIconId 对应的主题道具（抓包 24 个 choice 归纳）。
///
/// WEAK：内容包没有 choice→道具映射；icon 命名（key/hpmax/gold/population/...）与
/// 描述 get 计数是从 24 份 selectChoice 抓包反推的，进阶券/抗干扰指数用描述兜底。
fn choice_deterministic_items(
    state: &mut PlayerState,
    current: &Value,
    theme: &str,
    detail: &Record<'_>,
    choice: &ChoiceData,
    choice_id: &str,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> Vec<(String, i64)> {
    let mut rewards = Vec::<(String, i64)>::new();
    if theme == super::sarkaz_mechanics::THEME {
        if super::sarkaz_story::handles_reward(choice_id) {
            return rewards;
        }
        if let Some(items) = super::sarkaz_upgrade::rest_reward(choice_id) {
            return items;
        }
    }
    let effects = description_get_effects(&choice.description);
    for (value, context) in &effects {
        let suffix = if context.contains("目标生命上限") || (theme == "rogue_5" && context.contains("目标生命值上限")) {
            Some("hpmax")
        } else if context.contains("目标生命") || context.contains("生命值") {
            Some("hp")
        } else if context.contains("源石锭") {
            Some("gold")
        } else if context.contains("希望") {
            Some("population")
        } else if context.contains("护盾") {
            Some("shield")
        } else if context.contains("掷骰次数") {
            Some("dice")
        } else if context.contains("抗干扰指数") {
            Some("vision")
        } else if context.contains("密文板") {
            Some("totem")
        } else if context.contains("思绪") || context.contains("构想") {
            Some("fragment")
        } else if context.contains("进阶券") {
            Some("upgrade_ticket_all")
        } else if context.contains("票券") && theme == "rogue_5" {
            Some("divinationkit")
        } else if context.contains("烛火") && theme == "rogue_5" {
            Some("sky_ap")
        } else {
            None
        };
        if let Some(suffix) = suffix {
            let id = format!("{theme}_{suffix}");
            if item_exists(detail, &id) {
                let count = value.parse::<i64>().unwrap_or(1).max(0);
                add_choice_reward(&mut rewards, id, count);
            }
        }
    }
    if !choice.item_id.is_empty() && item_exists(detail, &choice.item_id) {
        if !rewards.iter().any(|(id, _)| id == &choice.item_id) {
            add_choice_reward(
                &mut rewards,
                choice.item_id.clone(),
                effects
                    .first()
                    .and_then(|(value, _)| value.parse::<i64>().ok())
                    .unwrap_or_else(|| description_get_count(&choice.description)),
            );
        }
    }
    if !rewards.is_empty() {
        return rewards;
    }

    let icon = choice.func_icon.as_str();
    let suffix = match icon {
        "key" => "key",
        "hpmax" => "hpmax",
        "gold" => "gold",
        "population" => "population",
        "chaos_purify" => "chaos_purify",
        "vision" => "vision",
        "member" => "squad_capacity",
        "dice" => "dice",
        "upgrade_ticket" => "upgrade_ticket_all",
        "squad_capacity" => "squad_capacity",
        "fragment" => "fragment",
        _ => icon.strip_prefix("initial_reward_").unwrap_or(""),
    };
    if choice.description.contains("终结的骨架")
        && choice.description.contains("无终之钥")
        && theme == "rogue_4"
    {
        return ["rogue_4_relic_final_7", "rogue_4_relic_final_11"]
            .into_iter()
            .filter(|id| item_exists(detail, id))
            .map(|id| (id.to_string(), 1))
            .collect();
    }

    if !suffix.is_empty() && suffix != "unknown" {
        let candidate = format!("{theme}_{suffix}");
        if item_exists(detail, &candidate) {
            return vec![(candidate, description_get_count(&choice.description))];
        }
    }
    let random_kind = if choice.description.contains("密文板") || icon == "totem" {
        Some("totem")
    } else if choice.description.contains("收藏品") {
        Some("relic")
    } else if (choice.description.contains("招募券") && choice.description.contains("随机"))
        || (theme == "rogue_5" && choice.description.contains("招募一名随机"))
    {
        Some("ticket")
    } else if choice.description.contains("随机")
        && (icon == "fragment" || choice.description.contains("思绪"))
    {
        Some("fragment")
    } else {
        None
    };
    let Some(kind) = random_kind else {
        return Vec::new();
    };
    let source = (theme == "rogue_6" && kind == "relic").then(|| {
        if choice_id.starts_with("choice_ro6_startbuff_") { choice_id }
        else { super::blackstream_relics::encounter_pool("", choice_id) }
    });
    let pool = if let Some(source) = source {
        let mut candidates = super::blackstream_relics::pool(state, detail, current, source);
        if candidates.is_empty() { candidates.extend(super::blackstream_relics::fallback(current)); }
        candidates
    } else if theme == "rogue_2" { super::caerula_archive::pool(state, detail, current, kind)
    } else if theme == super::sami_story::THEME && kind == "relic" {
        super::sami_chaos::relic_pool(state, detail, current, now)
    } else { item_pool(detail, theme, kind) };
    if pool.is_empty() {
        return Vec::new();
    }
    let mut rng = SeededRng::new(seed(now, theme, &format!("choice-reward|{choice_id}")));
    let count = description_get_count(&choice.description).max(1) as usize;
    let selected = if let Some(source) = source {
        super::blackstream_relics::pool_indices(state, &mut rng, &pool, detail, source, count, pool_config)
    } else {
        pool_pick_indices(&mut rng, &pool, count, pool_config, item_pool_kind(kind))
    };
    selected
        .into_iter()
        .filter_map(|index| pool.get(index).cloned())
        .map(|id| {
            let count = effects
                .iter()
                .find(|(_, context)| {
                    (kind == "totem" && context.contains("密文板"))
                        || (kind == "relic" && context.contains("收藏品"))
                        || (kind == "fragment" && context.contains("思绪"))
                })
                .and_then(|(value, _)| value.parse::<i64>().ok())
                .unwrap_or(1);
            (id, count)
        })
        .collect()
}

fn tagged_loss(description: &str) -> Option<String> {
    let start = description.find("lose>")? + "lose>".len();
    let end = description[start..].find("</>")? + start;
    Some(description[start..end].to_string())
}

fn numeric_loss(description: &str) -> Option<i64> {
    let loss = tagged_loss(description)?;
    let digits: String = loss.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

fn apply_choice_cost(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    current: &mut Value,
    player: &mut Value,
    choice: &ChoiceData,
    now: i64,
    pushes: &mut Vec<Value>,
) -> Result<(), RuleError> {
    let Some(loss) = tagged_loss(&choice.description).or_else(|| {
        (theme == "rogue_2" && choice.description.contains("消耗所有源石锭")).then(|| "所有".to_owned())
    }) else {
        return Ok(());
    };
    if choice.description.contains("麻烦") {
        return Ok(());
    }
    if theme == "rogue_6" && loss == "源私钥" {
        let slot = super::blackstream_relics::instances(current)
            .find(|(_, item)| item["id"].as_str() == Some(super::blackstream_relics::SOURCE_KEY))
            .map(|(slot, _)| slot.to_owned())
            .ok_or_else(|| RuleError::bad_request("缺少源私钥"))?;
        current["inventory"]["relic"].as_object_mut().expect("validated relic inventory").remove(&slot);
        state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &slot])?;
        return Ok(());
    }
    if choice.description.contains("绝望") {
        return Err(RuleError::bad_request("该选项需要尚未接入的收藏品效果"));
    }
    let amount = numeric_loss(&choice.description).unwrap_or(0);
    if choice.description.contains("提升") && choice.description.contains("坍缩值") {
        super::sami_chaos::change(current, pkg, amount);
        return Ok(());
    }
    if theme == "rogue_6" {
        if choice.description.contains("种子") && choice.description.contains("希望的沃土") {
            let seed = scrap::seed_id(pkg).ok_or_else(|| RuleError::internal("种子配置缺失"))?;
            return scrap::consume_named(current, seed);
        }
        if loss == "笼控器" && !choice.description.starts_with("持有") {
            return scrap::consume_named(current, "rogue_6_scrap_G_12");
        }
        if loss == "笼控器" {
            return Ok(());
        }
        if choice.description.contains("行动力") && choice.description.starts_with("消耗") {
            return debit_module(current, &["gridZone", "stepRemain"], amount.max(1));
        }
        if choice.description.contains("零件箱容量") && loss.starts_with('-') {
            pushes.extend(scrap::adjust_limit(current, loss.parse::<i64>().unwrap_or(-1))?);
            return Ok(());
        }
        if choice.description.contains("加工品") && choice.description.contains("消耗随机") {
            pushes.extend(scrap::consume_by_kind(
                pkg,
                current,
                scrap::Kind::Move,
                amount.max(1) as usize,
                now,
                Some(&choice.description),
            )?);
            return Ok(());
        }
        if choice.description.contains("自然物") && choice.description.contains("消耗随机") {
            pushes.extend(scrap::consume_by_kind(
                pkg,
                current,
                scrap::Kind::Goods,
                amount.max(1) as usize,
                now,
                Some(&choice.description),
            )?);
            return Ok(());
        }
    }
    if theme == "rogue_5" {
        let tail = choice.description.split_once("lose>")
            .and_then(|(_, text)| text.split_once("</>")).map(|(_, tail)| tail)
            .unwrap_or_default();
        let zone = player["cursor"]["zone"].as_i64().unwrap_or_default();
        let sky = super::portal::is_sky_zone(current, zone);
        if tail.starts_with("烛火") && super::portal::change_sky_ap(current, player, -amount)? {
            return Ok(());
        }
        if tail.starts_with("票券") {
            let id = "rogue_5_divinationkit";
            let balance = current["inventory"]["consumable"][id].as_i64().unwrap_or(0);
            if balance < amount {
                return Err(RuleError::bad_request("票券不足"));
            }
            current["inventory"]["consumable"][id] = json!(balance - amount);
            return Ok(());
        }
        if sky && (tail.starts_with("目标生命值上限") || tail.starts_with("目标生命上限")) {
            return debit_hp_max(player, amount);
        }
        if sky && tail.starts_with("目标生命值") {
            debit_hp(player, amount, true)?;
            run_counter_add(state, &["hpSpent"], amount);
            if tail.contains("及等量上限") {
                debit_hp_max(player, amount)?;
            }
            return Ok(());
        }
        if sky && tail.starts_with("希望") {
            let balance = player["property"]["population"]["cost"].as_i64().unwrap_or(0);
            let amount = if loss == "一半" { (balance + 1) / 2 } else { amount };
            return debit_population(player, amount, tail.contains("及等量上限"));
        }
        if sky && tail.starts_with("护盾") {
            let balance = player["property"]["shield"].as_i64().unwrap_or(0);
            let amount = if loss == "一半" { (balance + 1) / 2 } else { amount };
            return debit_property(player, "shield", amount);
        }
    }
    if choice.description.contains("源石锭") {
        let gold = player
            .pointer("/property/gold")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let cost = if loss.contains("全部") || loss.contains("所有") {
            gold
        } else if loss.contains("一半") {
            (gold + 1) / 2
        } else {
            amount
        };
        debit_property(player, "gold", cost)?;
        if theme == "rogue_2" {
            super::caerula_commission::gold_spent(player, cost);
        }
        if matches!(theme, "rogue_1" | "rogue_5" | "rogue_6") {
            run_counter_add(state, &["goldSpent"], cost);
        }
        return Ok(());
    }
    if choice.description.contains("目标生命值上限") && theme == "rogue_6" {
        let maximum = player["property"]["hp"]["max"].as_i64().unwrap_or(0);
        if amount <= 0 || maximum <= amount {
            return Err(RuleError::bad_request("目标生命上限不足"));
        }
        add_hp(player, "max", -amount);
        clamp_hp_current(player);
        return Ok(());
    }
    if choice.description.contains("目标生命上限") {
        return debit_hp_max(player, amount.max(1));
    }
    if choice.description.contains("目标生命") {
        let current_hp = player
            .pointer("/property/hp/current")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let cost = if loss.contains("一半") {
            (current_hp + 1) / 2
        } else {
            amount
        };
        debit_hp(player, cost, theme == "rogue_1" || choice.description.contains("至少保留"))?;
        if theme == "rogue_5" {
            run_counter_add(state, &["hpSpent"], cost);
        }
        return Ok(());
    }
    if choice.description.contains("希望") {
        if theme == "rogue_1" {
            let maximum = player["property"]["population"]["max"].as_i64().unwrap_or(0);
            let spent = player["property"]["population"]["cost"].as_i64().unwrap_or(0);
            if amount < 0 || maximum.saturating_sub(spent) < amount {
                return Err(RuleError::bad_request("希望不足"));
            }
            if choice.description.contains("及等量上限") {
                player["property"]["population"]["max"] = json!(maximum - amount);
            } else {
                player["property"]["population"]["cost"] = json!(spent.saturating_add(amount));
            }
            run_counter_add(state, &["hopeSpent"], amount);
            return Ok(());
        }
        return debit_population(player, amount, choice.description.contains("及等量上限"));
    }
    if choice.description.contains("掷骰次数") {
        debit_module(current, &["dice", "count"], amount.max(1))?;
        if theme == "rogue_2" {
            super::caerula_combat::on_spend_dice(pkg, current, amount.max(1));
        }
        super::caerula_modes::progress(pkg, current, player, "ITEM_COST", "DICE_POINT", amount.max(1));
        return Ok(());
    }
    if choice.description.contains("灯火") {
        return debit_module(current, &["san", "sanity"], amount);
    }
    if choice.description.contains("抗干扰指数") {
        let value = current
            .pointer("/module/vision/value")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        if value < amount {
            return Err(RuleError::bad_request("抗干扰指数不足"));
        }
        if theme == super::sami_story::THEME {
            super::sami_chaos::change_vision(current, pkg, -amount);
            if let Some(module_player) = current.get("player") {
                player["property"]["hp"] = module_player["property"]["hp"].clone();
            }
        } else if let Some(module) = current.get_mut("module") {
            exploration::set_vision_value(
                module,
                value - amount,
                exploration::vision_max(pkg, theme),
            );
        }
        return Ok(());
    }
    if choice.description.contains("护盾") {
        return debit_property(player, "shield", amount);
    }
    if choice.description.contains("构想") || choice.description.contains("思绪") {
        return consume_fragments(current, amount.max(1));
    }
    if choice.description.contains("概率") {
        return Ok(());
    }
    Err(RuleError::bad_request("该选项包含尚未支持的资源消耗"))
}

fn debit_property(player: &mut Value, field: &str, amount: i64) -> Result<(), RuleError> {
    let balance = player
        .pointer(&format!("/property/{field}"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if amount < 0 || balance < amount {
        return Err(RuleError::bad_request(format!("{field} 不足")));
    }
    if amount > 0 {
        player["property"][field] = json!(balance - amount);
    }
    Ok(())
}

fn debit_hp(player: &mut Value, amount: i64, keep_one: bool) -> Result<(), RuleError> {
    let balance = player
        .pointer("/property/hp/current")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if amount < 0 || balance - amount < i64::from(keep_one) {
        return Err(RuleError::bad_request("目标生命不足"));
    }
    player["property"]["hp"]["current"] = json!(balance - amount);
    Ok(())
}

fn debit_hp_max(player: &mut Value, amount: i64) -> Result<(), RuleError> {
    let maximum = player
        .pointer("/property/hp/max")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let current = player
        .pointer("/property/hp/current")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if amount < 0 || maximum <= amount || current > maximum - amount {
        return Err(RuleError::bad_request("目标生命上限不足"));
    }
    player["property"]["hp"]["max"] = json!(maximum - amount);
    Ok(())
}

fn debit_population(player: &mut Value, amount: i64, reduce_max: bool) -> Result<(), RuleError> {
    let cost = player
        .pointer("/property/population/cost")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let maximum = player
        .pointer("/property/population/max")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if amount < 0 || cost < amount || (reduce_max && maximum < amount) {
        return Err(RuleError::bad_request("希望不足"));
    }
    player["property"]["population"]["cost"] = json!(cost - amount);
    if reduce_max {
        player["property"]["population"]["max"] = json!(maximum - amount);
    }
    Ok(())
}

fn debit_module(current: &mut Value, path: &[&str], amount: i64) -> Result<(), RuleError> {
    let (last, prefix) = path
        .split_last()
        .ok_or_else(|| RuleError::bad_request("模块资源路径缺失"))?;
    let target = prefix
        .iter()
        .try_fold(&mut current["module"], |value, key| {
            value
                .get_mut(*key)
                .ok_or_else(|| RuleError::bad_request("模块资源不足"))
        })?;
    let balance = target.get(*last).and_then(Value::as_i64).unwrap_or(0);
    if amount < 0 || balance < amount {
        return Err(RuleError::bad_request("模块资源不足"));
    }
    target[*last] = json!(balance - amount);
    Ok(())
}

fn consume_fragments(current: &mut Value, amount: i64) -> Result<(), RuleError> {
    let fragments = current
        .pointer_mut("/module/fragment/fragments")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| RuleError::bad_request("构想不足"))?;
    let mut slots: Vec<String> = fragments
        .iter()
        .filter(|(_, fragment)| fragment.get("used").and_then(Value::as_bool) != Some(true))
        .map(|(slot, _)| slot.clone())
        .collect();
    slots.sort();
    if amount < 0 || slots.len() < amount as usize {
        return Err(RuleError::bad_request("构想不足"));
    }
    for slot in slots.into_iter().take(amount as usize) {
        if let Some(fragment) = fragments.get_mut(&slot) {
            fragment["used"] = json!(true);
        }
    }
    Ok(())
}

fn grant_choice_item(
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    detail: &Record<'_>,
    player: &mut Value,
    current: &mut Value,
    mut item: Value,
    now: i64,
    items: &mut Vec<Value>,
) -> Result<Vec<Value>, RuleError> {
    if let Some(variant) = item["id"].as_str()
        .and_then(|id| super::blackstream_difficulty::relic_variant(pkg, current, id))
    {
        item["id"] = json!(variant);
    }
    if theme == super::sami_story::THEME {
        if let (Some((_, node)), Some(id), Some(count)) = (cursor_node(current), item["id"].as_str(), item["count"].as_i64()) {
            item["count"] = json!(super::sami_totem::scale_node_reward(pkg, &node, id, count));
        }
    }
    let pushes = grant_reward_item(state, pkg, theme, detail, player, current, &item, now)?;
    // 官方响应 items 是 RoguelikeItemBundle {id,count}（抓包 11/44 份带 items，均无 type 字段）。
    items.push(json!({
        "id": item.get("id").cloned().unwrap_or(Value::Null),
        "count": item.get("count").cloned().unwrap_or(json!(1)),
    }));
    Ok(pushes)
}

/// DICE 事件内容（官方形状见 tmp/s183/pairs_raw.json 的 DICE 行）。
///
/// 组由调用方按来源决定（灯火/CHALLENGE/秘匣/WISH），面数、投点、档位与 mutation/virtue
/// 由 roll_dice_result 统一生成；WAL 重放按同一 (now, seed_key) 复算一致。
pub(super) fn dice_event_content(
    pkg: &Package,
    theme: &str,
    now: i64,
    event_seq: i64,
    current: &Value,
    detail: &Record<'_>,
    group: &str,
    is_sancheck: bool,
    reroll_count: i64,
    reward: Vec<Value>,
    pool_config: Option<&RunPoolConfig>,
) -> Value {
    let (_, mut result) = roll_dice_result(
        pkg,
        theme,
        now,
        current,
        detail,
        group,
        &format!("dice|{event_seq}"),
        pool_config,
    );
    if !reward.is_empty() {
        result.insert("reward".into(), Value::Array(reward));
    }
    let reroll_count = if theme == "rogue_2" && is_sancheck && reroll_count > 0 {
        let minimum = pkg.record(RLV2_TABLE, RLV2_MODULES, theme)
            .and_then(|module| module.table("Dice"))
            .and_then(|dice| scrap::row(&dice, "DiceRuleGroups", group))
            .and_then(|row| row.i64("MinGoodNum")).unwrap_or(6);
        let rolled = result["diceRoll"].as_i64().unwrap_or(0);
        i64::from(rolled < minimum)
    } else {
        reroll_count
    };
    json!({
        "dice": {
            "result": Value::Object(result),
            "rerollCount": reroll_count,
            "_isSancheck": is_sancheck,
            "_done": false,
            "_history": [],
        }
    })
}

/// 链式 SCENE 的 choices 子集（拟合规则，见 tmp/s183/NOTES.md §3）。
///
/// scene_<base>_<n> / scene_<base>_enter → 家族 choice_<base>_*；只展示
/// NextSceneId 为空的终结选项；没有候选时只给 choice_leave。独立场景
/// （independent=true 的战后奖励链）不在此规则内（WEAK）。
fn chain_scene_content(
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    source_choice: &str,
    scene_id: &str,
) -> Value {
    let mut choices = Map::new();
    let mut additional = Map::new();
    let configured = encounter::followup_choices(detail, source_choice);
    let configured = if configured.is_empty() {
        encounter::scene_choices(detail, scene_id)
    } else {
        configured
    };
    for id in configured {
        let Some(choice) = detail_choices(detail)
            .into_iter()
            .find(|choice| choice.id == id)
        else {
            continue;
        };
        let enabled = scene_choice_available(current, player, detail, &choice);
        choices.insert(id.clone(), json!(i64::from(enabled)));
        additional.insert(id, json!({ "rewards": [] }));
    }
    if choices.is_empty() {
        choices.insert("choice_leave".into(), json!(1));
        additional.insert("choice_leave".into(), json!({ "rewards": [] }));
    }
    json!({
        "id": scene_id,
        "choices": choices,
        "choiceAdditional": additional,
        "independent": false,
    })
}

pub(super) fn pinned_scene_content(
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    scene_id: &str,
) -> Value {
    chain_scene_content(detail, current, player, "", scene_id)
}

pub(crate) fn repair_empty_stashed_ticket_choices(pkg: &Package, current: &mut Value) {
    if current["game"]["theme"] != "rogue_6" || recruit::stashed_ticket_count(current) != 0 {
        return;
    }
    let Some(pending) = current.pointer_mut("/player/pending").and_then(Value::as_array_mut) else {
        return;
    };
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, "rogue_6") else {
        return;
    };
    for choices in pending.iter_mut().filter_map(|event| {
        event.pointer_mut("/content/scene/choices").and_then(Value::as_object_mut)
    }) {
        for (id, enabled) in choices.iter_mut() {
            if *enabled != 0
                && find_choice(&detail, id).is_some_and(|choice| choice.ty == CHOICE_USE_STASHED_TICKET)
            {
                *enabled = json!(0);
            }
        }
    }
}

/// 生成一条 SCENE pending 事件（index 用新分配的 e_N）。
pub(super) fn chain_scene_event(
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    source_choice: &str,
    scene_id: &str,
    event_seq: i64,
) -> Value {
    json!({
        "index": format!("e_{event_seq}"),
        "type": "SCENE",
        "content": {
            "scene": chain_scene_content(
                detail,
                current,
                player,
                source_choice,
                scene_id,
            )
        },
    })
}

fn incident_scene_event_index(current: &Value, player: &Value) -> Option<String> {
    let cursor = player.get("cursor")?;
    let zone = cursor.get("zone").and_then(Value::as_i64)?.to_string();
    let position = cursor.get("position")?;
    let x = position.get("x").and_then(Value::as_i64)?;
    let y = position.get("y").and_then(Value::as_i64)?;
    let nodes = current
        .get("map")?
        .get("zones")?
        .get(&zone)?
        .get("nodes")?
        .as_object()?;
    nodes.iter().find_map(|(index, node)| {
        let pos = node.get("pos")?;
        (pos.get("x").and_then(Value::as_i64) == Some(x)
            && pos.get("y").and_then(Value::as_i64) == Some(y)
            && node.get("type").and_then(Value::as_i64) == Some(32))
        .then(|| index.clone())
    })
}

fn portal_scene_destination(
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
) -> Option<(String, i64)> {
    let (_, node) = cursor_node(current)?;
    if node.get("type").and_then(Value::as_i64) != Some(EV_PORTAL) {
        return None;
    }
    let selector = choice.strip_prefix("choice_ro3_portal")?;
    let (portal, option) = selector.rsplit_once('_')?;
    option.parse::<u8>().ok()?;
    let portal_zones = detail.table("GameConst")?.list("PortalZones")?;
    if portal == "sample" {
        let index = (0..portal_zones.len()).find(|&index| {
            portal_zones
                .str(index)
                .is_some_and(|zone| zone.starts_with("zone_s_"))
        })?;
        return Some((portal_zones.str(index)?.to_string(), 8 + index as i64));
    }
    let portal = portal.strip_prefix('0')?.as_bytes();
    if portal.len() != 4 || portal[1] != b'0' {
        return None;
    }
    let floor = portal[0];
    let branch = portal[2];
    let letter = portal[3];
    if !(b'2'..=b'6').contains(&floor)
        || !(b'1'..=b'3').contains(&branch)
        || !(b'a'..=b'e').contains(&letter)
    {
        return None;
    }
    let zone_id = format!(
        "zone_s_{}_{}{}_{}",
        char::from(floor),
        char::from(branch),
        char::from(letter),
        char::from(branch)
    );
    (0..portal_zones.len())
        .find(|&index| portal_zones.str(index) == Some(zone_id.as_str()))
        .map(|index| (zone_id, 8 + index as i64))
}

fn stage_exists(detail: &Record<'_>, stage_id: &str) -> bool {
    detail.list("Stages").is_some_and(|stages| {
        (0..stages.len())
            .any(|index| stages.table(index).and_then(|entry| entry.str("Key")) == Some(stage_id))
    })
}

fn incident_battle_stage(
    detail: &Record<'_>,
    theme: &str,
    choice_id: &str,
    description: &str,
) -> Option<String> {
    let theme_number = theme.strip_prefix("rogue_")?;
    let prefix = format!("choice_ro{theme_number}_");
    let family = choice_id
        .strip_prefix(&prefix)
        .or_else(|| choice_id.strip_prefix("choice_"))?;
    let family = family.strip_prefix("bat")?;
    let node_number = family.split('_').next()?.parse::<usize>().ok()?;
    if theme == "rogue_6" && !(1..=5).contains(&node_number) {
        return None;
    }
    let normal = format!("ro{theme_number}_t_{node_number}");
    let elite = format!("ro{theme_number}_e_t_{node_number}");
    let difficult = description.contains("艰难") || description.contains("极其");
    if difficult && stage_exists(detail, &elite) {
        Some(elite)
    } else if stage_exists(detail, &normal) {
        Some(normal)
    } else if stage_exists(detail, &elite) {
        Some(elite)
    } else {
        None
    }
}

/// 当前 cursor 所在节点及索引：(zone 键, 节点 index, zone, x, y, 节点对象)。
pub(super) fn cursor_node_with_index(
    current: &Value,
) -> Option<(String, String, i64, i64, i64, Value)> {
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
    for (index, node) in nodes {
        if node_position_is(node, x, y) {
            return Some((zone_key.clone(), index.clone(), zone, x, y, node.clone()));
        }
    }
    None
}

/// 当前 cursor 所在节点：(zone 键, 节点对象)。
pub(super) fn cursor_node(current: &Value) -> Option<(String, Value)> {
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
    for (_, node) in nodes {
        if node_position_is(node, x, y) {
            return Some((zone_key.clone(), node.clone()));
        }
    }
    None
}

/// 把 generate_zone 的 {"zones":{...}} 合并进 current.map。
pub(super) fn merge_generated_zones(map: &mut Value, generated: &Value) {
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

/// 离开层末节点后的公共推进：生成下一层、移动 cursor，并按主题追加入口事件。
///
/// 官方 selectChoice 与 leaveShop 的层推进语义相同：当前节点位于本层最后一列时，
/// 先换到下一层、cursor.position=null，再按主题进入 rogue_2 DICE / rogue_3 PREDICT；
/// 其余主题保持 WAIT_MOVE。非层末节点不做任何事。
pub(super) struct LeaveAdvance {
    pub(super) map_changed: bool,
    pub(super) next_state: &'static str,
    pub(super) events: Vec<Value>,
    pub(super) pushes: Vec<Value>,
}

pub(super) fn advance_after_node_leave(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
) -> Result<LeaveAdvance, RuleError> {
    advance_after_exit(state, pkg, now, theme, detail, current, player, seed_event_index, false)
}

pub(super) fn advance_after_sky_return(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
) -> Result<LeaveAdvance, RuleError> {
    current["player"] = player.clone();
    let mut advance = advance_after_exit(
        state, pkg, now, "rogue_5", detail, current, player, seed_event_index, false,
    )?;
    if !advance.map_changed {
        advance.events.push(super::jiyuan_copper::draw_for_transition(
            state, pkg, current, now, "sky-leave",
        )?);
        advance.next_state = "PENDING";
    }
    advance.map_changed = true;
    Ok(advance)
}

pub(super) fn sky_return_if_exhausted(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
) -> Result<Option<LeaveAdvance>, RuleError> {
    let zone = player.pointer("/cursor/zone").and_then(Value::as_i64).unwrap_or_default();
    if !super::portal::sky_leave_if_exhausted(state, current, player, zone)? {
        return Ok(None);
    }
    advance_after_sky_return(state, pkg, now, detail, current, player, seed_event_index).map(Some)
}

fn advance_after_exit(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
    quiet_room: bool,
) -> Result<LeaveAdvance, RuleError> {
    let pool_config = active_pool_config(state, theme)?;
    let mut unchanged = LeaveAdvance {
        map_changed: false,
        next_state: "WAIT_MOVE",
        events: Vec::new(),
        pushes: Vec::new(),
    };
    let zone = player.pointer("/cursor/zone").and_then(Value::as_i64).unwrap_or_default();
    if super::portal::is_sky_zone(current, zone) {
        let failed = crate::ext::ext_remove(state, &["rlv2", "run", "sky", "failedBattle"])?;
        if let (false, Some(x), Some(y)) = (
            failed,
            player.pointer("/cursor/position/x").and_then(Value::as_i64),
            player.pointer("/cursor/position/y").and_then(Value::as_i64),
        ) {
            unchanged.pushes = super::portal::finish_sky(
                state, pkg, detail, current, player, zone, &(x * 100 + y).to_string(), now,
            )?;
        }
        if let Some(mut advance) = sky_return_if_exhausted(
            state, pkg, now, detail, current, player, seed_event_index,
        )? {
            unchanged.pushes.append(&mut advance.pushes);
            advance.pushes = unchanged.pushes;
            return Ok(advance);
        }
        return Ok(unchanged);
    }
    let Some((zone_key, node)) = cursor_node(current) else {
        return Ok(unchanged);
    };
    if theme == super::sarkaz_mechanics::THEME {
        if let Some((_, index, zone, ..)) = cursor_node_with_index(current) {
            if let Some(pushes) = super::sarkaz_rescue::enter_after_node(
                state, pkg, detail, current, player, zone, &index, now,
            )? {
                unchanged.pushes = pushes;
                unchanged.map_changed = true;
                return Ok(unchanged);
            }
            unchanged.pushes = super::sarkaz_era::on_node_leave(state, pkg, current, now, zone, &index, true)?;
        }
    }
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
    let zone = player
        .get("cursor")
        .and_then(|cursor| cursor.get("zone"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let mut chased = false;
    if theme == "rogue_6" {
        if super::portal::in_grid_portal(state, zone) {
            return Ok(unchanged);
        }
        chased = super::blackstream_mechanics::take_hunt_clear(state, zone)?;
        let node_type = node.get("type").and_then(Value::as_i64);
        let beaten_boss =
            node_type == Some(4) && node.get("zone_end").and_then(Value::as_bool) == Some(true);
        if !quiet_room && !chased && !beaten_boss && !matches!(node_type, Some(8_388_608 | 16_777_216)) {
            return Ok(unchanged);
        }
    } else if cursor_x < last_column {
        return Ok(unchanged);
    }
    if super::portal::leave_hidden(state, current, player, zone)? {
        if theme == super::sarkaz_mechanics::THEME {
            super::sarkaz_relics::project_layers(pkg, detail, current, player);
        }
        return Ok(unchanged);
    }
    let is_portal_zone = current
        .get("map")
        .and_then(|map| map.get("zones"))
        .and_then(|zones| zones.get(&zone_key))
        .and_then(|zone| zone.get("id"))
        .and_then(Value::as_str)
        .is_some_and(|id| id.starts_with("zone_s_"));
    if is_portal_zone {
        if theme == super::sami_story::THEME {
            run_counter_add(state, &["passedZones"], 1);
        }
        let origin = player
            .get("trace")
            .and_then(Value::as_array)
            .and_then(|trace| {
                trace.iter().rev().find_map(|entry| {
                    let origin_zone = entry.get("zone").and_then(Value::as_i64)?;
                    let position = entry.get("position")?.as_object()?;
                    (origin_zone != zone).then(|| (origin_zone, Value::Object(position.clone())))
                })
            })
            .ok_or_else(|| RuleError::bad_request("传送区域缺少返回位置"))?;
        player["cursor"] = json!({ "zone": origin.0, "position": origin.1 });
        return Ok(LeaveAdvance {
            map_changed: false,
            next_state: "WAIT_MOVE",
            events: Vec::new(),
            pushes: Vec::new(),
        });
    }
    let recalled = theme == "rogue_6" && (1000..1004).contains(&zone)
        && super::blackstream_mechanics::take_recall(state, current)?;
    let returning_to_castle = theme == "rogue_1"
        && current["map"]["zones"][&zone_key]["id"].as_str()
            .is_some_and(|id| id.starts_with("portal_zone_"));
    let next_zone = if returning_to_castle {
        zone
    } else if theme == "rogue_1" && (zone >= 6
        || (zone == 5 && !super::phantom_endings::continues(current))) {
        return Ok(unchanged);
    } else if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_story::next_floor(current, zone)
    } else if theme == super::sami_story::THEME {
        let Some(next) = super::sami_story::next_floor(current, zone) else { return Ok(unchanged) };
        next
    } else if theme == "rogue_6" && (1000..1006).contains(&zone) {
        zone - 998 - i64::from(recalled)
    } else if theme == "rogue_5" {
        super::jiyuan_mechanics::next_floor(current, zone)
    } else {
        zone + 1
    };
    let map_seed = seed(now, theme, &format!("zone|{next_zone}|{seed_event_index}"));
    if theme == "rogue_6" {
        let remain = current.pointer("/module/gridZone/stepRemain").and_then(Value::as_i64).unwrap_or(0).max(0);
        let unlocked = super::development::run_unlocked(state);
        if !chased && matches!(node["type"].as_i64(), Some(8_388_608 | 16_777_216))
            && super::development::difficulty_active(pkg, current, unlocked.as_ref(), super::development::VIVIPAROUS)
        {
            add_hp(player, "max", 2);
            add_hp(player, "current", 2);
        }
        let extra = if quiet_room {
            0
        } else if chased {
            -1
        } else if node.get("type").and_then(Value::as_i64) == Some(16_777_216) {
            remain
        } else {
            let hope = player.pointer("/property/population/max").and_then(Value::as_i64).unwrap_or(0);
            player["property"]["population"]["max"] = json!(hope.saturating_add(remain));
            run_counter_add(state, &["hopeGained"], remain);
            0
        };
        super::blackstream_difficulty::apply_floor_toll(pkg, current, player);
        let mut pushes = scrap::on_new_floor(state, pkg, current, now)?;
        super::blackstream_relics::triggers::finish_cache(state, pkg, current, player, now, &mut pushes)?;
        if !recalled {
            super::blackstream_relic_archive::record_floor_clear(state, pkg, current, zone);
            pushes.extend(super::blackstream_expedition::on_new_floor(state, pkg, current, player, now)?);
        }
        player["cursor"] = super::blackstream_mechanics::enter_floor(state, pkg, current, next_zone, now, map_seed, extra, recalled, chased, &mut pushes)?;
        let entered = player["cursor"]["zone"].as_i64().unwrap_or(0);
        let id = current["map"]["zones"][entered.to_string()]["id"].as_str().unwrap_or_default();
        let id = if recalled && id == "zone_4" { "zone_4_1" } else { id }.to_owned();
        pushes.extend(super::blackstream_relics::triggers::enter_floor(state, pkg, current, player, &id, now)?);
        state.set_value(&["rlv2", "current", "inventory"], current["inventory"].clone())?;
        if super::blackstream_bands::on_enter_floor(state, pkg, current, player, entered, recalled, now)? {
            state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
        }
        if !recalled {
            super::training::pass_zone(state, current, zone)?;
            if zone > 0 {
                super::collection::pass_zone(state, pkg, now)?;
            }
        }
        run_counter_add(state, &["passedZones"], 1);
        player["state"] = json!("WAIT_MOVE");
        return Ok(LeaveAdvance {map_changed:true,pushes,..unchanged});
    }
    let (mut generated, mut truth) = if returning_to_castle {
        super::exploration::return_to_castle_floor(state, pkg, zone, map_seed)?
    } else {
        generate_run_zone(state, pkg, theme, next_zone, map_seed)?
    };
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_story::configure_floor(state, current, next_zone, &mut generated);
        super::sarkaz_challenge::configure_floor(pkg, current, next_zone, &mut generated["zones"][next_zone.to_string()], map_seed);
        super::sarkaz_refresh::project(state, pkg, current, &mut generated["zones"][next_zone.to_string()]);
        super::sarkaz_mechanics::on_floor(state, pkg, current, player, next_zone, now)?;
        super::blackstream_expedition::prepare_sarkaz_return(state, current)?;
        state.set_value(&["rlv2", "current", "inventory"], current["inventory"].clone())?;
    } else if theme == "rogue_2" {
        super::caerula_archive::floor(state, pkg, current, player, zone)?;
        super::caerula_combat::cross_floor(state, current, player, zone)?;
        super::caerula_story::prepare_floor(state, detail, current, &mut generated, next_zone)?;
    } else if theme == super::sami_story::THEME {
        super::sami_story::prepare_floor(state, detail, current, &mut generated, truth.as_mut(), next_zone, now, map_seed)?;
    }
    if theme == "rogue_5" {
        super::jiyuan_mechanics::prepare_floor(current, &mut generated, next_zone);
        super::jiyuan_mechanics::on_new_floor(state, pkg, current, next_zone)?;
        run_counter_add(state, &["passedZones"], 1);
        run_counter_add(state, &["enteredZones", &format!("zone_{next_zone}")], 1);
        super::jiyuan_progress::record_month_floor(state, pkg, current, next_zone)?;
    }
    let mut map = current.get("map").cloned().unwrap_or_else(|| json!({"zones":{}}));
    if returning_to_castle {
        if let Some(nodes) = map["zones"][&zone_key]["nodes"].as_object() {
            let replacement = &generated["zones"][&zone_key]["nodes"];
            for (index, node) in nodes {
                let path = ["rlv2", "current", "map", "zones", &zone_key, "nodes", index];
                if replacement.get(index).is_none() {
                    state.remove_value_with_delta(&path)?;
                } else if let Some(fields) = node.as_object() {
                    for field in fields.keys().filter(|field| replacement[index].get(*field).is_none()) {
                        state.remove_value_with_delta(&[
                            "rlv2", "current", "map", "zones", &zone_key, "nodes", index, field,
                        ])?;
                    }
                }
            }
        }
        crate::ext::ext_remove(state, &["rlv2", "truth", &zone_key])?;
    }
    merge_generated_zones(&mut map, &generated);
    current["map"] = map;
    player["cursor"] = json!({ "zone": next_zone, "position": null });
    if theme == "rogue_2" {
        super::caerula_modes::progress(pkg, current, player, "ZONE_ENTER", "", next_zone);
        super::caerula_modes::record_month_floor(state, current, pkg, next_zone)?;
    }
    if theme == super::sarkaz_mechanics::THEME {
        super::sarkaz_relics::project_layers(pkg, detail, current, player);
    }
    if theme == "rogue_1" && !returning_to_castle {
        super::phantom_battle::cross_zone(state, player)?;
        super::phantom_opening::refresh_mission(state, pkg, player);
    }
    if theme == "rogue_1" && !returning_to_castle
        && current["buff"].get("capsule").is_some_and(|capsule| !capsule.is_null()) {
        current["buff"]["capsule"] = Value::Null;
        state.set_value(&["rlv2", "current", "buff", "capsule"], Value::Null)?;
    }
    if zone > 0 && !returning_to_castle {
        super::collection::pass_zone(state, pkg, now)?;
    }
    if theme == "rogue_5" {
        super::recruit::reward_stashed_recruit_on_floor(
            state,
            pkg,
            detail,
            current,
            next_zone,
            now,
        )?;
    }

    let mut events = Vec::new();
    let mut next_state = "WAIT_MOVE";
    let mut floor_pushes = Vec::new();
    match theme {
        "rogue_5" => {
            events.push(super::jiyuan_copper::enter_floor(state, pkg, current, now, next_zone)?);
            next_state = "PENDING";
        }
        "rogue_3" => {
            if let Some(id) = super::sami_chaos::take_prediction(current) {
                super::battle_reward::gain_sami_totem(state, pkg, current, &id, now)?;
            }
            super::sami_chaos::enter_zone(current, pkg, next_zone);
            super::sami_progress::enter_zone(state, pkg, current, next_zone);
            super::sami_chaos::record_changes(state, pkg, current, now)?;
            super::sami_story::prepare_expedition_return(state, current, next_zone, now)?;
            state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
            run_counter_add(state, &["passedZones"], 1);
            let seq = next_event_index(state)?;
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "PREDICT",
                "content": { "predict": {} },
            }));
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        "rogue_2" if zone >= 1 => {
            if zone == 3 {
                run_counter_add(state, &["passedZone3"], 1);
            }
            floor_pushes.extend(super::caerula_difficulty::enter_floor(state, pkg, current, next_zone, now)?);
            state.set_value(&["rlv2", "current", "module"], current["module"].clone())?;
            state.set_value(&["rlv2", "current", "inventory"], current["inventory"].clone())?;
            let san = current
                .get("module")
                .and_then(|module| module.get("san"))
                .and_then(|san| san.get("sanity"))
                .and_then(Value::as_i64)
                .unwrap_or(100);
            let base = sancheck_group(pkg, theme, san)
                .unwrap_or_else(|| "rogue_2_dicegroup_1".to_string());
            let mode = current
                .get("game")
                .and_then(|game| game.get("mode"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let group = if mode == "CHALLENGE" {
                challenge_group(current, &base).unwrap_or(base)
            } else {
                base
            };
            let unlocked = super::caerula_progress::run_development(state);
            let reroll_count = if free_reroll_available(unlocked.as_ref(), player) {
                1
            } else {
                0
            };
            let seq = next_event_index(state)?;
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "DICE",
                "content": dice_event_content(
                    pkg,
                    theme,
                    now,
                    seq,
                    current,
                    detail,
                    &group,
                    true,
                    reroll_count,
                    Vec::new(),
                    pool_config.as_ref(),
                ),
            }));
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        _ => {}
    }
    if let Some(truth) = truth {
        crate::ext::ext_set(state, &["rlv2", "truth", &next_zone.to_string()], truth)?;
    }
    if !returning_to_castle {
        super::training::pass_zone(state, current, zone)?;
    }
    player["state"] = json!(next_state);
    Ok(LeaveAdvance {
        map_changed: true,
        next_state,
        events,
        pushes: floor_pushes,
    })
}

/// 场景选项结算（/rlv2/selectChoice，切片 182）。
///
/// 官方语义（89 组抓包重建，见 tmp/s183/NOTES.md）：消费当前 SCENE 事件
/// （GAME_INIT_SUPPORT 开局支援走同一端点），按选项发奖并决定后续 pending：
/// - LEAVE：非层终点 → WAIT_MOVE；层终点 → 进下一层 + 主题入口事件（rogue_3 PREDICT、
///   rogue_2 DICE 理智检定，其余 WAIT_MOVE）；
/// - NEXT/TRADE/TRADE_PROB 等带 NextSceneId → 链式 SCENE（只出终结选项）；
/// - WISH → DICE（预 roll 奖励进 result.reward）+ 链式 SCENE；
/// - EXPEDITION → EXPEDITION + 原 SCENE（复用原事件 index）；
/// - 事件选项按 Choices/Items 和描述结算，随机物品固定写入 choiceAdditional/reward；
/// - type=32 遭遇战选择排队 BATTLE {state:0}，stage 从内容包可推导时预写入节点。
///
/// 普通续幕按内容包编号规则推导；已知主题剧情与特殊区域使用各自的状态推进。
pub fn select_choice(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: &str,
) -> Result<SelectChoiceOutcome, RuleError> {
    let mut candidate = state.fork();
    let outcome = select_choice_inner(&mut candidate, pkg, now, choice)?;
    super::sami_modes::refresh_investigation_tasks(&mut candidate, pkg)?;
    super::jiyuan_progress::update_challenge(&mut candidate, pkg)?;
    super::sarkaz_challenge::update(&mut candidate, pkg)?;
    *state = candidate;
    Ok(outcome)
}

fn select_choice_inner(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    choice: &str,
) -> Result<SelectChoiceOutcome, RuleError> {
    let Some(theme) = current_theme(state) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let pool_config = active_pool_config(state, &theme)?;
    let Some(detail) = pkg.record(RLV2_TABLE, RLV2_DETAILS, &theme) else {
        return Err(RuleError::bad_request(format!("未知集成战略主题：{theme}")));
    };
    let Some(current) = state.get(&["rlv2", "current"]) else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    if theme == "rogue_6" && current["player"]["state"].as_str() == Some("INIT") {
        return super::blackstream_opening::choose_support(
            state, pkg, &detail, current, choice, now, pool_config.as_ref(),
        );
    }
    if theme == "rogue_1" && current["player"]["state"].as_str() == Some("INIT") {
        return super::phantom_opening::choose_support(
            state, pkg, &detail, current, choice, now, pool_config.as_ref(),
        );
    }
    let Some(player) = current.get("player").cloned() else {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    };
    let idle = matches!(
        player.get("state").and_then(Value::as_str),
        None | Some("") | Some("NONE")
    );
    if idle {
        return Err(RuleError::bad_request("当前没有进行中的集成战略对局"));
    }
    let pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let Some(pos) = pending.iter().position(|event| {
        matches!(
            event.get("type").and_then(Value::as_str),
            Some("SCENE") | Some("GAME_INIT_SUPPORT")
        )
    }) else {
        return Err(RuleError::bad_request("当前没有待处理的场景选项"));
    };
    if matches!(theme.as_str(), "rogue_5" | "rogue_6") && pending[..pos].iter().any(|event| {
        event["type"].as_str() == Some("USE_STASHED_TICKET")
            || (event["type"].as_str() == Some("RECRUIT")
                && event.pointer("/content/recruit/ticket").and_then(Value::as_str).is_some_and(|id| {
                    let ticket = &current["inventory"]["recruit"][id];
                    ticket["from"].as_str() == Some("stash")
                        || ticket["id"].as_str() == Some(super::jiyuan_mechanics::BORROW_TICKET)
                }))
    }) {
        return Err(RuleError::bad_request("请先处理当前招募券"));
    }
    if matches!(theme.as_str(), "rogue_2" | "rogue_3" | "rogue_5" | "rogue_6") && pending[..pos].iter().any(|event| event["type"].as_str() == Some("EXPEDITION")) {
        return Err(RuleError::bad_request("请先处理先行一步"));
    }
    if theme == "rogue_6" && pending[..pos].iter().any(|event| {
        event["type"].as_str() == Some("SACRIFICE") && super::blackstream_relic_exchange::is_relic(event)
    }) {
        return Err(RuleError::bad_request("请先处理当前收藏品交换"));
    }
    if theme == "rogue_5" && pending[..pos].iter().any(|event| {
        matches!(event["type"].as_str(), Some("DRAW_COPPER" | "CHANGE_COPPER" | "GILD_COPPER" | "SACRIFICE"))
    }) {
        return Err(RuleError::bad_request("请先处理当前界园事件"));
    }
    let event = pending[pos].clone();
    let event_type = event
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let event_index = event
        .get("index")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    // 普通场景把 scene 放在 content.scene；开局支援事件是 content.initSupport.scene。
    let scene = match event_type.as_str() {
        "GAME_INIT_SUPPORT" => event
            .get("content")
            .and_then(|content| content.get("initSupport"))
            .and_then(|support| support.get("scene")),
        _ => event
            .get("content")
            .and_then(|content| content.get("scene")),
    };
    let Some(scene) = scene else {
        return Err(RuleError::bad_request("当前场景事件内容缺失"));
    };
    let trial_failed = choice == "choice_leave"
        && scene["id"].as_str().is_some_and(super::jiyuan_copper::divine_trial_failure);
    let phantom_route = theme == "rogue_1"
        && scene["id"].as_str().is_some_and(super::phantom_endings::route_scene);
    let is_incident = event_type == "SCENE"
        && (phantom_route
            || (theme == "rogue_1" && cursor_node(&current).is_some_and(|(_, node)| node["type"].as_i64() == Some(32)))
            || incident_scene_event_index(&current, &player).as_deref() == Some(event_index.as_str()));
    let Some(choices) = scene.get("choices").and_then(Value::as_object) else {
        return Err(RuleError::bad_request("当前场景没有可选选项"));
    };
    let Some(value) = choices.get(choice).and_then(Value::as_i64) else {
        return Err(RuleError::bad_request(format!("场景选项不存在：{choice}")));
    };
    if value == 0 {
        return Err(RuleError::bad_request("该场景选项当前不可选择"));
    }
    let Some(mut data) = find_choice(&detail, choice) else {
        return Err(RuleError::bad_request(format!("未知的场景选项：{choice}")));
    };
    if choice == "choice_ro3_ex3_1" {
        let mut rng = SeededRng::new(seed(now, &theme, &event_index));
        data.next_scene = format!("scene_ro3_ex3_{}", 1 + rng_below(&mut rng, 5));
    }
    let quiet_room = theme == "rogue_6" && scene["id"].as_str()
        .is_some_and(|id| id.starts_with("scene_ro6_surprise_"));
    if quiet_room {
        if let Some(next) = super::blackstream_relics::surprise::next_scene(choice, now, &event_index) {
            data.next_scene = next.to_owned();
        } else if choice == "choice_ro6_surprise_1" {
            data.item_id = super::blackstream_relics::SOURCE_KEY.into();
        }
    }
    if (theme == "rogue_5" && (!super::training_effects::choice_available(state, choice)
        || !super::jiyuan_mechanics::show_choice(state, &current, choice)
        || !super::portal::sky_trade_available(state, choice)))
        || (theme == "rogue_6" && !super::blackstream_story::show_choice(state, &detail, &current, choice, now))
        || !super::scene_choice_available_id(&current, &player, &detail, choice)
    {
        return Err(RuleError::bad_request("该场景选项的持有条件未满足"));
    }
    if theme == "rogue_5" {
        if super::jiyuan_copper::agent::jump(
            state, pkg, &detail, &current, &player, choice,
            pos, &event_index, now,
        )? {
            return Ok(SelectChoiceOutcome::default());
        }
        if let Some(next) = super::jiyuan_copper::divine_next_scene(choice, now, &event_index) {
            data.next_scene = next.to_owned();
        }
        let mut next_player = player.clone();
        if let Some(draw) = super::jiyuan_copper::begin_divine(
            state, pkg, &detail, &current, scene, choice, &data.next_scene, now,
        )? {
            let mut current = current;
            let mut push_messages = Vec::new();
            apply_choice_cost(state, pkg, &theme, &mut current, &mut next_player, &data, now, &mut push_messages)?;
            next_player["pending"][pos] = draw;
            state.set_value(&["rlv2", "current", "player"], next_player)?;
            return Ok(SelectChoiceOutcome { push_messages, ..Default::default() });
        }
        let kind = pkg.enum_name("enum__Torappu_RoguelikeGameChoiceType", data.ty);
        if matches!(kind, Some("GILD_COPPER" | "GILD_COPPER_ALL")) {
            let continuation = if data.next_scene.is_empty() {
                None
            } else {
                let seq = next_event_index(state)?;
                set_event_seq(state, seq + 1)?;
                let scene = pinned_scene_content(&detail, &current, &player, &data.next_scene);
                Some(pending_event("SCENE", seq + 1, json!({"scene": scene})))
            };
            let event = super::jiyuan_copper::gild_event(
                state, pkg, &data.description, kind == Some("GILD_COPPER_ALL"), continuation,
            )?;
            let mut player = player;
            player["pending"][pos] = event;
            state.set_value(&["rlv2", "current", "player"], player)?;
            return Ok(SelectChoiceOutcome::default());
        }
    }
    if theme == "rogue_6" && super::blackstream_story::handles(choice) {
        let mut current = current;
        let mut player = player;
        super::portal::resolve_scene_node(&mut current);
        let preview = scene["choiceAdditional"][choice]["rewards"][0]["id"].as_str();
        let mut change = super::blackstream_story::resolve(
            state, pkg, &detail, &mut current, &mut player, now, choice, &data.next_scene, &data.item_id, preview,
        )?;
        let mut pending = player["pending"].as_array().cloned().unwrap_or_default();
        let pos = pending.iter().position(|event| event["index"].as_str() == Some(&event_index))
            .ok_or_else(|| RuleError::internal("黑流树海场景事件缺失"))?;
        pending.remove(pos);
        for event in &mut change.events {
            if let Some(scene) = event.pointer_mut("/content/scene") {
                super::blackstream_story::filter_options(state, &detail, &current, scene, now);
            }
        }
        pending.splice(pos..pos, change.events);
        player["state"] = json!(if pending.is_empty() { "WAIT_MOVE" } else { "PENDING" });
        player["pending"] = json!(pending);
        let after = super::blackstream_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut change.pushes)?;
        state.set_value(&["rlv2", "current", "player"], player)?;
        state.set_value(&["rlv2", "current", "inventory"], current["inventory"].take())?;
        state.set_value(&["rlv2", "current", "module"], current["module"].take())?;
        if after || change.map_changed {
            state.set_value(&["rlv2", "current", "map"], current["map"].take())?;
        }
        return Ok(SelectChoiceOutcome { items: Vec::new(), push_messages: change.pushes });
    }
    let portal_target = if data.ty == CHOICE_TELEPORT && theme == "rogue_3" {
        portal_scene_destination(&detail, &current, choice)
    } else {
        None
    };
    let hidden_target = if data.ty == CHOICE_TELEPORT {
        super::portal::hidden_destination(&theme, choice)
    } else {
        None
    };
    let grid_target = if theme == "rogue_6" {
        super::portal::grid_entry_target(&detail, choice)
    } else {
        None
    };
    let grid_entry = grid_target.is_some() && choice.ends_with("_4");
    let grid_payment = grid_target.is_some() && !grid_entry;
    if grid_entry {
        let paid_scene = choice.strip_suffix("_4")
            .and_then(|id| id.strip_prefix("choice_"))
            .map(|stem| format!("scene_{stem}_1"));
        if paid_scene.as_deref() != scene["id"].as_str() {
            return Err(RuleError::bad_request("请先消耗加工品再进入黑潭"));
        }
    }
    let rogue2_teleport =
        data.ty == CHOICE_TELEPORT && theme == "rogue_2" && choice == "choice_ro2_teleport_3";
    if rogue2_teleport && scene["id"].as_str() != Some("scene_ro2_teleport_1") {
        return Err(RuleError::bad_request("请先消耗钥匙再进入绀碧摇篮"));
    }
    let sky_entry = data.ty == CHOICE_TELEPORT
        && theme == "rogue_5"
        && super::portal::sky_entry_supported(choice);
    let is_portal = portal_target.is_some()
        || hidden_target.is_some()
        || sky_entry
        || rogue2_teleport
        || grid_target.is_some();
    if matches!(data.ty, CHOICE_TELEPORT | CHOICE_JUMP | CHOICE_JUMP_PROB) && !is_portal {
        return Err(RuleError::bad_request(
            "该选项需要特殊区域地图，目前无法进入",
        ));
    }
    let portal_generated = if let Some((zone_id, zone_index)) = &portal_target {
        let zone_key = zone_index.to_string();
        let exists = current
            .get("map")
            .and_then(|map| map.get("zones"))
            .and_then(|zones| zones.get(&zone_key))
            .is_some();
        if exists {
            None
        } else {
            let portal_seed = seed(now, &theme, &format!("portal|{choice}|{zone_id}"));
            Some(
                crate::rlv2::map::generate_rogue3_portal_zone(
                    &detail,
                    zone_id,
                    *zone_index,
                    portal_seed,
                    pool_config.as_ref(),
                )
                .ok_or_else(|| RuleError::bad_request("该传送入口对应的特殊区域布局尚未取证"))?,
            )
        }
    } else {
        None
    };
    let sarkaz_wish_all = theme == super::sarkaz_mechanics::THEME && super::sarkaz_wish::is_all(choice);
    let is_wish = matches!(data.ty, CHOICE_WISH | CHOICE_WISH_ALL) && !sarkaz_wish_all;
    let mut current = current;
    let mut player = player;
    let mission_before = if theme == "rogue_2" {
        super::caerula_commission::accept(&mut player, scene, choice)?;
        super::caerula_commission::resource(&player, &current)
    } else { None };
    let inventory_before = current.get("inventory").cloned();
    let map_before = current.get("map").cloned();
    let module_before = current.get("module").cloned();
    let blackstream_duel_stage = if theme == "rogue_6"
        && data.func_icon == "duel"
        && data.next_scene.is_empty()
    {
        match choice {
            "choice_ro6_sala1_3" => Some("ro6_duel_1"),
            "choice_ro6_sala2_3" => Some("ro6_duel_2"),
            _ => None,
        }
    } else {
        None
    };
    let grid_scene = theme == "rogue_6" && event_type == "SCENE";
    let duel_scene = grid_scene
        && cursor_node(&current).is_some_and(|(_, node)| node["type"] == 262_144);
    if grid_scene && !duel_scene {
        super::portal::resolve_scene_node(&mut current);
    }
    let troop_before = current.get("troop").cloned();
    let buff_before = current.get("buff").cloned();
    let caerula_troop_before = (theme == "rogue_2").then(|| current["troop"].clone());
    let mut items: Vec<Value> = Vec::new();
    let mut push_messages = Vec::new();
    let mut dice_rewards: Vec<Value> = Vec::new();
    let mut additional_rewards: Vec<Value> = scene
        .get("choiceAdditional")
        .and_then(|additional| additional.get(choice))
        .and_then(|choice_rewards| choice_rewards.get("rewards"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if theme == super::sarkaz_mechanics::THEME && super::sarkaz_story::handles_reward(choice) {
        additional_rewards.clear();
    }
    let phantom_node = if theme == "rogue_1" {
        cursor_node(&current).and_then(|(_, node)| node["type"].as_i64()).unwrap_or(0)
    } else {
        0
    };
    let carnival = (phantom_node == 128 && super::phantom_battle::drama_id(&current) == 26)
        .then(|| player["property"].clone());
    let divine_applied = theme == "rogue_5" && super::jiyuan_copper::divine_followup(
        state, pkg, &detail, &mut current, &mut player, choice, now, &event_index, &mut push_messages,
    )?;
    if divine_applied {
        additional_rewards.clear();
    }
    if is_wish {
        dice_rewards = std::mem::take(&mut additional_rewards);
    } else {
        if let Some(relic) = super::sami_story::relic_cost(choice) {
            super::sami_story::consume_relic(state, &mut current, relic)?;
            if theme == super::sami_story::THEME {
                super::sami_chaos::sync_vision_cap(&mut current, pkg);
            }
        } else if theme == "rogue_5" && choice == "choice_ro5_market_32" {
            let remaining = player["property"]["hp"]["max"].as_i64().unwrap_or(1);
            player["property"]["hp"]["max"] = json!(remaining.saturating_sub(5).max(1));
            clamp_hp_current(&mut player);
        } else if !divine_applied && (is_incident || phantom_node == 128
            || (theme == "rogue_2" && event_type == "SCENE" &&
                (tagged_loss(&data.description).is_some() || choice == "choice_ro2_5_1"))
            || (theme == "rogue_2"
                && (choice == "choice_ro2_teleport_1"
                    || scene["id"].as_str().is_some_and(super::caerula_story::story_scene)))
            || is_portal
            || (theme == super::sami_story::THEME
                && (choice.starts_with("choice_ro3_ex2_") || data.description.contains("坍缩值")))
            || (theme == "rogue_5" && matches!(choice, "choice_ro5_bosslokk_4" | "choice_ro5_heaven3_1"))
            || (theme == "rogue_6" && (data.description.contains("零件箱容量")
                || matches!(choice, "choice_ro6_final1_8" | "choice_ro6_final1_10"))))
        {
            if grid_payment {
                push_messages.extend(scrap::consume_by_kind(
                    pkg, &mut current, scrap::Kind::Move, 1, now, None,
                )?);
            } else if !grid_entry
                && !super::caerula_story::choice_cost(pkg, &mut current, &mut player, choice)
                && !super::sarkaz_story::uses_idea(choice) && !(phantom_node == 128 && super::phantom_battle::drama_id(&current) == 13) {
                apply_choice_cost(state, pkg, &theme, &mut current, &mut player, &data, now, &mut push_messages)?;
            }
            if theme == "rogue_2" {
                let before = current["player"]["property"]["hp"]["current"].as_i64().unwrap_or(0);
                let after = player["property"]["hp"]["current"].as_i64().unwrap_or(before);
                super::caerula_archive::lose_hp(state, before.saturating_sub(after));
                if scene["id"].as_str().is_some_and(|id| id.starts_with("scene_ro2_ent1_")) {
                    if let Some(next) = super::caerula_archive::printer_roll(state, choice, &event_index, now)? {
                        data.next_scene = next.to_owned();
                    }
                }
            }
        }
        if let Some(before) = carnival {
            super::phantom_battle::carnival_refund(&mut player, &before, now, &event_index);
        }
        let previewed_rewards = !additional_rewards.is_empty();
        let mut deterministic_items = if divine_applied {
            Vec::new()
        } else if let Some(rewards) = super::sami_story::choice_rewards(choice)
            .or_else(|| super::sami_exchange::reward(state, &detail, &current, choice, now))
        {
            rewards
        } else if let Some(rewards) = super::jiyuan_mechanics::story_choice_rewards(choice) {
            additional_rewards.clear();
            rewards
        } else if previewed_rewards && data.item_id.is_empty() {
            Vec::new()
        } else {
            choice_deterministic_items(state, &current, &theme, &detail, &data, choice, now, pool_config.as_ref())
        };
        if theme == "rogue_2" {
            super::caerula_commission::reward_items(state, &detail, &current, choice, now, &mut deterministic_items);
            if choice == "choice_ro2_liar1_1" {
                add_choice_reward(&mut deterministic_items, "rogue_2_relic_grace_60".into(), 1);
            }
            if !previewed_rewards {
                if let Some(relic) = super::caerula_events::encounter_relic(choice, now, &event_index) {
                    deterministic_items.retain(|(id, _)| !id.starts_with("rogue_2_relic_"));
                    add_choice_reward(&mut deterministic_items, relic.into(), 1);
                }
            }
        }
        if theme == "rogue_5" {
            if let Some((item, count)) = super::jiyuan_mechanics::entry_ap(&detail, &data.item_id) {
                deterministic_items.retain(|(id, _)| id != &data.item_id);
                add_choice_reward(&mut deterministic_items, item, count);
            }
            if choice == "choice_ro5_heaven3_1" {
                add_choice_reward(&mut deterministic_items, "rogue_5_relic_final_3".into(), 1);
            }
        }
        if theme == "rogue_6" {
            if matches!(choice, "choice_ro6_normal3_1" | "choice_ro6_normal3_2")
                && !deterministic_items.iter().any(|(id, _)| id == "rogue_6_next_weather_1")
            {
                add_choice_reward(&mut deterministic_items, "rogue_6_next_weather_1".into(), 1);
            }
            let no_exit_scrap = super::blackstream_difficulty::exit_scrap_disabled(pkg, &current);
            for (count, effect) in description_get_effects(&data.description) {
                if no_exit_scrap
                    && choice.starts_with("choice_ro6_final")
                    && effect.contains("加工品")
                {
                    continue;
                }
                let kind = if effect.contains("加工品") || effect.contains("珍贵的加工品")
                {
                    Some(scrap::Kind::Move)
                } else if effect.contains("自然物") {
                    Some(scrap::Kind::Goods)
                } else {
                    None
                };
                if quiet_room && effect.contains("珍贵的加工品") {
                    if let Some(item) = super::blackstream_relics::surprise::rare_vehicle(pkg, &detail, now, &event_index) {
                        add_choice_reward(&mut deterministic_items, item, 1);
                    }
                } else if let Some(kind) = kind {
                    let count = count
                        .trim_end_matches('件')
                        .parse::<i64>()
                        .unwrap_or(1)
                        .clamp(1, 8);
                    for n in 0..count {
                        if let Some(item) = scrap::random_id(
                            pkg,
                            |ty| ty == kind,
                            now,
                            &format!("{choice}|{event_index}|{n}"),
                        ) {
                            add_choice_reward(&mut deterministic_items, item, 1);
                        }
                    }
                }
            }
        }
        if theme == "rogue_1" {
            super::phantom_battle::scene_rewards(
                &detail, &mut current, phantom_node, &mut deterministic_items, &mut additional_rewards, now, &event_index,
            );
        }
        let mut granted_ids = Vec::new();
        if !deterministic_items.is_empty() {
            for (item_id, count) in deterministic_items {
                if items
                    .iter()
                    .any(|item| item.get("id").and_then(Value::as_str) == Some(item_id.as_str()))
                {
                    continue;
                }
                granted_ids.push(item_id.clone());
                let item = json!({ "id": item_id, "type": "ITEM", "count": count });
                push_messages.extend(grant_choice_item(
                    state,
                    pkg,
                    &theme,
                    &detail,
                    &mut player,
                    &mut current,
                    item,
                    now,
                    &mut items,
                )?);
            }
        } else if event_type == "GAME_INIT_SUPPORT" && data.func_icon.ends_with("_unknown") {
            // 开局支援的「随机收藏品」：内容包没有支援选项奖励池（WEAK）。
            let pool = if theme == "rogue_6" {
                super::blackstream_relics::random_pool(state, &detail, &current)
            } else if theme == "rogue_2" { super::caerula_archive::pool(state, &detail, &current, "relic") }
            else { item_pool(&detail, &theme, "relic") };
            if !pool.is_empty() {
                let mut rng = SeededRng::new(seed(now, &theme, &format!("support|{choice}")));
                let pick = rng_below(&mut rng, pool.len());
                let item = json!({
                    "id": pool[pick.min(pool.len() - 1)],
                    "type": "ITEM",
                    "count": 1,
                });
                push_messages.extend(grant_choice_item(
                    state,
                    pkg,
                    &theme,
                    &detail,
                    &mut player,
                    &mut current,
                    item,
                    now,
                    &mut items,
                )?);
            }
        }
        for reward in additional_rewards {
            let is_item = reward.get("type").and_then(Value::as_str) == Some("ITEM")
                || reward.get("type").and_then(Value::as_i64) == Some(1);
            if !is_item {
                continue;
            }
            if reward
                .get("id")
                .and_then(Value::as_str)
                .is_some_and(|id| granted_ids.iter().any(|granted| granted == id))
            {
                continue;
            }
            if items.iter().any(|item| {
                item.get("id").and_then(Value::as_str) == reward.get("id").and_then(Value::as_str)
            }) {
                continue;
            }
            push_messages.extend(grant_choice_item(
                state,
                pkg,
                &theme,
                &detail,
                &mut player,
                &mut current,
                reward,
                now,
                &mut items,
            )?);
        }
    }
    if phantom_route {
        super::phantom_endings::update_route(&current, &mut player);
    }
    let mut map_changed = false;
    if theme == super::sarkaz_mechanics::THEME {
        map_changed = super::sarkaz_story::apply_choice(state, pkg, &detail, &mut current, &mut player, choice, now, &mut push_messages)?;
        if matches!(choice, "choice_ro4_normal6_1" | "choice_ro4_normal6_2") {
            push_messages.extend(super::sarkaz_era::start_prosperity(state, pkg, &mut current, now)?);
        }
    }
    if theme == super::sami_story::THEME {
        let (changed, pushes) = super::sami_story::select(state, &mut current, &mut player, choice)?;
        map_changed = changed;
        push_messages.extend(pushes);
    }
    if theme == "rogue_5" {
        if pkg.enum_name("enum__Torappu_RoguelikeGameChoiceType", data.ty) == Some("PACIFY_WRATH") {
            super::jiyuan_copper::pacify(state, pkg, &mut current)?;
        }
        if let Some((zone, stage)) = super::jiyuan_mechanics::ending_boss_choice(pkg, choice, &data.item_id)? {
            if !stage_exists(&detail, &stage) || !super::jiyuan_mechanics::replace_boss(&mut current["map"], zone, &stage) {
                return Err(RuleError::internal("界园结局关卡或地图缺失"));
            }
            map_changed = true;
            if zone == 5 && !super::jiyuan_mechanics::continues(&current, zone) {
                super::jiyuan_mechanics::change_ending(&mut player, "ro5_ending_2");
            }
        }
    }
    let mut next_state = "WAIT_MOVE";
    let mut events: Vec<Value> = Vec::new();
    let mut relic_exchange = None;
    let choice_dice_group = group_for_choice(pkg, &theme, choice);
    match data.ty {
        CHOICE_USE_STASHED_TICKET if matches!(theme.as_str(), "rogue_5" | "rogue_6") => {
            if choice == "choice_ro6_rest_7" {
                let unlocked = super::development::run_unlocked(state);
                if !buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_59") {
                    return Err(RuleError::bad_request("尚未解锁安全角落的留存券招募"));
                }
            }
            let count = recruit::stashed_ticket_count(&current);
            if count == 0 {
                return Err(RuleError::bad_request("没有可用的留存招募券"));
            }
            let seq = next_event_index(state)?;
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "USE_STASHED_TICKET",
                "content": {"useStashedTicket": {
                    "count": if theme == "rogue_5" { 1 } else { count },
                    "recruitCostAdd": if theme == "rogue_5" { -2 } else { 0 }
                }},
            }));
            events.push(chain_scene_event(&detail, &current, &player, choice, &data.next_scene, seq + 1));
            set_event_seq(state, seq + 2)?;
            next_state = "PENDING";
        }
        6 if theme == "rogue_2" && choice == "choice_ro2_sacrifice_1" => {
            events.push(super::caerula_events::begin_exchange(state, &event, &player)?);
            next_state = "PENDING";
        }
        6 if theme == super::sarkaz_mechanics::THEME && choice == "choice_ro4_sacrifice1_1" => {
            events.push(super::sarkaz_mechanics::enqueue_exchange(state, &current, &event)?);
            next_state = "PENDING";
        }
        6 if theme == "rogue_5" && data.func_icon == "sacrifice" => {
            events.push(super::jiyuan_copper::relic_exchange::enqueue(
                state, &detail, &current, &event, choice,
            )?);
            next_state = "PENDING";
        }
        6 if theme == "rogue_6" && data.func_icon == "sacrifice_scrap" => {
            let seq = next_event_index(state)?;
            let unlocked = state.get(&["rlv2", "outer", &theme, "buff", "unlocked"]);
            if !buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_8") {
                return Err(RuleError::bad_request("尚未解锁零件交换"));
            }
            let count = 1 + i64::from(buff_unlocked(unlocked.as_ref(), "rogue_6_outbuff_32"));
            let event_id = format!("e_{seq}");
            crate::ext::ext_set_i64(
                state,
                &["rlv2", "run", "scrapExchangeRemaining", &event_id],
                count,
            )?;
            events.push(json!({
                "index":event_id,
                "type":"SACRIFICE",
                "content":{"sacrifice":{"type":3,"priceId":"","cost":0,"_choiceId":choice}},
            }));
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        6 | 11 if theme == super::sami_story::THEME && super::sami_exchange::is_exchange(choice) => {
            events.push(super::sami_exchange::enqueue(state, &event, choice)?);
            next_state = "PENDING";
        }
        6 if theme == "rogue_6" && data.func_icon == "sacrifice" => {
            relic_exchange = Some(super::blackstream_relic_exchange::enqueue(
                state, &detail, &current, &event, choice,
            )?);
            next_state = "PENDING";
        }
        10 if theme == "rogue_6"
            && super::blackstream_relic_exchange::finish_after_reward(state, choice) =>
        {
            if player["pending"].as_array().is_some_and(|pending| {
                pending
                    .iter()
                    .any(|event| event["index"].as_str() != Some(event_index.as_str()))
            }) {
                next_state = "PENDING";
            }
        }
        _ if grid_entry => {
            let seq = ["rlv2", "run", "gridPortalSeq"];
            let zone_key = crate::ext::ext_get_i64(state, &seq).unwrap_or(3000);
            super::portal::enter_grid(
                state,
                pkg,
                &detail,
                &mut current,
                &mut player,
                choice,
                zone_key,
                now,
            )?;
            crate::ext::ext_set_i64(state, &seq, zone_key + 1)?;
            map_changed = true;
            next_state = "WAIT_MOVE";
        }
        _ if grid_payment => {
            let seq = next_event_index(state)?;
            events.push(chain_scene_event(&detail, &current, &player, choice, &data.next_scene, seq));
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        CHOICE_TELEPORT if is_portal => {
            if let Some((_, zone_index)) = portal_target.as_ref() {
                if let Some((generated, truth)) = portal_generated {
                    let mut map = current
                        .get("map")
                        .cloned()
                        .unwrap_or_else(|| json!({ "zones": {} }));
                    merge_generated_zones(&mut map, &generated);
                    current["map"] = map;
                    crate::ext::ext_set(state, &["rlv2", "truth", &zone_index.to_string()], truth)?;
                    super::sami_story::enter_portal(&current, &mut player, &zone_index.to_string());
                    map_changed = true;
                }
                player["cursor"] = json!({ "zone": zone_index, "position": null });
            } else if let Some(target) = hidden_target.as_deref() {
                if let Some((_, index, zone, ..)) = cursor_node_with_index(&current) {
                    push_messages.extend(super::sarkaz_era::on_node_leave(
                        state, pkg, &mut current, now, zone, &index, target != "zone_portal_travel_1",
                    )?);
                }
                push_messages.extend(super::portal::enter_hidden(
                    state,
                    pkg,
                    &detail,
                    &mut current,
                    &mut player,
                    target,
                    choice,
                    now,
                )?);
                map_changed = true;
            } else if sky_entry {
                super::portal::enter_sky(state, pkg, &detail, &mut current, &mut player, choice, now)?;
                map_changed = true;
            } else if rogue2_teleport {
                let map_seed = seed(now, &theme, &format!("teleport|{choice}|{event_index}"));
                super::portal::enter_caerula(state, &detail, &mut current, &mut player, map_seed)?;
                let sanity = current
                    .pointer("/module/san/sanity")
                    .and_then(Value::as_i64)
                    .unwrap_or(100);
                let base = sancheck_group(pkg, &theme, sanity)
                    .unwrap_or_else(|| "rogue_2_dicegroup_1".to_string());
                let mode = current
                    .pointer("/game/mode")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let group = if mode == "CHALLENGE" {
                    challenge_group(&current, &base).unwrap_or(base)
                } else {
                    base
                };
                let reroll_count = if free_reroll_available(
                    state
                        .get(&["rlv2", "outer", &theme, "buff", "unlocked"])
                        .as_ref(),
                    &player,
                ) {
                    1
                } else {
                    0
                };
                let seq = next_event_index(state)?;
                events.push(json!({
                    "index": format!("e_{seq}"),
                    "type": "DICE",
                    "content": dice_event_content(pkg, &theme, now, seq, &current, &detail, &group, true, reroll_count, Vec::new(), pool_config.as_ref()),
                }));
                set_event_seq(state, seq + 1)?;
                next_state = "PENDING";
                map_changed = true;
            }
            if !rogue2_teleport {
                next_state = "WAIT_MOVE";
            }
        }
        CHOICE_LEAVE | CHOICE_ZONE_END if data.func_icon != "battle" => {
            // 官方 89 份 selectChoice：层推进发生在当前节点位于本层最后一列时；
            // leaveShop 复用同一 helper，避免两套层末判断漂移。
            if quiet_room {
                push_messages.extend(super::blackstream_relics::grant_effect(
                    state, pkg, &detail, &mut current, &mut player, "rogue_6_next_weather_2", 1, now, &event_index,
                )?);
            }
            let left_trial = trial_failed || matches!(choice, "choice_ro5_bosslokk_5" | "choice_ro5_lokksp_2")
                || (choice.starts_with("choice_ro5_lokk") && data.description.contains("不消耗烛火"));
            if left_trial && super::portal::leave_sky_trial(state, &mut player)? {
                next_state = "WAIT_MOVE";
            } else if !super::portal::is_sky_zone(
                &current, player.pointer("/cursor/zone").and_then(Value::as_i64).unwrap_or_default(),
            ) {
                let advance = advance_after_exit(
                state,
                pkg,
                now,
                &theme,
                &detail,
                &mut current,
                &mut player,
                &event_index,
                quiet_room,
            )?;
                map_changed = advance.map_changed;
                next_state = advance.next_state;
                events = advance.events;
                push_messages.extend(advance.pushes);
            }
        }
        CHOICE_EXPEDITION_ALL | CHOICE_EXPEDITION_RETURN_ALL
            if theme == "rogue_5" && matches!(choice, "choice_ro5_end2_1" | "choice_ro5_end3_1") =>
        {
            super::jiyuan_mechanics::final_roster(state, &mut current, choice)?;
            let seq = next_event_index(state)?;
            events.push(chain_scene_event(&detail, &current, &player, choice, &data.next_scene, seq));
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        CHOICE_EXPEDITION | CHOICE_EXPEDITION_ALL | CHOICE_EXPEDITION_RETURN_ALL => {
            let seq = next_event_index(state)?;
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "EXPEDITION",
                "content": {
                    "expedition": {
                        "type": match choice {
                            "choice_ro6_scout_3" => "ENDING_RELIC",
                            "choice_ro5_scout_4" | "choice_ro5_scout_5" | "choice_ro5_lokksp_3" => "GUIDED",
                            "choice_ro5_scout_3" => "CANDLE",
                            _ => "NORMAL",
                        },
                        "priceId": if choice == "choice_ro5_scout_3" { "rogue_5_hp" } else { "" },
                        "cost": i64::from(choice == "choice_ro5_scout_3"),
                        "_originEventIndex": event_index,
                        "_choiceId": choice,
                    }
                },
            }));
            // 原场景内容原样保留、复用原事件 index（抓包 n=1800/2360）。
            events.push(event.clone());
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        CHOICE_WISH | CHOICE_WISH_ALL if !sarkaz_wish_all => {
            let group = choice_dice_group
                .clone()
                .unwrap_or_else(|| "rogue_2_dicegroup_8".to_string());
            let seq = next_event_index(state)?;
            let mut dice = dice_event_content(
                    pkg,
                    &theme,
                    now,
                    seq,
                    &current,
                    &detail,
                    &group,
                    false,
                    0,
                    dice_rewards.clone(),
                    pool_config.as_ref(),
            );
            if theme == "rogue_2" {
                let id = format!("e_{seq}");
                let result = &mut dice["dice"]["result"];
                let roll = result["diceRoll"].as_i64().unwrap_or(0);
                let rewards = super::caerula_combat::wish_rewards(state, &detail, &current, &dice_rewards, roll, now, &id);
                result["reward"] = json!(rewards);
                crate::ext::ext_set(state, &["rlv2", "run", "wish", &id], json!(dice_rewards))?;
            }
            if theme == "rogue_2" && dice["dice"]["result"]["diceRoll"].as_i64() == Some(1)
                && buff_unlocked(super::caerula_progress::run_development(state).as_ref(), "rogue_2_outbuff_45")
            {
                dice["dice"]["rerollCount"] = json!(1);
            }
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "DICE",
                "content": dice,
            }));
            events.push(chain_scene_event(
                &detail,
                &current,
                &player,
                choice,
                &data.next_scene,
                seq + 1,
            ));
            set_event_seq(state, seq + 2)?;
            next_state = "PENDING";
        }
        _ => {
            let terminal_battle = theme == super::sarkaz_mechanics::THEME && choice == "choice_ro4_end3_1";
            let duel_stage = if theme == super::sarkaz_mechanics::THEME {
                super::sarkaz_story::duel_stage(choice)
            } else {
                blackstream_duel_stage
            };
            let jiyuan_stage = if theme == "rogue_5" {
                super::jiyuan_copper::divine_battle_stage(choice, now, &event_index)
                    .or(super::jiyuan_mechanics::choice_stage(pkg, choice, &current, now, &event_index)?)
            } else {
                None
            };
            let sami_stage = super::sami_story::choice_stage(choice)
                .map(str::to_owned)
                .or_else(|| super::sami_exchange::battle_stage(&detail, choice, now));
            let caerula_stage = match choice {
                "choice_ro2_liar2_3" => Some("ro2_ev_1"),
                "choice_ro2_san1_4" => Some("ro2_ev_2"),
                _ => None,
            };
            if (data.func_icon == "battle" || duel_stage.is_some() || jiyuan_stage.is_some() || terminal_battle || caerula_stage.is_some() || sami_stage.is_some())
                && data.next_scene.is_empty()
            {
                if let Some(stage) = sami_stage {
                    if !stage_exists(&detail, &stage) {
                        return Err(RuleError::internal("萨米遭遇战关卡不在内容包中"));
                    }
                    let (zone, node, ..) = cursor_node_with_index(&current)
                        .ok_or_else(|| RuleError::bad_request("萨米遭遇战缺少节点"))?;
                    current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                    map_changed = true;
                }
                if terminal_battle {
                    let (zone, node, ..) = cursor_node_with_index(&current)
                        .filter(|(zone, _, _, _, _, _)| current["map"]["zones"][zone]["id"] == super::sarkaz_rescue::TERMINAL_ZONE)
                        .ok_or_else(|| RuleError::bad_request("当前不在败北断章"))?;
                    let stage = super::sarkaz_rescue::TERMINAL_STAGE;
                    if !stage_exists(&detail, stage) {
                        return Err(RuleError::internal("败北断章关卡不在内容包中"));
                    }
                    current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                    map_changed = true;
                }
                if let Some(stage) = jiyuan_stage.as_deref().or(caerula_stage) {
                    if !stage_exists(&detail, stage) {
                        return Err(RuleError::internal("界园遭遇战关卡不在内容包中"));
                    }
                    let (zone, node, ..) = cursor_node_with_index(&current)
                        .ok_or_else(|| RuleError::bad_request("遭遇战节点位置缺失"))?;
                    current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                    map_changed = true;
                }
                if let Some(stage) = duel_stage {
                    let (zone, node, _, _, _, map_node) = cursor_node_with_index(&current)
                        .filter(|(_, _, _, _, _, node)| node["type"].as_i64() == Some(262_144))
                        .ok_or_else(|| RuleError::bad_request("当前不在狭路相逢节点"))?;
                    if map_node["stage"].as_str() != Some(stage) {
                        current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                        map_changed = true;
                    }
                }
                if let Some(stage) = (theme == "rogue_1")
                    .then(|| super::phantom_endings::event_battle(choice, now, &event_index))
                    .flatten()
                {
                    let (zone, node, ..) = cursor_node_with_index(&current)
                        .filter(|(_, _, _, _, _, node)| node["type"].as_i64() == Some(32))
                        .ok_or_else(|| RuleError::bad_request("当前不在傀影事件节点"))?;
                    if !stage_exists(&detail, stage) {
                        return Err(RuleError::internal("傀影事件关卡不在内容包中"));
                    }
                    current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                    map_changed = true;
                } else if (is_incident || theme == "rogue_6")
                    && !super::jiyuan_mechanics::choice_battle(choice)
                    && jiyuan_stage.is_none()
                {
                    // 黑流树海的场景使用 e_N 编号，是否位于不期而遇节点由游标确定。
                    if let (Some(stage), Some((zone, node, ..))) = (
                        incident_battle_stage(&detail, &theme, choice, &data.description),
                        cursor_node_with_index(&current)
                            .filter(|(_, _, _, _, _, node)| is_incident || node["type"].as_i64() == Some(32)),
                    ) {
                        current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                        map_changed = true;
                    }
                }
                let seq = next_event_index(state)?;
                if theme == "rogue_6" && choice == "choice_ro6_normal2_2" {
                    let stages = ["ro6_t_13", "ro6_t_14", "ro6_t_15", "ro6_t_16"];
                    let mut rng = SeededRng::new(seed(now, &theme, &format!("{choice}|{event_index}")));
                    let stage = stages[rng_below(&mut rng, stages.len())];
                    let event = super::blackstream_story::queue_battle(state, &mut current, &detail, stage, seq)?;
                    crate::ext::ext_set(state, super::blackstream_relics::HUNT_MARK_EVENT, event["index"].clone())?;
                    events.push(event);
                    map_changed = true;
                } else {
                    events.push(json!({
                        "index": format!("e_{seq}"),
                        "type": "BATTLE",
                        "content": { "battle": { "state": 0 } },
                    }));
                    set_event_seq(state, seq + 1)?;
                }
                next_state = "PENDING";
            } else if let Some(group) =
                choice_dice_group.filter(|_| data.ty == 4 && theme == "rogue_2")
            {
                let seq = next_event_index(state)?;
                let mut dice = dice_event_content(
                    pkg, &theme, now, seq, &current, &detail, &group, false, 0,
                    Vec::new(), pool_config.as_ref(),
                );
                let knight_dice = choice == "choice_ro2_bossa1_2";
                let next_scene = if knight_dice {
                    if dice.pointer("/dice/result/diceEventId").and_then(Value::as_str)
                        == Some("rogue_2_diceEve_23")
                    {
                        dice["dice"]["result"]["reward"] = json!([
                            {"id":"rogue_2_relic_grace_83", "count":1}
                        ]);
                        "scene_ro2_bossa1_1"
                    } else {
                        "scene_ro2_bossa1_2"
                    }
                } else {
                    data.next_scene.as_str()
                };
                events.push(json!({
                    "index": format!("e_{seq}"),
                    "type": "DICE",
                    "content": dice,
                }));
                events.push(chain_scene_event(
                    &detail,
                    &current,
                    &player,
                    choice,
                    next_scene,
                    seq + 1,
                ));
                set_event_seq(state, seq + 2)?;
                next_state = "PENDING";
            } else if !data.next_scene.is_empty()
                && !(theme == "rogue_6"
                    && data.func_icon == "leave"
                    && (choice.starts_with("choice_ro6_evacuate")
                        || choice.starts_with("choice_ro6_sacrifice")))
            {
                let seq = next_event_index(state)?;
                events.push(chain_scene_event(
                    &detail,
                    &current,
                    &player,
                    choice,
                    &data.next_scene,
                    seq,
                ));
                set_event_seq(state, seq + 1)?;
                next_state = "PENDING";
            }
        }
    }
    if theme == "rogue_6" && !grid_entry && events.is_empty() && !map_changed {
        let exit_selected = choice.starts_with("choice_ro6_final")
            || (choice.starts_with("choice_ro6_evacuate") && data.func_icon != "leave");
        let portal_has_ended = super::portal::in_grid_portal(
            state,
            player
                .pointer("/cursor/zone")
                .and_then(Value::as_i64)
                .unwrap_or(0),
        ) && current
            .pointer("/module/gridZone/stepRemain")
            .and_then(Value::as_i64)
            == Some(0);
        if exit_selected && !portal_has_ended {
            let advance = advance_after_node_leave(
                state,
                pkg,
                now,
                &theme,
                &detail,
                &mut current,
                &mut player,
                &event_index,
            )?;
            map_changed = advance.map_changed;
            events = advance.events;
            push_messages.extend(advance.pushes);
            next_state = advance.next_state;
        }
    }
    // 开局支援选项只是 INIT 序列中的一步：清掉 SUPPORT 事件后仍停在 INIT（官方 n=1654/2054）。
    if event_type == "GAME_INIT_SUPPORT" {
        next_state = "INIT";
    }
    // 发奖可能在 pending 头部插入 RECRUIT（gain_recruit_ticket），按事件 index 精确移除旧场景。
    let mut pending = player
        .get("pending")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if let Some(exchange) = relic_exchange {
        if pending.first().and_then(|event| event["index"].as_str()) != Some(event_index.as_str()) {
            return Err(RuleError::bad_request("请先处理当前事件"));
        }
        // PC 2.7.91 保留场景时才会处理队首的交换待办。
        pending.insert(0, exchange);
    } else if let Some(pos) = pending
        .iter()
        .position(|event| event.get("index").and_then(Value::as_str) == Some(event_index.as_str()))
    {
        pending.remove(pos);
    }
    if theme == "rogue_6" {
        for event in &mut events {
            if let Some(scene) = event.pointer_mut("/content/scene") {
                super::blackstream_difficulty::project_exit_choices(pkg, &current, scene);
                super::blackstream_story::filter_options(state, &detail, &current, scene, now);
            }
        }
    }
    if theme == "rogue_2" {
        super::caerula_commission::resources(&mut player, &current, mission_before);
        for event in &mut events {
            super::caerula_commission::continue_reward(state, &current, event, now);
            let seq = event["index"].as_str().unwrap_or_default().to_owned();
            if let Some(scene) = event.pointer_mut("/content/scene") {
                super::caerula_events::project_terminal(state, &current, scene, &seq, now);
            }
        }
    }
    if theme == "rogue_5" {
        super::portal::record_sky_trade(state, choice, &data.description)?;
        for event in &mut events {
            if let Some(scene) = event.pointer_mut("/content/scene") {
                super::jiyuan_mechanics::filter_scene(state, &current, scene);
                super::jiyuan_copper::divine_project_options(pkg, &detail, &current, &player, scene);
                super::jiyuan_copper::agent::project_box(scene, choice, &event_index, now);
            }
        }
    }
    if theme == super::sarkaz_mechanics::THEME {
        for event in &mut events {
            if let Some(scene) = event.pointer_mut("/content/scene") {
                super::sarkaz_story::filter_options(state, &current, scene);
            }
        }
        let explicit_leave = matches!(data.ty, CHOICE_LEAVE | CHOICE_ZONE_END) && data.func_icon != "battle";
        if pending.is_empty() && events.is_empty() && next_state == "WAIT_MOVE"
            && !map_changed && !explicit_leave
        {
            let advance = advance_after_node_leave(
                state, pkg, now, &theme, &detail, &mut current, &mut player, &event_index,
            )?;
            map_changed = advance.map_changed;
            next_state = advance.next_state;
            push_messages.extend(advance.pushes);
            events = advance.events;
        }
    }
    // 客户端按当前格子的类型打开后续对话及擂台；结束事件时才可将其视为林间空地。
    if duel_scene
        && !events.iter().any(|event| matches!(event["type"].as_str(), Some("SCENE" | "BATTLE")))
    {
        super::portal::resolve_scene_node(&mut current);
    }
    pending.extend(events);
    if theme == "rogue_5" && pending.is_empty() && next_state == "WAIT_MOVE" {
        let zone = player.pointer("/cursor/zone").and_then(Value::as_i64).unwrap_or_default();
        if super::portal::is_sky_zone(&current, zone)
            && !(data.ty == CHOICE_LEAVE
                && (choice == "choice_ro5_bosslokk_5" || data.description.contains("不消耗烛火")))
        {
            let advance = if sky_entry {
                let advance = sky_return_if_exhausted(
                    state, pkg, now, &detail, &mut current, &mut player, &event_index,
                )?;
                if advance.is_none() {
                    pending.push(super::jiyuan_copper::draw_for_transition(
                        state, pkg, &mut current, now, "sky-enter",
                    )?);
                    next_state = "PENDING";
                }
                advance
            } else if trial_failed {
                sky_return_if_exhausted(state, pkg, now, &detail, &mut current, &mut player, &event_index)?
            } else {
                Some(advance_after_node_leave(state, pkg, now, &theme, &detail, &mut current, &mut player, &event_index)?)
            };
            if let Some(advance) = advance {
                map_changed |= advance.map_changed;
                next_state = advance.next_state;
                pending = advance.events;
                push_messages.extend(advance.pushes);
            }
        }
    }
    if matches!(theme.as_str(), "rogue_1" | "rogue_2" | "rogue_3" | "rogue_5")
        && next_state == "WAIT_MOVE" && !pending.is_empty()
    {
        next_state = "PENDING";
    }
    player["state"] = json!(next_state);
    player["pending"] = Value::Array(pending);
    if theme == "rogue_6" {
        map_changed |= super::blackstream_mechanics::after_action(state, pkg, now, &mut current, &mut player, &mut push_messages)?;
    }
    if theme == super::sarkaz_mechanics::THEME {
        map_changed |= current.get("map") != map_before.as_ref();
        if current.get("troop") != troop_before.as_ref() {
            state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
        }
    }
    if theme == "rogue_1" {
        super::phantom_opening::refresh_mission(state, pkg, &mut player);
    }
    state.set_value(&["rlv2", "current", "player"], player)?;
    if map_changed {
        if let Some(map) = current.get("map").cloned() {
            state.set_value(&["rlv2", "current", "map"], map)?;
        }
    }
    // 场景结算后按 visited ∪ [cursor_x, cursor_x+vision) 刷新迷雾（官方 1723）。
    if let Some(mut refreshed) = state.get(&["rlv2", "current"]) {
        refresh_cursor_fog(state, &mut refreshed)?;
        if let Some(map) = refreshed.get("map").cloned() {
            state.set_value(&["rlv2", "current", "map"], map)?;
        }
    }
    if current.get("inventory") != inventory_before.as_ref() {
        if let Some(inventory) = current.get("inventory").cloned() {
            state.set_value(&["rlv2", "current", "inventory"], inventory)?;
        }
    }
    if current.get("module") != module_before.as_ref() {
        if theme == super::sami_story::THEME {
            super::sami_chaos::record_changes(state, pkg, &current, now)?;
        }
        scrap::removal_delta(state, &current)?;
        if let Some(module) = current.get("module").cloned() {
            state.set_value(&["rlv2", "current", "module"], module)?;
        }
    }
    if current.get("buff") != buff_before.as_ref() {
        if let Some(buff) = current.get("buff").cloned() {
            state.set_value(&["rlv2", "current", "buff"], buff)?;
        }
    }
    if let Some(before) = caerula_troop_before {
        if current["troop"] != before {
            state.set_value(&["rlv2", "current", "troop"], current["troop"].clone())?;
        }
    }
    Ok(SelectChoiceOutcome {
        items,
        push_messages,
    })
}
