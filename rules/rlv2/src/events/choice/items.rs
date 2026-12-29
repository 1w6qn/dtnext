use super::*;

pub(crate) fn description_get_count(description: &str) -> i64 {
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

pub(super) fn description_get_effects(description: &str) -> Vec<(String, String)> {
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

pub(super) fn add_choice_reward(rewards: &mut Vec<(String, i64)>, id: String, count: i64) {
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
pub(super) fn choice_deterministic_items(
    state: &mut PlayerState,
    current: &Value,
    player: &Value,
    theme: &str,
    detail: &Record<'_>,
    choice: &ChoiceRow,
    choice_id: &str,
    previewed: bool,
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
    let pool = rewards::pool(state, detail, current, theme, kind);
    if pool.is_empty() {
        return Ok(rewards);
    }
    let mut rng = SeededRng::new(crate::random::draw(state, current, "choice-reward", choice_id)?);
    let count = if kind == "relic" {
        crate::scene::relic_reward_count(&choice.description)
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
pub(super) struct ChoiceGrants {
    pub(super) fixed: Vec<(String, i64)>,
    pub(super) previewed: Vec<Value>,
    pub(super) random_support: bool,
}

impl ChoiceGrants {
    pub(super) fn apply(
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
