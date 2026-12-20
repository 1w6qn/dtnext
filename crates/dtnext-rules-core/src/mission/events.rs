use super::*;
use crate::squad::SquadSlot;

pub enum MissionEvent<'a> {
    SquadChanged(&'a [Option<SquadSlot>]),
    SanitySpent(i64),
    RecruitmentAccelerated,
    RecruitmentFinished { now: i64, periodic_pending: bool },
}

impl MissionEvent<'_> {
    pub fn dispatch(self, state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
        match self {
            Self::SquadChanged(slots) => MissionExecutor::new(state, pkg)
                .apply(MissionTemplate::SquadFormation, |state, meta| {
                    squad_formation_matches(state, pkg, slots, meta)
                        .then_some(ProgressUpdate::Increment(1))
                }),
            Self::SanitySpent(amount) => add_progress(state, pkg, MissionTemplate::CostAp, amount),
            Self::RecruitmentAccelerated => {
                add_progress_branch(state, pkg, MissionTemplate::BoostNormalGacha, "0", 1)
            }
            Self::RecruitmentFinished { now, periodic_pending } => {
                let touched = if periodic_pending { progress_recruit(state, pkg, true)? } else { 0 };
                on_act3d0_recruit_finished(state, pkg, now)?;
                on_collection_recruit_finished(state, pkg, now)?;
                Ok(touched)
            }
        }
    }
}

/// 潜能门槛使用界面等级，存档索引从零开始。
pub fn on_boost_potential(
    state: &mut PlayerState,
    pkg: &Package,
    target_rank: i64,
) -> Result<usize, RuleError> {
    let attained_potential = target_rank.saturating_add(1);
    add_progress_where(state, pkg, MissionTemplate::BoostPotential, 1, &|meta| {
        param_at(meta, 0) == "1" && attained_potential >= int_or(param_at(meta, 2), 1)
    })
}

pub fn on_squad_formation(
    state: &mut PlayerState,
    pkg: &Package,
    slots: &[Option<SquadSlot>],
) -> Result<usize, RuleError> {
    MissionEvent::SquadChanged(slots).dispatch(state, pkg)
}

pub(super) fn squad_formation_matches(
    state: &mut PlayerState,
    pkg: &Package,
    slots: &[Option<SquadSlot>],
    meta: &MissionDef,
) -> bool {
    if param_at(meta, 0) != "0" {
        return false;
    }
    let professions = slots
        .iter()
        .flatten()
        .filter_map(|slot| slot_profession(state, pkg, slot))
        .collect::<std::collections::BTreeSet<_>>();
    param_at(meta, 1).split('#').all(|required| professions.contains(required))
}

fn slot_profession(state: &mut PlayerState, pkg: &Package, slot: &SquadSlot) -> Option<String> {
    use crate::character::{char_profession, template_unlocked, CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER};

    let inst = slot.char_inst_id.to_string();
    let base = state.get_str(&["troop", "chars", &inst, "charId"])?;
    // 编队未指定形态时使用基础职业，不跟随干员详情页的 currentTmpl。
    let selected = slot.current_tmpl.as_deref().filter(|id| !id.is_empty()).unwrap_or(&base);
    if selected != base {
        let ids = pkg.record(CHAR_PATCH_TABLE, PATCH_INFOS_CONTAINER, &base)?.list("TmplIds")?;
        if !(0..ids.len()).any(|i| ids.str(i) == Some(selected))
            || !state.contains(&["troop", "chars", &inst, "tmpl", selected])
            || !template_unlocked(state, pkg, selected)
        {
            return None;
        }
    }
    char_profession(pkg, selected)
}

pub fn on_change_squad_name(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, MissionTemplate::ChangeSquadName, "0", 1)
}

pub fn on_edit_business_card(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, MissionTemplate::EditBusinessCard, "0", 1)
}

pub fn on_set_building_assist(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, MissionTemplate::SetBuildingAssist, "0", 1)
}

pub fn on_send_clue(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    Ok(add_progress_branch(state, pkg, MissionTemplate::SendClue, "0", 1)?
        + advance_collection_branch(state, pkg, now, "SendClue", "0", 1)?)
}

pub fn on_visit_building(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, MissionTemplate::VisitBuilding, "0", 1)
}

pub fn on_recover_char_base_ap(
    state: &mut PlayerState,
    pkg: &Package,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    add_progress_branch(state, pkg, MissionTemplate::RecoverCharBaseAp, "0", count)
}

