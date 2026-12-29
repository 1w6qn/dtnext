use super::*;

pub(super) fn tagged_loss(description: &str) -> Option<(&str, &str)> {
    // 选项可先写持有条件再写消耗，后面的获得条款不能参与扣费类型判定。
    let clause = description.split_once("消耗<@").map_or(description, |(_, tail)| tail);
    let (token, tail) = clause.split_once("lose>")?.1.split_once("</>")?;
    Some((token.trim(), tail.split(['，', '。', '；', '<', '\n']).next()?.trim()))
}

pub(super) fn incident_has_cost(description: &str) -> bool {
    // “失去”也用于专属剧情物品，其转移由对应主题结算。
    description.contains("消耗<@")
        || description.contains("消耗随机<@")
        || description.contains("种下<@")
        || (description.contains("失去<@")
            && tagged_loss(description).is_some_and(|(_, resource)| !resource.is_empty()))
}

pub(super) fn trade_failed(state: &mut PlayerState, current: &Value, choice: &str, description: &str, event: &str) -> RuleResult<bool> {
    if !matches!(choice, "choice_ro2_trade4_2" | "choice_ro2_trade4_3") {
        return Ok(false);
    }
    let percent = description.split_once("%</>概率获得")
        .and_then(|(prefix, _)| prefix.rsplit_once("lose>"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
        .filter(|value| *value <= 100).or_internal("交易选项缺少有效的获奖概率")?;
    let mut rng = SeededRng::new(crate::random::keyed(state, current, "trade", &format!("{event}|{choice}")));
    Ok(rng_below(&mut rng, 100) >= percent)
}

#[derive(Clone, Copy)]
pub(super) struct DescribedCost<'a> {
    loss: &'a str,
    pub(super) resource: &'a str,
}

impl<'a> DescribedCost<'a> {
    pub(super) fn read(theme: &str, description: &'a str) -> Option<Self> {
        let (loss, resource) = tagged_loss(description).or_else(|| {
            (theme == "rogue_2" && description.contains("消耗所有源石锭")).then_some(("所有", "源石锭"))
        })?;
        Some(Self { loss, resource })
    }
}

#[derive(Default)]
pub(super) struct ChoiceCostReceipt {
    pub(super) paid_gold_or_hope: bool,
    pub(super) paid_gold: i64,
    pub(super) paid_hp: i64,
    pub(super) collapse_growth_already_rewarded: bool,
}

pub(super) fn apply_choice_cost(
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
            let seed = crate::random::draw(state, current, "rogue_6.consume", &choice.id)?;
            pushes.extend(scrap::consume_by_kind(pkg, current, kind, amount.max(1) as usize, Some(seed))?);
            return Ok(());
        }
    }
    if theme == "rogue_5" {
        let tail = resource;
        let zone = player["cursor"]["zone"].i64_or_zero();
        let sky = crate::portal::is_sky_zone(current, zone);
        if tail.starts_with("烛火") && crate::portal::change_sky_ap(current, player, -amount)? {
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
            crate::monthly::note_gold_spent(state, pkg, &current["game"], paid)?;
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
            (crate::scene::available_hope(player) + 1) / 2
        } else {
            amount
        };
        let reduce_max = resource.contains("及等量上限");
        pay_choice_resource(player, current, SpendKind::Hope { reduce_max }, amount, "希望不足")?;
        receipt.paid_gold_or_hope |= amount > 0;
        return Ok(());
    }
    if resource.contains("掷骰次数") {
        let hooks = selection::for_theme(theme).dice;
        let before = current["module"]["dice"]["count"].i64_or_zero();
        pay_choice_resource(player, current, SpendKind::Reroll, amount.max(1), "模块资源不足")?;
        if hooks.track_archive() {
            let paid = before.saturating_sub(current["module"]["dice"]["count"].i64_or_zero());
            crate::monthly::note_item_use(state, pkg, &current["game"], "DICE_POINT", paid)?;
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
pub(super) fn pay_choice_resource(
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
