use crate::choice::cursor_node;
use dtnext_rules_core::prelude::*;

pub(crate) fn pool(
    state: &mut PlayerState, detail: &Record<'_>, current: &Value, theme: &str, kind: &str,
) -> Vec<String> {
    match (theme, kind) {
        ("rogue_6", "relic") => crate::rogue_6_relics::random_pool(state, detail, current),
        (_, "relic") => crate::archive::relics::pool(state, detail, current, theme),
        _ => crate::scene::item_pool(detail, theme, kind),
    }
}

pub(crate) fn project_item(pkg: &Package, theme: &str, current: &Value, item: &mut Value) {
    if let Some(variant) = item["id"].as_str()
        .and_then(|id| crate::rogue_6_difficulty::relic_variant(pkg, current, id))
    {
        item["id"] = json!(variant);
    }
    if theme == crate::rogue_3_story::THEME {
        if let (Some(cursor), Some(id), Some(count)) =
            (cursor_node(current), item["id"].as_str(), item["count"].as_i64())
        {
            item["count"] = json!(crate::rogue_3_totem::scale_node_reward(pkg, cursor.node, id, count));
        }
    }
}

pub(crate) fn dual_recruit_choice(theme: &str, row: &crate::scene::ChoiceRow) -> bool {
    matches!((theme, row.id.as_str()),
        ("rogue_1", "choice_recruit1_1" | "choice_recruit2_1")
        | ("rogue_2", "choice_ro2_recruit1_1" | "choice_ro2_recruit2_1" | "choice_ro2_8_7")
        | ("rogue_3", "choice_ro3_rec1_1")
        | ("rogue_4", "choice_ro4_rec1_1"))
        && row.ty == 5 && row.func_icon == "recruit" && row.item_id.is_empty()
        && row.description.contains("招募一名干员（从随机2个职业中选择）")
}

pub(crate) fn valid_dual_recruit_offer(
    detail: &Record<'_>, theme: &str, rewards: &[Value],
) -> bool {
    let [reward] = rewards else { return false; };
    let Some(id) = reward["id"].as_str() else { return false; };
    let Some(suffix) = id.strip_prefix(theme).and_then(|s| s.strip_prefix("_recruit_ticket_double_")) else {
        return false;
    };
    let Some(ticket) = detail.dict_record("RecruitTickets", id) else { return false; };
    let Some(item) = detail.dict_record("Items", id) else { return false; };
    matches!(suffix, "1" | "2" | "3" | "4")
        && reward.get("count").is_none_or(|n| n.as_i64() == Some(1))
        && reward.get("type").is_none_or(|kind| kind == "ITEM")
        && crate::content::item_type_name(&item) == Some("RECRUIT_TICKET")
        && ticket.list("ProfessionList").is_some_and(|professions| {
            professions.len() == 2
                && professions.i64(0).zip(professions.i64(1)).is_some_and(|(a, b)| a != b)
        })
        && item.str("Usage")
            .is_some_and(|copy| copy.starts_with("招募一个") && copy.ends_with("干员") && copy.contains('或'))
}

/// These compound choices describe one recruitment in addition to the resource
/// in DisplayData. The original ticket catalogue confirms the exact subtype.
pub(crate) fn authored_compound_recruit(
    detail: &Record<'_>, row: &crate::scene::ChoiceRow,
) -> RuleResult<Option<&'static str>> {
    let (phrase, ticket, usage) = match row.id.as_str() {
        "choice_ro3_rec2_3" | "choice_ro3_month7_3" =>
            ("招募任意一名干员", "rogue_3_recruit_ticket_all", "招募一个任意干员"),
        "choice_ro3_month7_4" =>
            ("部分干员直接就是已进阶的状态", "rogue_3_recruit_ticket_all_discount", "部分干员招募时直接就是已进阶的状态"),
        "choice_ro6_hire1_1" =>
            ("招募1名直升的5星及以下先锋或近卫干员", "rogue_6_recruit_ticket_5star_double_1_vip", "5星及以下的先锋或近卫干员"),
        "choice_ro6_hire1_4" =>
            ("招募1名直升的5星及以下重装或辅助干员", "rogue_6_recruit_ticket_5star_double_2_vip", "5星及以下的重装或辅助干员"),
        "choice_ro6_hire1_5" =>
            ("招募1名直升的5星及以下医疗或狙击干员", "rogue_6_recruit_ticket_5star_double_3_vip", "5星及以下的医疗或狙击干员"),
        "choice_ro6_hire1_6" =>
            ("招募1名直升的5星及以下术师或特种干员", "rogue_6_recruit_ticket_5star_double_4_vip", "5星及以下的术师或特种干员"),
        _ => return Ok(None),
    };
    RuleError::reject_if(!row.description.contains(phrase)
        || detail.dict_record("RecruitTickets", ticket).is_none()
        || !detail.dict_record("Items", ticket).and_then(|item| item.str("Usage"))
            .is_some_and(|text| text.contains(usage)),
        "原包无法确认这一选项的招募奖励")?;
    Ok(Some(ticket))
}

pub(crate) fn encounter_relic(
    state: &mut PlayerState, current: &Value, choice: &str, event: &str,
) -> Option<&'static str> {
    let (key, pool) = match choice {
        "choice_1_1" => ("playwright", ["rogue_1_relic_m01", "rogue_1_relic_m02"]),
        "choice_2_1" => ("dancer", ["rogue_1_relic_m08", "rogue_1_relic_m09"]),
        "choice_ro2_1_1" => ("tidewatcher", ["rogue_2_relic_fight_38", "rogue_2_relic_fight_39"]),
        "choice_ro2_2_1" => ("singer", ["rogue_2_relic_fight_43", "rogue_2_relic_fight_44"]),
        _ => return None,
    };
    let mut rng = crate::SeededRng::new(crate::random::keyed(state, current, key, event));
    Some(pool[crate::rng_below(&mut rng, pool.len())])
}

pub(crate) use crate::rogue_2_commission::reward_items as add_commission_rewards;
pub(crate) use crate::rogue_1_battle::scene_rewards as theater_rewards;
pub(crate) use crate::rogue_4_story::handles_reward as grants_story_reward;
pub(crate) use crate::rogue_4_upgrade::rest_reward as badge_rest_reward;
pub(crate) use crate::rogue_3_story::choice_rewards as encounter_fixed_rewards;
pub(crate) use crate::rogue_3_exchange::reward as exchange_reward;
