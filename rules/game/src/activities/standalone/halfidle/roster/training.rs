use super::recruit::spend_balance;
use super::*;

fn tier(rarity: i64) -> String {
    format!("TIER_{}", rarity + 1)
}

fn phase_key(phase: i64) -> String {
    format!("PHASE_{phase}")
}

struct RankCap {
    level: i64,
    skill: i64,
}

fn rank_cap(content: &Content<'_>, rank: i64, phase: i64) -> Option<RankCap> {
    let tier = content.detail.dict_record("CharMaxRankData", &tier(rank))?;
    let cap = tier.dict_record("MaxRankData", &phase_key(phase))?;
    Some(RankCap {
        level: cap.i64("MaxLevel")?,
        skill: cap.i64("MaxSkillRank")?,
    })
}

pub(in super::super) fn battle_level_cap(
    package: &Package,
    content: &Content<'_>,
    operator: &Operator,
) -> Option<i64> {
    let rank = char_rarity(package, &operator.char_id)?;
    Some(rank_cap(content, rank, operator.evolve_phase)?.level)
}

fn accumulated(
    list: Option<List<'_>>,
    level_field: &str,
    total_field: &str,
    level: i64,
) -> RuleResult<i64> {
    rows(list)
        .find(|row| row.i64(level_field) == Some(level))
        .and_then(|row| row.i64(total_field))
        .ok_or_else(|| {
            RuleError::internal(format!("次生预案缺少 {level_field} {level} 的培训消耗配置"))
        })
}

struct TrainingDiscount {
    phase: Option<i64>,
    skill: i64,
}

impl TrainingDiscount {
    fn for_operator(content: &Content<'_>, owned: Option<&Value>, mobile: bool) -> RuleResult<Self> {
        if mobile {
            return Ok(Self {
                phase: Some(content.constants.require_i64("MaxEvolvePhase")?),
                skill: content.constants.require_i64("NpcMaxDiscountSkillLevel")?,
            });
        }
        let Some(owned) = owned else {
            return Ok(Self {
                phase: None,
                skill: 0,
            });
        };
        let max_spec = std::iter::once(owned)
            .chain(
                owned.field_object("tmpl")
                    .into_iter()
                    .flat_map(|templates| templates.values()),
            )
            .filter_map(|profile| profile.field_array("skills"))
            .flatten()
            .filter_map(|skill| skill.field_i64("specializeLevel"))
            .max()
            .unwrap_or(0)
            .clamp(0, 3);
        let main_skill = owned.field_i64("mainSkillLvl")
            .unwrap_or(0);
        let minimum = content.constants.require_i64("DefaultMaxDiscountSkillLevel")?;
        Ok(Self {
            phase: Some(
                owned.field_i64("evolvePhase")
                    .unwrap_or(0),
            ),
            skill: (main_skill.saturating_add(max_spec)).max(minimum),
        })
    }
}

fn discounted_cost(content: &Content<'_>, full: i64, eligible: i64) -> RuleResult<i64> {
    if eligible <= 0 {
        return Ok(full);
    }
    let ratio = content
        .constants
        .list("Discount")
        .and_then(|ratio| Some((ratio.i64(0)?, ratio.i64(1)?)))
        .filter(|(numerator, denominator)| {
            *denominator > 0 && (0..=*denominator).contains(numerator)
        }).or_internal("次生预案缺少培训折扣配置")?;
    Ok(full - eligible + eligible * ratio.0 / ratio.1)
}

fn level_cost(
    content: &Content<'_>,
    operator: &Operator,
    dest: i64,
    discount: &TrainingDiscount,
) -> RuleResult<i64> {
    let phase = content.detail.dict_record("CharRankData", &phase_key(operator.evolve_phase))
        .or_internal("次生预案缺少等级培训表")?;
    let list = phase.list("ExpData");
    // 等级档表示从该级升到下一级，最高等级本身没有经验档。
    let total_to = |level| {
        if level == 1 {
            Ok(0)
        } else {
            accumulated(list, "Level", "AccumulatedExp", level - 1)
        }
    };
    let full = total_to(dest)? - total_to(operator.level)?;
    let eligible = if discount
        .phase
        .is_some_and(|phase| phase >= operator.evolve_phase)
    {
        full
    } else {
        0
    };
    discounted_cost(content, full, eligible)
}

fn skill_cost(
    content: &Content<'_>,
    operator: &Operator,
    rank: i64,
    dest: i64,
    discount: &TrainingDiscount,
) -> RuleResult<i64> {
    let tier = content.detail.dict_record("CharSkillRankData", &tier(rank))
        .or_internal("次生预案缺少技能培训表")?;
    let list = tier.list("SkillRankData");
    let total_to = |level| {
        if level <= 1 {
            Ok(0)
        } else {
            accumulated(list, "SkillLevel", "AccumulatedCost", level)
        }
    };
    let current = total_to(operator.skill_lvl)?;
    let full = total_to(dest)? - current;
    let eligible = (total_to(dest.min(discount.skill))? - current).max(0);
    discounted_cost(content, full, eligible)
}