pub fn add_progress_branch(
    state: &mut PlayerState,
    pkg: &Package,
    template: MissionTemplate,
    branch: &str,
    delta: i64,
) -> Result<usize, RuleError> {
    add_progress_where(state, pkg, template, delta, &|meta| {
        param_at(meta, 0) == branch
    })
}

pub fn advance_collection_branch(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    template: &str,
    branch: &str,
    delta: i64,
) -> Result<usize, RuleError> {
    collection::advance(state, pkg, now, template, delta, |params| {
        params.first().is_some_and(|param| param == branch)
    })
}

/// 新手任务要求「使用公开招募」；日周常要求「完成」，停止招募不会推进。
pub fn on_recruit_start(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    progress_recruit(state, pkg, false)
}

fn progress_recruit(
    state: &mut PlayerState,
    pkg: &Package,
    periodic: bool,
) -> Result<usize, RuleError> {
    add_progress_where(state, pkg, MissionTemplate::NormalGacha, 1, &|meta| {
        param_at(meta, 0) == "0"
            && matches!(meta.ty.as_str(), "DAILY" | WEEKLY_MISSION_TYPE) == periodic
    })
}

pub fn on_shop_purchase(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    shop_type: &str,
    social_point: i64,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    match shop_type {
        "LS" | "HS" | "ES" => {
            touched += add_progress_branch(state, pkg, MissionTemplate::BuyShopItem, "0", 1)?;
        }
        "SOCIAL" => {
            touched += add_progress_branch(state, pkg, MissionTemplate::BuyShopItem, "1", 1)?;
            if social_point > 0 {
                touched += add_progress_branch(state, pkg, MissionTemplate::BuyShopItem, "3", social_point)?;
                touched += advance_collection_branch(state, pkg, now, "BuyShopItem", "3", social_point)?;
            }
        }
        _ => {}
    }
    Ok(touched)
}

pub fn diy_comfort_value(state: &mut PlayerState, meta: &MissionDef) -> i64 {
    if meta.param.len() < 2 {
        return -1;
    }
    let room_comfort_threshold = match param_at(meta, 0) {
        "0" => {
            let threshold = int_or(param_at(meta, 2), 0);
            if threshold <= 0 {
                return -1;
            }
            Some(threshold)
        }
        "1" => None,
        _ => return -1,
    };
    let mut value: i64 = 0;
    for slot in state
        .object_keys(&["building", "roomSlots"])
        .unwrap_or_default()
    {
        if state
            .get_str(&["building", "roomSlots", &slot, "roomId"])
            .as_deref()
            != Some("DORMITORY")
            || state.get_i64(&["building", "roomSlots", &slot, "state"]) != Some(2)
            || state
                .get_i64(&["building", "roomSlots", &slot, "level"])
                .unwrap_or(0)
                < 1
        {
            continue;
        }
        let Some(comfort) = state.get_i64(&["building", "rooms", "DORMITORY", &slot, "comfort"])
        else {
            continue;
        };
        let comfort = comfort.max(0);
        value = value.saturating_add(match room_comfort_threshold {
            Some(threshold) => i64::from(comfort >= threshold),
            None => comfort,
        });
    }
    value
}

/// 同一宿舍可反复保存，进度须按已建成宿舍的快照计算。
pub fn on_diy_comfort(
    state: &mut PlayerState,
    pkg: &Package,
    _comfort: i64,
) -> Result<usize, RuleError> {
    MissionExecutor::new(state, pkg).apply(MissionTemplate::DiyComfort, |state, meta| {
        Some(ProgressUpdate::Maximum(diy_comfort_value(state, meta)))
    })
}

pub fn on_manufacture_settle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    gained: &[(String, i64)],
    total: i64,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    if total > 0 {
        touched += add_progress_branch(state, pkg, MissionTemplate::ManufactureItem, "1", total)?;
    }
    for (item_id, count) in gained {
        if *count <= 0 {
            continue;
        }
        let wanted = item_id.as_str();
        touched += add_progress_where(
            state,
            pkg,
            MissionTemplate::ManufactureItem,
            *count,
            &|meta| match param_at(meta, 0) {
                "0" => param_at(meta, 2) == wanted,
                "2" => param_at(meta, 2).split('#').any(|value| value == wanted),
                _ => false,
            },
        )?;
        touched += collection::advance(state, pkg, now, "ManufactureItem", *count, |params| {
            params.first().is_some_and(|branch| branch == "0")
                && params.get(2).is_some_and(|item| item == wanted)
        })?;
    }
    Ok(touched)
}

