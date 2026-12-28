//! 同步与通关共用刷新规则。只有同步逐项提交，通关把解锁合入战斗候选态。
use crate::persist::*;
use crate::{anyhow_to_shard, Package, PlayerState, RuleError, ShardResult, ShardWorker};
use dtnext_rules::{self as rules, activity_checkin::float_parade, default_activity, mission};
use mission::{collection, main_buff, mission_only};

#[derive(Clone, Copy)]
enum Gate {
    Always,
    Open(fn(&Package, i64) -> bool),
    Needed(fn(&mut PlayerState, &Package, i64) -> bool),
}

impl Gate {
    fn allows<'a>(
        self,
        package: &Package,
        now: i64,
        state: impl FnOnce() -> ShardResult<&'a mut PlayerState>,
    ) -> ShardResult<bool> {
        Ok(match self {
            Self::Always => true,
            Self::Open(open) => open(package, now),
            Self::Needed(needed) => needed(state()?, package, now),
        })
    }
}

type Unlocks = Result<Vec<String>, RuleError>;

#[derive(Clone, Copy)]
pub(crate) struct Refresh {
    operation: u16,
    rule: &'static str,
    gate: Gate,
    stages: &'static [&'static str],
    apply: fn(&mut PlayerState, &Package, i64) -> Unlocks,
}

impl Refresh {
    const fn open(mut self, check: fn(&Package, i64) -> bool) -> Self {
        self.gate = Gate::Open(check);
        self
    }

    const fn needed(mut self, check: fn(&mut PlayerState, &Package, i64) -> bool) -> Self {
        self.gate = Gate::Needed(check);
        self
    }

    const fn entries(mut self, stages: &'static [&'static str]) -> Self {
        self.stages = stages;
        self
    }

    fn matches(&self, stage: Option<&str>) -> bool {
        stage.is_some_and(|stage| self.stages.contains(&stage))
    }

    pub(crate) fn unlock(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        outcome: &mut rules::StandardBattleFinishOutcome,
    ) -> ShardResult<Option<u16>> {
        if !self.matches(outcome.stage_id.as_deref())
            || !self.gate.allows(package, now, || Ok(&mut *state))?
        {
            return Ok(None);
        }
        let version = state.version();
        state.record_rule(self.rule);
        outcome.unlock_stages.extend((self.apply)(state, package, now)?);
        Ok((state.version() != version).then_some(self.operation))
    }

    pub(crate) fn commit(&self, worker: &mut ShardWorker, uid: &str, now: i64) -> ShardResult<()> {
        let Some(package) = worker.resources.package.clone() else { return Ok(()) };
        let run = self
            .gate
            .allows(&package, now, || Ok(&mut worker.player_mut(uid).map_err(anyhow_to_shard)?.player))?;
        worker.request(uid, now, self.operation).commit_refresh(
            self.rule,
            run.then_some(package),
            |player, package| (self.apply)(&mut player.player, &package, now).map(drop).map_err(Into::into),
        )
    }
}

macro_rules! refresh {
    ($op:ident, $rule:path $(, $arg:expr)*) => {
        Refresh {
            operation: $op, rule: stringify!($rule), gate: Gate::Always, stages: &[],
            apply: |state, package, now| {
                $rule(state, package, now $(, $arg)*)?;
                Ok(Vec::new())
            },
        }
    };
    (unlock $op:ident, $activity:ident) => {
        Refresh {
            stages: &[rules::$activity::MAIN_ENTRY],
            apply: rules::$activity::refresh,
            ..refresh!($op, rules::$activity::refresh)
        }
    };
}

const ACTIVITIES: &[Refresh] =
    &[refresh!(unlock OP_ACT_FOOTBALL, football), refresh!(unlock OP_HALFIDLE, halfidle)];
const MODES: &[Refresh] = &[refresh!(unlock OP_BOSS_RUSH, boss_rush), refresh!(unlock OP_ACT_DP, act_dp)];
const EVENT_ENTRIES: &[Refresh] = &[
    refresh!(OP_ACT42D0, rules::act42d0::refresh).entries(&[rules::act42d0::MAIN_ENTRY]),
    refresh!(OP_ACT12D6, rules::act12d6::refresh).entries(&["main_03-08", "act12d0_01"]),
];

const MONSTER_HUNT: Refresh =
    refresh!(OP_ACT24SIDE, rules::act24side::refresh).entries(&[rules::act24side::MAIN_ENTRY]);
