use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::activities::shared::sidestory::battle as side_battle;
use dtnext_rules_core::stage::{COMPLETE_STATE, StandardBattleStage};
use crate::RewardBundle;

use super::{active_id, coin, content, installed, stage_belongs, ORIGINAL, RERUN};

pub(super) const FAVORED: [&str; 4] = [
    "char_1026_gvial2",
    "char_4055_bgsnow",
    "char_497_ctable",
    "char_4054_malist",
];

pub(crate) fn favor_bonus(package: &Package, stage: &str, started_at: i64, char_id: &str) -> bool {
    side_battle::favor_bonus(
        stage_belongs(stage),
        || active_id(package, started_at).is_some(),
        &FAVORED,
        char_id,
    )
}

pub(crate) fn configured_parts(
    state: &mut PlayerState,
    package: &Package,
    stage: &str,
    replay: bool,
) -> Vec<String> {
    let uses_car = content::car_data(package)
        .and_then(|row| row.list("CartStages"))
        .is_some_and(|stages| content::strings(stages).any(|id| id == stage));
    if !uses_car {
        return Vec::new();
    }
    if replay {
        if let Some(parts) = crate::ext::ext_get(state, &[super::EXT, "replayParts", stage]) {
            if let Ok(parts) = serde_json::from_value(parts) {
                return parts;
            }
        }
    }
    state
        .get(&["car", "battleCar"])
        .as_ref()
        .map_or_else(Vec::new, installed)
}

pub(crate) fn adjust_drops(
    package: &Package,
    started_at: i64,
    stage: &StandardBattleStage,
    rank: i64,
    first: &mut Vec<RewardBundle>,
    regular: &mut Vec<RewardBundle>,
) {
    let Some(stage_id) = stage.stage_id.strip_prefix("act20side_") else {
        return;
    };
    side_battle::clear_currency(first, regular, |item| {
        [ORIGINAL, RERUN].into_iter().any(|id| coin(id) == Some(item))
    });
    if rank != COMPLETE_STATE {
        return;
    }
    let Some(book) = active_id(package, started_at).and_then(coin) else {
        return;
    };
    let index = |suffix: &str| suffix.parse::<usize>().ok()?.checked_sub(1);
    let is_main_stage = index(stage_id).is_some();
    let initial = if is_main_stage {
        index(stage_id).and_then(|i| [35, 35, 40, 40, 50, 50, 60, 60, 80].get(i))
    } else if let Some(suffix) = stage_id.strip_prefix("ex") {
        index(suffix).and_then(|i| [40, 40, 60, 60, 60, 60, 80, 80].get(i))
    } else if let Some(suffix) = stage_id.strip_prefix('s') {
        index(suffix).and_then(|i| [80, 80, 100, 100].get(i))
    } else {
        (stage_id == "mo01").then_some(&100)
    };
    if let Some(&count) = initial {
        first.push(RewardBundle::new(book, count, "ACTIVITY_ITEM"));
    }
    if is_main_stage && stage.ap_cost > 0 {
        regular.push(RewardBundle::new(book, stage.ap_cost, "ACTIVITY_ITEM"));
    }
}
