use std::collections::HashMap;

use dtnext_data::Package;
use dtnext_rules_core::activity;
use dtnext_rules_core::medal::{
    activity_consumption, param_num, Derived, MedalDef,
};
use dtnext_state::PlayerState;

pub(crate) mod battle;
mod conditions;
mod editions;
mod scope;

pub(crate) use conditions::Act42D0Battle;
pub(crate) use scope::ActivityScope;

pub(crate) const MILESTONE_POINT: &str = "ActivityMilestonePoint";
const ARKODC_VAR_MEDAL: &str = "ArkodcVarSeqAtLeast";

/// 仅沿用表内参数的模板可以复用通用回算缓存。
pub(crate) enum Selection {
    Table,
    Computed(Derived),
}

pub(crate) struct Editions<'a> {
    pkg: &'a Package,
    now: i64,
}

fn stat_ids(text: &str) -> impl Iterator<Item = &str> {
    text.split(';').map(str::trim).filter(|id| !id.is_empty())
}

fn split_stat_list(text: &str) -> Vec<String> {
    stat_ids(text).map(str::to_owned).collect()
}

pub(crate) use crate::act20side::reward_id as car_accessory_edition;

pub(crate) fn car_accessory_target(def: &MedalDef, accessory: &str) -> Option<i64> {
    if def.template != "GainCarAccessories" || !def.params.first()?.split(';').any(|id| id == accessory) {
        return None;
    }
    let target = param_num(&def.params, 1, 0);
    (target > 0).then_some(target)
}
