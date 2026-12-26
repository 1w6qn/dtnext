use super::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_state::DungeonStageEntry;
use super::activity::Start as FrozenActivities;
use super::stage::{owns_paradox_char, power_score_not_enough};

mod activity {
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::activity::retro;
    use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
    use dtnext_state::{DungeonStageEntry, DungeonStageField};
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
        ) -> RuleResult<Option<(StandardBattleStage, Self)>> {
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
                    .and_then(|row| stage_from_record(package, requested, &row, now))
                    .map(|stage| (stage, None))
            } else if crate::act17side::is_stage(requested) {
                resolve_stage(package, requested).map(|stage| (stage, None))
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
            && (!in_year5_chapter || entry.get(DungeonStageField::State) < 2);
        let mainss = crate::mainss::is_stage(package, &stage.stage_id);
        let full_first_fail_refund = mainss && in_period && entry.get(DungeonStageField::State) < 2;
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
}

fn apply_start(
    state: &mut PlayerState,
    package: &Package,
    writes: &StartWrites<'_>,
    ap_debit: i64,
    stage_entry: Option<DungeonStageEntry<'_>>,
) -> RuleResult {
    if let Some(mut entry) = stage_entry {
        let start_times = entry.get(DungeonStageField::StartTimes) + 1;
        entry.set(DungeonStageField::StartTimes, start_times);
        if writes.is_practice {
            let practice_times = entry.get(DungeonStageField::PracticeTimes) + 1;
            entry.set(DungeonStageField::PracticeTimes, practice_times);
        }
        state.put_dungeon_stage_entry(entry)?;
        ext_set(
            state,
            &["battle", LAST_BATTLE],
            json!({
                "stageId": writes.stage_id,
                "battleId": writes.battle_id,
                "ts": writes.ts,
                "replayOrigin": archive::origin(Some(package)),
            }),
        )?;
    }
    let notices = continuous::outstanding_notices(state)?;
    crate::system_push::enqueue_messages(state, notices)?;
    ext_set(
        state,
        &["battle", PENDING_BATTLE],
        json!({
            "entry": "standard",
            "stageId": writes.stage_id,
            "battleId": writes.battle_id,
            "isPractice": writes.is_practice,
            "apCharged": writes.ap_charged,
            "apFailReturn": writes.ap_fail_return,
            "practiceCost": writes.practice_cost,
            "loginTime": writes.login_time,
            "squad": writes.squad,
            "assistFriend": writes.assist_friend,
            "isReplay": if writes.is_replay { 1 } else { 0 },
            "ts": writes.ts,
            "replayOrigin": archive::origin(Some(package)),
            "settled": 0,
        }),
    )?;
    activity::save_and_pay(state, writes)?;
    if writes.is_practice {
        dtnext_rules_core::item::practice::refresh(state, package, writes.ts)?;
        if writes.practice_cost > 0 {
            dtnext_rules_core::item::Resource::Wallet(dtnext_state::WalletCurrency::PracticeTicket)
                .debit(state, None, "演习券", writes.practice_cost)?;
        }
    } else if ap_debit > 0 && !dtnext_rules_core::item::debit_ap(state, Some(package), writes.ts, ap_debit)? {
        return Err(RuleError::bad_request("理智不足，无法开始作战"));
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct BattleStartOptions<'a> {
    pub use_practice_ticket: bool,
    pub assist_friend: Option<&'a str>,
    pub is_replay: bool,
    pub is_retro: bool,
}

pub fn paradox_battle_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_id: &str,
    stage_id: &str,
    squad: &Value,
    battle_id: &str,
) -> RuleResult<StandardBattleStartOutcome> {
    let Some(package) = package else { return Ok(StandardBattleStartOutcome::rejected()); };
    battle_start_checked(
        state, package, now, stage_id, Some(char_id), &BattleStartOptions::default(),
        squad, battle_id, None, ApMode::Standard,
    )
}

/// 标准关卡入口；剿灭必须通过专用入口保存当期开战规则。
pub fn battle_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
) -> RuleResult<StandardBattleStartOutcome> {
    let Some(package) = package else { return Ok(StandardBattleStartOutcome::rejected()); };
    quest_start(state, package, now, stage_id, options, squad, battle_id, ApMode::Standard)
}

