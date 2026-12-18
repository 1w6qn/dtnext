//! 活动勋章只读查询。一次刷新共享期次，写入、缓存与集齐章结算由进度域负责。

use std::collections::{HashMap, HashSet};

use dtnext_data::Package;
use dtnext_rules_core::activity;
use dtnext_rules_core::medal::{
    activity_consumption, counter_progress, counter_value, param_num, Derived, MedalActivity, MedalDef,
};
use dtnext_state::PlayerState;
use serde_json::Value;

pub(crate) mod battle;
mod conditions;
mod consumption;
mod editions;
mod scope;

pub(crate) use conditions::Act42D0Battle;
pub(crate) use scope::ActivityScope;

const ARKODC_VAR_MEDAL: &str = "ArkodcVarSeqAtLeast";

/// 仅沿用表内参数的模板可以复用通用回算缓存。
pub(crate) enum Selection {
    Table,
    Override(Vec<String>),
    Computed(Derived),
}

pub(crate) struct Editions<'a> {
    pkg: &'a Package,
    now: i64,
    wolumonde: Option<&'static str>,
    casimir_open: bool,
    ideal_city: Option<&'static str>,
    act19side: Option<&'static str>,
    siracusano: Option<&'static str>,
    lone_trail: Option<&'static str>,
    volcano: Option<&'static str>,
    tuning: Option<&'static str>,
    firework_open: bool,
    gunsmith_open: bool,
    ruin_open: bool,
    snow: Option<&'static str>,
}

fn split_stat_list(text: &str) -> Vec<String> {
    text.split(';')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) use crate::act20side::reward_id as car_accessory_edition;

pub(crate) fn car_accessory_target(def: &MedalDef, accessory: &str) -> Option<i64> {
    if def.template != "GainCarAccessories" || !def.params.first()?.split(';').any(|id| id == accessory) {
        return None;
    }
    let target = param_num(&def.params, 1, 0);
    (target > 0).then_some(target)
}

/// 结算必须在活动写回回执前完成，调用方可立即使用本次达成的勋章。
pub(crate) trait ActivityMedals {
    fn settle_activity_medals(
        &mut self,
        pkg: &Package,
        now: i64,
        scope: ActivityScope<'_>,
    ) -> Result<Vec<String>, crate::RuleError>;
    fn record_car_accessory(
        &mut self,
        pkg: &Package,
        now: i64,
        accessory: &str,
    ) -> Result<(), crate::RuleError>;
    fn record_rebuild_clear(&mut self, pkg: &Package, now: i64, id: &str) -> Result<(), crate::RuleError>;
    fn settle_challenge_medals(
        &mut self,
        pkg: &Package,
        now: i64,
        battle: Act42D0Battle<'_>,
    ) -> Result<Vec<String>, crate::RuleError>;
}
