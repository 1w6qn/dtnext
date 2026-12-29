use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::retro;
use dtnext_state::{DungeonStageEntry, DungeonStageField};
use dtnext_rules_core::squad::squad_char_stats;
use super::super::stage::ap_protect_period;
use super::{
    BattleStartOptions, FrozenActivities, ObsidianBattleEntry, StandardBattleStage, StartWrites,
    PENDING_BATTLE,
};
use crate::act20side::{self, battle as cart};
use crate::act3d0::battle as obsidian;
use crate::activities::shared::stages::resolve_player_stage_at;
use crate::activity_checkin::year5;
use crate::ext::ext_set;

pub(super) fn predefined_squad(stage: &str, record: &Record<'_>) -> bool {
    record.bool("IsPredefined") == Some(true)
        || (!crate::act11d0::stage_belongs(stage) && record.bool("IsHardPredefined") == Some(true))
}

pub(super) struct Entry {
    act9d0_retro: bool,
    fixed_wolumonde_squad: bool,
    pub(super) obsidian_entry: Option<ObsidianBattleEntry>,
    pub(super) escort_task: Option<String>,
}

impl Entry {
    pub(super) fn resolve(
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        requested: &str,
        options: &BattleStartOptions<'_>,
        interlock_stage: Option<StandardBattleStage>,
    ) -> RuleResult<Option<(StandardBattleStage, Self)>> {
        let archived = retro::stage_archive(package, requested, now).is_some();
        if options.is_retro && !archived {
            return Ok(None);
        }
        let act9d0_retro = archived && crate::act9d0::uses_shared_stages(package, requested);
        let resolved = if let Some(stage) = interlock_stage {
            Some((stage, None))
        } else {
            resolve_player_stage_at(state, package, requested, now)
        };
        let (stage, obsidian_entry) = some_or!(resolved, return Ok(None));
        if requested.starts_with("act20side_sp") {
            return Ok(None);
        }
        let escort_task = if crate::act21side::escort_stage(package, requested) {
            if options.use_practice_ticket || options.is_replay {
                return Ok(None);
            }
            let task = some_or!(crate::act21side::escort_task(state, package, requested, now)?, return Ok(None));
            Some(task)
        } else {
            None
        };
        let fixed_wolumonde_squad = matches!(requested, "act11d0_s01#f#" | "act11d0_s02#f#");
        if fixed_wolumonde_squad && options.assist_friend.is_some_and(|id| !id.is_empty()) {
            return Ok(None);
        }
        let entry = Self {
            act9d0_retro,
            fixed_wolumonde_squad,
            obsidian_entry,
            escort_task,
        };
        Ok(Some((stage, entry)))
    }

    pub(super) fn pending_squad<'a>(&self, squad: &'a Value) -> &'a Value {
        if self.fixed_wolumonde_squad {
            &Value::Null
        } else {
            squad
        }
    }

    pub(super) fn prepare_tickets(&mut self, state: &mut PlayerState, practice: bool) -> bool {
        let entry = some_or!(&mut self.obsidian_entry, return true);
        if practice {
            entry.ticket_cost = 0;
            entry.ticket_fail_return = 0;
            true
        } else {
            obsidian::can_pay(state, entry)
        }
    }

    pub(super) fn save_setup(
        &self,
        state: &mut PlayerState,
        package: &Package,
        now: i64,
        stage: &str,
        options: &BattleStartOptions<'_>,
        activities: Option<FrozenActivities>,
    ) -> RuleResult {
        if options.is_retro {
            ext_set(state, &["battle", PENDING_BATTLE, "isRetro"], json!(true))?;
        }
        if self.act9d0_retro {
            ext_set(state, &["battle", PENDING_BATTLE, "act9d0Retro"], json!(true))?;
        }
        if crate::act12side::is_stage(stage) {
            crate::act12side::on_battle_start(state, package, now, stage, options.use_practice_ticket)?;
            let charms = crate::act12side::battle_charms(state, package, now, stage, options.is_replay);
            ext_set(state, &["battle", PENDING_BATTLE, "act12Charms"], json!(charms))?;
        }
        // 六星模拟不冻结活动输入，也跳过孤星的开战准备。
        if let Some(activities) = activities {
            activities.save(state)?;
            if !options.use_practice_ticket {
                crate::act25side::prepare_battle(state, package, now, stage)?;
            }
        }
        if act20side::stage_belongs(stage) {
            let parts = cart::configured_parts(state, package, stage, options.is_replay);
            ext_set(state, &["battle", PENDING_BATTLE, "cartParts"], json!(parts))?;
        }
        Ok(())
    }
}

pub(super) fn squad_allowed(
    state: &mut PlayerState,
    requested: &str,
    squad: &Value,
    assist_friend: Option<&str>,
) -> bool {
    if !matches!(requested, "act19side_s01" | "act19side_s02") {
        return true;
    }
    let allowed = |char_id: &str| crate::act19side::hidden::operator_allowed(requested, char_id);
    assist_friend.is_none_or(allowed)
        && squad_char_stats(state, squad)
            .iter()
            .all(|(id, _, _)| allowed(id))
}

pub(super) struct ApProtection {
    pub(super) in_period: bool,
    pub(super) fail_return: i64,
}

pub(super) fn ap_protection(
    package: &Package,
    now: i64,
    stage: &StandardBattleStage,
    entry: &DungeonStageEntry<'_>,
) -> ApProtection {
    let in_year5_chapter = stage.zone_id == year5::ZONE_ID;
    let in_period = ap_protect_period(package, &stage.zone_id, now)
        && !rank_passed(entry.get(DungeonStageField::State));
    let fail_return = if in_period {
        stage.ap_cost
    } else if in_year5_chapter {
        stage.ap_fail_return.min(stage.ap_cost.saturating_sub(1))
    } else {
        stage.ap_fail_return
    };
    ApProtection { in_period, fail_return }
}

/// 基础凭证会覆盖 pendingBattle，护送任务和门票必须在它之后写入。
pub(super) fn save_and_pay(state: &mut PlayerState, writes: &StartWrites<'_>) -> RuleResult {
    if let Some(task) = writes.escort_task {
        ext_set(state, &["battle", PENDING_BATTLE, "escortTask"], json!(task))?;
    }
    if let Some(entry) = writes.obsidian_entry {
        ext_set(state, &["battle", PENDING_BATTLE, "obsidian"], json!(entry))?;
        obsidian::pay(state, &entry)?;
    }
    Ok(())
}
