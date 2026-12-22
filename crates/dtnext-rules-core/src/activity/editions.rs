pub mod april_fool {
    use dtnext_data::{Package, Record};

    use super::window::ActivityPeriod;
    use crate::tables::{ACTIVITY_BASIC_INFO, ACTIVITY_ENUM, ACTIVITY_TABLE};

    pub const FAMILIES: [&str; 5] = ["act3fun", "act4fun", "act5fun", "act6fun", "act7fun"];
    pub const RAP_ACTIVITY: &str = "act17d7";

    fn activity_info<'a>(package: &'a Package, family: &str) -> Option<Record<'a>> {
        let info = package.record(ACTIVITY_TABLE, ACTIVITY_BASIC_INFO, family)?;
        (package.enum_name(ACTIVITY_ENUM, info.i64("Type")?)? == "APRIL_FOOL").then_some(info)
    }

    pub fn featured(package: &Package, family: &str, now: i64) -> bool {
        activity_info(package, family)
            .is_some_and(|info| ActivityPeriod::Play.contains_with_positive_start(info, now))
    }

    pub fn family_open(package: &Package, family: &str, now: i64, period: ActivityPeriod) -> bool {
        let Some(first_start) =
            activity_info(package, family).and_then(|info| info.i64("StartTime"))
        else {
            return false;
        };
        first_start > 0 && now >= first_start && archive_open(package, now, period)
    }

    // 《四月辑录》复刻沿用当年活动窗口，旧活动的大厅开关仍各自按首开窗口投影。
    fn archive_open(package: &Package, now: i64, period: ActivityPeriod) -> bool {
        FAMILIES
            .iter()
            .filter_map(|id| activity_info(package, id))
            .any(|info| period.contains_with_positive_start(info, now))
    }

    pub fn archive_open_since_2021(package: &Package, now: i64) -> bool {
        ActivityPeriod::Play.is_open_with_positive_start(package, RAP_ACTIVITY, now)
            || archive_open(package, now, ActivityPeriod::Play)
    }
}

pub mod retro {
    use dtnext_data::Package;
    use dtnext_state::PlayerState;
    use serde_json::Value;

    use crate::tables::{RETRO_ACT_LIST, RETRO_TABLE};

    pub fn archive_open(package: &Package, retro_id: &str, now: i64) -> bool {
        package
            .record(RETRO_TABLE, RETRO_ACT_LIST, retro_id)
            .and_then(|row| row.i64("StartTime"))
            .is_some_and(|start| start > 0 && now >= start)
    }

    pub fn block_open(state: &mut PlayerState, retro_id: &str) -> bool {
        flag(state, &["retro", "block", retro_id, "open"])
    }

    /// 旧档也使用数字标记，沿用非零整数视为已开启或已领取的口径。
    pub fn flag(state: &mut PlayerState, path: &[&str]) -> bool {
        match state.get(path) {
            Some(Value::Bool(value)) => value,
            Some(Value::Number(value)) => value.as_i64().is_some_and(|value| value != 0),
            _ => false,
        }
    }
}

pub mod act9d0 {
    use super::{stage_cleared, window::ActivityPeriod};
    use dtnext_data::{Package, Record};
    use dtnext_state::PlayerState;

    pub const TYPE: &str = "TYPE_ACT9D0";
    use crate::tables::ACTIVITY_TABLE as TABLE;
    pub const DETAILS: &str = "TypeAct9d0Data";
    pub const MAIN_ENTRY: &str = "main_01-10";

    pub fn editions(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
        super::tables::detail_entries(package, DETAILS)
    }

    pub fn detail<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
        editions(package).find_map(|(key, record)| (key == id).then_some(record))
    }

    pub fn basic<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
        let basic = package.record(TABLE, "BasicInfo", id)?;
        (package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, basic.i64("Type")?)? == TYPE)
            .then_some(basic)
    }

    pub fn token<'a>(package: &'a Package, id: &str) -> Option<&'a str> {
        detail(package, id)?.str("TokenItemId")
    }

    pub fn rewarding(package: &Package, id: &str, now: i64) -> bool {
        basic(package, id)
            .is_some_and(|row| ActivityPeriod::Claim.contains_with_positive_start(row, now))
    }

    pub fn entered(state: &mut PlayerState, _package: &Package, _id: &str) -> bool {
        stage_cleared(state, MAIN_ENTRY)
    }
}

pub mod act13d5 {
    use super::window;
    use dtnext_data::Package;

    pub const ORIGINAL: &str = "act13d5";
    pub const RERUN: &str = "act7sre";
    pub const TOKEN: &str = "act13d5_token_securities";
    pub const RERUN_TOKEN: &str = "act13d5_token_securities_rep_1";
    pub const ORIGINAL_SHOP: &str = "shop_act13d5";
    pub const RERUN_SHOP: &str = "shop_act7sre";

    // 1.1.90 的勋章参数后来被复刻内容覆盖，勋章 ID 沿用同一套。
    pub(crate) fn original_medal_params(id: &str, params: &mut [String]) {
        match (id, params) {
            ("medal_activity_13d5_02", [activity, _, target]) => {
                *activity = ORIGINAL.into();
                *target = "100".into();
            }
            ("medal_activity_13d5_07", [missions, _]) => {
                *missions = (1..=25)
                    .map(|n| format!("13D5Activity_{n}"))
                    .collect::<Vec<_>>()
                    .join(";");
            }
            ("medal_activity_13d5_08", [activity, _]) => *activity = ORIGINAL.into(),
            ("medal_activity_13d5_09", [_, deadline]) => *deadline = "1604519999".into(),
            ("medal_activity_13d5_10", [activity, token, target]) => {
                *activity = ORIGINAL.into();
                *token = TOKEN.into();
                *target = "4000".into();
            }
            _ => {}
        }
    }