fn evolve_row<'a>(
    content: &Content<'a>,
    rank: i64,
    profession: &str,
    phase: i64,
) -> Option<Record<'a>> {
    let tier = content.detail.dict_record("CharEvolveData", &tier(rank))?;
    let profession = tier.dict_record("ProfessionEvolveData", profession)?;
    profession.dict_record("EvolveData", &phase_key(phase))
}

fn evolve(
    progress: &mut Progress,
    content: &Content<'_>,
    character: Record<'_>,
    rank: i64,
    cap: RankCap,
    operator: &mut Operator,
    dest: i64,
    discount: &TrainingDiscount,
) -> RuleResult<Value> {
    if operator.evolve_phase.checked_add(1) != Some(dest)
        || rank_cap(content, rank, dest).is_none()
        || operator.level != cap.level
    {
        return Err(RuleError::bad_request("干员尚未满足本次精英化条件"));
    }
    let profession = character.enum_name("Profession", dtnext_data::enums::PROFESSION_CATEGORY)
        .or_internal("次生预案缺少干员职业配置")?;
    let row = evolve_row(content, rank, profession, dest).or_internal("次生预案缺少精英化消耗配置")?;
    let item = row.str("ItemId").or_internal("次生预案缺少精英化道具配置")?;
    let full = row.i64("ItemCount").or_internal("次生预案缺少精英化道具数量配置")?;
    let eligible = if discount.phase.is_some_and(|phase| phase >= dest) {
        full
    } else {
        0
    };
    let cost = discounted_cost(content, full, eligible)?;
    let balance = spend_balance(&progress.inventory, item, cost)?;
    let rebate = row.str("RebateItemId").zip(row.i64("RebateItemCount"));
    let rebate_change = rebate
        .map(|(id, count)| {
            let stock = if id == item {
                balance
            } else {
                progress.inventory.get(id).copied().unwrap_or(0)
            };
            let balance = stock.checked_add(count).or_internal("次生预案精英化奖励数量超限")?;
            Ok::<_, RuleError>((id, balance))
        })
        .transpose()?;
    progress.inventory.insert(item.to_owned(), balance);
    if let Some((item, balance)) = rebate_change {
        progress.inventory.insert(item.to_owned(), balance);
    }
    operator.evolve_phase = dest;
    operator.level = 1;
    Ok(json!({
        "charId": operator.char_id,
        "currentEvolvePhase": dest,
        "item": rebate.map(|(item, count)| json!({"itemId": item, "count": count})),
    }))
}

pub(in super::super) fn upgrade(
    progress: &mut Progress,
    content: &Content<'_>,
    player: &mut PlayerState,
    package: &Package,
    char_id: &str,
    dest: i64,
    kind: Upgrade,
) -> RuleResult<Value> {
    let owned = owned(player);
    let (key, mut operator) = progress
        .troop
        .chars
        .iter()
        .find(|(_, operator)| {
            operator.char_id == char_id && can_deploy(&owned, progress, operator)
        }).map(|(key, operator)| (key.clone(), operator.clone())).or_bad_request("干员尚未加入战备")?;
    let character =
        package.character(char_id).or_internal("次生预案缺少干员配置")?;
    let rank = character_rarity(&character).or_internal("次生预案缺少干员稀有度配置")?;
    let cap = rank_cap(content, rank, operator.evolve_phase).or_internal("次生预案缺少干员培训上限配置")?;
    let profile = owned.get(char_id).and_then(|inst| player.get(&["troop", "chars", inst]));
    let discount = TrainingDiscount::for_operator(
        content,
        profile.as_ref(),
        progress.troop.npc.iter().any(|id| id == char_id),
    )?;
    let (item_field, cost) = match kind {
        Upgrade::Level => {
            RuleError::reject_if(dest <= operator.level || dest > cap.level, "次生预案目标培训等级无效")?;
            let cost = level_cost(content, &operator, dest, &discount)?;
            operator.level = dest;
            ("LevelExpItemId", cost)
        }
        Upgrade::Skill => {
            RuleError::reject_if(dest <= operator.skill_lvl.max(1) || dest > cap.skill, "次生预案目标技能等级无效")?;
            let cost = skill_cost(content, &operator, rank, dest, &discount)?;
            operator.skill_lvl = dest;
            ("SkillExpItemId", cost)
        }
        Upgrade::Evolve => {
            let response = evolve(
                progress,
                content,
                character,
                rank,
                cap,
                &mut operator,
                dest,
                &discount,
            )?;
            progress.troop.chars.insert(key, operator);
            return Ok(response);
        }
    };
    let item = content
        .constants
        .str(item_field).or_internal("次生预案缺少培训道具配置")?;
    let balance = spend_balance(&progress.inventory, item, cost)?;
    progress.inventory.insert(item.to_owned(), balance);
    progress.troop.chars.insert(key, operator);
    Ok(json!({"charId": char_id, "currentLvl": dest}))
}
