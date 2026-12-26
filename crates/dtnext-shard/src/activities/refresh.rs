//! 活动入口各自决定刷新时机；分片在候选态运行规则，检查式提交后才发布。

use crate::persist::*;
use crate::{anyhow_to_shard, Package, PlayerState, RuleError, ShardError, ShardWorker};
use dtnext_rules::{self as rules, act_dp, boss_rush, football, halfidle, mission::main_buff};

type RefreshEntry = fn(&mut PlayerState, &Package, i64) -> Result<Vec<String>, RuleError>;
type ActivityEntry = (&'static str, u16, RefreshEntry);

const ACTIVITY_ENTRIES: &[ActivityEntry] = &[
    (football::MAIN_ENTRY, OP_ACT_FOOTBALL, football::refresh),
    (halfidle::MAIN_ENTRY, OP_HALFIDLE, halfidle::refresh),
];
const MODE_ENTRIES: &[ActivityEntry] = &[
    (boss_rush::MAIN_ENTRY, OP_BOSS_RUSH, boss_rush::refresh),
    (act_dp::MAIN_ENTRY, OP_ACT_DP, act_dp::refresh),
];

pub(crate) fn entry_unlocks(stage: Option<&str>) -> impl Iterator<Item = (u16, RefreshEntry)> + '_ {
    // 通关解锁先处理玩法，最后一次修改决定本次操作码。
    MODE_ENTRIES.iter().chain(ACTIVITY_ENTRIES).filter_map(move |&(entry, operation, refresh)| {
        (stage == Some(entry)).then_some((operation, refresh))
    })
}

impl ShardWorker {
    pub(crate) fn refresh_online_activities(
        &mut self, uid: &str, now: i64, login: bool,
    ) -> Result<(), ShardError> {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let version = player.player.version();
        let checked = player.checked_activities == Some((now, version));
        if !checked {
            self.refresh_personal_activities(uid, now)?;
        }
        // 登录专属刷新须保留在两组规则之间。它若改写玩家，后续玩法须按新版本重算。
        if login {
            self.refresh_fifth_anniv(uid, now)?;
        }
        if !checked || self.players[uid].player.version() != version {
            self.refresh_personal_modes(uid, now)?;
            let player = self.players.get_mut(uid).expect("activity player was prepared");
            player.checked_activities = (player.player.version() == version).then_some((now, version));
        }
        // 其他队员可以独立推进共享任务，后续结算仍按原顺序执行。
        self.refresh_team_quest(uid, now)?;
        self.refresh_activity_if_needed(
            uid, now, OP_INTERLOCK,
            rules::interlock::needs_refresh, rules::interlock::refresh,
        )?;
        self.refresh_open_activity(uid, now, OP_ARKODC, rules::arkodc::rewarding, rules::arkodc::refresh)
    }

    fn refresh_personal_activities(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.refresh_crisis_v2(uid, now)?;
        self.refresh_open_activity(
            uid, now, OP_WOLUMONDE_REFRESH,
            rules::act11d0::missions_available, rules::mission::refresh_wolumonde,
        )?;
        self.refresh_act5d0(uid, now)?;
        self.refresh_act5d1(uid, now)?;
        self.commit_activity_refresh(uid, now, OP_ACT12SIDE, rules::act12side::refresh)?;
        self.refresh_act24side(uid, now)?;
        self.commit_activity_refresh(uid, now, OP_ACT25SIDE, rules::act25side::refresh)?;
        self.refresh_open_activity(
            uid, now, OP_ACT27SIDE,
            |package, now| rules::act27side::reward_edition(package, now).is_some(),
            |state, package, now| rules::act27side::refresh(state, package, now, None),
        )?;
        self.commit_activity_refresh(uid, now, OP_ACT13D5, rules::act13d5::refresh)?;
        self.commit_activity_refresh(uid, now, OP_ACT13SIDE, rules::act13side::refresh)?;
        if let Some(package) = self.resources.package.clone() {
            self.commit_user_request_checked(uid, now, OP_ACT17SIDE, |worker, _| {
                worker
                    .sync_cache
                    .refresh_deepsea(&mut worker.player, &package, now)?;
                Ok(())
            })?;
        }
        self.commit_activity_refresh(uid, now, OP_ACT19SIDE, rules::act19side::refresh)?;
        self.commit_activity_refresh(uid, now, OP_ACT20SIDE, rules::act20side::refresh)?;
        self.commit_activity_refresh(uid, now, OP_ACT29SIDE, rules::act29side::refresh)?;
        self.refresh_open_activity(
            uid, now, OP_ACT32SIDE,
            rules::act32side::rewarding, rules::act32side::refresh,
        )?;
        self.refresh_activity_if_needed(
            uid, now, OP_ACT9D0,
            rules::act9d0::needs_refresh, rules::act9d0::refresh,
        )?;
        self.refresh_default_activity(uid, now)?;
        self.commit_activity_refresh(uid, now, OP_ACT21SIDE, rules::act21side::refresh)?;
        self.refresh_open_activity(uid, now, OP_ACT3D0, rules::act3d0::has_open_rewards, rules::act3d0::refresh)?;
        self.commit_activity_refresh(
            uid, now, OP_ACT35SIDE,
            |state, package, now| rules::act35side::refresh(state, package, now, None),
        )?;
        self.commit_activity_refresh(uid, now, OP_ACT36SIDE, rules::act36side::refresh)?;
        self.refresh_act38side(uid, now)?;
        self.commit_activity_refresh(uid, now, OP_ACT42SIDE, rules::act42side::refresh)?;
        self.refresh_open_activity(
            uid, now, OP_ACT44SIDE,
            rules::act44side::may_refresh,
            |state, package, now| rules::act44side::refresh(state, package, now, None),
        )?;
        self.refresh_act45side(uid, now)?;
        self.refresh_open_activity(
            uid, now, OP_ACT46SIDE,
            rules::act46side::may_refresh,
            |state, package, now| rules::act46side::refresh(state, package, now, None),
        )?;
        self.refresh_act54side(uid, now)?;
        self.refresh_open_activity(
            uid, now, OP_STORY_COLLECTION,
            rules::story_collection::has_open_rewards, rules::story_collection::refresh,
        )?;
        self.refresh_arcade(uid, now)?;
        self.refresh_entry_group(uid, now, ACTIVITY_ENTRIES)?;
        self.refresh_activity_if_needed(
            uid, now, OP_MAINLINE_BP,
            rules::mainline_bp::needs_refresh, rules::mainline_bp::refresh,
        )?;
        self.refresh_activity_if_needed(uid, now, OP_MAIN_BUFF, main_buff::needs_refresh, main_buff::refresh)?;
        self.commit_activity_refresh(uid, now, OP_MAINSS, rules::mainss::refresh)
    }