    pub fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
        window::edition_at(package, now, reward_period, [ORIGINAL, RERUN])
    }
}

pub mod act25side {
    use dtnext_data::Package;

    pub const ORIGINAL: &str = "act25side";
    pub const RERUN: &str = "act25sre";
    pub const ORIGINAL_COIN: &str = "act25side_token_fdrchips";
    pub const RERUN_COIN: &str = "act25side_token_fdrchips_rep_1";
    pub const ORIGINAL_SHOP: &str = "shop_act25side";
    pub const RERUN_SHOP: &str = "shop_act25sre";

    pub fn edition_at(package: &Package, now: i64, reward_period: bool) -> Option<&'static str> {
        super::window::edition_at(package, now, reward_period, [RERUN, ORIGINAL])
    }
}

pub mod act38side {
    use dtnext_data::Package;

    pub const ORIGINAL: &str = "act38side";
    pub const RERUN: &str = "act38sre";
    pub const FIREWORK_BUCKET: &str = "randomMaterial_act38side";

    pub fn edition_at(package: &Package, now: i64, rewards: bool) -> Option<&'static str> {
        super::window::edition_at(package, now, rewards, [ORIGINAL, RERUN])
    }
}

pub mod act42side {
    use dtnext_data::Package;

    pub const ORIGINAL: &str = "act42side";
    pub const RERUN: &str = "act42sre";

    pub const TYPE: &str = "TYPE_ACT42SIDE";
    use crate::tables::ACTIVITY_TABLE as TABLE;

    #[derive(Clone, Copy)]
    pub struct Schedule {
        pub start: i64,
        pub end: i64,
        pub reward_end: i64,
    }

    pub fn schedule(package: &Package, id: &str) -> Option<Schedule> {
        let row = package.record(TABLE, "BasicInfo", id)?;
        let (start, end, reward_end) = super::window::validated_times(row)?;
        (package.enum_name(dtnext_data::enums::ACTIVITY_TYPE, row.i64("Type")?)? == TYPE).then_some(
            Schedule {
                start,
                end,
                reward_end,
            },
        )
    }

    pub fn edition_at(package: &Package, now: i64, rewards: bool) -> Option<&'static str> {
        [RERUN, ORIGINAL].into_iter().find(|id| {
            schedule(package, id).is_some_and(|window| {
                let end = if rewards {
                    window.reward_end
                } else {
                    window.end
                };
                (window.start..=end).contains(&now)
            })
        })
    }

    pub const MEDAL_TEMPLATE: &str = "Act42sideUnlockGunCnt";
}

pub mod act44side {
    use super::window::{self, ActivityPeriod, ActivityWindow};
    use dtnext_data::{Package, Record};

    pub const ORIGINAL: &str = "act44side";
    pub const RERUN: &str = "act44sre";

    const ACTIVITY_TYPE: &str = "TYPE_ACT44SIDE";

    pub fn active_id(package: &Package, now: i64, reward_period: bool) -> Option<&str> {
        window::latest_edition_at(
            details(package).filter_map(|(id, _)| Some((id, schedule(package, id)?))),
            ActivityPeriod::from_rewards(reward_period),
            now,
        )
    }

    pub fn schedule(package: &Package, id: &str) -> Option<ActivityWindow> {
        let basic = super::tables::verified_basic(package, id, ACTIVITY_TYPE)?;
        ActivityWindow::validated(basic)
    }

    pub fn details(package: &Package) -> impl Iterator<Item = (&str, Record<'_>)> {
        super::tables::detail_entries(package, "TypeAct44SideData")
    }

    pub const MEDAL_TEMPLATE: &str = "ActivityMilestonePoint";
}

pub mod act46side {
    use dtnext_data::{Package, Record};

    pub const ORIGINAL: &str = "act46side";
    pub const RERUN: &str = "act46sre";

    pub const ACTIVITY_TYPE: &str = "TYPE_ACT46SIDE";

    pub const STAGE_PREFIX: &str = "act46side_";

    pub fn stage_belongs(stage: &str) -> bool {
        stage.starts_with(STAGE_PREFIX)
    }

    fn times(package: &Package, id: &str) -> Option<(i64, i64, i64)> {
        super::window::validated_times(basic_info(package, id)?)
    }

    pub fn basic_info<'a>(package: &'a Package, id: &str) -> Option<Record<'a>> {
        super::tables::verified_basic(package, id, ACTIVITY_TYPE)
    }

    pub fn edition_at(package: &Package, now: i64, include_reward: bool) -> Option<&'static str> {
        [RERUN, ORIGINAL].into_iter().find(|id| {
            times(package, id).is_some_and(|(start, end, reward_end)| {
                (start..=if include_reward { reward_end } else { end }).contains(&now)
            })
        })
    }

    pub const MEDAL_TEMPLATE: &str = "Act46sidePassMonopolyStage";
}
