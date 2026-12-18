//! 普通战斗的活动接入。开战时冻结选择，结算时按凭证恢复期次与战报策略。

use dtnext_data::Package;
use dtnext_rules_core::report::{merge_activity_battle_stats, report_fields};
use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
use dtnext_state::PlayerState;
use serde_json::{json, Value};

use super::{
    BattleStartOptions, ObsidianBattleEntry, ObsidianEdition, StandardBattleFinishOutcome,
    StandardBattleStage, PENDING_BATTLE,
};
use crate::act27side::event as volcano;
use crate::act32side::battle as crystal_arrow;
use crate::act3d0::battle as obsidian;
use crate::activities::shared::battle::{BattleReport, BattleStage};
use crate::activities::shared::stages::{
    resolve_obsidian_stage, resolve_stage_at, stage_from_record, stage_record_at,
};
use crate::ext::ext_set;
use crate::{act17side, act42side, RuleError};

mod drops;
mod favor;
mod granted;
mod progress;

pub(super) struct Start {
    deep_sea: Option<Value>,
    gunsmith: Option<Value>,
}

impl Start {
    pub(super) fn freeze(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage: &str,
        options: &BattleStartOptions<'_>,
    ) -> Result<Option<Self>, RuleError> {
        let deep_sea = if act17side::is_stage(stage) {
            let Some(setup) =
                act17side::battle::freeze(state, package, now, stage, options.is_retro, options.is_replay)?
            else {
                return Ok(None);
            };
            Some(setup)
        } else {
            None
        };
        let gunsmith = if !options.use_practice_ticket && act42side::stage_belongs(stage) {
            Some(act42side::freeze_orders(state, package, now, stage)?)
        } else {
            None
        };
        Ok(Some(Self { deep_sea, gunsmith }))
    }

    pub(super) fn save(self, state: &mut PlayerState) -> Result<(), RuleError> {
        if let Some(setup) = self.deep_sea {
            ext_set(
                state,
                &["battle", PENDING_BATTLE, act17side::battle::PENDING_FIELD],
                setup,
            )?;
        }
        if let Some(orders) = self.gunsmith {
            ext_set(state, &["battle", PENDING_BATTLE, act42side::EXT], orders)?;
        }
        Ok(())
    }
}

pub(super) fn requires_special_entry(package: &Package, stage_id: &str) -> bool {
    dtnext_rules_core::activity::boss_rush_stage_belongs(package, stage_id)
        || crate::act_dp::stage_belongs(package, stage_id)
        || crate::football::stage_belongs(package, stage_id)
        || crate::act42d0::stage_belongs(package, stage_id)
}

/// 共用关卡优先沿用回溯凭证，其次选择开战时生效的活动。
#[derive(Clone, Copy, PartialEq, Eq)]
enum SharedStage {
    Retro,
    DefaultActivity,
    Act9d0,
    Other,
}

pub(super) struct Activities<'a> {
    package: &'a Package,
    pending: &'a Value,
    started_at: i64,
    now: i64,
    kind: BattleStage,
    act24_id: Option<&'a str>,
    act27_id: Option<&'static str>,
    mainss_activity: Option<&'static str>,
    shared: SharedStage,
    interlock: Option<crate::multiplayer::interlock::Settlement<'a>>,
    obsidian_entry: Option<ObsidianBattleEntry>,
    deep_sea: Option<act17side::battle::Setup<'a>>,
    gunsmith: Option<act42side::Battle<'a>>,
}

impl<'a> Activities<'a> {
    pub(super) fn from_pending(
        package: &'a Package,
        pending: &'a Value,
        stage_id: &str,
        started_at: i64,
        now: i64,
    ) -> Option<Self> {
        let act24_id = pending
            .get("act24side")
            .and_then(|value| value.get("activityId"))
            .and_then(Value::as_str);
        let activity_stage = BattleStage::classify(stage_id);
        let mainss_activity = crate::mainss::activity_for_stage(package, stage_id);
        let shared = if pending["act9d0Retro"].as_bool() == Some(true) {
            SharedStage::Retro
        } else if crate::default_activity::stage_open(package, stage_id, started_at) == Some(true) {
            SharedStage::DefaultActivity
        } else if crate::act9d0::edition_for_stage(package, stage_id, started_at)
            .is_some_and(|id| !crate::act9d0::custom_edition(id))
        {
            SharedStage::Act9d0
        } else {
            SharedStage::Other
        };
        let interlock = if crate::multiplayer::interlock::stage_belongs(stage_id) {
            Some(crate::multiplayer::interlock::Settlement::read(
                package, pending, stage_id, started_at, now,
            )?)
        } else {
            None
        };
        if activity_stage == BattleStage::Act32Side
            && !crystal_arrow::stage_open(package, stage_id, started_at)
        {
            return None;
        }
        if crate::arkodc::stage_belongs(stage_id)
            && (activity_stage != BattleStage::ArkOdc
                || !crate::arkodc::stage_open(package, stage_id, started_at)
                || !crate::arkodc::rewarding(package, now))
        {
            return None;
        }
        let act27_id = volcano::stage_belongs(stage_id)
            .then(|| volcano::edition(package, started_at, false))
            .flatten();
        let obsidian_entry = pending
            .get("obsidian")
            .and_then(|value| serde_json::from_value(value.clone()).ok());
        Some(Self {
            package,
            pending,
            started_at,
            now,
            kind: activity_stage,
            act24_id,
            act27_id,
            mainss_activity,
            shared,
            interlock,
            obsidian_entry,
            deep_sea: act17side::battle::Setup::from_pending(pending),
            gunsmith: act42side::Battle::from_pending(package, stage_id, started_at, pending),
        })
    }

