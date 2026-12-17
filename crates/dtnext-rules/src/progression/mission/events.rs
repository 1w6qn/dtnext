//! 养成、社交、招募与基建事件对任务进度的影响。

use super::*;

/// 事件：提升干员潜能（`BoostPotential` 分支 1 的门槛使用界面等级，非存档零基索引）。
pub fn on_boost_potential(
    state: &mut PlayerState,
    pkg: &Package,
    target_rank: i64,
) -> Result<usize, RuleError> {
    let attained_potential = target_rank.saturating_add(1);
    add_progress_where(state, pkg, "BoostPotential", 1, &|meta| {
        param_at(meta, 0) == "1" && attained_potential >= int_or(param_at(meta, 2), 1)
    })
}

/// 事件：保存编队（`SquadFormation` 分支 0，每次 +1）。
pub fn on_squad_formation(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "SquadFormation", "0", 1)
}

/// 事件：编队改名（`ChangeSquadName` 分支 0，每次 +1）。
pub fn on_change_squad_name(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "ChangeSquadName", "0", 1)
}

/// 事件：编辑名片（`EditBusinessCard` 分支 0，每次 +1）。
pub fn on_edit_business_card(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "EditBusinessCard", "0", 1)
}

/// 分支 1 要求同时设置 Param[1] 名助战，按已达到的栏位数回算，不累计提交次数。
pub fn on_set_assist_char_list(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    let index = mission_refresh_index(pkg);
    let mut touched = 0;
    for bucket in state.object_keys(&["mission", "missions"]).unwrap_or_default() {
        for (_, meta) in index.candidates(state, &bucket, Some(MISSION_STATE_ACTIVE)) {
            if meta.template != "SetAssistCharList" || meta.ty != bucket
                || !conditions_met(state, pkg, &meta)
            {
                continue;
            }
            let before = state.version();
            refresh_mission(state, pkg, &meta)?;
            touched += usize::from(state.version() != before);
        }
    }
    Ok(touched)
}

/// 事件：设置基建助战位（`SetBuildingAssist` 分支 0，每次 +1）。
pub fn on_set_building_assist(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "SetBuildingAssist", "0", 1)
}

/// 事件：发送线索（`SendClue` 分支 0，每次 +1）。
pub fn on_send_clue(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    Ok(add_progress_branch(state, pkg, "SendClue", "0", 1)?
        + advance_collection_branch(state, pkg, now, "SendClue", "0", 1)?)
}

/// 事件：访问好友基建（`VisitBuilding` 分支 0，每次 +1）。
pub fn on_visit_building(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress_branch(state, pkg, "VisitBuilding", "0", 1)
}

/// 事件：干员心情（基建 ap）恢复（`RecoverCharBaseAp` 分支 0，按恢复人数累加）。
pub fn on_recover_char_base_ap(
    state: &mut PlayerState,
    pkg: &Package,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    add_progress_branch(state, pkg, "RecoverCharBaseAp", "0", count)
}

/// 按模板参数分支（`Param[0]`）推进进度：事件驱动型模板用。
pub fn add_progress_branch(
    state: &mut PlayerState,
    pkg: &Package,
    template: &str,
    branch: &str,
    delta: i64,
) -> Result<usize, RuleError> {
    add_progress_where(state, pkg, template, delta, &|meta| {
        param_at(meta, 0) == branch
    })
}

pub(super) fn advance_collection_branch(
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

pub(crate) fn on_periodic_recruit_finished(
    state: &mut PlayerState,
    pkg: &Package,
) -> Result<usize, RuleError> {
    progress_recruit(state, pkg, true)
}

fn progress_recruit(
    state: &mut PlayerState,
    pkg: &Package,
    periodic: bool,
) -> Result<usize, RuleError> {
    add_progress_where(state, pkg, "NormalGacha", 1, &|meta| {
        param_at(meta, 0) == "0"
            && matches!(meta.ty.as_str(), "DAILY" | WEEKLY_MISSION_TYPE) == periodic
    })
}

/// 事件：商店购买成功。
///
/// 参考实现 `BuyShopItem` 分支语义：0 = LS/HS/ES 各计 1；1 = 信用商店（SOCIAL）计 1；
/// 3 = 信用商店按花费的社交点累计。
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
            touched += add_progress_branch(state, pkg, "BuyShopItem", "0", 1)?;
        }
        "SOCIAL" => {
            touched += add_progress_branch(state, pkg, "BuyShopItem", "1", 1)?;
            if social_point > 0 {
                touched += add_progress_branch(state, pkg, "BuyShopItem", "3", social_point)?;
                touched += advance_collection_branch(state, pkg, now, "BuyShopItem", "3", social_point)?;
            }
        }
        _ => {}
    }
    Ok(touched)
}

