use dtnext_rules_core::prelude::*;

use super::super::GOLD;
use super::Outcome;

pub(super) fn check(
    pkg: &Package,
    module: &Record<'_>,
    event: &str,
    family: &str,
    choice: u16,
    outcome: &mut Outcome,
) -> RuleResult {
    let row = module
        .dict_record("CopperDivineData", event)
        .or_bad_request("原包缺少此次投钱检定结果")?;
    let kind = row
        .i64("DivineType")
        .and_then(|number| pkg.enum_name("enum__Torappu_RoguelikeCopperDivineType", number));
    let result = row
        .i64("ResultType")
        .and_then(|number| pkg.enum_name("enum__Torappu_RoguelikeCopperDivineResultType", number));
    let group = row
        .nonempty_str("GroupId")
        .and_then(|key| key.strip_prefix("rogue_5_coppergame_"))
        .and_then(|number| number.parse::<u16>().ok())
        .filter(|&number| number > 0);
    RuleError::reject_if(
        row.str("EventId") != Some(event)
            || kind != Some("EVENT")
            || !matches!(result, Some("GOOD" | "BAD" | "NORMAL"))
            || group.is_none(),
        "原包投钱检定的结果身份或类别不一致",
    )?;

    // 仅 trash 的结果文案描述即时奖励，其他场景由后续选项发放。
    let Some(tier) = family
        .strip_prefix("trash")
        .and_then(|name| name.parse::<u16>().ok())
    else {
        return Ok(());
    };
    let expected_group = 34 + 2 * tier + (choice - 3);
    RuleError::reject_if(
        group != Some(expected_group) || !matches!(result, Some("GOOD" | "BAD")),
        "原包投钱检定的即时奖励组不一致",
    )?;
    let text = row
        .nonempty_str("ShowDesc")
        .or_bad_request("原包缺少投钱即时奖励说明")?;
    match text {
        "可以招募随机2个职业的干员" => outcome.tickets = 2,
        "可以招募一名随机职业的干员" => outcome.tickets = 1,
        _ => resource(text, outcome)?,
    }
    Ok(())
}

fn resource(text: &str, outcome: &mut Outcome) -> RuleResult {
    let effect = text
        .strip_prefix("获得了")
        .or_bad_request("原包投钱即时奖励无法确认")?;
    let (count, suffix) = effect.split_at(
        effect
            .find(|c: char| !c.is_ascii_digit())
            .or_bad_request("原包投钱即时奖励缺少资源")?,
    );
    let count = count
        .parse::<i64>()
        .ok()
        .filter(|&count| count > 0)
        .or_bad_request("原包投钱即时奖励数量无效")?;
    match suffix {
        "个随机收藏品" => {
            outcome.relics =
                usize::try_from(count).map_err(|_| RuleError::bad_request("收藏品数量超出范围"))?
        }
        "个随机通宝" => {
            outcome.coins =
                usize::try_from(count).map_err(|_| RuleError::bad_request("通宝数量超出范围"))?
        }
        "源石锭" => outcome.item(GOLD, count),
        "目标生命值上限" => outcome.item("rogue_5_hpmax", count),
        "目标生命值" => outcome.item("rogue_5_hp", count),
        "护盾" => outcome.item("rogue_5_shield", count),
        _ => return Err(RuleError::bad_request("原包投钱即时奖励资源无法确认")),
    }
    Ok(())
}