    pub(super) fn merge_report(
        &self,
        stage_id: &str,
        report: &mut Value,
        battle_data: Option<&Value>,
        kills: i64,
    ) -> i64 {
        let report_policy = if self.act27_id.is_some()
            || matches!(self.shared, SharedStage::Act9d0 | SharedStage::DefaultActivity)
        {
            BattleReport::MergeStatsAndKills
        } else {
            self.kind.report()
        };
        if report_policy != BattleReport::Standard
            || self.act24_id.is_some()
            || crate::quest::zone_mission_id(stage_id).is_some()
            || self.mainss_activity == Some("act4mainss")
            || self.interlock.is_some()
        {
            merge_activity_battle_stats(report, battle_data);
        }
        if report_policy == BattleReport::MergeStatsAndKills {
            report_fields(report).2
        } else {
            kills
        }
    }

    pub(super) fn resolve_stage(&self, stage_id: &str) -> Option<StandardBattleStage> {
        let (package, started_at) = (self.package, self.started_at);
        if obsidian::is_stage(stage_id) {
            let edition = self
                .obsidian_entry
                .map_or(ObsidianEdition::Permanent, |entry| entry.edition);
            resolve_obsidian_stage(package, stage_id, edition, started_at).map(|(stage, _)| stage)
        } else if self.shared == SharedStage::Retro {
            package
                .record(RETRO_TABLE, RETRO_STAGE_LIST, stage_id)
                .map(|row| stage_from_record(package, stage_id, &row, started_at))
        } else if crate::act12side::is_stage(stage_id) {
            resolve_stage_at(package, stage_id, self.now)
        } else {
            resolve_stage_at(package, stage_id, started_at)
        }
    }

    pub(super) fn can_replay(&self, stage_id: &str) -> bool {
        let record = if self.shared == SharedStage::Retro {
            self.package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage_id)
        } else {
            stage_record_at(self.package, stage_id, self.started_at)
        };
        record.and_then(|row| row.bool("CanBattleReplay")) == Some(true)
    }

    pub(super) fn mainss(&self) -> bool {
        self.mainss_activity.is_some()
    }

    pub(super) fn finish_escort(
        &self,
        state: &mut PlayerState,
        stage_id: &str,
        complete_state: i64,
        report: &Value,
    ) -> Result<Option<StandardBattleFinishOutcome>, RuleError> {
        if !crate::act21side::escort_stage(self.package, stage_id) {
            return Ok(None);
        }
        let Some(task_id) = self.pending.get("escortTask").and_then(Value::as_str) else {
            return Ok(Some(StandardBattleFinishOutcome {
                result: 1,
                ..Default::default()
            }));
        };
        ext_set(state, &["battle", PENDING_BATTLE, "settled"], json!(1))?;
        crate::act21side::complete_escort(
            state,
            self.package,
            self.started_at,
            stage_id,
            task_id,
            complete_state,
            &report["battleData"]["stats"],
        )?;
        Ok(Some(StandardBattleFinishOutcome {
            applied: true,
            changed: true,
            stage_id: Some(stage_id.to_owned()),
            complete_state,
            ..Default::default()
        }))
    }

    pub(super) fn configure_trial(
        &mut self,
        stage: &mut StandardBattleStage,
        complete_state: i64,
        report: &Value,
    ) -> Result<(), RuleError> {
        if let Some(settlement) = &mut self.interlock {
            settlement.configure_trial(stage, complete_state, report)?;
        }
        Ok(())
    }

    pub(super) fn restore_retro_stage(&self, stage_id: &str, stage: &mut StandardBattleStage) -> Option<()> {
        if self.deep_sea.as_ref().is_some_and(|setup| setup.is_retro()) {
            let row = self.package.record(RETRO_TABLE, "StageList", stage_id)?;
            *stage = stage_from_record(self.package, stage_id, &row, self.started_at);
        }
        Some(())
    }

    pub(super) fn battle(
        self,
        stage: &'a StandardBattleStage,
        report: &'a Value,
        battle_id: &'a str,
        rank: i64,
    ) -> Battle<'a> {
        let (package, started_at, now) = (self.package, self.started_at, self.now);
        // 首开和复刻共享关卡 ID；过期战斗可结算关卡，但不能带入另一期的任务和标志物。
        let dossoles_id = crate::act12side::is_stage(&stage.stage_id)
            .then(|| crate::act12side::active_id(package, started_at))
            .flatten()
            .filter(|id| crate::act12side::active_id(package, now) == Some(*id));
        Battle {
            activities: self,
            stage,
            report,
            battle_id,
            rank,
            dossoles_id,
            act13side_victory: false,
        }
    }
}

/// 通过演习与入口校验后才进入普通结算。掉落、信赖和到账后进度共享本场判定。
pub(super) struct Battle<'a> {
    activities: Activities<'a>,
    stage: &'a StandardBattleStage,
    report: &'a Value,
    battle_id: &'a str,
    rank: i64,
    dossoles_id: Option<&'static str>,
    act13side_victory: bool,
}