/// 事件：制造站结算收集产物。
///
/// `ManufactureItem` 分支：1 = 任意产出按数量累加；0 = 指定物品（Param[2]）累加数量；
/// 2 = 物品集合（Param[2] 以 `#` 分隔）命中任意一个计 1（此处按产出数量累加，与分支 0 同口径）。
pub fn on_manufacture_settle(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    gained: &[(String, i64)],
    total: i64,
) -> Result<usize, RuleError> {
    let mut touched = 0;
    if total > 0 {
        touched += add_progress_branch(state, pkg, "ManufactureItem", "1", total)?;
    }
    for (item_id, count) in gained {
        if *count <= 0 {
            continue;
        }
        let wanted = item_id.as_str();
        touched += add_progress_where(
            state,
            pkg,
            "ManufactureItem",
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

/// 事件：贸易站成功交付订单；分支 0 只认指定货物，分支 1 认任意货物。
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
    let mut touched = add_progress_where(state, pkg, "DeliveryOrder", count, &|meta| {
        param_at(meta, 0) == "0" && param_at(meta, 2) == delivery_item_id
    })?;
    touched += add_progress_branch(state, pkg, "DeliveryOrder", "1", count)?;
    touched += advance_collection_branch(state, pkg, now, "DeliveryOrder", "1", count)?;
    Ok(touched)
}

/// 事件：加工站合成（`WorkshopSynthesis` 分支 0，按产物 id 与数量累加）。
pub fn on_workshop_synthesis(
    state: &mut PlayerState,
    pkg: &Package,
    item_id: &str,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    add_progress_where(state, pkg, "WorkshopSynthesis", count, &|meta| {
        param_at(meta, 0) == "0" && param_at(meta, 2) == item_id
    })
}

pub(crate) fn refresh_growth_counts(
    state: &mut PlayerState,
    pkg: &Package,
) -> Result<usize, RuleError> {
    let index = mission_refresh_index(pkg);
    let mut touched = 0;
    for bucket in state.object_keys(&["mission", "missions"]).unwrap_or_default() {
        for (_, meta) in index.candidates(state, &bucket, Some(MISSION_STATE_ACTIVE)) {
            if !matches!(meta.template.as_str(), "EvolveChar" | "UpgradeChar")
                || param_at(&meta, 0) != "1" || meta.ty != bucket || !conditions_met(state, pkg, &meta)
            {
                continue;
            }
            let before = state.version();
            refresh_mission(state, pkg, &meta)?;
            touched += usize::from(state.version() != before);
        }
    }
    Ok(touched)
}

/// 强化次数与达到门槛的干员人数分别统计。
pub fn on_char_upgrade(
    state: &mut PlayerState,
    pkg: &Package,
    char_inst_id: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "UpgradeChar", "0", 1)?;
    if char_inst_id > 0 {
        touched += refresh_growth_counts(state, pkg)?;
    }
    Ok(touched)
}

pub fn on_evolve_char(
    state: &mut PlayerState,
    pkg: &Package,
    _new_phase: i64,
) -> Result<usize, RuleError> {
    refresh_growth_counts(state, pkg)
}

/// 事件：技能升级（`UpgradeSkill` 分支 0 计次；分支 1 记录达到的最高等级）。
pub fn on_upgrade_skill(
    state: &mut PlayerState,
    pkg: &Package,
    target_level: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "UpgradeSkill", "0", 1)?;
    if target_level <= 0 {
        return Ok(touched);
    }
    for id in pkg.keys(MISSION_TABLE, "Missions").unwrap_or_default() {
        let Some(meta) = meta_of(pkg, &id) else {
            continue;
        };
        if meta.template != "UpgradeSkill"
            || param_at(&meta, 0) != "1"
            || state_of(state, &meta.ty, &id) != MISSION_STATE_ACTIVE
            || !is_unlocked(state, pkg, &id)
        {
            continue;
        }
        let Some((target, value)) = first_progress(state, &meta) else {
            continue;
        };
        if value < target
            && target_level > value
            && write_node(state, &meta, MISSION_STATE_ACTIVE, target, target_level)?
        {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 事件：领取昨日社交点（`ReceiveSocialPoint` 分支 0 按点数累加、分支 1 每次领取计 1）。
pub fn on_receive_social_point(
    state: &mut PlayerState,
    pkg: &Package,
    points: i64,
) -> Result<usize, RuleError> {
    if points <= 0 {
        return Ok(0);
    }
    let mut touched = add_progress_branch(state, pkg, "ReceiveSocialPoint", "0", points)?;
    touched += add_progress_branch(state, pkg, "ReceiveSocialPoint", "1", 1)?;
    Ok(touched)
}

/// 事件：基建领取干员信赖（`GainIntimacy` 分支 0，按成功互动次数累加）。
pub fn on_gain_intimacy(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<usize, RuleError> {
    if count <= 0 {
        return Ok(0);
    }
    Ok(add_progress_branch(state, pkg, "GainIntimacy", "0", count)?
        + advance_collection_branch(state, pkg, now, "GainIntimacy", "0", count)?)
}

/// 事件：DIY 房间布置（`DiyComfort`）。
///
/// 内容包参数两种形状：`[0, 目标房间数, 舒适度阈值]` 与 `[1, 宿舍总氛围值目标]`。
/// 两分支均按已建成宿舍快照回算，不能把同一房间反复保存视为新增宿舍或新增氛围值。
pub fn on_diy_comfort(
    state: &mut PlayerState,
    pkg: &Package,
    _comfort: i64,
) -> Result<usize, RuleError> {
    let Some(keys) = pkg.keys(MISSION_TABLE, "Missions") else {
        return Ok(0);
    };
    let mut touched = 0;
    for mission_id in keys {
        let Some(meta) = meta_of(pkg, &mission_id) else {
            continue;
        };
        if meta.template != "DiyComfort" {
            continue;
        }
        if state_of(state, &meta.ty, &mission_id) != MISSION_STATE_ACTIVE {
            continue;
        }
        if !is_unlocked(state, pkg, &mission_id) {
            continue;
        }
        let Some((_, value)) = first_progress(state, &meta) else {
            continue;
        };
        let current = diy_comfort_value(state, &meta);
        if current < 0 {
            continue;
        }
        // 与其它状态回算保持一致：保留历史最高值及超过目标的真实总氛围值。
        let target = target_of(&meta);
        let next = value.max(current);
        if write_node(state, &meta, MISSION_STATE_ACTIVE, target, next)? {
            touched += 1;
        }
    }
    Ok(touched)
}

/// 事件：专精等级结算（`UpgradeSpecialization`）。
///
/// 分支 0 每次结算 +1；分支 1 仅在结算后的等级 >= Param[1] 时 +1。
pub fn on_upgrade_specialization(
    state: &mut PlayerState,
    pkg: &Package,
    level: i64,
) -> Result<usize, RuleError> {
    let mut touched = add_progress_branch(state, pkg, "UpgradeSpecialization", "0", 1)?;
    if level > 0 {
        touched += add_progress_where(state, pkg, "UpgradeSpecialization", 1, &|meta| {
            param_at(meta, 0) == "1" && level >= int_or(param_at(meta, 1), 1)
        })?;
    }
    Ok(touched)
}

/// 事件：加速订单（`AccelerateOrder`，每次成功加速 +1）。
pub fn on_accelerate_order(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress(state, pkg, "AccelerateOrder", 1)
}

/// 事件：开启情报分享（`StartInfoShare`，每次 +1）。
pub fn on_start_info_share(state: &mut PlayerState, pkg: &Package, now: i64) -> Result<usize, RuleError> {
    Ok(add_progress(state, pkg, "StartInfoShare", 1)?
        + advance_collection_branch(state, pkg, now, "StartInfoShare", "1", 1)?)
}

/// 事件：加工站产出副产物（`WorkshopExBonus`，每次触发副产物 +1）。
pub fn on_workshop_ex_bonus(state: &mut PlayerState, pkg: &Package) -> Result<usize, RuleError> {
    add_progress(state, pkg, "WorkshopExBonus", 1)
}

/// 事件：领取全部剿灭突破奖励（`CompleteBreakReward`）。
pub fn on_complete_break_reward(
    state: &mut PlayerState,
    pkg: &Package,
) -> Result<usize, RuleError> {
    add_progress(state, pkg, "CompleteBreakReward", 1)
}

pub(crate) fn on_act3d0_draw(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "Act3d0Gacha", count, &|_| true)?;
    Ok(())
}

pub(crate) fn on_act3d0_recruit_finished(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "NormalGacha", 1, &|meta| {
        param_at(meta, 0) == "0" && param_at(meta, 1) == "-1"
    })?;
    Ok(())
}

pub(crate) fn on_collection_recruit_finished(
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

pub(crate) fn on_collection_dorm_entry(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<usize, RuleError> {
    advance_collection_branch(state, pkg, now, "RecoverCharBaseAp", "0", count)
}

pub(crate) fn on_collection_char_training(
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

pub(crate) fn on_act3d0_obsidian_gain(
    state: &mut PlayerState,
    pkg: &Package,
    now: i64,
    count: i64,
) -> Result<(), RuleError> {
    act3d0_daily::advance(state, pkg, now, "Act3d0GainPoint", count, &|_| true)?;
    Ok(())
}
