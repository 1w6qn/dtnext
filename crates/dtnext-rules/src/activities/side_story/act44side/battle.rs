use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use crate::activities::shared::sidestory::battle as side_battle;
use crate::activities::shared::sidestory::{self, Archive, SideStoryStages};
use dtnext_rules_core::stage::StandardBattleStage;
use super::{
    FAVOR_CHARACTERS, MAIN_ENTRY, ORIGINAL, RERUN, RETRO, content, edition_at, passed,
    shop_currency,
};

const PREFIX: &str = "act44side_";

pub fn stage_belongs(stage: &str) -> bool {
    STAGES.belongs(stage)
}

pub(super) fn archive_open(package: &Package, now: i64) -> bool {
    sidestory::archive_open(package, RETRO, now)
}

pub(in crate::activities) const STAGES: SideStoryStages = SideStoryStages {
    prefix: PREFIX,
    zone_prefixes: [ORIGINAL, RERUN],
    retro: Archive::ListedStage(RETRO),
    active_id: |pkg, now| edition_at(pkg, now, false),
    entered: |state| passed(state, MAIN_ENTRY),
    allowed: |state, _, archived| !archived || sidestory::archive_unlocked(state, RETRO),
};

pub(crate) fn seed_stage_entries(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    STAGES.seed_entries(
        state,
        package,
        now,
        [
            "act44side_st01",
            "act44side_ex01",
            "act44side_s01",
            "act44side_sp01",
        ],
    )
}

pub(crate) fn stage_variant(package: &Package, now: i64, stage: &mut StandardBattleStage) {
    if stage_belongs(&stage.stage_id) && edition_at(package, now, false) == Some(ORIGINAL) {
        if let Some(suffix) = stage.zone_id.strip_prefix(RERUN) {
            stage.zone_id = format!("{ORIGINAL}{suffix}");
        }
    }
}

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char_id: &str) -> bool {
    side_battle::favor_bonus(
        stage_belongs(stage),
        || edition_at(package, started_at, false).is_some(),
        &FAVOR_CHARACTERS,
        char_id,
    )
}

pub(crate) fn adjust_drops(
    DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
    drops: &mut Drops,
) {
    let suffix = some_or!(stage.stage_id.strip_prefix(PREFIX), return);
    side_battle::clear_currency(&mut drops.first, &mut drops.normal, |id| {
        id.starts_with("act44side_token_ticket") || id.starts_with("act44side_token_information")
    });
    let edition = some_or!(edition_at(package, started_at, false), return);
    let (_, coin) = some_or!(shop_currency(edition), return);
    // 掉落展示表仅标记物品类型，数量取两期关卡的公开奖励。
    let count = match suffix {
        "01" | "02" | "ex01" | "ex02" => 40,
        "03" | "04" | "05" | "ex03" | "ex04" | "ex05" | "ex06" | "s01" | "s02" | "sp01" => 60,
        "06" | "07" | "08" | "s03" | "sp02" => 80,
        "ex07" | "ex08" | "s04" | "sp03" => 100,
        _ => return,
    };
    let main = matches!(
        suffix,
        "01" | "02" | "03" | "04" | "05" | "06" | "07" | "08"
    );
    if let Some(count) = drops.award_currency(coin, count, main.then_some(stage.ap_cost), rank) {
        if let Some((rumor, item_type)) = content::token(package, edition) {
            drops.normal.push(RewardBundle::new(rumor, count, item_type));
        }
    }
}
