use dtnext_data::{Package, Record};

pub const ORIGINAL: &str = "act46side";
pub const RERUN: &str = "act46sre";

pub const ACTIVITY_TYPE: &str = "TYPE_ACT46SIDE";

pub const STAGE_PREFIX: &str = "act46side_";

pub fn stage_belongs(stage: &str) -> bool {
    stage.starts_with(STAGE_PREFIX)
}

fn times(package: &Package, id: &str) -> Option<(i64, i64, i64)> {
    crate::activity::window::validated_times(basic_info(package, id)?)
}

pub fn basic_info<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
    crate::activity::tables::verified_basic(package, id, ACTIVITY_TYPE)
}

pub fn edition_at(package: &Package, now: i64, include_reward: bool) -> Option<&'static str> {
    [RERUN, ORIGINAL].into_iter().find(|id| {
        times(package, id).is_some_and(|(start, end, reward_end)| {
            (start..=if include_reward { reward_end } else { end }).contains(&now)
        })
    })
}

pub const MEDAL_TEMPLATE: &str = "Act46sidePassMonopolyStage";