    fn refresh_personal_modes(&mut self, uid: &str, now: i64) -> Result<(), ShardError> {
        self.commit_activity_refresh(uid, now, OP_VEC_BREAK, rules::vec_break::refresh)?;
        self.refresh_entry_group(uid, now, MODE_ENTRIES)?;
        self.commit_activity_refresh(uid, now, OP_ACT42D0, rules::act42d0::refresh)?;
        self.commit_activity_refresh(uid, now, OP_ACT12D6, rules::act12d6::refresh)?;
        self.refresh_open_activity(
            uid, now, OP_MULTIPLAY,
            rules::multiplay::reward_window_open, rules::multiplay::refresh,
        )?;
        self.commit_activity_refresh(uid, now, OP_MULTIPLAY_V3, rules::multiplay_v3::refresh)?;
        self.refresh_open_activity(
            uid, now, OP_MULTIPLAY_VERIFY2,
            rules::multiplay_verify2::reward_open, rules::multiplay_verify2::refresh,
        )
    }

    fn refresh_entry_group(&mut self, uid: &str, now: i64, entries: &[ActivityEntry]) -> Result<(), ShardError> {
        for &(_, operation, refresh) in entries {
            self.commit_activity_refresh(uid, now, operation, refresh)?;
        }
        Ok(())
    }

    pub(crate) fn commit_activity_refresh<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        refresh: impl FnOnce(&mut PlayerState, &Package, i64) -> Result<T, RuleError>,
    ) -> Result<(), ShardError> {
        self.refresh_open_activity(uid, now, operation, |_, _| true, refresh)
    }

    pub(crate) fn refresh_open_activity<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        is_open: impl FnOnce(&Package, i64) -> bool,
        refresh: impl FnOnce(&mut PlayerState, &Package, i64) -> Result<T, RuleError>,
    ) -> Result<(), ShardError> {
        let Some(package) = self
            .resources
            .package
            .as_ref()
            .filter(|p| is_open(p, now))
            .cloned()
        else {
            return Ok(());
        };
        self.commit_loaded_refresh(uid, now, operation, &package, refresh)
    }

    pub(crate) fn refresh_activity_if_needed<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        needs_refresh: impl FnOnce(&mut PlayerState, &Package, i64) -> bool,
        refresh: impl FnOnce(&mut PlayerState, &Package, i64) -> Result<T, RuleError>,
    ) -> Result<(), ShardError> {
        let Some(package) = self.resources.package.clone() else {
            return Ok(());
        };
        let state = &mut self.player_mut(uid).map_err(anyhow_to_shard)?.player;
        if !needs_refresh(state, &package, now) {
            return Ok(());
        }
        self.commit_loaded_refresh(uid, now, operation, &package, refresh)
    }

    fn commit_loaded_refresh<T>(
        &mut self,
        uid: &str,
        now: i64,
        operation: u16,
        package: &Package,
        refresh: impl FnOnce(&mut PlayerState, &Package, i64) -> Result<T, RuleError>,
    ) -> Result<(), ShardError> {
        self.commit_user_request_checked(uid, now, operation, |player, _| {
            refresh(&mut player.player, package, now)?;
            Ok(())
        })
    }
}