const ARCADE: Refresh = refresh!(OP_ARCADE, rules::arcade::refresh).entries(&[rules::arcade::MAIN_ENTRY]);

pub(crate) fn entry_unlocks() -> impl Iterator<Item = &'static Refresh> {
    MODES.iter().chain(ACTIVITIES).chain(EVENT_ENTRIES)
}

pub(crate) const INTERLOCK: Refresh = refresh!(OP_INTERLOCK, rules::interlock::refresh)
    .entries(&[rules::interlock::MAIN_ENTRY])
    .needed(rules::interlock::needs_refresh);

const ONBOARDING: Refresh = refresh!(OP_NEW_ROLE_SYNC, rules::onboarding::initialize)
    .needed(|state, _, _| rules::onboarding::pending(state));
const LOGIN_BACKFLOW: Refresh = refresh!(OP_BACKFLOW, refresh_backflow, true);
const STATUS_BACKFLOW: Refresh = refresh!(OP_BACKFLOW, refresh_backflow, false)
    .needed(|state, _, now| rules::backflow::needs_status_refresh(state, now));
pub(crate) const SOCIAL_PERIOD: Refresh = refresh!(OP_SOCIAL_COMMIT, rules::social_credit::refresh_daily)
    .needed(|state, _, now| {
        state
            .get_i64(&["dnExt", "socialCredit", "day"])
            .is_none_or(|day| day < rules::reset::game_day_key(now))
    });
// 跨日先独立提交新任务周期，后续业务事件才能落入新桶。
pub(crate) const MISSION_PERIOD: Refresh =
    refresh!(OP_MISSION_PERIOD_REFRESH, mission::refresh_mission_period).needed(mission::mission_period_due);
pub(crate) const COLLECTION: Refresh =
    refresh!(OP_COLLECTION, collection::refresh).needed(collection::needs_refresh);
const TRAINING: Refresh = refresh!(OP_CAMPAIGN_RETURN_TRAINING, rules::campaign::refresh)
    .needed(rules::campaign::needs_return_training_refresh);
const AUTOCHESS: Refresh = refresh!(OP_AUTOCHESS_VERIFY1, rules::autochess_verify1::refresh)
    .open(rules::autochess_verify1::reward_open);

const MISSIONS: Refresh = refresh!(OP_ACTIVITY_MISSION, mission_only::refresh)
    .needed(|state, package, now| mission_only::reward_open(package, now) || mission_only::has_entry(state));
const RECRUIT: Refresh = refresh!(OP_RECRUIT_ONLY, rules::recruit::refresh_recruit_only)
    .open(rules::recruit::recruit_only_entry_open);
const PARADE: Refresh = refresh!(OP_FLOAT_PARADE, float_parade::refresh).open(float_parade::has_active);
const ENEMY_DUEL: Refresh = refresh!(OP_ENEMY_DUEL, rules::enemy_duel::refresh);

pub(crate) const LOGIN_START: &[Refresh] = &[ONBOARDING, LOGIN_BACKFLOW];
pub(crate) const LOGIN_ACTIVITIES: &[Refresh] =
    &[refresh!(OP_FIFTH_ANNIV, rules::fifth_anniv::refresh).needed(rules::fifth_anniv::needs_refresh)];
pub(crate) const LOGIN_END: &[Refresh] = &[AUTOCHESS, ENEMY_DUEL, MISSIONS, COLLECTION, RECRUIT, PARADE];
pub(crate) const STATUS_START: &[Refresh] = &[STATUS_BACKFLOW, TRAINING, AUTOCHESS];
pub(crate) const STATUS_END: &[Refresh] = &[ENEMY_DUEL, RECRUIT, PARADE];

impl ShardWorker {
    pub(crate) fn refresh_crisis_v2(&mut self, uid: &str, now: i64) -> ShardResult<()> {
        let Some(tables) = self.resources.crisis.clone() else { return Ok(()) };
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let needed = rules::crisis::v2_needs_refresh(&mut player.player, &tables, now);
        self.request(uid, now, OP_CRISIS_V2_GET_INFO).commit_refresh(
            "rules::crisis::v2_refresh",
            needed.then_some(tables),
            |player, tables| Ok(rules::crisis::v2_refresh(&mut player.player, &tables, now)?),
        )
    }