pub fn on_delivery_order(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    delivery_item_id: &str,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    let mut touched = add_progress_where(state, pkg, MissionTemplate::DeliveryOrder, count, &|meta| {
        param_at(meta, 0) == "0" && param_at(meta, 2) == delivery_item_id
    })?;
    touched += add_progress_branch(state, pkg, MissionTemplate::DeliveryOrder, "1", count)?;
    touched += advance_collection_branch(state, pkg, now, "DeliveryOrder", "1", count)?;
    Ok(touched)
}

pub fn on_workshop_synthesis(
    state: &mut PlayerState,
    pkg: &Package,
    item_id: &str,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    add_progress_where(state, pkg, MissionTemplate::WorkshopSynthesis, count, &|meta| {
        param_at(meta, 0) == "0" && param_at(meta, 2) == item_id
    })
}

pub fn on_upgrade_skill(
    state: &mut PlayerState,
    pkg: &Package,
    target_level: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, MissionTemplate::UpgradeSkill, "0", 1)?;
    if target_level <= 0 {
        return Ok(touched);
    }
    touched += MissionExecutor::new(state, pkg).apply(MissionTemplate::UpgradeSkill, |_, meta| {
        (param_at(meta, 0) == "1").then_some(ProgressUpdate::Level(target_level))
    })?;
    Ok(touched)
}

pub fn on_receive_social_point(
    state: &mut PlayerState,
    pkg: &Package,
    points: i64,
) -> Result<usize, RuleError> {
    if points <= 0 {
        return Ok(0);
    }
    let mut touched = add_progress_branch(state, pkg, MissionTemplate::ReceiveSocialPoint, "0", points)?;
    touched += add_progress_branch(state, pkg, MissionTemplate::ReceiveSocialPoint, "1", 1)?;
    Ok(touched)
}

pub fn on_gain_intimacy(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    Ok(add_progress_branch(state, pkg, MissionTemplate::GainIntimacy, "0", count)?
        + advance_collection_branch(state, pkg, now, "GainIntimacy", "0", count)?)
}

pub fn on_upgrade_specialization(
    state: &mut PlayerState,
    pkg: &Package,
    level: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, MissionTemplate::UpgradeSpecialization, "0", 1)?;
    if level > 0 {
        touched += add_progress_where(state, pkg, MissionTemplate::UpgradeSpecialization, 1, &|meta| {
            param_at(meta, 0) == "1" && level >= int_or(param_at(meta, 1), 1)
        })?;
    }
    Ok(touched)
}

pub fn on_accelerate_order(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress(state, pkg, MissionTemplate::AccelerateOrder, 1)
}

pub fn on_start_info_share(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    Ok(add_progress(state, pkg, MissionTemplate::StartInfoShare, 1)?
        + advance_collection_branch(state, pkg, now, "StartInfoShare", "1", 1)?)
}

pub fn on_workshop_ex_bonus(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress(state, pkg, MissionTemplate::WorkshopExBonus, 1)
}

pub fn on_complete_break_reward(
    state: &mut PlayerState,
    pkg: &Package,
) -> Result<usize, RuleError> {
    add_progress(state, pkg, MissionTemplate::CompleteBreakReward, 1)
}

pub fn on_act3d0_draw(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "Act3d0Gacha", count, &|_| true)?;
    Ok(())
}

fn on_act3d0_recruit_finished(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "NormalGacha", 1, &|meta| {
        param_at(meta, 0) == "0" && param_at(meta, 1) == "-1"
    })?;
    Ok(())
}

fn on_collection_recruit_finished(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    collection::advance(state, pkg, now, "NormalGacha", 1, |params| {
        params.first().is_some_and(|branch| branch == "0")
            && params.get(1).is_some_and(|tag| tag == "-1")
    })?;
    Ok(())
}

pub fn on_collection_dorm_entry(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<usize, RuleError> {
    advance_collection_branch(state, pkg, now, "RecoverCharBaseAp", "0", count)
}

pub fn on_collection_char_training(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    gold: i64,
    exp: i64,
) -> Result<(), RuleError> {
    advance_collection_branch(state, pkg, now, "CostGoldPlus", "0", gold)?;
    advance_collection_branch(state, pkg, now, "UpgradeChar", "2", exp)?;
    Ok(())
}

pub fn on_act3d0_obsidian_gain(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "Act3d0GainPoint", count, &|_| true)?;
    Ok(())
}
