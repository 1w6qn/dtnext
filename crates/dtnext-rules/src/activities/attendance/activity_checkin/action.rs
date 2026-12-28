use super::*;
use super::login_variants::{login_claim, Login};
use crate::open_server::v3;

pub struct CheckinOutcome<'a> {
    pub fields: Value,
    pub vote: Option<(&'a str, &'static str)>,
}

impl From<Map<String, Value>> for CheckinOutcome<'_> {
    fn from(fields: Map<String, Value>) -> Self {
        Self { fields: Value::Object(fields), vote: None }
    }
}

macro_rules! checkin_actions {
    (
        |$state:ident, $package:ident, $now:ident, $event:ident, $releases:ident, $totals:ident, $seed:ident|
        by_activity { $($name:ident { $($key:ident: $ty:ty),* } => $handler:expr,)* }
        other { $($other:ident { $($field:ident: $field_ty:ty),* } => $custom:expr,)* }
    ) => {
        /// 旧客户端缺失或类型不符的可选字段在各活动规则中校验。
        #[derive(Debug)]
        pub enum CheckinAction {
            $($name { activity_id: Option<String>, $($key: $ty),* },)*
            $($other { $($field: $field_ty),* },)*
        }

        pub fn claim<'a>(
            $state: &mut PlayerState,
            $package: &'a Package,
            $now: i64,
            action: &'a CheckinAction,
            $releases: Option<&BTreeMap<String, i64>>,
            $totals: Option<&BTreeMap<String, i64>>,
            $seed: u64,
        ) -> RuleResult<CheckinOutcome<'a>> {
            $state.try_update(|$state| {
                let outcome = match action {
                    $(CheckinAction::$name { activity_id, $($key),* } => {
                        let id = require_string(activity_id.as_deref(), "activityId")?;
                        let $event = Event { package: $package, now: $now, id };
                        $handler?.into()
                    },)*
                    $(CheckinAction::$other { $($field),* } => ($custom).into(),)*
                };
                Ok(outcome)
            })
        }
    };
}

checkin_actions! {
    |state, package, now, event, releases, totals, seed|
    by_activity {
        CheckIn { index: Option<i64>, dyn_opt: Option<String> } =>
            checkin_claim(state, event, "CHECKIN_ONLY", checkin_index(*index)?, dyn_opt.as_deref()),
        LoginReward {} => login_claim(state, event, Login::Standard),
        PrayReward { pray_array: Option<Vec<Option<i64>>> } =>
            login_variants::pray_claim(state, event, pray_array.as_deref(), seed),
        GridGacha {} => grid_gacha::claim(state, event, grid_gacha::Version::Original, seed),
        GridGachaV2 {} => grid_gacha::claim(state, event, grid_gacha::Version::V2, seed),
        UniqueLoginReward {} => login_claim(state, event, Login::Unique),
        FlipRaffle { position: Option<i64> } => flip_only::raffle(state, event, *position, seed),
        FlipGrandReward {} => flip_only::grand(state, event),
        SwitchReward { reward: Option<String> } =>
            switch_claim(state, event, require_string(reward.as_deref(), "reward")?, releases),
        AllPlayerCheckIn { index: Option<i64> } =>
            checkin_claim(state, event, "CHECKIN_ALL_PLAYER", checkin_index(*index)?, None),
        AllPlayerSync {} => all_player::sync(state, event, totals, all_player::Sync),
        AllPlayerBehaviorReward { all_behavior_id: Option<String> } =>
            all_player::sync(state, event, totals, all_player::Claim(all_behavior_id.as_deref())),
        VideoReward { index: Option<i64> } => video_bless::video_claim(state, event, checkin_index(*index)?),
        CheckInReward { index: Option<i64>, is_festival: Option<i64> } => {
            if activity_type(package, event.id)? == "CHECKIN_ACCESS" {
                checkin_access_claim(state, event)
            } else {
                video_bless::bless_claim(state, event, *index, *is_festival)
            }
        },
        BlessReward { index: Option<i64>, is_festival: Option<i64> } =>
            video_bless::bless_claim(state, event, *index, *is_festival),
        ChangeFestivalChar { index: Option<i64>, new_char: Option<String> } =>
            video_bless::change_festival_char(state, event, *index, new_char.as_deref()),
        AccessReward {} => checkin_access_claim(state, event),
        RewardOnlyClaim { pool_id: Option<String> } => special::reward_only(state, event, pool_id.as_deref(), true),
        RewardOnlyChoice { pool_id: Option<String> } => special::reward_only(state, event, pool_id.as_deref(), false),
    }
    other {
        FloatParade { activity_id: String, strategy: i64 } =>
            float_parade::raffle(state, Event { package, now, id: activity_id }, *strategy, seed)?,
        VersusSign { act_id: Option<String>, taste_choice: Option<i64> } => {
            let id = require_string(act_id.as_deref(), "actId")?;
            versus::sign(state, Event { package, now, id }, *taste_choice, totals)?
        },
        Year5Reward { activity_id: String, reward_count: i64 } =>
            year5::claim(state, Event { package, now, id: activity_id }, *reward_count)?,
        OpenServerCheckIn { index: Option<i64> } => {
            let outcome = v3::check_in_reward(state, package, now, checkin_index(*index)?)?;
            Map::from_iter([("items".to_owned(), Value::Array(outcome.reward_items))])
        },
        OpenServerMilestone { levels: Option<Vec<i64>> } => {
            let levels = levels.as_deref().or_bad_request("levels 必须是整数列表")?;
            let outcome = v3::milestone_reward(state, package, now, levels)?;
            Map::from_iter([("items".to_owned(), Value::Array(outcome.reward_items))])
        },
    }
}