    pub(crate) fn refresh_act38side(&mut self, uid: &str, now: i64) -> ShardResult<()> {
        // 即使内容包缺席，已有存档的凭证兑换进度仍须投影到商店。
        let resources = self.resources.clone();
        self.request(uid, now, OP_ACT38SIDE).commit_refresh(
            "rules::template_shop::refresh_firework_exchange",
            Some(resources),
            |player, resources| {
                if let Some(package) = resources.package.as_deref() {
                    player.player.record_rule("rules::act38side::refresh");
                    rules::act38side::refresh(&mut player.player, package, now, None)?;
                }
                rules::template_shop::refresh_firework_exchange(&mut player.player)?;
                Ok(())
            },
        )
    }

    pub(crate) fn refresh_group(&mut self, uid: &str, now: i64, group: &[Refresh]) -> ShardResult<()> {
        for refresh in group {
            refresh.commit(self, uid, now)?;
        }
        Ok(())
    }

    pub(crate) fn refresh_after_quest_finish(
        &mut self,
        uid: &str,
        now: i64,
        outcome: &rules::StandardBattleFinishOutcome,
    ) {
        if !outcome.applied || outcome.is_practice || outcome.complete_state < 2 {
            return;
        }
        let stage = outcome.stage_id.as_deref();
        for refresh in [MONSTER_HUNT, ARCADE].iter().filter(|r| r.matches(stage)) {
            if let Err(error) = refresh.commit(self, uid, now) {
                tracing::warn!(uid, rule = refresh.rule, ?error, "activity refresh after quest failed");
            }
        }
    }

    pub(crate) fn refresh_online_activities(
        &mut self,
        uid: &str,
        now: i64,
        extra: &[Refresh],
    ) -> ShardResult<()> {
        let player = self.player_mut(uid).map_err(anyhow_to_shard)?;
        let version = player.player.version();
        let checked = player.checked_activities == Some((now, version));
        if !checked {
            self.refresh_personal_activities(uid, now)?;
        }
        // 登录专属刷新若改写玩家，后续玩法须按新版本重算。
        self.refresh_group(uid, now, extra)?;
        if !checked || self.players[uid].player.version() != version {
            self.refresh_personal_modes(uid, now)?;
            let player = self.players.get_mut(uid).expect("activity player was prepared");
            player.checked_activities = (player.player.version() == version).then_some((now, version));
        }
        // 其他队员可以独立推进共享任务，后续结算仍按原顺序执行。
        self.refresh_team_quest(uid, now)?;
        self.refresh_group(
            uid,
            now,
            &[INTERLOCK, refresh!(OP_ARKODC, rules::arkodc::refresh).open(rules::arkodc::rewarding)],
        )
    }

