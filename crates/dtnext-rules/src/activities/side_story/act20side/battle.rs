use crate::battle::activity::{DropRound, Drops};
use dtnext_data::Package;
use dtnext_state::PlayerState;

use crate::activities::shared::sidestory::battle as side_battle;

use super::{active_id, coin, content, installed, ORIGINAL, RERUN};

pub(super) const FAVORED: [&str; 4] = [
    "char_1026_gvial2",
    "char_4055_bgsnow",
    "char_497_ctable",
    "char_4054_malist",
];

pub(crate) use super::favor_bonus;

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
    DropRound { package, started_at, stage, rank, .. }: DropRound<'_>,
    drops: &mut Drops,
) {
    if !stage.stage_id.starts_with("act20side_") { return; }
    side_battle::clear_currency(&mut drops.first, &mut drops.normal, |item| {
        [ORIGINAL, RERUN].into_iter().any(|id| coin(id) == Some(item))
    });
    let Some(edition) = active_id(package, started_at) else { return };
    let Some(item) = coin(edition) else { return };
    drops.authored_currency(package, edition, &stage.stage_id, rank, item);
}
