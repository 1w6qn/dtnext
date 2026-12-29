use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct ItemRange {
    pub(super) id: String,
    pub(super) min: i64,
    pub(super) max: i64,
}

#[derive(Default)]
pub(super) struct ItemEffects {
    pub(super) costs: Vec<ItemRange>,
    pub(super) rewards: Vec<ItemRange>,
}

fn plain_description(mut text: &str) -> Option<String> {
    let mut result = String::new();
    while let Some((prefix, markup)) = text.split_once('<') {
        result.push_str(prefix);
        let (tag, tail) = markup.split_once('>')?;
        if tag != "/color" {
            let rgb = tag.strip_prefix("color=#")?;
            if !matches!(rgb.len(), 6 | 8) || !rgb.bytes().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
        }
        text = tail;
    }
    result.push_str(text);
    Some(result)
}

fn take_count(text: &str) -> Option<(i64, &str)> {
    let len = text.bytes().take_while(u8::is_ascii_digit).count();
    let value: i64 = text.get(..len)?.parse().ok()?;
    (value <= i64::from(i32::MAX)).then_some((value, &text[len..]))
}

fn item_ranges(items: &Value, topic: &str, text: &str, cost: bool) -> Option<Vec<ItemRange>> {
    text.split(['与', '、', '和']).map(|part| {
        let (min, tail) = take_count(part.trim())?;
        let (max, mut name) = match tail.strip_prefix('-') {
            Some(remaining) => take_count(remaining)?,
            None => (min, tail),
        };
        name = name.trim();
        if max < min || max == 0 || (cost && min != max) {
            return None;
        }
        let find = |name: &str| -> Option<&str> {
            let mut matches = items.object_entries().filter(|(id, row)| {
                row["itemName"].as_str() == Some(name)
                    && id.strip_prefix(topic).is_some_and(|tail| tail.starts_with('_'))
            });
            let (key, _) = matches.next()?;
            matches.next().is_none().then_some(key.as_str())
        };
        let bare_name = name.strip_prefix(['份', '瓶', '个', '件']).unwrap_or(name);
        let id = match (find(name), find(bare_name)) {
            (Some(a), Some(b)) if a != b => return None,
            (Some(id), _) | (_, Some(id)) => id,
            (None, None) => return None,
        };
        Some(ItemRange { id: id.to_owned(), min, max })
    }).collect()
}

pub(in super::super) fn can_award_pig(ctx: &Context<'_>) -> bool {
    choice_items(ctx, "choice_pig_2_1", false).is_some()
}

fn measured_items(ctx: &Context<'_>, mode: &str, id: &str, seed: u64) -> Option<Vec<ItemRange>> {
    let key = format!("{}.{id}", ctx.topic);
    let items = crate::battle::drop_patterns::mode_bundle(ctx.package, mode, &key, seed)?;
    items.iter().map(|(item, count)| {
        ctx.items[item].is_object().then(|| ItemRange {
            id: item.clone(), min: *count, max: *count,
        })
    }).collect()
}

pub(super) fn choice_items(ctx: &Context<'_>, choice: &str, leave: bool) -> Option<ItemEffects> {
    let mut effects = ItemEffects::default();
    // 离开选项含叙事文本，已领取物资后的确认键也可能标记为 NEXT。
    if leave || choice.contains("_leave_") {
        return Some(effects);
    }
    if choice == "choice_pig_2_1" {
        let seed = roll(ctx, choice, u64::MAX);
        // scene_pig_2_1 只写明圆圆肉片。无实测件数时按同样花费一次决断的
        // 狩猎奇遇 choice_deer_1_1 的原包数量区间估算。
        effects.rewards = if let Some(items) = measured_items(ctx, "sandbox.event", choice, seed) {
            items
        } else if dtnext_rules_drops::allow_estimates(ctx.package) {
            let other = &ctx.data["eventChoiceData"]["choice_deer_1_1"];
            if other["costAction"] != ctx.data["eventChoiceData"][choice]["costAction"] {
                return None;
            }
            choice_items(ctx, "choice_deer_1_1", false)?.rewards
        } else {
            return None;
        };
        let [meat] = effects.rewards.as_slice() else { return None };
        return (meat.id == "sandbox_1_venison" && meat.min > 0).then_some(effects);
    }
    let desc = plain_description(ctx.data["eventChoiceData"][choice]["desc"].str_or_empty())?;
    let desc = desc.trim().trim_end_matches('。');
    // 天气、观察台与祈愿把物资消耗、地图效果写在同一段，后者由 choose 结算。
    let desc = match choice {
        "choice_weather_1_1" | "choice_pray_1_1" | "choice_pray_2_1" | "choice_scan_1_1"
        | "choice_beacon_1_1" => {
            desc.split_once('，')?.0
        }
        "choice_baselvl_1" | "choice_gate1_2" | "choice_main1_1" | "choice_main2_1" | "choice_main3_1"
        | "choice_miner_1" | "choice_xbele_1" | "choice_xbele_2" | "choice_xbele_3" | "choice_clking_1"
        | "choice_missionleave_1"
        | "choice_forest_1_1" | "choice_forest_1_5" | "choice_forest_2_1" | "choice_forest_3_1"
        | "choice_bug_1_1" | "choice_bug_2_1" | "choice_bug_2_2"
        | "choice_pig_1_1" | "choice_pig_1_2"
        | "choice_wounded_1_1" | "choice_wounded_2_1" | "choice_tribe_1_1" | "choice_tribe_1_2" => {
            return Some(effects);
        }
        _ => desc,
    };
    for part in desc.split(['，', ',']) {
        let sentence = part.trim()
            .strip_prefix("我们会").or_else(|| part.trim().strip_prefix("我们将"))
            .unwrap_or(part.trim());
        if let Some(cost) = sentence.strip_prefix("支付")
            .or_else(|| sentence.strip_prefix("消耗"))
            .or_else(|| sentence.strip_prefix("送出"))
            .or_else(|| sentence.strip_prefix("出售"))
        {
            effects.costs.extend(item_ranges(ctx.items, ctx.topic, cost, true)?);
        } else if let Some(reward) = sentence.strip_prefix("获得").or_else(|| sentence.strip_prefix("获取")) {
            effects.rewards.extend(item_ranges(ctx.items, ctx.topic, reward, false)?);
        } else {
            return None;
        }
    }
    Some(effects)
}