    fn refresh_personal_activities(&mut self, uid: &str, now: i64) -> ShardResult<()> {
        let resources = self.resources.clone();
        self.refresh_crisis_v2(uid, now)?;
        self.refresh_group(
            uid,
            now,
            &[
                refresh!(OP_WOLUMONDE_REFRESH, mission::refresh_wolumonde)
                    .open(rules::act11d0::missions_available),
                refresh!(OP_ACT5D0, rules::act5d0::refresh).needed(|state, package, now| {
                    rules::act5d0::edition_at(package, now, true).is_some()
                        || rules::act5d0::retro_open(state)
                }),
            ],
        )?;
        self.request(uid, now, OP_RUNE_ARCHIVE_COMMIT).commit_refresh(
            "rules::rune::refresh",
            resources.rune_archive.as_deref().filter(|tables| tables.day().is_some()),
            |player, tables| Ok(rules::rune::refresh(&mut player.player, tables)?),
        )?;
        self.refresh_group(
            uid,
            now,
            &[
                refresh!(OP_ACT12SIDE, rules::act12side::refresh),
                MONSTER_HUNT,
                refresh!(OP_ACT25SIDE, rules::act25side::refresh),
                refresh!(OP_ACT27SIDE, rules::act27side::refresh, None)
                    .open(|package, now| rules::act27side::reward_edition(package, now).is_some()),
                refresh!(OP_ACT13D5, rules::act13d5::refresh),
                refresh!(OP_ACT13SIDE, rules::act13side::refresh),
            ],
        )?;
        self.request(uid, now, OP_ACT17SIDE).commit_refresh(
            "refresh_deepsea",
            resources.package.as_ref(),
            |player, package| Ok(player.sync_cache.refresh_deepsea(&mut player.player, package, now)?),
        )?;
        self.refresh_group(
            uid,
            now,
            &[
                refresh!(OP_ACT19SIDE, rules::act19side::refresh),
                refresh!(OP_ACT20SIDE, rules::act20side::refresh),
                refresh!(OP_ACT29SIDE, rules::act29side::refresh),
                refresh!(OP_ACT32SIDE, rules::act32side::refresh).open(rules::act32side::rewarding),
                refresh!(OP_ACT9D0, rules::act9d0::refresh).needed(rules::act9d0::needs_refresh),
                refresh!(OP_DEFAULT_ACTIVITY, refresh_default).needed(|state, package, now| {
                    default_activity::needs_refresh(state, package, now)
                        || (default_activity::rewarding(package, now) && default_activity::entered(state))
                }),
                refresh!(OP_ACT21SIDE, rules::act21side::refresh),
                refresh!(OP_ACT3D0, rules::act3d0::refresh).open(rules::act3d0::has_open_rewards),
                refresh!(OP_ACT35SIDE, rules::act35side::refresh, None),
                refresh!(OP_ACT36SIDE, rules::act36side::refresh),
            ],
        )?;
        self.refresh_act38side(uid, now)?;
        self.refresh_group(
            uid,
            now,
            &[
                refresh!(OP_ACT42SIDE, rules::act42side::refresh),
                refresh!(OP_ACT44SIDE, rules::act44side::refresh, None).open(rules::act44side::may_refresh),
                refresh!(OP_ACT45SIDE, refresh_act45side)
                    .open(|package, now| rules::act45side::active(package, now, true)),
                refresh!(OP_ACT46SIDE, rules::act46side::refresh, None).open(rules::act46side::may_refresh),
            ],
        )?;
        self.request(uid, now, OP_ACT54SIDE).commit_refresh(
            "rules::act54side::refresh_compiled",
            resources
                .package
                .as_deref()
                .zip(resources.act54side.as_ref().filter(|config| config.rewarding(now))),
            |player, (package, config)| {
                rules::act54side::refresh_compiled(&mut player.player, package, now, None, config)?;
                Ok(())
            },
        )?;
        self.refresh_group(
            uid,
            now,
            &[
                refresh!(OP_STORY_COLLECTION, rules::story_collection::refresh)
                    .open(rules::story_collection::has_open_rewards),
                ARCADE,
            ],
        )?;
        self.refresh_group(uid, now, ACTIVITIES)?;
        self.refresh_group(
            uid,
            now,
            &[
                refresh!(OP_MAINLINE_BP, rules::mainline_bp::refresh)
                    .needed(rules::mainline_bp::needs_refresh),
                refresh!(OP_MAIN_BUFF, main_buff::refresh).needed(main_buff::needs_refresh),
                refresh!(OP_MAINSS, rules::mainss::refresh),
            ],
        )
    }

    fn refresh_personal_modes(&mut self, uid: &str, now: i64) -> ShardResult<()> {
        refresh!(OP_VEC_BREAK, rules::vec_break::refresh).commit(self, uid, now)?;
        self.refresh_group(uid, now, MODES)?;
        self.refresh_group(uid, now, EVENT_ENTRIES)?;
        self.refresh_group(
            uid,
            now,
            &[
                refresh!(OP_MULTIPLAY, rules::multiplay::refresh).open(rules::multiplay::reward_window_open),
                refresh!(OP_MULTIPLAY_V3, rules::multiplay_v3::refresh),
                refresh!(OP_MULTIPLAY_VERIFY2, rules::multiplay_verify2::refresh)
                    .open(rules::multiplay_verify2::reward_open),
            ],
        )
    }
}

fn refresh_backflow(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    login: bool,
) -> Result<(), RuleError> {
    let version = state.version();
    rules::backflow::refresh_online(state, package, now, login)?;
    if state.version() != version && rules::backflow::projects_campaign(state) {
        rules::campaign::refresh(state, package, now)?;
    }
    Ok(())
}

fn refresh_default(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    default_activity::refresh(state, package, now)?;
    mission::refresh_default_activity_missions(state, package, now)?;
    Ok(())
}

fn refresh_act45side(state: &mut PlayerState, package: &Package, now: i64) -> Result<(), RuleError> {
    rules::act45side::refresh_for_sync(state, package, now)?;
    mission::refresh_act45side_missions(state, package, now)?;
    Ok(())
}
