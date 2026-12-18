use dtnext_rules_core::tables::{RETRO_STAGE_LIST, RETRO_TABLE};
use super::*;

use super::stage::{ap_protect_period, owns_paradox_char, power_score_not_enough};

fn apply_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    writes: &StartWrites<'_>,
    ap_debit: i64,
    settlement_policy: Option<policy::Settlement>,
    six_star_run: bool,
) -> Result<(), RuleError> {
    if writes.escort_task.is_none() && !six_star_run {
        let mut entry = state.dungeon_stage_entry_with_defaults(writes.stage_id);
        let start_times = entry.get(DungeonStageField::StartTimes).unwrap_or(0) + 1;
        entry.set(DungeonStageField::StartTimes, start_times);
        if writes.is_practice {
            let practice_times = entry.get(DungeonStageField::PracticeTimes).unwrap_or(0) + 1;
            entry.set(DungeonStageField::PracticeTimes, practice_times);
        }
        state.put_dungeon_stage_entry(entry)?;
        // /quest/saveBattleReplay 通过最近一次可存录像的战斗反查 stageId。
        ext_set(
            state,
            &["battle", LAST_BATTLE],
            json!({
                "stageId": writes.stage_id,
                "battleId": writes.battle_id,
                "ts": writes.ts,
                "replayOrigin": archive::origin(package),
            }),
        )?;
    }
    write_pending_battle(
        state,
        &json!({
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
            "historicalRules": settlement_policy,
            "replayOrigin": archive::origin(package),
            "settled": 0,
        }),
    )?;
    if let Some(task) = writes.escort_task {
        ext_set(state, &["battle", PENDING_BATTLE, "escortTask"], json!(task))?;
    }
    if let Some(entry) = writes.obsidian_entry {
        ext_set(state, &["battle", PENDING_BATTLE, "obsidian"], json!(entry))?;
        obsidian::pay(state, &entry)?;
    }
    if writes.is_practice {
        if writes.practice_cost > 0 {
            dtnext_rules_core::item::Resource::Wallet(dtnext_state::WalletCurrency::PracticeTicket)
                .debit(state, None, "演习券", writes.practice_cost)?;
        }
    } else if ap_debit > 0 && !crate::item::debit_ap(state, writes.ts, ap_debit)? {
        return Err(RuleError::bad_request("理智不足，无法开始作战"));
    }
    Ok(())
}

/// battleStart 选项（各玩法入口共用的开战参数）。
#[derive(Debug, Clone, Default)]
pub struct BattleStartOptions<'a> {
    pub use_practice_ticket: bool,
    /// 助战干员的形态 ID（无助战时为 None）。
    pub assist_friend: Option<&'a str>,
    /// 是否代理作战（客户端 isReplay）。
    pub is_replay: bool,
    pub is_retro: bool,
}

/// 悖论开战的 outcome 与落档标记。
#[derive(Debug, Clone, Default)]
pub struct MiniBattleStart {
    pub outcome: StandardBattleStartOutcome,
    pub wrote: bool,
}

/// 悖论入口只接受请求干员对应的手册关卡，不能退化为普通关卡或无凭证成功响应。
pub fn paradox_battle_start(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    char_id: &str,
    stage_id: Option<&str>,
    squad: &Value,
    battle_id: &str,
) -> Result<MiniBattleStart, RuleError> {
    let rejected = || MiniBattleStart {
        outcome: StandardBattleStartOutcome {
            result: 1,
            ..Default::default()
        },
        wrote: false,
    };
    let Some(package) = package else {
        return Ok(rejected());
    };
    let stage_id = stage_id.unwrap_or("");
    let Some(meta) = paradox_meta(package, stage_id) else {
        return Ok(rejected());
    };
    if meta.char_id != char_id {
        return Ok(rejected());
    }
    let outcome = battle_start_checked(
        state,
        Some(package),
        now,
        stage_id,
        true,
        &BattleStartOptions::default(),
        squad,
        battle_id,
        None,
        ApMode::Standard,
    )?;
    Ok(MiniBattleStart {
        wrote: outcome.result == 0,
        outcome,
    })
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
) -> Result<StandardBattleStartOutcome, RuleError> {
    quest_start(state, package, now, stage_id, options, squad, battle_id, ApMode::Standard)
}

