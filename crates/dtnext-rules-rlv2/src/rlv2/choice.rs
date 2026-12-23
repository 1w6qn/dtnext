use crate::rlv2::runtime::pending::EventKind;
use crate::rlv2::common::RunSection;
use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::exploration::{advance_zone_flow, node_position_is, refresh_cursor_fog, ZoneFlow};
use super::economy::{ResourceQuote, SpendKind};
use super::runtime::pending::{scene_content, BarrierPolicy, PendingQueue};
use super::runtime::profile::{choice as selection, Topic};
use selection::{flow, grid, menu, rewards, rolls, routes, SceneStyle};
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum OrdinaryAction { Leave, Next, NextProb, Trade, TradeProb, TradeProbShow }
impl OrdinaryAction {
    fn read(pkg:&Package, ty:i64)->Option<Self> {
        Some(match pkg.enum_name("enum__Torappu_RoguelikeGameChoiceType",ty)? {
            "LEAVE"=>Self::Leave, "NEXT"=>Self::Next, "NEXT_PROB"=>Self::NextProb,
            "TRADE"=>Self::Trade, "TRADE_PROB"=>Self::TradeProb, "TRADE_PROB_SHOW"=>Self::TradeProbShow,
            _=>return None,
        })
    }
    fn branches(self)->bool { matches!(self,Self::NextProb|Self::TradeProb|Self::TradeProbShow) }
}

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
    reward_seed: u64,
    pool_config: Option<&RunPoolConfig>,
) -> RuleResult<Vec<(String, i64)>> {
    let mut rewards = Vec::<(String, i64)>::new();
    if theme == Topic::Rogue4.id() {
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
    let phase = rewards::PoolPhase::Resolve(choice_id);
    let pool = selection::for_theme(theme).relics.pool(state, pkg, detail, current, theme, kind, now, phase)?;
    if pool.is_empty() {
        return Ok(rewards);
    }
    let mut rng = SeededRng::new(reward_seed);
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

fn trade_failed(choice: &str, description: &str, now: i64, event: &str) -> RuleResult<bool> {
    if !matches!(choice, "choice_ro2_trade4_2" | "choice_ro2_trade4_3") {
        return Ok(false);
    }
    let percent = description.split_once("%</>概率获得")
        .and_then(|(prefix, _)| prefix.rsplit_once("lose>"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .filter(|value| *value <= 100).or_internal("交易选项缺少有效的获奖概率")?;
    let mut rng = SeededRng::new(seed(now, "rogue_2", &format!("trade|{event}|{choice}")));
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

fn note_gold_payment(state:&mut PlayerState,pkg:&Package,current:&Value,player:&mut Value,theme:&str,paid:i64)->RuleResult {
    if paid<=0 { return Ok(()) }
    if matches!(theme,"rogue_2"|"rogue_3") { super::monthly::note_gold_spent(state,pkg,&current["game"],paid)?; }
    if theme=="rogue_2" { routes::commission_gold_spent(player,paid); }
    if matches!(theme,"rogue_1"|"rogue_4"|"rogue_5"|"rogue_6") { run_counter_add(state,&["goldSpent"],paid); }
    Ok(())
}

fn apply_choice_cost(
    cost: Option<DescribedCost<'_>>,
    state: &mut PlayerState,
    pkg: &Package,
    theme: &str,
    current: &mut Value,
    player: &mut Value,
    choice: &ChoiceRow,
    cost_seed:i64,
    shown_costs:&[Value],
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
        routes::raise_collapse(state, pkg, current, player, increase);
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
        if resource.contains("加工品") && choice.description.contains("消耗随机") {
            pushes.extend(scrap::pay_scene_instances(
                pkg,
                current,
                scrap::Kind::Move,
                amount.max(1) as usize,
                cost_seed,
                Some(&choice.description), shown_costs,
            )?);
            return Ok(());
        }
        if resource.contains("自然物") && choice.description.contains("消耗随机") {
            pushes.extend(scrap::pay_scene_instances(
                pkg,
                current,
                scrap::Kind::Goods,
                amount.max(1) as usize,
                cost_seed,
                Some(&choice.description), shown_costs,
            )?);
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
            receipt.paid_hp = receipt.paid_hp.saturating_add(before.saturating_sub(player["property"]["hp"]["current"].i64_or_zero()).max(0));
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
        } else {
            amount
        };
        pay_choice_resource(player, current, SpendKind::Gold, cost, "gold 不足")?;
        let paid = gold.saturating_sub(player["property"]["gold"].i64_or_zero()).max(0);
        receipt.paid_gold = receipt.paid_gold.saturating_add(paid);
        receipt.paid_gold_or_hope |= paid > 0;
        note_gold_payment(state,pkg,current,player,theme,paid)?;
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
        receipt.paid_hp = receipt.paid_hp.saturating_add(current_hp.saturating_sub(player["property"]["hp"]["current"].i64_or_zero()).max(0));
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
    let pushes = RunRewards::new(pkg, theme, detail, now)
        .from_source(super::economy::RewardSource::Scene).item(state, player, current, &item)?;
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
    draw: u64,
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
        draw as i64,
        current,
        detail,
        group,
        group,
        pool_config,
    );
    if !reward.is_empty() {
        result.insert("reward".into(), Value::Array(reward));
    }
    let result = Value::Object(result);
    let reroll_count = super::dice::projected_reroll_count(pkg, theme, &result, reroll_count, is_sancheck);
    json!({
        "dice": {
            "result": result,
            "rerollCount": reroll_count,
            "_isSancheck": is_sancheck,
            "_done": false,
            "_history": [],
        }
    })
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
    let rows = detail_choices(detail);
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
    if let Some(pkg) = pkg { encounter::supplement(pkg, detail, current, player, &mut scene); }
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
    Ok(pending_event(EventKind::Scene, event_seq, json!({"scene": scene})))
}

struct ContinuationMenu<'a, 'd> {
    package: &'a Package,
    detail: &'a Record<'d>,
    pools: Option<&'a RunPoolConfig>,
    reward_stream: u64,
    now: i64,
}

impl ContinuationMenu<'_, '_> {
    fn publish(&self, state: &mut PlayerState, current: &Value, player: &Value, destination: &str, seq: i64) -> RuleResult<Value> {
        let mut scene = pinned_scene_content_native(self.package, self.detail, current, player, destination)?;
        crate::rlv2::catalog::loaded(self.package)?.ordinary_choices.project(state,self.package,self.detail,current,player,&mut scene);
        encounter::lock_previews(state, self.package, self.detail, current, &mut scene,
            self.reward_stream, self.now, self.pools);
        Ok(pending_event(EventKind::Scene, seq, json!({"scene":scene})))
    }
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

pub(super) struct CursorNode<'a> {
    pub zone_key: String,
    pub index: String,
    pub zone: i64,
    pub x: i64,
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
    Some(CursorNode { zone_key, index: index.clone(), zone, x, node })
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
            let mut pending = PendingQueue::from_player(player);
            pending.extend(self.events);
            pending.install(player);
            player["state"] = json!(self.next_state);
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
    exploration::complete_visit(state, current, player)?;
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
    current["player"] = player.clone();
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
    current["player"] = player.clone();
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
    let mut unchanged = LeaveAdvance {
        map_changed: false,
        next_state: "WAIT_MOVE",
        events: Vec::new(),
        pushes: Vec::new(),
    };
    let zone = player["cursor"]["zone"].i64_or_zero();
    let sky = super::portal::is_sky_zone(current, zone);
    let failed = sky && crate::ext::ext_remove(state, &["rlv2", "run", "sky", "failedBattle"])?;
    if theme == "rogue_5" && !failed && player.pointer("/cursor/position/x").is_some() {
        let battle = PendingQueue::view(&current["player"]).first()
            .is_some_and(|event| event["type"] == "BATTLE_REWARD");
        coin::finish_node_draw(pkg, current, player, battle);
    }
    if sky {
        if let (false, Some(x), Some(y)) = (
            failed,
            player["cursor"]["position"]["x"].as_i64(),
            player["cursor"]["position"]["y"].as_i64(),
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
    let Some(CursorNode { index, zone, node, .. }) = cursor_node(current) else {
        return Ok(unchanged);
    };
    let node_type = node["type"].as_i64();
    let before = exploration::policy::before_zone_flow(state, pkg, theme, detail, current, player, zone, &index, now)?;
    unchanged.pushes = before.pushes;
    if before.redirected {
        unchanged.map_changed = true;
        return Ok(unchanged);
    }
    let entry = match advance_zone_flow(state, pkg, theme, current, player, quiet_room)? {
        ZoneFlow::Stay => return Ok(unchanged),
        ZoneFlow::Returned => return Ok(LeaveAdvance { map_changed: true, ..unchanged }),
        ZoneFlow::Resume(cursor) => {
            player["cursor"] = cursor;
            player["state"] = json!("WAIT_MOVE");
            return Ok(LeaveAdvance { map_changed: true, ..unchanged });
        }
        ZoneFlow::Enter(entry) => entry,
    };
    let zone = player["cursor"].field_i64("zone").or_internal("离开节点时玩家游标缺少区域编号")?;
    let next_zone = entry.next_zone;
    let returning_to_entrance = entry.replacing_source;
    let visit = exploration::cursor_visit_key(player).unwrap_or_default();
    let map_kind = if entry.replacing_source { "replacement" } else if entry.recalled { "recall" } else { "main" };
    let map_seed = random::RunRandom::load(state)?.derive(random::RngDomain::MapTopology,
        &[theme, map_kind, &next_zone.to_string(), if map_kind == "main" { "" } else { &visit }]);
    let mut floor = exploration::policy::NextFloor {
        state, pkg, theme, detail, current, player, entry: &entry, source_zone: zone,
        node_type, now, seed: map_seed, quiet_room, pool: pool_config.as_ref(),
    };
    if entry.is_grid() {
        let pushes = floor.enter_grid()?;
        return Ok(LeaveAdvance { map_changed: true, pushes, ..unchanged });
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
    let next_state = continuation.next_state();
    let events = continuation.events;
    let floor_pushes = continuation.pushes;
    if let Some(truth) = truth {
        crate::ext::ext_set(state, &["rlv2", "truth", &next_zone.to_string()], truth)?;
    }
    if !returning_to_entrance {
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
    let player = common::player_from_current(&current)?;
    common::ensure_active(&player)?;
    let plan = ChoicePlan::read(&theme, &current, &player, &detail, choice)?;
    apply_choice_plan(plan, state, pkg, now, choice, theme, detail, current, player, pool_config)
}

fn replace_choice_at(player: &mut Value, position: usize, event: Value) {
    let mut pending = PendingQueue::from_player(player);
    let replaced = pending.replace_at(position, event);
    debug_assert!(replaced);
    pending.install(player);
}

fn apply_choice_plan(
    plan: ChoicePlan,
    state: &mut PlayerState,
    pkg: &crate::Context<'_>,
    now: i64,
    choice: &str,
    theme: String,
    detail: Record<'_>,
    current: Value,
    player: Value,
    pool_config: Option<RunPoolConfig>,
) -> RuleResult<SelectChoiceOutcome> {
    let ChoicePlan { event, position: pos, row: mut data, projected } = plan;
    let rules = selection::for_theme(&theme);
    let event_type = event.field_str("type").unwrap_or_default().to_owned();
    let event_index = event.field_str("index").unwrap_or_default().to_owned();
    let scene = scene_content(&event).or_bad_request("当前场景事件内容缺失")?;
    let safe_house = if theme == Topic::Rogue2.id() {
        super::rogue_2_events::safe_house_selection(&detail, &current,
            scene["id"].as_str().unwrap_or_default(), choice)?
    } else { None };
    let trial_failed = choice == "choice_leave"
        && scene["id"].as_str().is_some_and(coin::failed_trial);
    let rogue_1_route = theme == "rogue_1"
        && scene["id"].as_str().is_some_and(menu::is_route_scene);
    let is_incident = event_type == "SCENE"
        && (rogue_1_route
            || cursor_node(&current).is_some_and(|cursor| cursor.node["type"] == event_kind::INCIDENT));
    let visit = exploration::cursor_visit_key(&player).unwrap_or_else(|| "opening".into());
    let scene_id = scene.field_str("id").unwrap_or_default();
    let shown_costs=scene["choiceAdditional"][choice]["costs"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let path = ["rlv2", "run", "sceneOutcomes", &visit, scene_id, choice];
    let ordinal = crate::ext::ext_get_i64(state, &path).unwrap_or(0);
    let next = ordinal.checked_add(1).or_internal("场景选项次数溢出")?;
    crate::ext::ext_set_i64(state, &path, next)?;
    let root = random::RunRandom::load(state)?;
    let scope=ordinal.to_string();
    let stream=|domain,purpose:&str| root.derive(domain,&[&theme,&visit,scene_id,choice,&scope,purpose]);
    let pick=|purpose:&str| stream(random::RngDomain::Scene,purpose);
    let payoff=|purpose:&str| stream(random::RngDomain::Reward,purpose);
    let chance = pick("outcome") as i64;
    let continuation = ContinuationMenu { package:pkg, detail:&detail, pools:pool_config.as_ref(), now,
        reward_stream:payoff("next-menu") };
    routes::project_destination(&theme, chance, choice, &mut data);
    let authored_chance = routes::authored_chance_destination(
        &detail, &theme, scene, &data, chance, choice,
    )?;
    let scripted = if event_type == "SCENE" {
        crate::rlv2::catalog::loaded(pkg)?.ordinary_choices.get(&theme,scene_id,choice)
            .map(|script| {
                let action=OrdinaryAction::read(pkg,data.ty).or_bad_request("该选项属于专用机制，不能由普通剧情规则接管")?;
                let plan = script.resolve(pkg,&detail,&current,&player,choice,scene_id,pick("script-branch"))?;
                RuleError::reject_if(plan.has_local_cost && (incident_has_cost(&data.description)
                    || DescribedCost::read(&theme,&data.description).is_some()),
                    "本地费用不能重复原包已声明的费用")?;
                RuleError::reject_if(plan.fixed.is_some() && !data.item_id.is_empty(),"本地奖励不能替换原包配置的物品")?;
                if plan.next.is_some() {
                    let native=detail.dict_record("Choices",choice).and_then(|row|row.nonempty_str("NextSceneId"));
                    // A probabilistic native choice can specify its success destination;
                    // the other declared outcomes must not be collapsed into that one.
                    RuleError::reject_if(!action.branches() || native.is_some_and(|fixed|!script.includes_destination(fixed)),
                        "固定原包后继不接受本地随机分支")?;
                }
                Ok::<_,RuleError>(plan)
            }).transpose()?
    } else { None };
    // Native explicit destinations are not overridden by synthetic defaults.
    let authored_chance = scripted.as_ref().and_then(|script|script.next.clone()).or(authored_chance);
    if let Some(next) = &authored_chance {
        data.next_scene.clone_from(next);
    }
    let quiet_room = if let Some(grid) = rules.grid {
        grid.prepare_quiet_room(pkg, scene, &mut data, pick("quiet-room") as i64, choice)?
    } else {
        false
    };
    RuleError::reject_if(
        theme == Topic::Rogue5.id() && scene::garden_hp_copper_exchange(&data),
        "筹谋缺少原包通宝交换候选及续幕，未扣除目标生命值",
    )?;
    let grid_quest = theme == Topic::Rogue6.id() && event_type == "SCENE"
        && matches!(choice, "choice_ro6_task1_3" | "choice_ro6_task1_4" | "choice_ro6_task2_3" | "choice_ro6_task2_4");
    if !rules.show_choice(state, pkg, &detail, &current, choice, now, true)
        || (!grid_quest && !scene::scene_choice_available_id_native(pkg, &current, &player, &detail, choice))
    {
        return Err(RuleError::bad_request("该场景选项的持有条件未满足"));
    }
    // Capture the menu the player actually accepted before a dedicated continuation
    // can replace it. A later failed validation rolls this receipt back with the choice.
    if event_type == "SCENE" {
        super::ending_details::note_scene_choice(state, pkg, &current, scene, choice, now)?;
    }
    let agent_box = if let Some(coin) = rules.coin {
        match coin.before_choice(
            state, pkg, &detail, &current, &player, scene, &event, &mut data, pos,
            pick("copper-branch"), payoff("copper-draw"),
        )? {
            coin::CoinPrompt::Completed => return Ok(SelectChoiceOutcome::default()),
            coin::CoinPrompt::Continue(continuation) => continuation,
            coin::CoinPrompt::Draw(draw) => {
                let mut current = current;
                let mut player = player;
                let mut push_messages = Vec::new();
                let cost = DescribedCost::read(&theme, &data.description);
                apply_choice_cost(
                    cost, state, pkg, &theme, &mut current, &mut player, &data, pick("payment") as i64, shown_costs, &mut push_messages,
                    &mut ChoiceCostReceipt::default(),
                )?;
                replace_choice_at(&mut player, pos, draw);
                state.save_part(RunSection::Player, player)?;
                return Ok(SelectChoiceOutcome { push_messages, ..Default::default() });
            }
            coin::CoinPrompt::Gild { event, all } => {
                let mut player = player;
                replace_choice_at(&mut player, pos, event);
                state.save_part(RunSection::Player, player)?;
                coin.after_gild_prompt(state, pkg, now, all)?;
                return Ok(SelectChoiceOutcome::default());
            }
        }
    } else {
        None
    };
    if grid_quest {
        let mut current = current;
        let mut player = player;
        let mut pushes = super::portal::grid_quest_choice(pkg, &mut current, &player, choice)?
            .or_bad_request("原包没有该剧情的前往或标记规则")?;
        let mut pending = PendingQueue::from_player(&player);
        let consumed = pending.consume_kind(&event_index, EventKind::Scene);
        RuleError::internal_if(consumed.is_none(), "黑流树海剧情事件缺失")?;
        if pending.is_empty() { exploration::complete_visit(state, &current, &player)?; }
        player["state"] = json!(if pending.is_empty() { "WAIT_MOVE" } else { "PENDING" });
        pending.install(&mut player);
        if let Some(grid) = rules.grid {
            // After the last AP has already been spent on entering this tile,
            // removing the scene can unlock the ordinary chase/return tail.
            grid.after_action(state, pkg, now, &mut current, &mut player, &mut pushes)?;
        }
        state.save_part(RunSection::Player, player)?;
        state.save_present(&current, &[RunSection::Map, RunSection::Inventory, RunSection::Module])?;
        return Ok(SelectChoiceOutcome { items: Vec::new(), push_messages: pushes });
    }
    if let Some(grid) = rules.grid.filter(|grid| grid.resolves_story(choice)) {
        let mut current = current;
        let mut player = player;
        let mut change = grid.resolve_story(
            state, pkg, &detail, &mut current, &mut player, now, &data, projected.first_reward_id(),
            scene, &event_index, payoff("grid-selection"),
        )?;
        let mut pending = PendingQueue::from_player(&player);
        pending.position(&event_index).or_internal("黑流树海场景事件缺失")?;
        grid.project_followup(state, pkg, &detail, &current, &mut change.events, now, true);
        let spliced = pending.splice(&event_index, change.events);
        debug_assert!(spliced);
        if pending.is_empty() { exploration::complete_visit(state, &current, &player)?; }
        player["state"] = json!(if pending.is_empty() { "WAIT_MOVE" } else { "PENDING" });
        pending.install(&mut player);
        let after = grid.after_action(state, pkg, now, &mut current, &mut player, &mut change.pushes)?;
        state.save_part(RunSection::Player, player)?;
        state.save_part(RunSection::Inventory, current["inventory"].take())?;
        state.save_part(RunSection::Module, current["module"].take())?;
        if after || change.map_changed {
            state.save_part(RunSection::Map, current["map"].take())?;
        }
        return Ok(SelectChoiceOutcome { items: Vec::new(), push_messages: change.pushes });
    }
    let described_cost = DescribedCost::read(&theme, &data.description);
    let vision_choice_fee = routes::vision_choice_allows(pkg, &theme, &current, choice).is_some()
        && incident_has_cost(&data.description);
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
    if grid_payment {
        let source_zone = player["cursor"].field_i64("zone").or_bad_request("黑潭入口缺少来源区域")?;
        super::portal::require_new_portal_layout(state, pkg, source_zone)?;
    }
    if grid_entry {
        let paid_scene = choice.strip_suffix("_4")
            .and_then(|id| id.strip_prefix("choice_"))
            .map(|stem| format!("scene_{stem}_1"));
        RuleError::reject_if(paid_scene.as_deref() != scene["id"].as_str(), "请先消耗加工品再进入黑潭")?;
    }
    let rogue_2_teleport =
        data.ty == CHOICE_TELEPORT && theme == "rogue_2" && choice == "choice_ro2_teleport_3";
    if theme == "rogue_2" && choice == "choice_ro2_teleport_1" {
        super::portal::require_rogue_2_layout(state, pkg, &current, &player)?;
    }
    RuleError::reject_if(rogue_2_teleport && scene["id"].as_str() != Some("scene_ro2_teleport_1"), "请先消耗钥匙再进入绀碧摇篮")?;
    let sky_entry = data.ty == CHOICE_TELEPORT
        && theme == "rogue_5"
        && super::portal::sky_entry_supported(choice);
    let is_portal = portal_target.is_some()
        || hidden_target.is_some()
        || sky_entry
        || rogue_2_teleport
        || grid_target.is_some();
    if matches!(data.ty, CHOICE_TELEPORT | CHOICE_JUMP | CHOICE_JUMP_PROB) && !is_portal {
        return Err(RuleError::bad_request(
            "该选项需要特殊区域地图，目前无法进入",
        ));
    }
    let portal_generated = if let Some((zone_id, zone_index)) = &portal_target {
        let zone_key = zone_index.to_string();
        let existing = current["map"]["zones"].get(&zone_key);
        if let Some(zone) = existing {
            RuleError::reject_if(zone.field_str("id") != Some(zone_id.as_str())
                || !zone.field_object("nodes").is_some_and(|nodes| !nodes.is_empty()),
                "已存传送区域与目标不符，未重建")?;
            None
        } else {
            let source = player["cursor"].field_i64("zone").or_bad_request("传送缺少来源层")?;
            super::map::custom_floor_config(state, pkg, &theme, source, "萨米传送地图")?;
            let portal_seed = root.derive(random::RngDomain::MapTopology, &[&theme, &visit, "portal", zone_id]);
            Some(
                crate::rlv2::map::generate_rogue_3_portal_zone(&crate::rlv2::catalog::loaded(pkg)?.columns,
                    &detail,
                    zone_id,
                    *zone_index,
                    portal_seed,
                    pool_config.as_ref(),
                )
                .or_bad_request("该传送入口对应的特殊区域布局尚未取证")?,
            )
        }
    } else {
        None
    };
    let rogue_4_wish_all = theme == Topic::Rogue4.id() && routes::unconditional_wish(choice);
    let is_wish = matches!(data.ty, CHOICE_WISH | CHOICE_WISH_ALL) && !rogue_4_wish_all;
    let dequantization = routes::choice_dequantization(pkg, &theme, &current, &event_type, &event_index, choice);
    let mut cost_receipt = ChoiceCostReceipt::default();
    let mut current = current;
    let mut player = player;
    if let Some(script) = scripted.as_ref() {
        let gold=player["property"]["gold"].i64_or_zero();
        let hp=player["property"]["hp"]["current"].i64_or_zero();
        let hope=super::economy::available_hope(&player);
        script.price.pay_parts(&mut player,&mut current)?;
        cost_receipt.paid_gold=gold.saturating_sub(player["property"]["gold"].i64_or_zero());
        cost_receipt.paid_hp=hp.saturating_sub(player["property"]["hp"]["current"].i64_or_zero());
        let hope_paid=hope.saturating_sub(super::economy::available_hope(&player));
        cost_receipt.paid_gold_or_hope=cost_receipt.paid_gold>0 || hope_paid>0;
        note_gold_payment(state,pkg,&current,&mut player,&theme,cost_receipt.paid_gold)?;
        if theme=="rogue_5" && cost_receipt.paid_hp>0 { run_counter_add(state,&["hpSpent"],cost_receipt.paid_hp); }
        if theme=="rogue_1" && hope_paid>0 { run_counter_add(state,&["hopeSpent"],hope_paid); }
    }
    let mission_before = if theme == "rogue_2" {
        routes::accept_commission(&detail, &mut player, scene, choice)?;
        routes::commission_resource(&player, &current)
    } else { None };
    let inventory_before = current.get("inventory").cloned();
    let map_before = current.get("map").cloned();
    let module_before = current.get("module").cloned();
    let rogue_6_duel_stage = if theme == "rogue_6"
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
        && cursor_node(&current).is_some_and(|cursor| cursor.node["type"] == 262_144);
    if grid_scene && !duel_scene {
        super::portal::resolve_scene_node(&mut current);
    }
    let troop_before = current.get("troop").cloned();
    let buff_before = current.get("buff").cloned();
    let late_troop_before = rules.finish.old_troop_for_tail(&current);
    let mut items: Vec<Value> = Vec::new();
    let mut push_messages = Vec::new();
    let mut dice_rewards: Vec<Value> = Vec::new();
    let mut additional_rewards = projected.into_rewards();
    if safe_house.is_some() {
        // All six reward amounts are fixed; do not award a legacy preview on
        // top of the actual native choice.
        additional_rewards.clear();
    }
    if rewards::dual_recruit_choice(&theme, &data) {
        RuleError::reject_if(!rewards::valid_dual_recruit_offer(pkg, &detail, &theme, &additional_rewards),
            "原包未给出本次双职业招募候选，未扣除资源")?;
    }
    let royal_choice = theme == Topic::Rogue2.id() && rolls::royal_choice(choice);
    let story_dice = theme == Topic::Rogue2.id() && rolls::is_story_dice_choice(choice);
    if story_dice {
        // These proposals were not authenticated against an outcome-specific pool.
        additional_rewards.clear();
    }
    let royal_preview = if royal_choice { std::mem::take(&mut additional_rewards) } else { Vec::new() };
    if theme == Topic::Rogue4.id() && rewards::grants_story_reward(choice) {
        additional_rewards.clear();
    }
    let rogue_1_node = if theme == "rogue_1" {
        cursor_node(&current).and_then(|cursor| cursor.node["type"].as_i64()).unwrap_or(0)
    } else {
        0
    };
    let carnival = (rogue_1_node == 128 && routes::carnival_active(state, &current))
        .then(|| player["property"].clone());
    let divine_applied = theme == "rogue_5" && coin::resolve_trial(
        state, pkg, &detail, &mut current, &mut player, choice, now,
        payoff("divine"), &mut push_messages,
    )?;
    if divine_applied {
        additional_rewards.clear();
    }
    if is_wish {
        if theme == Topic::Rogue2.id() {
            // The native menu's branches each promise the one item already
            // shown. A missing preview does not authorize a replacement pool.
            let has_item = matches!(additional_rewards.as_slice(), [item]
                if item["count"].as_i64() == Some(1) && item["id"].as_str()
                    .and_then(|id| content::roguelike_item_type(pkg, &detail, id))
                    .as_deref() == Some("RELIC"));
            RuleError::reject_if(!has_item, "得偿所愿选项缺少已展示的收藏品")?;
        }
        dice_rewards = std::mem::take(&mut additional_rewards);
    } else {
        if let Some(relic) = routes::story_relic_cost(choice) {
            routes::consume_story_relic(state, &mut current, relic)?;
            if theme == Topic::Rogue3.id() {
                routes::sync_vision_cap(&mut current, pkg);
            }
        } else if let Some(cost) = scene::authored_idea_cost(&data).filter(|_| theme == Topic::Rogue4.id()) {
            let item = scene::authored_idea_id(&detail).or_bad_request("原包未确认该选项所需构想")?;
            super::rogue_4_mechanics::consume_item(&mut current, item, cost)?;
        } else if theme == "rogue_5" && choice == "choice_ro5_market_32" {
            let cost = scene::garden_instrument_cost(&data).or_bad_request("原包未确认追忆仪的生命上限费用")?;
            pay_choice_resource(&mut player, &mut current, SpendKind::HpMax { clamp: true }, cost, "目标生命上限不足")?;
        } else if theme == "rogue_5" && routes::garden_pacify_fee(&data).is_some() {
            routes::apply_garden_pacification(state, pkg, &mut current, &mut player,
                scene["id"].as_str().unwrap_or_default(), &data)?;
        } else if !divine_applied && !(theme == "rogue_5" && choice == "choice_ro5_market_39")
            && (authored_chance.is_some() || event_type == "GAME_INIT_SUPPORT" || rogue_1_node == 128
            || (is_incident && (theme == "rogue_1" || incident_has_cost(&data.description)))
            || vision_choice_fee
            || (choice.starts_with("choice_ro4_ent3_") && incident_has_cost(&data.description))
            || (theme == "rogue_2" && event_type == "SCENE" &&
                (tagged_loss(&data.description).is_some() || choice == "choice_ro2_5_1"))
            || (theme == "rogue_2"
                && (choice == "choice_ro2_teleport_1"
                    || scene["id"].as_str().is_some_and(routes::is_archive_story)))
            || is_portal
            || (theme == Topic::Rogue3.id()
                && (choice.starts_with("choice_ro3_ex2_") || data.description.contains("坍缩值")))
            || (theme == "rogue_5" && matches!(choice, "choice_ro5_bosslokk_4" | "choice_ro5_heaven3_1"))
            || (theme == "rogue_6" && (data.description.contains("零件箱容量")
                || matches!(choice, "choice_ro6_final1_8" | "choice_ro6_final1_10"))))
        {
            if grid_payment {
                push_messages.extend(scrap::pay_scene_instances(
                    pkg, &mut current, scrap::Kind::Move, 1, pick("payment") as i64, None, shown_costs,
                )?);
            } else if !grid_entry
                && !routes::archive_choice_cost(state, pkg, &mut current, &mut player, choice)?
                && !routes::uses_idea_instead(choice) && !(rogue_1_node == 128 && routes::theater_act(&current) == 13) {
                apply_choice_cost(
                    described_cost, state, pkg, &theme, &mut current, &mut player, &data, pick("payment") as i64, shown_costs,
                    &mut push_messages, &mut cost_receipt,
                )?;
            }
            if theme == "rogue_2" {
                let before = current["player"]["property"]["hp"]["current"].i64_or_zero();
                let after = player["property"]["hp"]["current"].as_i64().unwrap_or(before);
                routes::record_archive_hp_loss(state, before.saturating_sub(after));
                if scene["id"].as_str().is_some_and(|id| id.starts_with("scene_ro2_ent1_")) {
                    if let Some(next) = routes::printer_followup(state, choice, &event_index, now)? {
                        data.next_scene = next.to_owned();
                    }
                }
            }
        }
        if let Some(before) = carnival {
            routes::carnival_record_payment(state, &current, &before, &player["property"])?;
        }
        if theme == Topic::Rogue1.id() && event_type == "SCENE" && cost_receipt.paid_gold > 0 {
            if let Some(scene_id) = scene["id"].as_str() {
                super::ending_details::note_paid_choice(
                    state, pkg, &current, scene_id, choice, cost_receipt.paid_gold,
                )?;
            }
        }
        let redeemed = theme == Topic::Rogue1.id()
            && routes::carnival_redeem(state, pkg, &detail, &current, &mut player, choice)?;
        if theme == Topic::Rogue5.id() && cost_receipt.paid_hp > 0 {
            routes::record_copper_hp_cost(pkg, &mut current, cost_receipt.paid_hp);
        }
        let trade_failed = trade_failed(choice, &data.description, pick("trade") as i64, choice)?;
        if trade_failed || redeemed {
            additional_rewards.clear();
        }
        let previewed_rewards = !additional_rewards.is_empty();
        let mut deterministic_items = if divine_applied || trade_failed || redeemed || royal_choice || story_dice {
            Vec::new()
        } else if let Some(rewards) = safe_house
            .or_else(|| scripted.as_ref().and_then(|rule|rule.fixed.clone()))
            .or_else(|| rewards::encounter_fixed_rewards(choice))
            .or_else(|| rewards::exchange_reward(state, &detail, &current, choice, now, payoff("exchange")))
        {
            rewards
        } else if let Some(rewards) = coin::story_rewards(choice) {
            additional_rewards.clear();
            rewards
        } else if previewed_rewards && data.item_id.is_empty() {
            Vec::new()
        } else {
            choice_deterministic_items(
                state, pkg, &current, &player, &theme, &detail, &data, choice, previewed_rewards, now,
                payoff("grant"),
                pool_config.as_ref(),
            )?
        };
        if let Some(script) = scripted.as_ref().filter(|_|!trade_failed) {
            for (id,count) in &script.bonus { add_choice_reward(&mut deterministic_items,id.clone(),*count); }
        }
        if theme == "rogue_2" {
            rewards::add_commission_rewards(state, pkg, &detail, &current, choice, now, &mut deterministic_items);
            if !previewed_rewards {
                if let Some(relic) = rewards::encounter_relic(choice, payoff("reward") as i64, choice) {
                    deterministic_items.retain(|(id, _)| !id.starts_with("rogue_2_relic_"));
                    add_choice_reward(&mut deterministic_items, relic.into(), 1);
                }
            }
        }
        if theme == "rogue_5" {
            if data.item_id == "rogue_5_feature_rest_levelcharlimit" {
                deterministic_items.clear();
                add_inventory_relic(&mut current, &data.item_id, now);
            }
            if let Some((item, count)) = coin::sky_entry_ap(&detail, &data.item_id) {
                // 基础烛火同时出现在描述与一次性入口效果中，以内容包效果的数量为准。
                deterministic_items.retain(|(id, _)| id != &data.item_id && id != &item);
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
            let no_exit_scrap = grid::exit_scrap_disabled(pkg, &current);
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
                    if let Some(item) = grid::rare_room_vehicle(pkg, &detail, payoff("vehicle") as i64, choice) {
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
                            payoff("scrap") as i64,
                            &format!("{choice}|{n}"),
                        ) {
                            add_choice_reward(&mut deterministic_items, item, 1);
                        }
                    }
                }
            }
        }
        if theme == "rogue_1" && !redeemed {
            rewards::theater_rewards(
                &detail, &mut current, rogue_1_node, &mut deterministic_items, &mut additional_rewards, payoff("theater-rest"),
            );
        }
        if theme == Topic::Rogue5.id() && choice == "choice_ro5_spband_43"
            && data.ty == 4 && data.item_id == "rogue_5_relic_spband_1"
        {
            let ap = pkg.rogue_module(Topic::Rogue5.id()).and_then(|module| module.table("Sky"))
                .and_then(|sky| sky.table("ModuleConsts")).and_then(|row| row.nonempty_str("SkyApItemId"))
                .or_bad_request("原包缺少岁兽残识烛火资源")?;
            // The feature owns its one-time entry bonuses. Its descriptive
            // 6 refers to candles on entry, not six copies/a direct payment.
            deterministic_items.retain(|(id, _)| id != ap && id != &data.item_id);
            additional_rewards.retain(|item| item.field_str("id").is_none_or(|id| id != ap && id != data.item_id));
            deterministic_items.push((data.item_id.clone(), 1));
        }
        let random_support = deterministic_items.is_empty()
            && event_type == "GAME_INIT_SUPPORT" && data.func_icon.ends_with("_unknown");
        if random_support {
            // 内容包未提供开局支援的随机收藏品池。
            let pool = rules.relics.pool(
                state, pkg, &detail, &current, &theme, "relic", now, rewards::PoolPhase::Support,
            )?;
            if !pool.is_empty() {
                let mut rng = SeededRng::new(payoff("support"));
                let pick = rng_below(&mut rng, pool.len());
                deterministic_items.push((pool[pick.min(pool.len() - 1)].clone(), 1));
            }
        }
        push_messages.extend(ChoiceGrants {
            fixed: deterministic_items,
            previewed: additional_rewards,
            random_support,
        }.apply(state, pkg, &theme, &detail, &mut player, &mut current, now, &mut items)?);
    }
    if theme == Topic::Rogue5.id() && event_type == "SCENE" {
        if let Some(scene_id) = scene["id"].as_str() {
            super::rogue_5::combat::record_choice_layers(pkg, &mut current, scene_id, choice);
        }
    }
    let mut map_changed = rules.story.apply(routes::AfterSelection {
        state, pkg, detail: &detail, current: &mut current, player: &mut player,
        choice: &data, now, finale_scene: rogue_1_route, pushes: &mut push_messages,
    })?;
    if let Some(dequantization) = dequantization {
        dequantization.finish(
            state, pkg, &mut current, &mut player, cost_receipt.paid_gold_or_hope,
            cost_receipt.collapse_growth_already_rewarded,
        );
    }
    let mut next_state = "WAIT_MOVE";
    let mut events: Vec<Value> = Vec::new();
    let mut relic_exchange = None;
    let choice_dice_group = group_for_choice(pkg, &theme, choice);
    RuleError::reject_if((royal_choice || story_dice) && choice_dice_group.is_none(), "原包缺少本次场景骰规则")?;
    let mut exchange = rules.exchange.plan(flow::ExchangeRequest {
        state, pkg, detail: &detail, current: &current, player: &player, event: &event, row: &data,
    })?;
    match data.ty {
        CHOICE_USE_STASHED_TICKET if rules.barriers.stash => {
            if choice == "choice_ro6_rest_7" {
                let unlocked = super::development::run_unlocked(state);
                RuleError::reject_if(native_growth::amount(pkg, "rogue_6", unlocked.as_ref(), Growth::StashAtRest, None) == 0, "尚未解锁安全角落的留存券招募")?;
            }
            let count = recruit::stashed_ticket_count(&current);
            RuleError::reject_if(count == 0, "没有可用的留存招募券")?;
            let seq = next_event_index(state)?;
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "USE_STASHED_TICKET",
                "content": {"useStashedTicket": {
                    "count": if rules.coin.is_some() { 1 } else { count },
                    "recruitCostAdd": if rules.coin.is_some() { -2 } else { 0 }
                }},
            }));
            events.push(continuation.publish(state, &current, &player, &data.next_scene, seq + 1)?);
            set_event_seq(state, seq + 2)?;
            next_state = "PENDING";
        }
        _ if exchange.is_some() => {
            match exchange.take().expect("planned exchange action") {
                flow::ExchangeAction::Append(event) => {
                    events.push(event);
                    next_state = "PENDING";
                }
                flow::ExchangeAction::PrefixWhileKeepingScene(event) => {
                    relic_exchange = Some(event);
                    next_state = "PENDING";
                }
                flow::ExchangeAction::Finish => {
                    if PendingQueue::view(&player).iter()
                        .any(|event| event.field_str("index") != Some(event_index.as_str()))
                    {
                        next_state = "PENDING";
                    }
                }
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
            events.push(continuation.publish(state, &current, &player, &data.next_scene, seq)?);
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        CHOICE_TELEPORT if is_portal => {
            if let Some((_, zone_index)) = portal_target.as_ref() {
                let new_map = portal_generated.is_some();
                if let Some((generated, truth)) = portal_generated {
                    let mut map = current
                        .get("map")
                        .cloned()
                        .unwrap_or_else(|| json!({ "zones": {} }));
                    merge_generated_zones(&mut map, &generated);
                    current["map"] = map;
                    crate::ext::ext_set(state, &["rlv2", "truth", &zone_index.to_string()], truth)?;
                    map_changed = true;
                }
                if player["cursor"]["zone"].as_i64() != Some(*zone_index) {
                    push_messages.extend(routes::enter_omen_portal(
                        state, pkg, &detail, &mut current, &mut player, &zone_index.to_string(), new_map, now,
                    )?);
                }
                player["cursor"] = json!({ "zone": zone_index, "position": null });
            } else if let Some(target) = hidden_target.as_deref() {
                if let Some(CursorNode { index, zone, .. }) = cursor_node(&current) {
                    push_messages.extend(routes::era_node_leave(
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
            } else if rogue_2_teleport {
                let map_seed = root.derive(random::RngDomain::MapTopology, &[&theme, &visit, "teleport", choice]);
                super::portal::enter_rogue_2(state, pkg, &detail, &mut current, &mut player, map_seed)?;
                let sanity = current["module"]["san"]["sanity"].as_i64()
                    .unwrap_or(100);
                let base = sancheck_group(pkg, &theme, sanity)
                    .unwrap_or_else(|| "rogue_2_dicegroup_1".to_string());
                let mode = current["game"]["mode"].str_or_empty();
                let group = if mode == "CHALLENGE" {
                    challenge_group(&current, &base).unwrap_or(base)
                } else {
                    base
                };
                let reroll_count = if free_reroll_available(
                    pkg, routes::archive_development(state).as_ref(),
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
                    "content": dice_event_content(pkg, &theme, crate::rlv2::random::RunRandom::next(state, crate::rlv2::random::RngDomain::Dice, &["zone", &group])?, &current, &detail, &group, true, reroll_count, Vec::new(), pool_config.as_ref()),
                }));
                set_event_seq(state, seq + 1)?;
                next_state = "PENDING";
                map_changed = true;
            }
            if !rogue_2_teleport {
                next_state = "WAIT_MOVE";
            }
        }
        CHOICE_LEAVE | CHOICE_ZONE_END if data.func_icon != "battle" => {
            // 官方 89 份 selectChoice：层推进发生在当前节点位于本层最后一列时；
            // leaveShop 复用同一 helper，避免两套层末判断漂移。
            if quiet_room {
                push_messages.extend(grid::grant_encounter_effect(
                    state, pkg, &detail, &mut current, &mut player, "rogue_6_next_weather_2", 1, now, &event_index,
                )?);
            }
            let left_trial = trial_failed || matches!(choice, "choice_ro5_bosslokk_5" | "choice_ro5_lokksp_2")
                || (choice.starts_with("choice_ro5_lokk") && data.description.contains("不消耗烛火"));
            if left_trial && super::portal::leave_sky_trial(state, &mut player)? {
                next_state = "WAIT_MOVE";
            } else if !super::portal::is_sky_zone(
                &current, player["cursor"]["zone"].i64_or_zero(),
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
            coin::finalize_roster(state, pkg, &mut current, choice)?;
            let seq = next_event_index(state)?;
            events.push(continuation.publish(state, &current, &player, &data.next_scene, seq)?);
            set_event_seq(state, seq + 1)?;
            next_state = "PENDING";
        }
        CHOICE_EXPEDITION | CHOICE_EXPEDITION_ALL | CHOICE_EXPEDITION_RETURN_ALL => {
            let (kind, cost) = if theme == "rogue_5" && data.ty == CHOICE_EXPEDITION {
                coin::expedition_from_choice(choice).or_bad_request("未知的界园派遣选项")?
            } else if choice == "choice_ro6_scout_3" {
                ("ENDING_RELIC", 0)
            } else {
                ("NORMAL", 0)
            };
            let seq = next_event_index(state)?;
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "EXPEDITION",
                "content": {
                    "expedition": {
                        "type": kind,
                        "priceId": if cost > 0 { "rogue_5_hp" } else { "" },
                        "cost": cost,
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
        CHOICE_WISH | CHOICE_WISH_ALL if !rogue_4_wish_all => {
            let group = choice_dice_group
                .clone()
                .unwrap_or_else(|| "rogue_2_dicegroup_8".to_string());
            let seq = next_event_index(state)?;
            let mut dice = dice_event_content(
                    pkg,
                    &theme,
                    crate::rlv2::random::RunRandom::next(state, crate::rlv2::random::RngDomain::Dice, &["wish", &group])?,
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
                let roll = result["diceRoll"].i64_or_zero();
                let rewards = rolls::wish_rewards(state, pkg, &detail, &current, &dice_rewards, roll, now, &id);
                result["reward"] = json!(rewards);
                crate::ext::ext_set(state, &["rlv2", "run", "wish", &id], json!(dice_rewards))?;
            }
            if theme == "rogue_2" && dice["dice"]["result"]["diceRoll"].as_i64() == Some(1)
                && native_growth::run(state, pkg, "rogue_2", Growth::WishReroll) > 0
            {
                let count = super::dice::projected_reroll_count(pkg, &theme, &dice["dice"]["result"], 1, false);
                dice["dice"]["rerollCount"] = json!(count);
            }
            events.push(json!({
                "index": format!("e_{seq}"),
                "type": "DICE",
                "content": dice,
            }));
            events.push(continuation.publish(state, &current, &player,
                &data.next_scene,
                seq + 1,
            )?);
            set_event_seq(state, seq + 2)?;
            next_state = "PENDING";
        }
        _ => {
            let terminal_battle = theme == Topic::Rogue4.id() && choice == "choice_ro4_end3_1";
            let duel_stage = if theme == Topic::Rogue4.id() {
                routes::badge_duel(choice)
            } else {
                rogue_6_duel_stage
            };
            let rogue_5_stage = if theme == "rogue_5" {
                coin::trial_battle(choice, chance, choice)
                    .or(coin::trial_choice_stage(pkg, choice, &current, chance, choice)?)
            } else {
                None
            };
            let rogue_3_stage = routes::omen_battle(choice)
                .map(str::to_owned)
                .or_else(|| routes::exchange_battle(&detail, choice, chance));
            let event_stage = match choice {
                "choice_ro2_liar2_3" => Some("ro2_ev_1"),
                "choice_ro2_san1_4" => Some("ro2_ev_2"),
                "choice_ro4_ent3_7" => Some("ro4_e_t_2"),
                _ => None,
            };
            if (data.func_icon == "battle" || duel_stage.is_some() || rogue_5_stage.is_some() || terminal_battle || event_stage.is_some() || rogue_3_stage.is_some())
                && data.next_scene.is_empty()
            {
                if let Some(stage) = rogue_3_stage {
                    RuleError::internal_if(!stage_exists(&detail, &stage), "萨米遭遇战关卡不在内容包中")?;
                    let CursorNode { zone_key: zone, index: node, .. } = cursor_node(&current)
                        .or_bad_request("萨米遭遇战缺少节点")?;
                    current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                    map_changed = true;
                }
                if terminal_battle {
                    let CursorNode { zone_key: zone, index: node, .. } = cursor_node(&current)
                        .filter(|cursor| current["map"]["zones"][&cursor.zone_key]["id"] == routes::TERMINAL_RESCUE_ZONE)
                        .or_bad_request("当前不在败北断章")?;
                    let stage = routes::TERMINAL_RESCUE_STAGE;
                    RuleError::internal_if(!stage_exists(&detail, stage), "败北断章关卡不在内容包中")?;
                    current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                    map_changed = true;
                }
                if let Some(stage) = rogue_5_stage.as_deref().or(event_stage) {
                    RuleError::internal_if(!stage_exists(&detail, stage), "遭遇战关卡不在内容包中")?;
                    let CursorNode { zone_key: zone, index: node, .. } = cursor_node(&current)
                        .or_bad_request("遭遇战节点位置缺失")?;
                    current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                    map_changed = true;
                }
                if let Some(stage) = duel_stage {
                    let CursorNode { zone_key: zone, index: node, node: map_node, .. } = cursor_node(&current)
                        .filter(|cursor| cursor.node["type"].as_i64() == Some(262_144))
                        .or_bad_request("当前不在狭路相逢节点")?;
                    if map_node["stage"].as_str() != Some(stage) {
                        current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                        map_changed = true;
                    }
                }
                if let Some(stage) = (theme == "rogue_1")
                    .then(|| routes::route_battle(pkg,&detail,choice,chance,choice))
                    .transpose()?.flatten()
                {
                    let CursorNode { zone_key: zone, index: node, .. } = cursor_node(&current)
                        .filter(|cursor| cursor.node["type"].as_i64() == Some(32))
                        .or_bad_request("当前不在傀影事件节点")?;
                    RuleError::internal_if(!stage_exists(&detail, &stage), "傀影事件关卡不在内容包中")?;
                    current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                    map_changed = true;
                } else if (is_incident || theme == "rogue_6")
                    && !coin::requires_battle(choice)
                    && rogue_5_stage.is_none()
                {
                    // 黑流树海的场景使用 e_N 编号，是否位于不期而遇节点由游标确定。
                    if let (Some(stage), Some(CursorNode { zone_key: zone, index: node, .. })) = (
                        incident_battle_stage(&detail, &theme, choice, &data.description),
                        cursor_node(&current)
                            .filter(|cursor| is_incident || cursor.node["type"].as_i64() == Some(32)),
                    ) {
                        current["map"]["zones"][&zone]["nodes"][&node]["stage"] = json!(stage);
                        map_changed = true;
                    }
                }
                let seq = next_event_index(state)?;
                if theme == "rogue_6" && choice == "choice_ro6_normal2_2" {
                    let stage=routes::route_battle(pkg,&detail,choice,chance,choice)?
                        .or_bad_request("当前狩猎事件没有可用关卡")?;
                    let event = grid::queue_marked_hunt(state, &mut current, &detail, &stage, seq)?;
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
                    pkg, &theme, crate::rlv2::random::RunRandom::next(state, crate::rlv2::random::RngDomain::Dice, &["scene", choice, &group])?, &current, &detail, &group, false, 0,
                    Vec::new(), pool_config.as_ref(),
                );
                let knight_dice = choice == "choice_ro2_bossa1_2";
                let royal_scene = if royal_choice {
                    Some(rolls::royal_roll(
                        state, pkg, &detail, &current, choice, &format!("e_{seq}"),
                        &mut dice["dice"]["result"], &royal_preview, &data.next_scene,
                        now, pool_config.as_ref(),
                    )?)
                } else {
                    None
                };
                let story_scene = rolls::story_dice_route(
                    state, pkg, &detail, choice, &format!("e_{seq}"), &mut dice["dice"]["result"],
                )?;
                let next_scene = if let Some(scene) = royal_scene.as_deref().or(story_scene.as_deref()) {
                    scene
                } else if knight_dice {
                    if dice["dice"]["result"]["diceEventId"].as_str()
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
                events.push(continuation.publish(state, &current, &player,
                    next_scene,
                    seq + 1,
                )?);
                set_event_seq(state, seq + 2)?;
                next_state = "PENDING";
            } else if !data.next_scene.is_empty()
                && !(theme == "rogue_6"
                    && data.func_icon == "leave"
                    && (choice.starts_with("choice_ro6_evacuate")
                        || choice.starts_with("choice_ro6_sacrifice")))
            {
                let seq = next_event_index(state)?;
                events.push(continuation.publish(state, &current, &player,
                    &data.next_scene,
                    seq,
                )?);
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
            player["cursor"]["zone"].i64_or_zero(),
        ) && current["module"]["gridZone"]["stepRemain"].as_i64()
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
        if theme != "rogue_2" {
            crate::ext::ext_set(state, &["rlv2", "run", "initial", "support"], json!(choice))?;
        }
        next_state = "INIT";
    }
    // 发奖可能在 pending 头部插入 RECRUIT（gain_recruit_ticket），按事件 index 精确移除旧场景。
    let mut pending = PendingQueue::from_player(&player);
    if let Some(exchange) = relic_exchange {
        if pending.front().and_then(|event| event.field_str("index")) != Some(event_index.as_str()) {
            return Err(RuleError::bad_request("请先处理当前事件"));
        }
        // PC 2.7.91 保留场景时才会处理队首的交换待办。
        pending.prepend(exchange);
    } else {
        let _ = pending.consume(&event_index);
    }
    if let Some(grid) = rules.grid {
        grid.project_followup(state, pkg, &detail, &current, &mut events, now, false);
    }
    if rules.scene == SceneStyle::Commission {
        routes::project_commission_followups(state, pkg, &current, &mut player, mission_before, &mut events, pick("follow-up"));
    }
    if let Some(coin) = rules.coin {
        coin.project_followups(state, pkg, &detail, &current, &player, &data, &mut events, pool_config.as_ref(), agent_box)?;
    }
    if rules.scene == SceneStyle::BadgeRest {
        routes::project_badge_followups(state, &current, &mut events);
    }
    if rules.finish.implicit_exit {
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
    for event in &mut events {
        if let Some(scene) = event.pointer_mut("/content/scene") {
            super::scene::ensure_exit(scene);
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
        let zone = player["cursor"]["zone"].i64_or_zero();
        if super::portal::is_sky_zone(&current, zone)
            && !(data.ty == CHOICE_LEAVE
                && (choice == "choice_ro5_bosslokk_5" || data.description.contains("不消耗烛火")))
        {
            let advance = if sky_entry {
                Some(advance_after_sky_entry(state, pkg, now, &detail, &mut current, &mut player, &event_index)?)
            } else if trial_failed {
                sky_return_if_exhausted(state, pkg, now, &detail, &mut current, &mut player, &event_index)?
            } else {
                Some(advance_after_node_leave(state, pkg, now, &theme, &detail, &mut current, &mut player, &event_index)?)
            };
            if let Some(advance) = advance {
                map_changed |= advance.map_changed;
                next_state = advance.next_state;
                pending.extend(advance.events);
                push_messages.extend(advance.pushes);
            }
        }
    }
    if rules.finish.tail_holds_move && next_state == "WAIT_MOVE" && !pending.is_empty() {
        next_state = "PENDING";
    }
    player["state"] = json!(next_state);
    pending.install(&mut player);
    if let Some(grid) = rules.grid {
        map_changed |= grid.after_action(state, pkg, now, &mut current, &mut player, &mut push_messages)?;
    }
    map_changed |= rules.finish.before_player_save(
        state, pkg, &current, &mut player, map_before.as_ref(), troop_before.as_ref(),
    )?;
    state.save_part(RunSection::Player, player)?;
    if map_changed {
        state.save_present(&current, &[RunSection::Map])?;
    }
    state.save_changed(&current, RunSection::Inventory, &inventory_before)?;
    if current.get("module") != module_before.as_ref() {
        rules.finish.before_module_save(state, pkg, &current, now)?;
        scrap::removal_delta(state, &current)?;
        state.save_present(&current, &[RunSection::Module])?;
    }
    // Read back the assembled candidate, so fog sees this option's paid vision,
    // committed cursor and map. These updates are one RunTxn, not a later visit.
    if let Some(mut refreshed) = state.get(&["rlv2", "current"]) {
        refresh_cursor_fog(state, pkg, &mut refreshed)?;
        state.save_present(&refreshed, &[RunSection::Map])?;
    }
    state.save_changed(&current, RunSection::Buff, &buff_before)?;
    if let Some(before) = late_troop_before {
        if current["troop"] != before {
            state.save_part(RunSection::Troop, &current["troop"])?;
        }
    }
    Ok(SelectChoiceOutcome {
        items,
        push_messages,
    })
}

pub(in crate::rlv2) mod policy;
pub(in crate::rlv2) mod coin;
pub(in crate::rlv2) mod story;