pub(super) fn expedition_items(ctx: &Context<'_>, row: &Value, slot: usize) -> Option<Vec<ItemRange>> {
    let desc = plain_description(row["desc"].as_str()?)?;
    let (_, reward) = desc.rsplit_once("，获得")?;
    let reward = reward.trim().trim_end_matches('。');
    let Some((count, kind)) = take_count(reward).filter(|(_, kind)| kind.contains("随机")) else {
        return item_ranges(ctx.items, ctx.topic, reward, false);
    };
    let id = row["expeditionId"].as_str()?;
    let seed = roll(ctx, &format!("expedition/{slot}/{id}"), u64::MAX);
    if let Some(items) = measured_items(ctx, "sandbox.expedition", id, seed) {
        return (items.iter().map(|item| item.min).sum::<i64>() == count).then_some(items);
    }
    if !dtnext_rules_drops::allow_estimates(ctx.package) {
        return None;
    }
    // 六种派遣只给出品类与件数。按原包可制作的基础设施、支援道具或
    // 有配方的食品选取。优质食品排除最低稀有度，品类内缺少权重时等权。
    let mut candidates: Vec<_> = match kind {
        "份随机食品" | "份品质更好的随机食品" => {
            let mut food: Vec<_> = ctx.data["foodData"].object_entries()
                .filter(|(id, row)| ctx.items[*id]["itemType"] == "FOOD" && !list(&row["recipes"]).is_empty())
                .map(|(id, _)| id.as_str())
                .collect();
            if kind == "份品质更好的随机食品" {
                let lowest = food.iter().map(|id| number(&ctx.items[*id]["itemRarity"])).min()?;
                food.retain(|id| number(&ctx.items[*id]["itemRarity"]) > lowest);
            }
            food
        }
        "个随机支援道具" | "个随机设施" => {
            let ty = if kind == "个随机设施" { "BATTLE" } else { "TACTICAL" };
            ctx.data["itemTrapData"].object_entries()
                .filter(|(id, trap)| {
                    ctx.trap_type(trap) == Some(ty) && trap["minLevelItemId"] == id.as_str()
                        && ctx.data["craftItemData"][*id]["materialItems"].is_object()
                        && (ty != "TACTICAL" || trap["buffId"].str_or_empty().is_empty())
                })
                .map(|(id, _)| id.as_str())
                .collect()
        }
        _ => return None,
    };
    if candidates.is_empty() || count == 0 {
        return None;
    }
    candidates.sort_unstable();
    let mut items = Vec::new();
    for draw in 0..count {
        let index = crate::tower::tower_seed(ctx.uid, seed, draw, id) as usize % candidates.len();
        items.push(ItemRange { id: candidates[index].to_owned(), min: 1, max: 1 });
    }
    Some(items)
}

pub(super) fn award_ranges(ctx: &mut Context<'_>, rows: &[ItemRange], seed: &str) -> Result<Vec<Value>> {
    let mut items = Vec::new();
    for ItemRange { id, min, max } in rows {
        let count = min + roll(ctx, &format!("{seed}/{id}"), (max - min + 1) as u64) as i64;
        if count > 0 {
            let amount = item_quantity(ctx, id, count)?;
            economy::change_item(ctx, id, amount)?;
            items.push(json!({"id":id,"count":amount,"type":"SANDBOX_PERM"}));
        }
    }
    Ok(items)
}

pub(super) fn item_quantity(ctx: &Context<'_>, id: &str, count: i64) -> Result<i64> {
    if ctx.items[id]["itemType"].as_str() == Some("STAMINAPOT") {
        let unit = ctx.data["basicConst"].config_positive("drinkCostOnce")?;
        return count.checked_mul(unit).context("生息演算体力兑换数量溢出");
    }
    Ok(count)
}