/// Start a native sandbox run, independently of the generic practice flag.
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
) -> Result<StandardBattleStartOutcome, RuleError> {
    let rejected = StandardBattleStartOutcome { result: 1, ..Default::default() };
    let Some(package) = package else { return Ok(rejected); };
    if options.use_practice_ticket || options.is_replay
        || !crate::six_star::valid_simulation_selection(package, stage, tags)
        || state.get_i64(&[DUNGEON, "stages", stage, "state"]).unwrap_or(0) < 2
    {
        return Ok(rejected);
    }
    quest_start(state, Some(package), now, stage, options, squad, battle_id, ApMode::SixStar)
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
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
    ap_mode: ApMode,
) -> Result<StandardBattleStartOutcome, RuleError> {
    let rejected = || StandardBattleStartOutcome {
        result: 1,
        ..Default::default()
    };
    if options.is_replay && load_battle_replay(state, stage_id.trim()).is_empty() {
        return Ok(rejected());
    }
    if let Some(package) = package {
        if let Some(stage) = resolve_stage_at(package, stage_id.trim(), now) {
            if stage.is_campaign() {
                return Ok(rejected());
            }
            let record = if options.is_retro && crate::act9d0::uses_shared_stages(package, &stage.stage_id) {
                package.record(RETRO_TABLE, RETRO_STAGE_LIST, &stage.stage_id)
            } else {
                stage_record_at(package, &stage.stage_id, now)
            };
            if let Some(record) = record {
                // 剧情关走独立结算；能否演习/代理由能力字段决定，不能从费用为零推断。
                if record.bool("IsStoryOnly") == Some(true)
                    || (options.use_practice_ticket && record.bool("CanPractice") != Some(true))
                    || (options.is_replay && record.bool("CanBattleReplay") != Some(true))
                {
                    return Ok(rejected());
                }
                let predefined = record.bool("IsPredefined") == Some(true)
                    || (!crate::act11d0::stage_belongs(&stage.stage_id)
                        && record.bool("IsHardPredefined") == Some(true));
                if !standard_squad_valid(state, squad, predefined) {
                    return Ok(rejected());
                }
            }
        }
    }
    battle_start_checked(
        state, package, now, stage_id, false, options, squad, battle_id, None, ap_mode,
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
) -> Result<StandardBattleStartOutcome, RuleError> {
    let stage_id = stage.stage_id.clone();
    let record = stage_record_at(package, &stage_id, now);
    if (options.use_practice_ticket && record.and_then(|row| row.bool("CanPractice")) != Some(true))
        || (options.is_replay && record.and_then(|row| row.bool("CanBattleReplay")) != Some(true))
    {
        return Ok(StandardBattleStartOutcome { result: 1, ..Default::default() });
    }
    battle_start_checked(
        state, Some(package), now, &stage_id, false, options, squad, battle_id, Some(stage), ApMode::Standard,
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
) -> Result<StandardBattleStartOutcome, RuleError> {
    let rejected = || StandardBattleStartOutcome { result: 1, ..Default::default() };
    let Some(package) = package else { return Ok(rejected()); };
    let Some(record) = package.record(STAGE_TABLE, STAGES_CONTAINER, stage_id) else {
        return Ok(rejected());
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
        return Ok(rejected());
    }
    let mut draft = state.fork();
    crate::campaign::refresh(&mut draft, package, now)?;
    let kind = match crate::campaign::validate_campaign_stage(&mut draft, package, now, stage_id) {
        Ok(kind) => kind,
        Err(_) => return Ok(rejected()),
    };
    let outcome = battle_start_checked(
        &mut draft, Some(package), now, stage_id, false, options, squad, battle_id, None, ApMode::Standard,
    )?;
    if outcome.result == 0 {
        ext_set(&mut draft, &["battle", PENDING_BATTLE, "campaignKind"], json!(kind.as_i64()))?;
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

/// 开战预览和实际扣费共用这次只读计算。
#[allow(clippy::too_many_arguments)]
pub(super) fn battle_fee(
    state: &mut PlayerState, package: &Package, now: i64, stage: &StandardBattleStage,
    effective_policy: &policy::AtStart, use_practice_ticket: bool, is_interlock: bool,
    ap_mode: ApMode,
) -> BattleFee {
    let entry = state.dungeon_stage_entry_with_defaults(&stage.stage_id);
    let no_cost = entry.get(DungeonStageField::NoCostCount).unwrap_or(0) == 1;
    let in_year5_chapter = stage.zone_id == year5::ZONE_ID;
    // EP14 再战激励只在未通关时标记保护，仍在开战时扣除理智。
    let in_ap_protect_period = ap_protect_period(package, &stage.zone_id, now)
        && (!in_year5_chapter || entry.get(DungeonStageField::State).unwrap_or(0) < 2);
    let mainss = crate::mainss::is_stage(package, &stage.stage_id);
    let full_first_fail_refund = mainss && in_ap_protect_period
        && entry.get(DungeonStageField::State).unwrap_or(0) < 2;
    let ap_protected = no_cost
        || (in_ap_protect_period && !in_year5_chapter && !mainss)
        || stage.ap_cost == 0
        || use_practice_ticket;
    let is_six_star_run = ap_mode == ApMode::SixStar;
    let deferred_ap = matches!(ap_mode, ApMode::Sequential | ApMode::Multiple);
    let ap_charged = if (ap_protected || is_six_star_run) && !deferred_ap { 0 } else { stage.ap_cost };
    let full_refund = effective_policy.settlement.full_failure_refund && !stage.is_campaign() && !is_interlock;
    let mut ap_fail_return = stage.ap_fail_return;
    if full_refund || no_cost || full_first_fail_refund || (in_year5_chapter && in_ap_protect_period) {
        ap_fail_return = stage.ap_cost;
    } else if in_year5_chapter {
        ap_fail_return = ap_fail_return.min(stage.ap_cost.saturating_sub(1));
    }
    if stage.ap_cost == 0 || use_practice_ticket || is_six_star_run {
        ap_fail_return = 0;
    }
    // 参考实现口径：免理智 / 保护期置 1，但 0 理智关与演习不标记保护。
    let is_ap_protect =
        if (no_cost || (in_ap_protect_period && !mainss) || full_first_fail_refund)
            && stage.ap_cost > 0 && !use_practice_ticket && !is_six_star_run {
            1
        } else {
            0
        };
    let ap_debit = if ap_mode == ApMode::Multiple {
        ap_fail_return = ap_charged;
        0
    } else if ap_mode == ApMode::Sequential {
        ap_fail_return = if full_refund || is_ap_protect != 0 {
            ap_charged
        } else {
            ap_fail_return.clamp(0, ap_charged.saturating_sub(1))
        };
        ap_charged - ap_fail_return
    } else {
        ap_charged
    };
    BattleFee { no_cost, in_ap_protect_period, ap_charged, ap_fail_return, is_ap_protect, ap_debit }
}

/// battleStart 内核：`addon_stage` 标记本次开战是否经干员密录（悖论模拟）入口。
#[allow(clippy::too_many_arguments)]
fn battle_start_checked(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
    addon_stage: bool,
    options: &BattleStartOptions<'_>,
    squad: &Value,
    battle_id: &str,
    interlock_stage: Option<StandardBattleStage>,
    ap_mode: ApMode,
) -> Result<StandardBattleStartOutcome, RuleError> {
    let use_practice_ticket = options.use_practice_ticket;
    let is_interlock = interlock_stage.is_some();
    let requested = stage_id.trim();
    let rejected = StandardBattleStartOutcome {
        result: 1,
        battle_id: String::new(),
        ..Default::default()
    };
    if requested.is_empty()
        || (options.is_retro
            && (act32side::stage_belongs(requested)
                || SideStory::for_stage(requested).is_some_and(|story| !story.allow_retro)))
    {
        return Ok(rejected);
    }
    let Some(package) = package else {
        return Ok(rejected);
    };
    if options.is_retro && snow_mountain::stage_belongs(requested)
        && !snow_mountain::retro_stage(package, requested, now)
    {
        return Ok(rejected);
    }
    let act9d0_retro = crate::act9d0::uses_shared_stages(package, requested)
        && (options.is_retro || crate::act9d0::retro_stage(package, requested, now));
    let resolved = if let Some(stage) = interlock_stage {
        Some((stage, None))
    } else if act9d0_retro {
        crate::act9d0::retro_stage(package, requested, now)
            .then(|| crate::act9d0::retro_id(package, requested, now))
            .flatten()
            .filter(|id| crate::retro::flag(state, &["retro", "block", id, "open"]))
            .and_then(|_| package.record(RETRO_TABLE, RETRO_STAGE_LIST, requested))
            .map(|row| (stage_from_record(package, requested, &row, Some(now)), None))
    } else if crate::act17side::is_stage(requested) {
        resolve_stage(package, requested).map(|stage| (stage, None))
    } else {
        resolve_player_stage_at(state, package, requested, now)
    };
    let Some((stage, mut obsidian_entry)) = resolved else {
        return Ok(rejected);
    };
    if requested.starts_with("act20side_sp") {
        return Ok(rejected);
    }
    let escort_task = if crate::act21side::escort_stage(package, requested) {
        if use_practice_ticket || options.is_replay {
            return Ok(rejected);
        }
        let Some(task) = crate::act21side::escort_task(state, package, requested, now)? else {
            return Ok(rejected);
        };
        Some(task)
    } else {
        None
    };
    let fixed_wolumonde_squad = matches!(requested, "act11d0_s01#f#" | "act11d0_s02#f#");
    if fixed_wolumonde_squad && options.assist_friend.is_some_and(|id| !id.is_empty()) {
        return Ok(rejected);
    }
    // 悖论模拟只允许从 /charBuild/addonStage 开战。
    let paradox = paradox_meta(package, &stage.stage_id);
    if addon_stage != paradox.is_some() {
        return Ok(rejected);
    }
    if let Some(meta) = paradox {
        if meta.unlock_ts > 0 && now < meta.unlock_ts {
            return Ok(rejected);
        }
        if !owns_paradox_char(state, &meta) {
            return Ok(rejected);
        }
    }
    if crate::act13side::stage_available(state, package, now, &stage.stage_id) == Some(false)
        || !crate::open_server::v3::resource_zone_available(state, package, &stage.zone_id, now)
    {
        return Ok(rejected);
    }
    // 解锁条件：StageData.UnlockCondition（如 camp_01 需要 main_01-05 通关、main_0x-01 需要前置关 COMPLETE）。
    if !stage_conditions_satisfied(state, &stage.unlock_conditions) {
        return Ok(rejected);
    }
    if matches!(requested, "act19side_s01" | "act19side_s02") {
        let allowed = |char_id: &str| crate::act19side::hidden::operator_allowed(requested, char_id);
        if options.assist_friend.is_some_and(|id| !allowed(id))
            || squad_char_stats(state, squad)
                .iter()
                .any(|(id, _, _)| !allowed(id))
        {
            return Ok(rejected);
        }
    }
    // 开局条件（stageStartConds）：如 8-16 / 14-19 要求编队带「精英二阿米娅」。
    // isNotPass=true 表示只在关卡未通关时校验（见 StageStartCond 注释）。
    if let Some(cond) = stage_start_cond(package, &stage.stage_id) {
        let cleared = state
            .get_i64(&[DUNGEON, "stages", stage.stage_id.as_str(), "state"])
            .unwrap_or(0);
        if !(cond.is_not_pass && cleared >= 2) {
            let stats = squad_char_stats(state, squad);
            let satisfied = cond.require_chars.iter().all(|(char_id, need)| {
                stats
                    .iter()
                    .any(|(id, phase, _)| id == char_id && phase >= need)
            });
            if !satisfied {
                return Ok(rejected);
            }
        }
    }
    let effective_policy = policy::at_start(package, now)?;
    let practice_cost = if effective_policy.free_practice {
        0
    } else {
        stage.practice_ticket_cost.max(0)
    };
    if use_practice_ticket && practice_cost > 0 {
        let held = state.get_i64(&["status", "practiceTicket"]).unwrap_or(0);
        if held < practice_cost {
            return Ok(rejected);
        }
    }
    if let Some(entry) = &mut obsidian_entry {
        if use_practice_ticket {
            entry.ticket_cost = 0;
            entry.ticket_fail_return = 0;
        } else if !obsidian::can_pay(state, entry) {
            return Ok(rejected);
        }
    }
    let is_six_star_run = ap_mode == ApMode::SixStar;
    let deferred_ap = matches!(ap_mode, ApMode::Sequential | ApMode::Multiple);
    let BattleFee { no_cost, in_ap_protect_period, ap_charged, ap_fail_return, is_ap_protect, ap_debit } =
        battle_fee(state, package, now, &stage, &effective_policy, use_practice_ticket, is_interlock, ap_mode);
    if ap_charged > 0 && crate::item::current_ap(state, now) < stage.ap_cost {
        return Ok(rejected);
    }
    let activities = if is_six_star_run {
        None
    } else {
        let Some(activities) = activity::Start::freeze(state, package, now, &stage.stage_id, options)? else {
            return Ok(rejected);
        };
        Some(activities)
    };
    if deferred_ap && !continuous::debit_ap(state, now, ap_debit)? {
        return Ok(rejected);
    }
    let login_time = dtnext_rules_core::report::login_time_of(state);
    apply_start(
        state,
        Some(package),
        &StartWrites {
            stage_id: &stage.stage_id,
            battle_id,
            is_practice: use_practice_ticket,
            ap_charged,
            ap_fail_return,
            practice_cost,
            login_time,
            squad: if fixed_wolumonde_squad { &Value::Null } else { squad },
            ts: now,
            assist_friend: options.assist_friend,
            is_replay: options.is_replay,
            obsidian_entry,
            escort_task: escort_task.as_deref(),
        },
        if deferred_ap { 0 } else { ap_debit },
        Some(effective_policy.settlement),
        is_six_star_run,
    )?;
    if is_six_star_run {
        ext_set(state, &["battle", PENDING_BATTLE, "sixStarSimulation"], json!(true))?;
    }
    if ap_mode == ApMode::Sequential && no_cost {
        state.set_dungeon_stage(&stage.stage_id, DungeonStageField::NoCostCount, 0)?;
        ext_set(state, &["battle", PENDING_BATTLE, "continuousApShield"], json!(true))?;
    }
    if options.is_retro {
        ext_set(state, &["battle", PENDING_BATTLE, "isRetro"], json!(true))?;
    }
    if act9d0_retro {
        ext_set(state, &["battle", PENDING_BATTLE, "act9d0Retro"], json!(true))?;
    }
    if crate::act12side::is_stage(&stage.stage_id) {
        crate::act12side::on_battle_start(state, package, now, &stage.stage_id, use_practice_ticket)?;
        let charms = crate::act12side::battle_charms(
            state, package, now, &stage.stage_id, options.is_replay,
        );
        ext_set(state, &["battle", PENDING_BATTLE, "act12Charms"], json!(charms))?;
    }
    if let Some(activities) = activities {
        activities.save(state)?;
    }
    if !use_practice_ticket && !is_six_star_run {
        crate::act25side::prepare_battle(state, package, now, &stage.stage_id)?;
    }
    if act20side::stage_belongs(&stage.stage_id) {
        let parts = cart::configured_parts(state, package, &stage.stage_id, options.is_replay);
        ext_set(state, &["battle", PENDING_BATTLE, "cartParts"], json!(parts))?;
    }
    // 剿灭预扣的理智可能全额退还，实际消耗在歼灭数结算时才确定。
    if !stage.is_campaign() {
        crate::mission_progress::on_cost_ap(state, package, ap_debit)?;
    }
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
        obsidian_entry,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn battle_start_replay(
    state: &mut PlayerState,
    package: Option<&Package>,
    now: i64,
    stage_id: &str,
    battle_id: &str,
    is_practice: bool,
    ap_charged: i64,
    ap_fail_return: i64,
    practice_cost: i64,
    login_time: i64,
    squad: &Value,
    assist_friend: Option<&str>,
    is_replay: bool,
) -> Result<(), RuleError> {
    apply_start(
        state,
        package,
        &StartWrites {
            stage_id,
            battle_id,
            is_practice,
            ap_charged,
            ap_fail_return,
            practice_cost,
            login_time,
            squad,
            ts: now,
            assist_friend,
            is_replay,
            obsidian_entry: None,
            escort_task: None,
        },
        ap_charged,
        None,
        false,
    )?;
    if let Some(package) = package {
        crate::mission_progress::on_cost_ap(state, package, ap_charged)?;
    }
    Ok(())
}