#[allow(clippy::too_many_arguments)]
pub fn six_star_battle_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage: &str,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
    tags: &[String],
) -> RuleResult<StandardBattleStartOutcome> {
    let Some(package) = package else { return Ok(StandardBattleStartOutcome::rejected()); };
    if options.use_practice_ticket || options.is_replay
        || !crate::six_star::valid_simulation_selection(package, stage, tags)
        || !stage_cleared(state, stage)
    {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    quest_start(state, package, now, stage, options, squad, battle_id, ApMode::SixStar)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ApMode {
    Standard,
    SixStar,
    Sequential,
    Multiple,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn quest_start(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
    ap_mode: ApMode,
) -> RuleResult<StandardBattleStartOutcome> {
    let stage_id = stage_id.trim();
    if options.is_replay && load_battle_replay(state, stage_id).is_empty() {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    if let Some(stage) = resolve_stage_at(package, stage_id, now) {
        if stage.is_campaign() {
            return Ok(StandardBattleStartOutcome::rejected());
        }
        let record = activity::quest_record(package, &stage.stage_id, now, options.is_retro);
        if let Some(record) = record {
            // 剧情关走独立结算；能否演习/代理由能力字段决定，不能从费用为零推断。
            if record.bool("IsStoryOnly") == Some(true)
                || (options.use_practice_ticket && record.bool("CanPractice") != Some(true))
                || (options.is_replay && record.bool("CanBattleReplay") != Some(true))
            {
                return Ok(StandardBattleStartOutcome::rejected());
            }
            let predefined = activity::predefined_squad(&stage.stage_id, &record);
            if !standard_squad_valid(state, squad, predefined) {
                return Ok(StandardBattleStartOutcome::rejected());
            }
        }
    }
    battle_start_checked(
        state, package, now, stage_id, None, options, squad, battle_id, None, ap_mode,
    )
}

pub(crate) fn start_interlock(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage: StandardBattleStage,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
) -> RuleResult<StandardBattleStartOutcome> {
    let stage_id = stage.stage_id.clone();
    let record = stage_record_at(package, &stage_id, now);
    if (options.use_practice_ticket && record.and_then(|row| row.bool("CanPractice")) != Some(true))
        || (options.is_replay && record.and_then(|row| row.bool("CanBattleReplay")) != Some(true))
    {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    battle_start_checked(
        state, package, now, &stage_id, None, options, squad, battle_id, Some(stage), ApMode::Standard,
    )
}

/// 剿灭入口按内容包开放窗口校验，并将关卡类别固定到凭证，避免跨轮换结算换档。
#[allow(clippy::too_many_arguments)]
pub fn campaign_battle_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
) -> RuleResult<StandardBattleStartOutcome> {
    let Some(package) = package else { return Ok(StandardBattleStartOutcome::rejected()); };
    let Some(record) = package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id) else {
        return Ok(StandardBattleStartOutcome::rejected());
    };
    // 退役后的剿灭战模拟仍是正式作战，不能把训练开放表当作演习资格。
    let predefined = record.bool("IsPredefined") == Some(true)
        || record.bool("IsHardPredefined") == Some(true);
    if (options.use_practice_ticket && record.bool("CanPractice") != Some(true))
        || (options.is_replay
            && (record.bool("CanBattleReplay") != Some(true)
                || load_battle_replay(state, stage_id).is_empty()))
        || !standard_squad_valid(state, squad, predefined)
    {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    let mut draft = state.fork();
    crate::campaign::refresh(&mut draft, package, now)?;
    let kind = match crate::campaign::validate_campaign_stage(&mut draft, package, now, stage_id) {
        Ok(kind) => kind,
        Err(_) => return Ok(StandardBattleStartOutcome::rejected()),
    };
    let outcome = battle_start_checked(
        &mut draft, package, now, stage_id, None, options, squad, battle_id, None, ApMode::Standard,
    )?;
    if outcome.result == 0 {
        ext_set(&mut draft, &["battle", PENDING_BATTLE, "campaignKind"], json!(kind.as_i64()))?;
        if !options.is_replay && !options.use_practice_ticket {
            super::replay::clear_missing_replay_flag(&mut draft, stage_id)?;
        }
        *state = draft;
    }
    Ok(outcome)
}

pub(super) struct BattleFee {
    no_cost: bool,
    in_ap_protect_period: bool,
    pub(super) ap_charged: i64,
    pub(super) ap_fail_return: i64,
    is_ap_protect: i64,
    ap_debit: i64,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn battle_fee(
    entry: &DungeonStageEntry<'_>, package: &Package, now: i64, stage: &StandardBattleStage,
    use_practice_ticket: bool,
    ap_mode: ApMode,
) -> BattleFee {
    let no_cost = entry.get(DungeonStageField::NoCostCount) == 1;
    let protection = activity::ap_protection(package, now, stage, entry);
    let in_ap_protect_period = protection.in_period;
    let ap_protected = no_cost || protection.waive_cost || stage.ap_cost == 0 || use_practice_ticket;
    let is_six_star_run = ap_mode == ApMode::SixStar;
    let deferred_ap = matches!(ap_mode, ApMode::Sequential | ApMode::Multiple);
    let ap_charged = if (ap_protected || is_six_star_run) && !deferred_ap { 0 } else { stage.ap_cost };
    let mut ap_fail_return = if no_cost {
        stage.ap_cost
    } else {
        protection.fail_return
    };
    if stage.ap_cost == 0 || use_practice_ticket || is_six_star_run {
        ap_fail_return = 0;
    }
    let is_ap_protect =
        if (no_cost || protection.mark_protected)
            && stage.ap_cost > 0 && !use_practice_ticket && !is_six_star_run {
            1
        } else {
            0
        };
    let ap_debit = if ap_mode == ApMode::Multiple {
        ap_fail_return = ap_charged;
        0
    } else if ap_mode == ApMode::Sequential {
        ap_fail_return = if is_ap_protect != 0 {
            ap_charged
        } else {
            ap_fail_return.clamp(0, ap_charged)
        };
        ap_charged - ap_fail_return
    } else {
        ap_charged
    };
    BattleFee { no_cost, in_ap_protect_period, ap_charged, ap_fail_return, is_ap_protect, ap_debit }
}

fn stage_start_squad_allowed(
    state: &mut PlayerState, package: &Package, stage: &str, squad: &Value,
) -> bool {
    let condition = match stage_start_cond(package, stage) {
        Ok(Some(condition)) => condition,
        Ok(None) => return true,
        Err(_) => return false,
    };
    if condition.is_not_pass && stage_cleared(state, stage) {
        return true;
    }
    let stats = squad_char_stats(state, squad);
    condition.require_chars.iter().all(|(char_id, need)| {
        stats.iter().any(|(id, phase, _)| id == char_id && phase >= need)
    })
}

#[allow(clippy::too_many_arguments)]
fn battle_start_checked(
    state: &mut PlayerState,
    package: &Package,
    now: i64,
    stage_id: &str,
    addon_char_id: Option<&str>,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
    interlock_stage: Option<StandardBattleStage>,
    ap_mode: ApMode,
) -> RuleResult<StandardBattleStartOutcome> {
    let use_practice_ticket = options.use_practice_ticket;
    let is_interlock = interlock_stage.is_some();
    let requested = stage_id.trim();
    if requested.is_empty()
        || (options.is_retro && !activity::retro_allowed(requested))
        || (use_practice_ticket && options.is_replay)
    {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    let Some((stage, mut entry)) =
        activity::Entry::resolve(state, package, now, requested, options, interlock_stage)?
    else {
        return Ok(StandardBattleStartOutcome::rejected());
    };
    // 悖论模拟只允许从 /charBuild/addonStage 开战。
    let paradox = paradox_meta(package, &stage.stage_id);
    if addon_char_id != paradox.as_ref().map(|meta| meta.char_id.as_str()) {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    if let Some(meta) = paradox {
        if meta.unlock_ts > 0 && now < meta.unlock_ts {
            return Ok(StandardBattleStartOutcome::rejected());
        }
        if !owns_paradox_char(state, &meta) {
            return Ok(StandardBattleStartOutcome::rejected());
        }
    }
    if !activity::stage_available(state, package, now, &stage) {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    if !stage_conditions_satisfied(state, &stage.unlock_conditions) {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    if !activity::squad_allowed(state, requested, squad, options.assist_friend) {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    // 8-16 等关卡要求编队中有精二阿米娅，普通前置关卡条件无法表达。
    if !stage_start_squad_allowed(state, package, &stage.stage_id, squad) {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    if !use_practice_ticket && !is_interlock {
        let may_first = dtnext_rules_core::activity::stage_state(state, &stage.stage_id) != COMPLETE_STATE;
        if ap_mode != ApMode::SixStar {
            policy::require_event_drops(package, &stage, now, may_first)?;
        }
        if !options.is_retro {
            crate::act9d0::require_battle_coins(package, &stage, now, may_first, None)?;
        }
    }
    let practice_cost = if use_practice_ticket {
        let Some(record) = activity::quest_record(package, &stage.stage_id, now, options.is_retro)
            .filter(|record| record.bool("CanPractice") == Some(true))
        else {
            return Ok(StandardBattleStartOutcome::rejected());
        };
        let cost = policy::practice_cost(record)?;
        if cost > 0 && dtnext_rules_core::item::practice::balance_at(state, package, now) < cost {
            return Ok(StandardBattleStartOutcome::rejected());
        }
        cost
    } else {
        0
    };
    if !entry.prepare_tickets(state, use_practice_ticket) {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    let is_six_star_run = ap_mode == ApMode::SixStar;
    let deferred_ap = matches!(ap_mode, ApMode::Sequential | ApMode::Multiple);
    let progress = state.dungeon_stage_entry_with_defaults(&stage.stage_id)?;
    let BattleFee { no_cost, in_ap_protect_period, ap_charged, ap_fail_return, is_ap_protect, ap_debit } =
        battle_fee(&progress, package, now, &stage, use_practice_ticket, ap_mode);
    if ap_charged > 0 && !stage.is_campaign() && ap_mode != ApMode::Multiple {
        policy::require_refund(package)?;
        if !is_interlock {
            policy::agreed_value(None, ap_fail_return.clamp(0, ap_charged), ap_charged,
                "当前原包无法确认作战失败的理智返还，未扣理智")?;
        }
    }
    if !use_practice_ticket && !stage.is_campaign() && !is_interlock && !is_six_star_run {
        if stage.exp_gain > 0 || stage.gold_gain > 0 {
            super::complete_gain_bonus(package)?;
        }
        policy::require_favor(package, 2)?;
        policy::require_favor(package, COMPLETE_STATE)?;
        for favor in [stage.pass_favor, stage.complete_favor] {
            policy::agreed_value(None, favor, ap_charged,
                "当前原包无法确认本关信赖是否按实际消耗理智结算，未扣理智")?;
        }
    }
    if ap_charged > 0 && dtnext_rules_core::item::current_ap(state, Some(package), now) < stage.ap_cost {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    let activities = if is_six_star_run {
        None
    } else {
        let Some(activities) = FrozenActivities::freeze(state, package, now, &stage.stage_id, options)? else {
            return Ok(StandardBattleStartOutcome::rejected());
        };
        Some(activities)
    };
    if deferred_ap && !continuous::debit_ap(state, Some(package), now, ap_debit)? {
        return Ok(StandardBattleStartOutcome::rejected());
    }
    let compatibility = if ap_mode == ApMode::Standard && !use_practice_ticket && !options.is_replay
        && !options.is_retro && !is_interlock && !stage.is_campaign() && addon_char_id.is_none()
        && entry.obsidian_entry.is_none() && entry.escort_task.is_none()
    {
        compatibility::quote(state, package, &stage, now).filter(|quote| {
            quote.supports_sync()
                && stage_start_squad_allowed(state, package, &quote.lower.stage_id, squad)
        })
    } else { None };
    let login_time = dtnext_rules_core::report::login_time_of(state);
    apply_start(
        state,
        package,
        &StartWrites {
            stage_id: &stage.stage_id,
            battle_id,
            is_practice: use_practice_ticket,
            ap_charged,
            ap_fail_return,
            practice_cost,
            login_time,
            squad: entry.pending_squad(squad),
            ts: now,
            assist_friend: options.assist_friend,
            is_replay: options.is_replay,
            obsidian_entry: entry.obsidian_entry,
            escort_task: entry.escort_task.as_deref(),
        },
        if deferred_ap { 0 } else { ap_debit },
        (entry.escort_task.is_none() && !is_six_star_run).then_some(progress),
    )?;
    if let Some(compatibility) = compatibility {
        compatibility.freeze(state)?;
    }
    if is_six_star_run {
        ext_set(state, &["battle", PENDING_BATTLE, "sixStarSimulation"], json!(true))?;
    }
    if ap_mode == ApMode::Sequential && no_cost {
        state.set_dungeon_stage(&stage.stage_id, DungeonStageField::NoCostCount, 0)?;
        ext_set(state, &["battle", PENDING_BATTLE, "continuousApShield"], json!(true))?;
    }
    entry.save_setup(state, package, now, &stage.stage_id, options, activities)?;
    Ok(StandardBattleStartOutcome {
        result: 0,
        stage_id: stage.stage_id.clone(),
        battle_id: battle_id.to_string(),
        ap_charged,
        practice_cost,
        login_time,
        ap_fail_return,
        is_ap_protect,
        in_ap_protect_period,
        notify_power_score_not_enough_if_failed: power_score_not_enough(state, &stage, squad),
        obsidian_entry: entry.obsidian_entry,
    })
}
