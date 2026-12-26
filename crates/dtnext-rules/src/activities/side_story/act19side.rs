pub(crate) mod hidden;

use crate::battle::activity::{DropRound, Drops};
use crate::activities::shared::medals::ActivityScope;
use crate::medal_progress::settle_activity_medals;
use dtnext_rules_core::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_TABLE};
use crate::activities::shared::window::ActivityPeriod;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::retro;
use crate::activities::shared::currency::ShopCoin;
use crate::activities::shared::sidestory::{self, Archive};

pub(crate) const ORIGINAL: &str = "act19side";
pub(crate) const RERUN: &str = "act19sre";
pub(crate) const RETRO: &str = "permanent_sidestory_15_Dorothy's_Vision";
pub const MAIN_ENTRY: &str = "main_01-10";
const TYPE: &str = "TYPE_ACT9D0";
const ORIGINAL_COIN: &str = "act19side_token_reagents";
const RERUN_COIN: &str = "act19side_token_reagents_rep_1";
const FAVOR: [&str; 3] = ["char_4048_doroth", "char_1027_greyy2", "char_135_halo"];
// 首开内容表从 12:00 预载，官方公告和版本维护结束时间均为 16:00。
const ORIGINAL_OPEN: i64 = 1_657_008_000;

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    sidestory::stage_cleared(state, MAIN_ENTRY)
}

pub(crate) fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
    [RERUN, ORIGINAL].into_iter().find(|id| {
        let basic = some_or!(package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, id), return false);
        let Some(start) = basic.i64("StartTime") else { return false };
        let start = if *id == ORIGINAL && start == 1_656_993_600 {
            ORIGINAL_OPEN
        } else {
            start
        };
        start > 0
            && ActivityPeriod::from_rewards(reward_period)
                .end(basic)
                .is_some_and(|end| (start..=end).contains(&now))
    })
}

pub fn has_activity(package: &Package, now: i64) -> bool {
    edition_at(package, now, true).is_some()
}

crate::activities::shared::sidestory::story_stages! {
    "act19side_", [RERUN, ORIGINAL], Archive::ListedStage(RETRO);
    active: |pkg, now| edition_at(pkg, now, false),
    entered: entered,
    allowed: |state, stage, archived| {
        (!archived || retro::block_open(state, RETRO)) && hidden::unlocked(state, stage)
    },
    favor: FAVOR,
}

pub(crate) fn stage_open(package: &Package, stage: &str, now: i64) -> Option<bool> {
    STAGES.open(package, stage, now)
}

pub(crate) fn player_stage_open(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    now: i64,
) -> bool {
    STAGES.player_open(state, package, stage, now)
}

pub(crate) fn seed_stage_entries(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    for id in ["act19side_st01", "act19side_ex01", "act19side_s01", "act19side_s02"] {
        if state.contains(&["dungeon", "stages", id]) {
            continue;
        }
        // 未开启回溯或隐藏关时跳过战斗配置解析。表键与实际关卡不一致时仍以解析结果为准。
        if !player_stage_open(state, package, id, now)
            && [("stage_table", "Stages"), ("retro_table", "StageList")]
                .into_iter()
                .all(|(table, list)| {
                    package.record(table, list, id)
                        .and_then(|row| row.str("StageId"))
                        .is_none_or(|actual| actual == id)
                })
        {
            continue;
        }
        sidestory::seed_resolved_stage(state, id, |state| {
            crate::activities::shared::stages::resolve_player_stage_at(state, package, id, now).map(|(stage, _)| stage)
        })?;
    }
    Ok(())
}

