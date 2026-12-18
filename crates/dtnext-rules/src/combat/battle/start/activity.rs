//! 普通开战的活动资格、费用和凭证。各阶段由开战入口穿插在通用校验与扣费之间。

use dtnext_data::{Package, Record};
use dtnext_rules_core::activity::retro;
use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
use dtnext_state::{DungeonStageEntry, DungeonStageField, PlayerState};
use serde_json::{json, Value};

use dtnext_rules_core::squad::squad_char_stats;
use dtnext_rules_core::stage::resolve_stage;

use super::super::stage::ap_protect_period;
use super::{
    BattleStartOptions, FrozenActivities, ObsidianBattleEntry, StandardBattleStage, StartWrites,
    PENDING_BATTLE,
};
use crate::act20side::{self, battle as cart};
use crate::act3d0::battle as obsidian;
use crate::act46side::battle as snow_mountain;
use crate::activities::shared::sidestory::SideStory;
use crate::activities::shared::stages::{resolve_player_stage_at, stage_from_record, stage_record_at};
use crate::activity_checkin::year5;
use crate::ext::ext_set;
use crate::RuleError;

pub(super) fn quest_record<'a>(
    package: &'a Package,
    stage: &str,
    now: i64,
    is_retro: bool,
) -> Option<Record<'a>> {
    if is_retro && crate::act9d0::uses_shared_stages(package, stage) {
        package.record(RETRO_TABLE, RETRO_STAGE_LIST, stage)
    } else {
        stage_record_at(package, stage, now)
    }
}

pub(super) fn predefined_squad(stage: &str, record: &Record<'_>) -> bool {
    record.bool("IsPredefined") == Some(true)
        || (!crate::act11d0::stage_belongs(stage) && record.bool("IsHardPredefined") == Some(true))
}

pub(super) fn retro_allowed(requested: &str) -> bool {
    !crate::act32side::stage_belongs(requested)
        && SideStory::for_stage(requested).is_none_or(|story| story.allow_retro)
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
    ) -> Result<Option<(StandardBattleStage, Self)>, RuleError> {
        if options.is_retro
            && snow_mountain::stage_belongs(requested)
            && !snow_mountain::retro_stage(package, requested, now)
        {
            return Ok(None);
        }
        let act9d0_retro = crate::act9d0::uses_shared_stages(package, requested)
            && (options.is_retro || crate::act9d0::retro_stage(package, requested, now));
        let resolved = if let Some(stage) = interlock_stage {
            Some((stage, None))
        } else if act9d0_retro {
            crate::act9d0::retro_stage(package, requested, now)
                .then(|| crate::act9d0::retro_id(package, requested, now))
                .flatten()
                .filter(|id| retro::block_open(state, id))
                .and_then(|_| package.record(RETRO_TABLE, RETRO_STAGE_LIST, requested))
                .map(|row| (stage_from_record(package, requested, &row, now), None))
        } else if crate::act17side::is_stage(requested) {
            resolve_stage(package, requested).map(|stage| (stage, None))
        } else {
            resolve_player_stage_at(state, package, requested, now)
        };
        let Some((stage, obsidian_entry)) = resolved else {
            return Ok(None);
        };
        if requested.starts_with("act20side_sp") {
            return Ok(None);
        }
        let escort_task = if crate::act21side::escort_stage(package, requested) {
            if options.use_practice_ticket || options.is_replay {
                return Ok(None);
            }
            let Some(task) = crate::act21side::escort_task(state, package, requested, now)? else {
                return Ok(None);
            };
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
        let Some(entry) = &mut self.obsidian_entry else {
            return true;
        };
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
    ) -> Result<(), RuleError> {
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

pub(super) fn stage_available(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: &StandardBattleStage,
) -> bool {
    crate::act13side::stage_available(state, package, now, &stage.stage_id) != Some(false)
        && crate::open_server::v3::resource_zone_available(state, package, &stage.zone_id, now)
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
    pub(super) waive_cost: bool,
    pub(super) mark_protected: bool,
    pub(super) fail_return: i64,
}

pub(super) fn ap_protection(
    package: &Package,
    now: i64,
    stage: &StandardBattleStage,
    entry: &DungeonStageEntry<'_>,
) -> ApProtection {
    let in_year5_chapter = stage.zone_id == year5::ZONE_ID;
    // EP14 再战激励只在未通关时标记保护，仍在开战时扣除理智。
    let in_period = ap_protect_period(package, &stage.zone_id, now)
        && (!in_year5_chapter || entry.get(DungeonStageField::State).unwrap_or(0) < 2);
    let mainss = crate::mainss::is_stage(package, &stage.stage_id);
    let full_first_fail_refund = mainss && in_period && entry.get(DungeonStageField::State).unwrap_or(0) < 2;
    let fail_return = if full_first_fail_refund || (in_year5_chapter && in_period) {
        stage.ap_cost
    } else if in_year5_chapter {
        stage.ap_fail_return.min(stage.ap_cost.saturating_sub(1))
    } else {
        stage.ap_fail_return
    };
    ApProtection {
        in_period,
        waive_cost: in_period && !in_year5_chapter && !mainss,
        mark_protected: (in_period && !mainss) || full_first_fail_refund,
        fail_return,
    }
}

/// 基础凭证会覆盖 pendingBattle，护送任务和门票必须在它之后写入。
pub(super) fn save_and_pay(state: &mut PlayerState, writes: &StartWrites<'_>) -> Result<(), RuleError> {
    if let Some(task) = writes.escort_task {
        ext_set(state, &["battle", PENDING_BATTLE, "escortTask"], json!(task))?;
    }
    if let Some(entry) = writes.obsidian_entry {
        ext_set(state, &["battle", PENDING_BATTLE, "obsidian"], json!(entry))?;
        obsidian::pay(state, &entry)?;
    }
    Ok(())
}
