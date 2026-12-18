//! 活动期次特有的任务和消费参数。

use super::*;

pub(super) fn wolumonde_original_params(def: &MedalDef) -> Option<Vec<String>> {
    match def.id.as_str() {
        "medal_activity_11d0_09" => {
            Some(edition_params::coin_cost("act11d0", "act11d0_token_currency", 4_000).into())
        }
        "medal_activity_11d0_10" | "medal_activity_11d0_11" => {
            let mut params = def.params.clone();
            let missions = params.first_mut()?;
            *missions = missions.replace("5sreActivity_", "11D0Activity_");
            Some(params)
        }
        _ => None,
    }
}

pub(super) fn act19side_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act19side::ORIGINAL;

    match def.id.as_str() {
        "medal_activity_19side_03" => {
            let end = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_19side_04" => {
            Some(edition_params::coin_cost(ORIGINAL, "act19side_token_reagents", 4_000).into())
        }
        "medal_activity_19side_05" => edition_params::mission_group(pkg, ORIGINAL, None),
        _ => None,
    }
}

pub(super) fn ideal_city_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    let id = crate::act20side::ORIGINAL;
    match def.id.as_str() {
        "medal_activity_20side_02" => {
            let end = edition_params::reward_deadline(pkg, id)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_20side_03" => {
            Some(edition_params::coin_cost(id, crate::act20side::coin(id)?, 4_000).into())
        }
        "medal_activity_20side_04" => edition_params::mission_group(pkg, id, Some(50)),
        _ => None,
    }
}

pub(super) fn siracusano_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act21side::{economy::ORIGINAL_COIN, ORIGINAL};

    match def.id.as_str() {
        "medal_activity_21side_03" => {
            let mut params = def.params.clone();
            *params.get_mut(1)? = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(params)
        }
        "medal_activity_21side_04" => {
            Some(edition_params::coin_cost(ORIGINAL, ORIGINAL_COIN, 4_000).into())
        }
        "medal_activity_21side_05" => {
            let mut params = def.params.clone();
            let missions = params.first_mut()?;
            *missions = missions.replace("21sreActivity_", "21sideActivity_");
            Some(params)
        }
        _ => None,
    }
}

pub(super) fn volcano_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    let id = crate::act27side::ORIGINAL;
    match def.id.as_str() {
        "medal_activity_27side_02" => {
            let end = edition_params::reward_deadline(pkg, id)?;
            Some(vec![def.params.first()?.clone(), end])
        }
        "medal_activity_27side_04" => edition_params::mission_group(pkg, id, None),
        _ => None,
    }
}

pub(super) fn tuning_original_params(pkg: &Package, def: &MedalDef) -> Option<Vec<String>> {
    use crate::act29side::ORIGINAL;

    match def.id.as_str() {
        "medal_activity_29side_02" => {
            let deadline = edition_params::reward_deadline(pkg, ORIGINAL)?;
            Some(vec![def.params.first()?.clone(), deadline])
        }
        "medal_activity_29side_03" => {
            Some(edition_params::coin_cost(ORIGINAL, "act29side_token_erin", 4_000).into())
        }
        "medal_activity_29side_05" => edition_params::mission_group(pkg, ORIGINAL, None),
        "medal_activity_29side_06" => Some(vec![ORIGINAL.into(), "20".into()]),
        "medal_activity_29side_10" | "medal_activity_29side_105" => {
            Some(vec![ORIGINAL.into(), def.params.get(1)?.clone()])
        }
        _ => None,
    }
}
