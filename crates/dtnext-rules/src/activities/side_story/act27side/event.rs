use crate::battle::activity::{DropRound, Drops};
use dtnext_rules_core::prelude::*;
use crate::activities::shared::currency::credit_shop_coin;
use crate::activities::shared::sidestory::{self, Archive};
use dtnext_rules_core::stage::StandardBattleStage;

pub(crate) use super::content::edition;
use super::{content, ORIGINAL, RERUN, TYPE};

pub(crate) const ORIGINAL_SHOP: &str = "shop_act27side";
pub(crate) const RERUN_SHOP: &str = "shop_act27sre";
const ORIGINAL_COIN: &str = "act27side_token_fur";
const RERUN_COIN: &str = "act27side_token_fur_rep_1";
const RETRO: &str = "permanent_sidestory_21_so_Long_Adele";

pub(crate) const FAVOR: [&str; 4] = [
    "char_1016_agoat2",
    "char_1033_swire2",
    "char_488_buildr",
    "char_4106_bryota",
];

pub(crate) fn entered(state: &mut PlayerState) -> bool {
    super::passed(state, super::MAIN_ENTRY)
}

crate::activities::shared::sidestory::story_stages! {
    "act27side_", [RERUN, ORIGINAL], Archive::ListedStage(RETRO);
    active: |pkg, now| edition(pkg, now, false),
    entered: |_| true,
    allowed: |state, _, archived| {
        if archived {
            sidestory::archive_unlocked(state, RETRO)
        } else {
            entered(state)
        }
    },
}

pub(crate) fn apply_original_challenge(
    package: &Package,
    now: i64,
    stage: &mut StandardBattleStage,
) {
    if stage_belongs(&stage.stage_id)
        && stage.stage_id.ends_with("#f#")
        && edition(package, now, false) == Some(ORIGINAL)
    {
        // 2023 首开 StageTable 的突袭返还和普通通关信赖均为一半理智。
        stage.ap_fail_return = stage.ap_cost / 2;
        stage.pass_favor = stage.ap_cost / 2;
    }
}

crate::activities::shared::currency::edition_shops! {
    grant_currency;
    [(ORIGINAL, ORIGINAL_SHOP, ORIGINAL_COIN), (RERUN, RERUN_SHOP, RERUN_COIN)]
    => |state, edition, shop, _item, gain| credit_shop_coin(state, TYPE, edition, shop, gain)
}

pub(super) fn sync_currency(state: &mut PlayerState, id: &str) -> RuleResult {
    let shop = if id == ORIGINAL { ORIGINAL_SHOP } else { RERUN_SHOP };
    credit_shop_coin(state, TYPE, id, shop, 0)
}

pub(crate) fn convert_furniture(
    state: &mut PlayerState,
    package: &Package,
    reward: &RewardBundle,
) -> RuleResult<Vec<RewardBundle>> {
    dtnext_rules_core::reward::replicate_furniture(state, package, RERUN, reward)
}

pub(crate) fn adjust_drops(round: DropRound<'_>, drops: &mut Drops) {
    drops.authored_edition_currency(round, "act27side_", CURRENCIES, || {
        edition(round.package, round.started_at, false)
    });
}

pub(crate) fn record_campaign(
    state: &mut PlayerState,
    package: &Package,
    id: &str,
    stage: &str,
    kills: i64,
) -> RuleResult {
    if stage != "act27side_mo01" || kills <= 0 {
        return Ok(());
    }
    let Some(limit) = content::detail(package, id)
        .and_then(|row| row.table("ConstData"))
        .and_then(|row| row.i64("CampaignEnemyCnt"))
        .filter(|limit| kills <= *limit)
    else {
        return Ok(());
    };
    let path = ["activity", TYPE, id, "campaignCnt"];
    if kills > state.get_i64_or_zero(&path).min(limit) {
        state.set_i64(&path, kills)?;
    }
    Ok(())
}

pub(crate) mod mission_rules {
    use dtnext_rules_core::prelude::*;
    use crate::activities::missions::*;
    use crate::act27side::event;

    pub(crate) fn refresh_act27side_missions(
        state: &mut PlayerState,
        pkg: &Package,
        id: &str,
        now: i64,
    ) -> RuleResult {
        if event::edition(pkg, now, true) != Some(id) || !event::entered(state) {
            return Ok(());
        }
        stage_records::refresh_rewarding(state, pkg, now, id, |state, meta| update(state, pkg, meta, None))
    }

    pub(crate) struct Act27sideBattle<'a> {
        pub stage: &'a str,
        pub rank: i64,
        pub enemy_stats: &'a Value,
        pub extra_info: &'a Value,
    }

    pub(crate) fn record_act27side_battle(
        state: &mut PlayerState,
        pkg: &Package,
        id: &str,
        battle: &Act27sideBattle<'_>,
    ) -> RuleResult {
        for meta in &unlocked_missions(state, pkg, id) {
            update(state, pkg, meta, Some(battle))?;
        }
        Ok(())
    }

    pub(crate) fn update(
        state: &mut PlayerState,
        pkg: &Package,
        meta: &MissionDef,
        battle: Option<&Act27sideBattle<'_>>,
    ) -> RuleResult<bool> {
        if !mission_active(state, pkg, meta) {
            return Ok(false);
        }
        let saved = saved_value(state, meta);
        let param = |index| param_at(meta, index);
        let (target, value) = match (meta.template.as_str(), param(0)) {
            ("CompleteAnyStage", "0") => (1, saved.max(stage_progress(state, meta))),
            ("CompleteStageAct", "0" | "1") => {
                let rank = if param(0) == "0" {
                    2
                } else {
                    int_or(param(3), 2)
                };
                let passed = battle.is_some_and(|battle| {
                    battle.rank >= rank && param(1).split('^').any(|stage| stage == battle.stage)
                });
                (target_of(meta), saved.saturating_add(i64::from(passed)))
            }
            ("CompleteStageCondition", "8") => {
                let reached = battle.is_some_and(|battle| {
                    stage_records::battle_threshold(meta, battle.stage, battle.rank, battle.extra_info, battle.enemy_stats)
                });
                (1, saved.max(i64::from(reached)))
            }
            _ => return Ok(false),
        };
        if target <= 0 {
            return Ok(false);
        }
        set_node(state, meta, MISSION_STATE_ACTIVE, target, value)
    }
}