pub fn refresh(state: &mut PlayerState, package: &Package, now: i64) -> RuleResult {
    if !entered(state) {
        return Ok(());
    }
    seed_stage_entries(state, package, now)?;
    if stage_open(package, "act19side_st01", now) == Some(true)
        && player_stage_open(state, package, "act19side_st01", now)
    {
        hidden::refresh(state, package)?;
    }
    let id = some_or!(edition_at(package, now, true), return Ok(()));
    let shop = format!("shop_{id}");
    let coin = ShopCoin::new(&shop, ["activity", TYPE, id, "coin"]).balance(state);
    write_coin(state, id, &shop, coin)?;
    let favor: &[&str] = if edition_at(package, now, false) == Some(id) {
        &FAVOR
    } else {
        &[]
    };
    state.set_value(&["activity", TYPE, id, "favorList"], json!(favor))?;
    for (key, default) in [("news", json!({})), ("campaignCnt", json!(0))] {
        let path = ["activity", TYPE, id, key];
        state.set_if_missing(&path, || default)?;
    }
    crate::activities::missions::refresh_act19side_missions(state, package, now)?;
    settle_activity_medals(state, package, now, ActivityScope::Act19Side)?;
    Ok(())
}

crate::activities::shared::currency::edition_shops! {
    grant_currency;
    [(ORIGINAL, "shop_act19side", ORIGINAL_COIN), (RERUN, "shop_act19sre", RERUN_COIN)]
    => |state, id, shop, _item, gain| {
        let coin = ShopCoin::new(shop, ["activity", TYPE, id, "coin"]).balance(state);
        let next = coin.checked_add(gain).or_internal("神秘试剂数量溢出")?;
        write_coin(state, id, shop, next)
    }
}

fn write_coin(state: &mut PlayerState, activity: &str, shop: &str, count: i64) -> RuleResult {
    ShopCoin::new(shop, ["activity", TYPE, activity, "coin"]).write_mirrors(state, count)?;
    for (key, default) in [("info", json!([])), ("progressInfo", json!({}))] {
        let path = ["tshop", shop, key];
        state.set_if_missing(&path, || default)?;
    }
    Ok(())
}

pub(crate) fn adjust_drops(
    DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
    drops: &mut Drops,
) {
    let Some((_, edition, coin)) = drops.edition_currency(
        &stage.stage_id, STAGES.prefix, CURRENCIES, || (STAGES.active_id)(package, started_at),
    ) else { return };
    crate::act9d0::append_coin_drops(
        &mut drops.first, &mut drops.normal, package, edition, &stage.stage_id, rank, coin, "ACTIVITY_ITEM",
    );
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::act19side::{edition_at, entered, ORIGINAL, RERUN};

    pub(crate) fn is_edition(id: &str) -> bool {
        matches!(id, ORIGINAL | RERUN)
    }

    pub(crate) fn refresh_act19side_missions(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
    ) -> RuleResult {
        if let Some(edition) = edition_at(pkg, now, true) {
            update_missions(state, pkg, edition, None)?;
        }
        Ok(())
    }

    pub(crate) fn record_act19side_battle(
        state: &mut PlayerState,
        pkg: &Package,
        started_at: i64,
        stage_id: &str,
        rank: i64,
    ) -> RuleResult {
        if !matches!(rank, 2 | 3) {
            return Ok(());
        }
        if let Some(edition) = edition_at(pkg, started_at, false) {
            update_missions(state, pkg, edition, Some((stage_id, rank)))?;
        }
        Ok(())
    }

    fn update_missions(
        state: &mut PlayerState,
        pkg: &Package,
        edition: &str,
        battle: Option<(&str, i64)>,
    ) -> RuleResult {
        if !entered(state) {
            return Ok(());
        }
        for meta in &unlocked_missions(state, pkg, edition) {
            update_mission(state, pkg, meta, battle)?;
        }
        Ok(())
    }

    pub(crate) fn update_mission(
        state: &mut PlayerState,
        pkg: &Package,
        meta: &MissionDef,
        battle: Option<(&str, i64)>,
    ) -> RuleResult<bool> {
        if !mission_active(state, pkg, meta) {
            return Ok(false);
        }
        let saved = saved_value(state, meta).max(0);
        let value = some_or!(stage_records::edition_progress(state, meta, saved, battle), return Ok(false));
        write_node(state, meta, MISSION_STATE_ACTIVE, target_of(meta), value)
    }

    pub(crate) fn claim_open(
        state: &mut PlayerState,
        pkg: &Package,
        now: i64,
        id: &str,
    ) -> bool {
        edition_at(pkg, now, true) == Some(id) && entered(state)
    }
}
