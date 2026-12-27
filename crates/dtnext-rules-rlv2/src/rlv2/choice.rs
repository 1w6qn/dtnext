use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::exploration::{advance_zone_flow, node_position_is, refresh_cursor_fog, ZoneFlow};
use super::economy::{ResourceQuote, SpendKind};
use super::runtime::pending::{scene_content, BarrierPolicy, PendingQueue};
use super::runtime::profile::{choice as selection, Topic};
use selection::{flow, grid, menu, rewards, rolls, routes, SceneStyle};
use super::*;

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

#[derive(Debug, Clone, Default)]
pub struct SelectChoiceOutcome {
    pub items: Vec<Value>,
    pub push_messages: Vec<Value>,
}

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
        let relative_end = some_or!(description[start..].find("</>"), break);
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

fn item_exists(detail: &Record<'_>, item_id: &str) -> bool {
    detail.records("Items").any(|entry| entry.str("Key") == Some(item_id))
}

/// 内容包缺少选项到道具的映射，图标和描述的对应关系由 24 份 selectChoice 抓包推断。
fn choice_deterministic_items(
    state: &mut PlayerState,
    pkg: &Package,
    current: &Value,
    player: &Value,
    theme: &str,
    detail: &Record<'_>,
    choice: &ChoiceRow,
    choice_id: &str,
    previewed: bool,
    now: i64,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Vec<(String, i64)>> {
    let mut rewards = Vec::<(String, i64)>::new();
    if theme == Topic::Rogue4.id() {
        let fragments = match choice_id {
            "choice_ro4_res4_2" => Some(2),
            "choice_ro4_res5_1" => Some(3),
            "choice_ro4_res5_2" => Some(5),
            _ => None,
        };
        if let Some(count) = fragments {
            return Ok(vec![(choice.item_id.clone(), count)]);
        }
        if rewards::grants_story_reward(choice_id) {
            return Ok(rewards);
        }
        if let Some(items) = rewards::badge_rest_reward(choice_id) {
            return Ok(items);
        }
    }
    let effects = description_get_effects(&choice.description);
    for (value, context) in &effects {
        let suffix = if context.contains("目标生命上限") || context.contains("目标生命值上限") {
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
                let count = if suffix == "hp" && matches!(value.as_str(), "所有" | "全部") {
                    let hp = &player["property"]["hp"];
                    hp["max"].i64_or_zero()
                        .saturating_sub(hp["current"].i64_or_zero()).max(0)
                } else {
                    value.parse::<i64>().unwrap_or(1).max(0)
                };
                add_choice_reward(&mut rewards, id, count);
            }
        }
    }
    if let Some(ticket) = rewards::authored_compound_recruit(detail, choice)? {
        add_choice_reward(&mut rewards, ticket.to_owned(), 1);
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
    // 复合奖励的 ItemId 只标注主资源，链式场景没有预抽的收藏品。
    let has_fixed = !rewards.is_empty();
    let extra_relic = has_fixed && !previewed && matches!(theme, "rogue_3" | "rogue_5")
        && choice.description.contains("随机收藏品");
    rewards.retain(|(_, count)| *count > 0);
    if has_fixed && !extra_relic {
        return Ok(rewards);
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
        return Ok(["rogue_4_relic_final_7", "rogue_4_relic_final_11"]
            .into_iter()
            .filter(|id| item_exists(detail, id))
            .map(|id| (id.to_string(), 1))
            .collect());
    }

    if !extra_relic && !suffix.is_empty() && suffix != "unknown" {
        let candidate = format!("{theme}_{suffix}");
        if item_exists(detail, &candidate) {
            return Ok(vec![(candidate, description_get_count(&choice.description))]);
        }
    }
    if previewed {
        // The event already chose the random reward during projection.
        return Ok(rewards);
    }
    let random_kind = if extra_relic {
        Some("relic")
    } else if choice.description.contains("密文板") || icon == "totem" {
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
    let kind = some_or!(random_kind, return Ok(Vec::new()));
    let phase = rewards::PoolPhase::Resolve;
    let pool = selection::for_theme(theme).relics.pool(state, pkg, detail, current, theme, kind, now, phase)?;
    if pool.is_empty() {
        return Ok(rewards);
    }
    let mut rng = SeededRng::new(crate::rlv2::random::draw(state, current, "choice-reward", choice_id)?);
    let count = if kind == "relic" {
        super::scene::relic_reward_count(&choice.description)
    } else {
        description_get_count(&choice.description).max(1) as usize
    };
    let selected = pool_pick_indices(&mut rng, &pool, count, pool_config, item_pool_kind(kind));
    rewards.extend(selected
        .into_iter()
        .filter_map(|index| pool.get(index).cloned())
        .map(|id| {
            let count = effects
                .iter()
                .find(|(_, context)| {
                    (kind == "totem" && context.contains("密文板"))
                        || (kind == "fragment" && context.contains("思绪"))
                })
                .and_then(|(value, _)| value.parse::<i64>().ok())
                .unwrap_or(1);
            (id, count)
        }));
    Ok(rewards)
}

fn tagged_loss(description: &str) -> Option<(&str, &str)> {
    // 选项可先写持有条件再写消耗，后面的获得条款不能参与扣费类型判定。
    let clause = description.split_once("消耗<@").map_or(description, |(_, tail)| tail);
    let (token, tail) = clause.split_once("lose>")?.1.split_once("</>")?;
    Some((token.trim(), tail.split(['，', '。', '；', '<', '\n']).next()?.trim()))
}

fn incident_has_cost(description: &str) -> bool {
    // “失去”也用于专属剧情物品，其转移由对应主题结算。
    description.contains("消耗<@")
        || description.contains("消耗随机<@")
        || description.contains("种下<@")
        || (description.contains("失去<@")
            && tagged_loss(description).is_some_and(|(_, resource)| !resource.is_empty()))
}

fn trade_failed(state: &mut PlayerState, current: &Value, choice: &str, description: &str, event: &str) -> RuleResult<bool> {
    if !matches!(choice, "choice_ro2_trade4_2" | "choice_ro2_trade4_3") {
        return Ok(false);
    }
    let percent = description.split_once("%</>概率获得")
        .and_then(|(prefix, _)| prefix.rsplit_once("lose>"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .filter(|value| *value <= 100).or_internal("交易选项缺少有效的获奖概率")?;
    let mut rng = SeededRng::new(super::random::keyed(state, current, "trade", &format!("{event}|{choice}")));
    Ok(rng_below(&mut rng, 100) >= percent)
}

#[derive(Clone, Copy)]
struct DescribedCost<'a> {
    loss: &'a str,
    resource: &'a str,
}

impl<'a> DescribedCost<'a> {
    fn read(theme: &str, description: &'a str) -> Option<Self> {
        let (loss, resource) = tagged_loss(description).or_else(|| {
            (theme == "rogue_2" && description.contains("消耗所有源石锭")).then_some(("所有", "源石锭"))
        })?;
        Some(Self { loss, resource })
    }
}

#[derive(Default)]
struct ChoiceCostReceipt {
    paid_gold_or_hope: bool,
    paid_gold: i64,
    paid_hp: i64,
    collapse_growth_already_rewarded: bool,
}

fn apply_choice_cost(
    cost: Option<DescribedCost<'_>>,
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    current: &mut Value,
    player: &mut Value,
    choice: &ChoiceRow,
    pushes: &mut Vec<Value>,
    receipt: &mut ChoiceCostReceipt,
) -> RuleResult {
    let Some(DescribedCost { loss, resource }) = cost else {
        return Ok(());
    };
    if choice.description.contains("麻烦") || loss.ends_with('%')
        || choice.description.contains("需要掷出至少")
        || (theme == "rogue_5" && matches!(choice.ty, CHOICE_EXPEDITION | CHOICE_USE_STASHED_TICKET))
    {
        return Ok(());
    }
    if theme == "rogue_6" && loss == "源私钥" {
        let slot = grid::relic_instances(current)
            .find(|(_, item)| item["id"].as_str() == Some(grid::SOURCE_KEY))
            .map(|(slot, _)| slot.to_owned()).or_bad_request("缺少源私钥")?;
        current["inventory"]["relic"].as_object_mut().expect("validated relic inventory").remove(&slot);
        state.remove_value_with_delta(&["rlv2", "current", "inventory", "relic", &slot])?;
        return Ok(());
    }
    RuleError::reject_if(choice.description.contains("绝望"), "该选项需要尚未接入的收藏品效果")?;
    let amount = loss.trim_end_matches(|c: char| !c.is_ascii_digit()).parse::<i64>().unwrap_or(0);
    if let Some(increase) = scene::described_collapse_increase(&choice.description)
        .filter(|_| theme == Topic::Rogue3.id() && resource == "坍缩值")
    {
        let before = current["module"]["chaos"]["value"].i64_or_zero();
        routes::raise_collapse(state, pkg, current, player, increase)?;
        receipt.collapse_growth_already_rewarded = current["module"]["chaos"]["value"].i64_or_zero() > before;
        return Ok(());
    }
    if theme == "rogue_6" {
        if choice.description.contains("种子") && choice.description.contains("希望的沃土") {
            let seed = scrap::seed_id(pkg).or_internal("种子配置缺失")?;
            return scrap::consume_named(current, seed);
        }
        if loss == "笼控器" && !choice.description.starts_with("持有") {
            return scrap::consume_named(current, "rogue_6_scrap_G_12");
        }
        if loss == "笼控器" {
            return Ok(());
        }
        if resource.contains("行动力") && choice.description.starts_with("消耗") {
            return pay_choice_resource(player, current, SpendKind::GridSteps, amount.max(1), "模块资源不足");
        }
        if choice.description.contains("零件箱容量") && loss.starts_with('-') {
            pushes.extend(scrap::adjust_limit(current, loss.parse::<i64>().unwrap_or(-1))?);
            return Ok(());
        }
        if choice.description.contains("消耗随机") && (resource.contains("加工品") || resource.contains("自然物")) {
            let kind = if resource.contains("加工品") { scrap::Kind::Move } else { scrap::Kind::Goods };
            let seed = crate::rlv2::random::draw(state, current, "rogue_6.consume", &choice.id)?;
            pushes.extend(scrap::consume_by_kind(pkg, current, kind, amount.max(1) as usize, Some(seed))?);
            return Ok(());
        }
    }
    if theme == "rogue_5" {
        let tail = resource;
        let zone = player["cursor"]["zone"].i64_or_zero();
        let sky = super::portal::is_sky_zone(current, zone);
        if tail.starts_with("烛火") && super::portal::change_sky_ap(current, player, -amount)? {
            return Ok(());
        }
        if tail.starts_with("票券") {
            return pay_choice_resource(
                player, current, SpendKind::Consumable("rogue_5_divinationkit".to_owned()), amount, "票券不足",
            );
        }
        if sky && (tail.starts_with("目标生命值上限") || tail.starts_with("目标生命上限")) {
            return pay_choice_resource(player, current, SpendKind::HpMax { clamp: false }, amount, "目标生命上限不足");
        }
        if sky && tail.starts_with("目标生命值") {
            let mut quote = ResourceQuote::single(SpendKind::Hp { keep_one: true }, amount)
                .map_err(|_| RuleError::bad_request("目标生命不足"))?;
            RuleError::reject_if(
                player["property"]["hp"]["current"].i64_or_zero().saturating_sub(amount) < 1
                    || !quote.can_pay_parts(player, current),
                "目标生命不足",
            )?;
            if tail.contains("及等量上限") {
                quote.add(SpendKind::HpMax { clamp: false }, amount)
                    .map_err(|_| RuleError::bad_request("目标生命上限不足"))?;
            }
            let before = player["property"]["hp"]["current"].i64_or_zero();
            quote.pay_parts(player, current).map_err(|_| RuleError::bad_request("目标生命上限不足"))?;
            receipt.paid_hp = before.saturating_sub(player["property"]["hp"]["current"].i64_or_zero()).max(0);
            run_counter_add(state, &["hpSpent"], amount);
            return Ok(());
        }
        if sky && tail.starts_with("护盾") {
            let balance = player["property"]["shield"].i64_or_zero();
            let amount = if loss == "一半" { (balance + 1) / 2 } else { amount };
            return pay_choice_resource(player, current, SpendKind::Shield, amount, "shield 不足");
        }
    }
    if resource.contains("源石锭") {
        let gold = player["property"]["gold"].i64_or_zero();
        let cost = if loss.contains("全部") || loss.contains("所有") {
            gold
        } else if loss.contains("一半") {
            (gold + 1) / 2
        } else if theme == "rogue_5" {
            scene::garden_gold_cost(loss, gold).unwrap_or(amount)
        } else {
            amount
        };
        pay_choice_resource(player, current, SpendKind::Gold, cost, "gold 不足")?;
        let paid = gold.saturating_sub(player["property"]["gold"].i64_or_zero()).max(0);
        receipt.paid_gold = receipt.paid_gold.saturating_add(paid);
        receipt.paid_gold_or_hope |= paid > 0;
        if matches!(theme, "rogue_2" | "rogue_3") {
            super::monthly::note_gold_spent(state, pkg, &current["game"], paid)?;
        }
        if theme == "rogue_2" {
            routes::commission_gold_spent(player, cost);
        }
        if matches!(theme, "rogue_1" | "rogue_4" | "rogue_5" | "rogue_6") {
            run_counter_add(state, &["goldSpent"], cost);
        }
        return Ok(());
    }
    if resource.contains("目标生命值上限") && theme == "rogue_6" {
        RuleError::reject_if(amount <= 0, "目标生命上限不足")?;
        return pay_choice_resource(player, current, SpendKind::HpMax { clamp: true }, amount, "目标生命上限不足");
    }
    if resource.contains("目标生命上限") || resource.contains("目标生命值上限") {
        return pay_choice_resource(player, current, SpendKind::HpMax { clamp: false }, amount.max(1), "目标生命上限不足");
    }
    if resource.contains("目标生命") {
        let current_hp = player["property"]["hp"]["current"].i64_or_zero();
        let cost = if loss.contains("一半") {
            (current_hp + 1) / 2
        } else {
            amount
        };
        let keep_one = theme == "rogue_1" || choice.description.contains("至少保留");
        RuleError::reject_if(current_hp.saturating_sub(cost) < i64::from(keep_one), "目标生命不足")?;
        pay_choice_resource(player, current, SpendKind::Hp { keep_one }, cost, "目标生命不足")?;
        receipt.paid_hp = current_hp.saturating_sub(player["property"]["hp"]["current"].i64_or_zero()).max(0);
        if theme == "rogue_5" {
            run_counter_add(state, &["hpSpent"], cost);
        }
        return Ok(());
    }
    if resource.contains("希望") {
        let amount = if loss == "一半" {
            (super::scene::available_hope(player) + 1) / 2
        } else {
            amount
        };
        let reduce_max = resource.contains("及等量上限");
        pay_choice_resource(player, current, SpendKind::Hope { reduce_max }, amount, "希望不足")?;
        receipt.paid_gold_or_hope |= amount > 0;
        if theme == "rogue_1" {
            run_counter_add(state, &["hopeSpent"], amount);
        }
        return Ok(());
    }
    if resource.contains("掷骰次数") {
        let hooks = selection::for_theme(theme).dice;
        let before = current["module"]["dice"]["count"].i64_or_zero();
        pay_choice_resource(player, current, SpendKind::Reroll, amount.max(1), "模块资源不足")?;
        if hooks.track_archive() {
            let paid = before.saturating_sub(current["module"]["dice"]["count"].i64_or_zero());
            super::monthly::note_item_use(state, pkg, &current["game"], "DICE_POINT", paid)?;
        }
        hooks.spend_from_choice(pkg, current, player, amount.max(1));
        return Ok(());
    }
    if resource.contains("灯火") {
        return pay_choice_resource(player, current, SpendKind::Sanity, amount, "模块资源不足");
    }
    if resource.contains("抗干扰指数") {
        let quote = ResourceQuote::single(SpendKind::Vision, amount)
            .map_err(|_| RuleError::bad_request("抗干扰指数不足"))?;
        RuleError::reject_if(!quote.can_pay_parts(player, current), "抗干扰指数不足")?;
        routes::spend_vision(pkg, theme, current, player, amount);
        return Ok(());
    }
    if resource.contains("护盾") {
        return pay_choice_resource(player, current, SpendKind::Shield, amount, "shield 不足");
    }
    if resource.contains("构想") || resource.contains("思绪") {
        return consume_fragments(current, amount.max(1));
    }
    if choice.description.contains("概率") {
        return Ok(());
    }
    Err(RuleError::bad_request("该选项包含尚未支持的资源消耗"))
}

/// Economy quotes debit the authoritative part; event hooks/counters that
/// depend on the old balance are kept on the same run candidate.
fn pay_choice_resource(
    player: &mut Value, current: &mut Value, kind: SpendKind, amount: i64, message: &str,
) -> RuleResult {
    ResourceQuote::single(kind, amount)
        .and_then(|quote| quote.pay_parts(player, current))
        .map_err(|_| RuleError::bad_request(message))
}

fn consume_fragments(current: &mut Value, amount: i64) -> RuleResult {
    let fragments = current
        .pointer_mut("/module/fragment/fragments")
        .and_then(Value::as_object_mut).or_bad_request("构想不足")?;
    let mut slots: Vec<String> = fragments
        .iter()
        .filter(|(_, fragment)| fragment.field_bool("used") != Some(true))
        .map(|(slot, _)| slot.clone())
        .collect();
    slots.sort();
    RuleError::reject_if(amount < 0 || slots.len() < amount as usize, "构想不足")?;
    for slot in slots.into_iter().take(amount as usize) {
        if let Some(fragment) = fragments.get_mut(&slot) {
            fragment["used"] = json!(true);
        }
    }
    Ok(())
}

fn grant_choice_item(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    theme: &str,
    detail: &Record<'_>,
    player: &mut Value,
    current: &mut Value,
    mut item: Value,
    now: i64,
    items: &mut Vec<Value>,
) -> RuleResult<Vec<Value>> {
    rewards::project_item(pkg, theme, current, &mut item);
    let pushes = RunRewards::new(pkg, theme, detail, now).item(state, player, current, &item)?;
    // 官方响应 items 是 RoguelikeItemBundle {id,count}（抓包 11/44 份带 items，均无 type 字段）。
    items.push(json!({
        "id": item.get("id").cloned().unwrap_or(Value::Null),
        "count": item.get("count").cloned().unwrap_or(json!(1)),
    }));
    Ok(pushes)
}

/// Fixed rewards and the persisted preview have different duplicate rules.
struct ChoiceGrants {
    fixed: Vec<(String, i64)>,
    previewed: Vec<Value>,
    random_support: bool,
}

impl ChoiceGrants {
    fn apply(
        self,
        state: &mut PlayerState,
        pkg: &crate::Context<'_>,
        theme: &str,
        detail: &Record<'_>,
        player: &mut Value,
        current: &mut Value,
        now: i64,
        items: &mut Vec<Value>,
    ) -> RuleResult<Vec<Value>> {
        let mut pushes = Vec::new();
        let mut fixed_ids = Vec::new();
        let fixed = self.fixed.into_iter()
            .map(|(id, count)| (json!({"id":id,"type":"ITEM","count":count}), true));
        let previewed = self.previewed.into_iter()
            .filter(|reward| reward.field_str("type") == Some("ITEM") || reward.field_i64("type") == Some(1))
            .map(|reward| (reward, false));
        for (reward, fixed) in fixed.chain(previewed) {
            let id = reward.field_str("id");
            if items.iter().any(|item| item.field_str("id") == id) {
                continue;
            }
            // A difficulty variant can change the granted ID. Still deduplicate
            // the subsequently applied preview against the original fixed item ID.
            if fixed && !self.random_support {
                fixed_ids.push(reward["id"].str_or_empty().to_owned());
            } else if !fixed && id.is_some_and(|id| fixed_ids.iter().any(|granted| granted == id)) {
                continue;
            }
            pushes.extend(grant_choice_item(state, pkg, theme, detail, player, current, reward, now, items)?);
        }
        Ok(pushes)
    }
}

pub(super) fn dice_event_content(
    pkg: &Package,
    theme: &str,
    state: &mut PlayerState,
    event_seq: i64,
    current: &Value,
    detail: &Record<'_>,
    group: &str,
    is_sancheck: bool,
    reroll_count: i64,
    reward: Vec<Value>,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Value> {
    let (_, mut result) = roll_dice_result(
        pkg,
        theme,
        state,
        current,
        detail,
        group,
        &format!("dice|{event_seq}"),
        pool_config,
    )?;
    if !reward.is_empty() {
        result.insert("reward".into(), Value::Array(reward));
    }
    let result = Value::Object(result);
    let reroll_count = super::dice::projected_reroll_count(pkg, theme, &result, reroll_count)?;
    Ok(json!({
        "dice": {
            "result": result,
            "rerollCount": reroll_count,
            "_isSancheck": is_sancheck,
            "_done": false,
            "_history": [],
        }
    }))
}

pub(super) fn pinned_scene_content(
    menus: crate::rlv2::catalog::SceneMenus<'_>,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    scene_id: &str,
) -> RuleResult<Value> {
    pinned_scene_content_inner(menus, None, detail, current, player, scene_id)
}

pub(super) fn pinned_scene_content_native(
    pkg: &Package, detail: &Record<'_>, current: &Value, player: &Value, scene_id: &str,
) -> RuleResult<Value> {
    pinned_scene_content_inner(crate::rlv2::catalog::loaded(pkg)?.menus(), Some(pkg), detail, current, player, scene_id)
}

fn pinned_scene_content_inner(
    menus: crate::rlv2::catalog::SceneMenus<'_>,
    pkg: Option<&Package>, detail: &Record<'_>, current: &Value, player: &Value, scene_id: &str,
) -> RuleResult<Value> {
    let mut menu = encounter::SceneMenu::default();
    let rows = detail_choices(detail)?;
    let ids=encounter::scene_choices(menus, detail,scene_id,&rows)?
        .ok_or_else(||RuleError::bad_request(format!("没有为当前场景定义可用菜单：{scene_id}")))?;
    for id in ids {
        let choice = some_or!(rows.iter().find(|choice| choice.id == id), continue);
        let theme = current["game"]["theme"].as_str().unwrap_or_default();
        let enabled = scene::scene_choice_available_with_pkg(pkg, current, player, detail, choice)
            && !rewards::dual_recruit_choice(theme, choice);
        menu.insert(id, enabled, Vec::new());
    }
    let mut scene = menu.finish(scene_id);
    if current["game"]["theme"] == Topic::Rogue2.id() {
        super::rogue_2_events::safe_house_followup(detail, current, &mut scene);
    }
    super::scene::ensure_exit(&mut scene);
    Ok(scene)
}

pub fn repair_empty_stashed_ticket_choices(pkg: &Package, current: &mut Value) {
    // This existing load-time hook also refreshes the one old native light
    // threshold that could leave a legitimate open menu disabled on reconnect.
    if current["game"]["theme"] == "rogue_2" {
        let id = "choice_ro2_san1_2";
        if let Some(detail) = pkg.rogue_detail("rogue_2") {
            super::rogue_2_events::repair_safe_house_pending(&detail, current);
            let allowed = scene::find_choice(&detail, id)
                .and_then(|row| scene::authored_choice_condition(current, &detail, &row));
            if let Some(allowed) = allowed {
                if let Some(pending) = current.pointer_mut("/player/pending").and_then(Value::as_array_mut) {
                    for event in pending.iter_mut().filter(|event| event["type"] == "SCENE") {
                        if event["content"]["scene"]["id"] == "scene_ro2_san1_enter" {
                            if let Some(flag) = event.pointer_mut("/content/scene/choices")
                                .and_then(|choices| choices.get_mut(id)).filter(|flag| flag.is_i64())
                            {
                                *flag = json!(i64::from(allowed));
                            }
                        }
                    }
                }
            }
        }
        return;
    }
    if current["game"]["theme"] != "rogue_6" {
        return;
    }
    let detail = some_or!(pkg.rogue_detail("rogue_6"), return);
    super::rogue_6_story::repair_wish_pending(&detail, current);
    if recruit::stashed_ticket_count(current) != 0 { return; }
    let pending = some_or!(current.pointer_mut("/player/pending").and_then(Value::as_array_mut), return);
    for choices in pending.iter_mut().filter_map(|event| {
        event.pointer_mut("/content/scene/choices").and_then(Value::as_object_mut)
    }) {
        for (id, enabled) in choices.iter_mut() {
            if *enabled != 0
                && scene::find_choice(&detail, id).is_some_and(|choice| choice.ty == CHOICE_USE_STASHED_TICKET)
            {
                *enabled = json!(0);
            }
        }
    }
}

pub(super) fn chain_scene_event(
    menus: crate::rlv2::catalog::SceneMenus<'_>,
    detail: &Record<'_>,
    current: &Value,
    player: &Value,
    scene_id: &str,
    event_seq: i64,
) -> RuleResult<Value> {
    let scene = pinned_scene_content(menus, detail, current, player, scene_id)?;
    Ok(pending_event("SCENE", event_seq, json!({"scene": scene})))
}

fn chain_scene_event_native(
    pkg: &Package, detail: &Record<'_>, current: &Value, player: &Value, scene_id: &str, event_seq: i64,
) -> RuleResult<Value> {
    let scene = pinned_scene_content_native(pkg, detail, current, player, scene_id)?;
    Ok(pending_event("SCENE", event_seq, json!({"scene": scene})))
}

fn portal_scene_destination(
    detail: &Record<'_>,
    current: &Value,
    choice: &str,
) -> Option<(String, i64)> {
    let node = cursor_node(current)?.node;
    if node.field_i64("type") != Some(EV_PORTAL) {
        return None;
    }
    routes::omen_portal(detail, choice)
}

pub(super) fn stage_exists(detail: &Record<'_>, stage_id: &str) -> bool {
    detail.records("Stages").any(|entry| entry.str("Key") == Some(stage_id))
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
    let family = if theme == "rogue_2" {
        family.strip_prefix('t')?
    } else {
        family.strip_prefix("bat")?
    };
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

pub(super) struct CursorNode<'a> {
    pub zone_key: String,
    pub index: String,
    pub zone: i64,
    pub x: i64,
    pub y: i64,
    pub node: &'a Value,
}

pub(super) fn cursor_node(current: &Value) -> Option<CursorNode<'_>> {
    let cursor = &current["player"]["cursor"];
    let zone = cursor["zone"].as_i64()?;
    let x = cursor["position"]["x"].as_i64()?;
    let y = cursor["position"]["y"].as_i64()?;
    let zone_key = zone.to_string();
    let nodes = current["map"]["zones"][&zone_key]["nodes"].as_object()?;
    let (index, node) = nodes.iter().find(|(_, node)| node_position_is(node, x, y))?;
    Some(CursorNode { zone_key, index: index.clone(), zone, x, y, node })
}

pub(super) fn merge_generated_zones(map: &mut Value, generated: &Value) {
    if map.field_object("zones").is_none() {
        map["zones"] = json!({});
    }
    if let (Some(dst), Some(src)) = (
        map.get_mut("zones").and_then(Value::as_object_mut),
        generated.field_object("zones"),
    ) {
        for (key, zone) in src {
            dst.insert(key.clone(), zone.clone());
        }
    }
}

pub(super) struct LeaveAdvance {
    pub(super) map_changed: bool,
    pub(super) next_state: &'static str,
    pub(super) events: Vec<Value>,
    pub(super) pushes: Vec<Value>,
}

impl LeaveAdvance {
    pub(super) fn apply_transition(self, player: &mut Value, pushes: &mut Vec<Value>) -> bool {
        pushes.extend(self.pushes);
        if self.map_changed {
            let mut pending = PendingQueue::take(player);
            pending.extend(self.events);
            pending.resume(player);
        }
        self.map_changed
    }
}

pub(super) fn advance_after_node_leave(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
) -> RuleResult<LeaveAdvance> {
    advance_after_exit(state, pkg, now, theme, detail, current, player, seed_event_index, false)
}

pub(super) fn advance_after_sky_return(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
) -> RuleResult<LeaveAdvance> {
    current["player"]["cursor"] = player["cursor"].clone();
    let mut advance = advance_after_exit(
        state, pkg, now, "rogue_5", detail, current, player, seed_event_index, false,
    )?;
    if !advance.map_changed {
        advance.events.push(coin::transition_draw(
            state, pkg, current, now, "sky-leave",
        )?);
        advance.next_state = "PENDING";
    }
    advance.map_changed = true;
    Ok(advance)
}

pub(super) fn advance_after_sky_entry(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    event: &str,
) -> RuleResult<LeaveAdvance> {
    if let Some(advance) = sky_return_if_exhausted(state, pkg, now, detail, current, player, event)? {
        return Ok(advance);
    }
    current["player"]["cursor"] = player["cursor"].clone();
    Ok(LeaveAdvance {
        map_changed: true,
        next_state: "PENDING",
        events: vec![coin::transition_draw(state, pkg, current, now, "sky-enter")?],
        pushes: Vec::new(),
    })
}

pub(super) fn sky_return_if_exhausted(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
) -> RuleResult<Option<LeaveAdvance>> {
    let zone = player["cursor"]["zone"].i64_or_zero();
    if !super::portal::sky_leave_if_exhausted(state, pkg, current, player, zone)? {
        return Ok(None);
    }
    advance_after_sky_return(state, pkg, now, detail, current, player, seed_event_index).map(Some)
}

fn advance_after_exit(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    theme: &str,
    detail: &Record<'_>,
    current: &mut Value,
    player: &mut Value,
    seed_event_index: &str,
    quiet_room: bool,
) -> RuleResult<LeaveAdvance> {
    let pool_config = active_pool_config(state, theme)?;
    let mut advance = LeaveAdvance {
        map_changed: false,
        next_state: "WAIT_MOVE",
        events: Vec::new(),
        pushes: Vec::new(),
    };
    let zone = player["cursor"]["zone"].i64_or_zero();
    let sky = super::portal::is_sky_zone(current, zone);
    let failed = sky && crate::ext::ext_remove(state, &["rlv2", "run", "sky", "failedBattle"])?;
    if theme == "rogue_5" && !failed && player.pointer("/cursor/position/x").is_some() {
        let battle = state.get(&["rlv2", "current", "player", "pending"])
            .is_some_and(|events| events[0]["type"] == "BATTLE_REWARD");
        coin::finish_node_draw(pkg, current, player, battle);
    }
    if sky {
        if let (false, Some(x), Some(y)) = (
            failed,
            player["cursor"]["position"]["x"].as_i64(),
            player["cursor"]["position"]["y"].as_i64(),
        ) {
            advance.pushes = super::portal::finish_sky(
                state, pkg, detail, current, player, zone, &(x * 100 + y).to_string(), now,
            )?;
        }
        if let Some(returned) = sky_return_if_exhausted(
            state, pkg, now, detail, current, player, seed_event_index,
        )? {
            advance.pushes.extend(returned.pushes);
            return Ok(LeaveAdvance { pushes: advance.pushes, ..returned });
        }
        return Ok(advance);
    }
    let Some(CursorNode { index, zone, node, .. }) = cursor_node(current) else {
        return Ok(advance);
    };
    let node_type = node["type"].as_i64();
    let before = exploration::policy::before_zone_flow(state, pkg, theme, detail, current, player, zone, &index, now)?;
    advance.pushes = before.pushes;
    if before.redirected {
        advance.map_changed = true;
        return Ok(advance);
    }
    let entry = match advance_zone_flow(state, pkg, theme, current, player, quiet_room)? {
        ZoneFlow::Stay | ZoneFlow::Returned => return Ok(advance),
        ZoneFlow::Resume(cursor) => {
            player["cursor"] = cursor;
            player["state"] = json!(advance.next_state);
            advance.map_changed = true;
            return Ok(advance);
        }
        ZoneFlow::Enter(entry) => entry,
    };
    advance.map_changed = true;
    let zone = player["cursor"].field_i64("zone").or_internal("离开节点时玩家游标缺少区域编号")?;
    let next_zone = entry.next_zone;
    let returning_to_entrance = entry.replacing_source;
    let map_seed = crate::rlv2::random::keyed(state, current, "floor", &format!("{next_zone}|{seed_event_index}"));
    let mut floor = exploration::policy::NextFloor {
        state, pkg, theme, detail, current, player, entry: &entry, source_zone: zone,
        node_type, now, seed: map_seed, quiet_room, pool: pool_config.as_ref(),
    };
    if entry.is_grid() {
        advance.pushes.extend(floor.enter_grid()?);
        return Ok(advance);
    }
    let (mut generated, mut truth) = entry.generate_columns(floor.state, pkg, theme, map_seed)?;
    floor.prepare_columns(&mut generated, truth.as_mut())?;
    entry.install_columns(floor.state, floor.current, floor.player, &generated)?;
    floor.after_columns()?;
    if zone > 0 && !returning_to_entrance {
        if floor.count_passed_on_leaving() {
            run_counter_add(floor.state, &["passedZones"], 1);
        }
        super::collection::pass_zone(floor.state, pkg, now)?;
    }
    let continuation = floor.continuation()?;
    advance.next_state = continuation.next_state();
    advance.events = continuation.events;
    advance.pushes.extend(continuation.pushes);
    if let Some(truth) = truth {
        crate::ext::ext_set(state, &["rlv2", "truth", &next_zone.to_string()], truth)?;
    }
    if !returning_to_entrance {
        super::training::pass_zone(state, current, zone)?;
    }
    player["state"] = json!(advance.next_state);
    Ok(advance)
}

pub fn select_choice(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    choice: &str,
) -> RuleResult<SelectChoiceOutcome> {
    common::resolve_event(state, pkg, now, |state| select_choice_inner(state, pkg, now, choice))
}

/// The accepted wire event, its original slot, and its already projected
/// option. Resolutions may choose new continuations but cannot rebuild this menu.
struct ChoicePlan {
    event: Value,
    position: usize,
    row: ChoiceRow,
    projected: encounter::ProjectedChoice,
}

impl ChoicePlan {
    fn read(
        theme: &str, current: &Value, player: &Value, detail: &Record<'_>, choice: &str,
    ) -> RuleResult<Self> {
        let pending = BarrierPolicy::for_theme(theme).first_scene(current, player)?;
        let row = scene::find_choice(detail, choice)
            .ok_or_else(|| RuleError::bad_request(format!("未知的场景选项：{choice}")))?;
        let projected = encounter::ProjectedChoice::select(
            pending.content()?, choice, scene::authored_choice_condition(current, detail, &row),
        )?;
        Ok(Self { event: pending.event.clone(), position: pending.position, row, projected })
    }
}

fn select_choice_inner(
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    choice: &str,
) -> RuleResult<SelectChoiceOutcome> {
    let theme = common::require_theme(state)?;
    let pool_config = active_pool_config(state, &theme)?;
    let detail = common::theme_detail(pkg, &theme)?;
    let mut current = common::require_current(state)?;
    if theme == Topic::Rogue6.id() {
        super::rogue_6_story::repair_wish_pending(&detail, &mut current);
    } else if theme == Topic::Rogue2.id() {
        super::rogue_2_events::repair_safe_house_pending(&detail, &mut current);
    }
    if let Some(choose_support) = selection::for_theme(&theme).opening
        .filter(|_| current["player"]["state"] == "INIT")
    {
        let outcome = choose_support(
            state, pkg, &detail, current, choice, now, pool_config.as_ref(),
        )?;
        crate::ext::ext_set(state, &["rlv2", "run", "initial", "support"], json!(choice))?;
        return Ok(outcome);
    }
    let player = &current["player"];
    common::ensure_active(player)?;
    let ChoicePlan {
        event,
        position,
        row,
        projected,
    } = ChoicePlan::read(&theme, &current, player, &detail, choice)?;
    // 旧随机事件池可能在第八层之外发出“谋定”。保留原场景，移除无法生效的终局选择。
    if theme == Topic::Rogue5.id() && choice.starts_with("choice_ro5_end4_")
        && player["cursor"]["zone"].as_i64().is_some_and(|zone| zone != 8)
        && matches!(event["content"]["scene"]["id"].as_str(), Some("scene_ro5_end4_enter" | "scene_ro5_end4_1"))
    {
        let scene = &mut current["player"]["pending"][position]["content"]["scene"];
        for (id, flag) in scene["choices"].as_object_mut().or_internal("谋定选项缺失")? {
            if id.starts_with("choice_ro5_end4_") {
                *flag = json!(0);
            }
        }
        scene::ensure_exit(scene);
        state.save_part("player", current["player"].take())?;
        return Ok(SelectChoiceOutcome::default());
    }
    let selected = SceneChoice {
        pkg,
        now,
        theme: &theme,
        detail: &detail,
        pool: pool_config.as_ref(),
        id: choice,
        rules: selection::for_theme(&theme),
        event: &event,
        event_type: event.field_str("type").unwrap_or_default(),
        event_index: event.field_str("index").unwrap_or_default(),
        scene: scene_content(&event).or_bad_request("当前场景事件内容缺失")?,
        row,
    };
    let draft = ChoiceDraft::open(state, current)?;
    selected.apply(draft, position, projected)
}

struct SceneChoice<'a> {
    pkg: &'a crate::Context<'a>,
    now: i64,
    theme: &'a str,
    detail: &'a Record<'a>,
    pool: Option<&'a RunPoolConfig>,
    id: &'a str,
    rules: selection::ChoiceRules,
    event: &'a Value,
    event_type: &'a str,
    event_index: &'a str,
    scene: &'a Value,
    row: ChoiceRow,
}

type ChoiceDraft<'a> = crate::rlv2::runtime::ActionContext<'a, SelectChoiceOutcome>;

struct SceneRoute {
    trial_failed: bool,
    finale_scene: bool,
    incident: bool,
    authored_chance: bool,
    quiet_room: bool,
    grid_quest: bool,
}

impl SceneChoice<'_> {
    fn apply(
        mut self,
        mut draft: ChoiceDraft<'_>,
        position: usize,
        projected: encounter::ProjectedChoice,
    ) -> RuleResult<SelectChoiceOutcome> {
        let safe_house = if self.theme == Topic::Rogue2.id() {
            crate::rlv2::rogue_2_events::safe_house_selection(
                self.detail,
                &draft.current,
                self.scene["id"].as_str().unwrap_or_default(),
                self.id,
            )?
        } else {
            None
        };
        let route = self.prepare(&mut draft)?;
        let agent_box = if let Some(coin) = self.rules.coin {
            match coin.before_choice(
                draft.state,
                self.pkg,
                self.detail,
                &draft.current,
                &draft.player,
                self.scene,
                self.event,
                &mut self.row,
                position,
                self.event_index,
            )? {
                coin::CoinPrompt::Completed => return Ok(draft.outcome),
                coin::CoinPrompt::Continue(continuation) => continuation,
                coin::CoinPrompt::Draw(draw) => return self.draw_coin(draft, position, draw),
                coin::CoinPrompt::Gild { event, all } => {
                    draft.save_prompt(position, event)?;
                    coin.after_gild_prompt(draft.state, self.pkg, self.now, all)?;
                    return Ok(draft.outcome);
                }
            }
        } else {
            None
        };
        // 选项记录归属原游标，铜钱子菜单不计入已选场景。
        if self.event_type == "SCENE" {
            if let Some(scene_id) = self.scene["id"].as_str() {
                crate::rlv2::ending_details::note_scene_choice(
                    draft.state,
                    self.pkg,
                    &draft.current,
                    scene_id,
                    self.id,
                    self.now,
                )?;
            }
        }
        if route.grid_quest {
            return self.grid_quest(draft);
        }
        if let Some(grid) = self.rules.grid.filter(|grid| grid.resolves_story(self.id)) {
            return self.grid_story(draft, grid, projected.first_reward_id());
        }

        self.resolve(draft, route, projected, safe_house, agent_box)
    }

    fn resolve(
        mut self,
        mut draft: ChoiceDraft<'_>,
        route: SceneRoute,
        projected: encounter::ProjectedChoice,
        safe_house: Option<Vec<(String, i64)>>,
        agent_box: Option<crate::rlv2::rogue_5_copper::agent::BoxOutcome<'_>>,
    ) -> RuleResult<SelectChoiceOutcome> {
        let vision_choice_fee =
            routes::vision_choice_allows(self.pkg, self.theme, &draft.current, self.id).is_some()
                && incident_has_cost(&self.row.description);
        let portal = self.plan_portal(&mut draft)?;
        let dequantization = routes::choice_dequantization(
            self.pkg,
            self.theme,
            &draft.current,
            self.event_type,
            self.event_index,
            self.id,
        );
        let before = self.begin(&mut draft)?;
        let (cost, dice) = self.settle(
            &mut draft,
            &route,
            portal.as_ref(),
            vision_choice_fee,
            projected,
            safe_house,
        )?;
        if self.theme == Topic::Rogue5.id() && self.event_type == "SCENE" {
            if let Some(scene_id) = self.scene["id"].as_str() {
                crate::rlv2::rogue_5::combat::record_choice_layers(
                    self.pkg,
                    &mut draft.current,
                    scene_id,
                    self.id,
                );
            }
        }
        let map_changed = self.rules.story.apply(routes::AfterSelection {
            state: draft.state,
            pkg: self.pkg,
            detail: self.detail,
            current: &mut draft.current,
            player: &mut draft.player,
            choice: &self.row,
            now: self.now,
            finale_scene: route.finale_scene,
            pushes: &mut draft.outcome.push_messages,
        })?;
        if let Some(dequantization) = dequantization {
            dequantization.finish(
                draft.state,
                self.pkg,
                &mut draft.current,
                &mut draft.player,
                cost.paid_gold_or_hope,
                cost.collapse_growth_already_rewarded,
            )?;
        }

        let mut next = Continuation::new(map_changed);
        let sky_entry = matches!(portal, Some(Portal::Sky));
        self.queue(&mut draft, &route, portal, dice, &mut next)?;
        self.finish(
            draft,
            before,
            next,
            agent_box,
            sky_entry,
            route.trial_failed,
        )
    }
}

mod battle;
mod continuation;
mod destination;
mod finish;
mod grants;
mod prompt;
mod roll;
mod settlement;

use continuation::Continuation;
use destination::Portal;
use settlement::DiceRewards;

pub(in crate::rlv2) mod policy;
pub(in crate::rlv2) mod coin;
pub(in crate::rlv2) mod story;
