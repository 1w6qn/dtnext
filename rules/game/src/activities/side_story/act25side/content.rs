use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::stage::STAGE_TABLE;
pub(crate) use dtnext_rules_core::activity::{main_entry_cleared, stage_cleared as stage_clear};
use dtnext_rules_core::stage::StandardBattleStage;

pub use dtnext_rules_core::activity::act25side::{ORIGINAL, RERUN, edition_at};

pub const RETRO: &str = "permanent_sub_5_Lone_Trail";
const STAGE_PREFIX: &str = "act25side_";
pub(super) const FAVOR_CHARACTERS: [&str; 4] = [
    "char_249_mlyss",
    "char_4027_heyak",
    "char_1031_slent2",
    "char_4006_melnte",
];

crate::activities::shared::side_story::story_stages! {
    STAGE_PREFIX, RETRO;
    active: |pkg, now| edition_at(pkg, now, false),
    allowed: |state, stage, archived| {
        archived || !is_fog_stage(stage) || state.contains(&["dungeon", "stages", stage])
    },
    entries: [
        "act25side_st01", "act25side_ex01", "act25side_s01_a", "act25side_s01_b",
        "act25side_sp01", "act25side_sp02",
    ],
}

fn fog_index(stage: &str) -> Option<&'static str> {
    match stage {
        "act25side_sp01" => Some("01"),
        "act25side_sp02" => Some("02"),
        _ => None,
    }
}

pub fn is_fog_stage(stage: &str) -> bool {
    fog_index(stage).is_some()
}

pub fn unlock_fog(state: &mut PlayerState, package: &Package, stage: &str, now: i64) -> RuleResult {
    let index = fog_index(stage).or_bad_request("未知的秘密区块关卡")?;
    let edition = edition_at(package, now, false)
        .filter(|_| {
            STAGES.open(package, stage, now) == Some(true) && main_entry_cleared(state)
        }).or_bad_request("孤星秘密区块未开放")?;
    let row = package
        .record(
            STAGE_TABLE,
            "StageFogInfo",
            &format!("{edition}_lock{index}"),
        )
        .filter(|row| row.str("StageId") == Some(stage)).or_internal("孤星秘密区块配置缺失")?;
    let path = ["dungeon", "stages", stage];
    if state.contains(&path) {
        return Ok(());
    }
    let required = row.str("PreposedStageId").or_internal("孤星秘密区块前置缺失")?;
    RuleError::reject_if(!stage_clear(state, required), "秘密区块的前置关卡尚未通关")?;
    let item = row.str("UnlockItemId").or_internal("孤星秘密区块许可缺失")?;
    let cost = row.i64("UnlockItemNum").filter(|count| *count > 0).or_internal("孤星秘密区块许可数量无效")?;
    let balance = state.inventory_count(item);
    RuleError::reject_if(balance < cost, "特殊作战许可不足")?;
    state.inventory_set(item, balance - cost)?;
    state.seed_dungeon_stage(stage)?;
    Ok(())
}

pub(crate) fn stage_variant(package: &Package, now: i64, stage: &mut StandardBattleStage) {
    if !stage_belongs(&stage.stage_id) {
        return;
    }
    if edition_at(package, now, false) == Some(ORIGINAL) {
        // 首开突袭关失败返还、通关信赖均按理智消耗的一半计算。
        if stage.stage_id.ends_with("#f#") {
            stage.ap_fail_return = stage.ap_cost / 2;
            stage.pass_favor = stage.ap_cost / 2;
        }
    }
    if is_fog_stage(&stage.stage_id) {
        for reward in &mut stage.first_rewards {
            reward.count = match reward.id.as_str() {
                "4001" => 20_000,
                "2003" => 10,
                _ => reward.count,
            };
        }
    }
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
    let Some((edition, coin)) = drops.edition_currency(
        &round.stage.stage_id, STAGE_PREFIX, super::economy::CURRENCIES,
        || edition_at(round.package, round.started_at, false),
    ) else { return };
    drops.append_currency(round, edition, |table, first| {
        table.item(first, coin, None).or_else(|| {
            if first || round.rank != dtnext_rules_core::stage::PASS_STATE
                || !dtnext_rules_drops::allow_estimates(round.package)
            {
                return None;
            }
            // 同类支线的二星通关筹码为三星定额的一半，向下取整。
            let mut item = crate::activities::shared::side_story::battle::FixedDrops::load(
                round.package, edition, &round.stage.stage_id, dtnext_rules_core::stage::COMPLETE_STATE,
            ).item(false, coin, None)?;
            item.count /= 2;
            Some(item)
        })
    });
}

pub(crate) fn favor_bonus(package: &Package, started_at: i64, char_id: &str) -> bool {
    edition_at(package, started_at, false).is_some() && FAVOR_CHARACTERS.contains(&char_id)
}
