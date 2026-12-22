//! Standard stage conditions, original-package policy and the frozen lower-stage receipt.

pub mod stage {
    use dtnext_rules_core::some_or;
    use super::super::*;

    // 助战通过独立字段传递，不参与编队条件。isNotPass 暂按仅未通关时校验解释，未经真机确认。
    #[derive(Debug, Clone, Default)]
    pub(in super::super) struct StageStartCond {
        pub(in super::super) require_chars: Vec<(String, i64)>,
        pub(in super::super) is_not_pass: bool,
    }

    pub(in super::super) fn stage_start_cond(package: &Package, stage_id: &str) -> Option<StageStartCond> {
        let record = package.record(STAGE_TABLE, STAGE_START_CONDS_CONTAINER, stage_id)?;
        let mut require_chars = Vec::new();
        if let Some(list) = record.list("RequireChars") {
            for entry in list.records() {
                let char_id = some_or!(entry.str("CharId"), continue);
                if char_id.trim().is_empty() {
                    continue;
                }
                let phase = entry.i64_or_zero("EvolvePhase").max(0);
                require_chars.push((char_id.to_string(), phase));
            }
        }
        if require_chars.is_empty() {
            return None;
        }
        Some(StageStartCond {
            require_chars,
            is_not_pass: record.bool("IsNotPass").unwrap_or(false),
        })
    }

    pub(in super::super) fn ap_protect_period(package: &Package, zone_id: &str, now: i64) -> bool {
        if zone_id.trim().is_empty() {
            return false;
        }
        let record = some_or!(package.record(STAGE_TABLE, AP_PROTECT_ZONE_CONTAINER, zone_id), return false);
        let list = some_or!(record.list("TimeRanges"), return false);
        list.records()
            .any(|entry| {
                let start = entry.i64_or_zero("StartTs");
                let end = entry.i64_or_zero("EndTs");
                start > 0 && end > 0 && now >= start && now <= end
            })
    }

    // DangerLevel 形如「精英2 LV.30」，只取末尾的等级数字。
    fn danger_level_number(danger: &str) -> Option<i64> {
        let tail: String = danger.chars().rev().take(2).collect();
        let digits: String = tail.chars().rev().collect::<String>().replace('.', "");
        digits.parse::<i64>().ok()
    }

    // 战力不足只影响客户端提示，不影响开战资格。
    pub(in super::super) fn power_score_not_enough(
        state: &mut PlayerState,
        stage: &StandardBattleStage,
        squad: &Value,
    ) -> bool {
        let danger = stage.danger_level.trim();
        if danger.is_empty() || danger == "-" {
            return false;
        }
        let required_phase = if danger.starts_with("精英2") {
            2
        } else if danger.starts_with("精英1") {
            1
        } else {
            return false;
        };
        let stage_level = some_or!(danger_level_number(danger), return false);
        squad_char_stats(state, squad)
            .iter()
            .any(|(_, phase, level)| *phase < required_phase || *level < stage_level)
    }

    pub(in super::super) fn owns_paradox_char(state: &mut PlayerState, meta: &ParadoxMeta) -> bool {
        let chars = some_or!(state.get(&["troop", "chars"]), return false);
        let chars = some_or!(chars.as_object(), return false);
        for instance in chars.values() {
            if instance.field_str("charId") != Some(meta.char_id.as_str()) {
                continue;
            }
            let phase = instance.field_i64("evolvePhase")
                .unwrap_or(0);
            let level = instance.field_i64("level").unwrap_or(0);
            return phase >= meta.unlock_phase && level >= meta.unlock_level;
        }
        false
    }
}

pub mod policy {
    use dtnext_rules_core::prelude::*;

    fn has_stage_fields(package: &Package, fields: &[&str]) -> bool {
        package.class("clz_Torappu_StageData").is_some_and(|class| {
            fields.iter().all(|name| class.field(name).is_some_and(|field| {
                matches!(field.kind, dtnext_data::Kind::Int(_))
            }))
        })
    }

    pub(in super::super) fn practice_cost(stage: Record<'_>) -> RuleResult<i64> {
        // A correctly typed, omitted FlatBuffers scalar is zero; an unknown
        // schema or malformed row does not authorize a free practice attempt.
        stage.native_enum_i32("PracticeTicketCost")
            .filter(|&amount| amount >= 0)
            .or_bad_request("当前原包缺少有效的关卡演习券费用（PracticeTicketCost）")
    }

    pub(in super::super) fn require_refund(package: &Package) -> RuleResult {
        RuleError::reject_if(!has_stage_fields(package, &["ApFailReturn"]),
            "当前原包缺少关卡失败理智返还字段（ApFailReturn）")
    }

    pub(in super::super) fn require_favor(package: &Package, rank: i64) -> RuleResult {
        let field = if rank == super::super::COMPLETE_STATE { "CompleteFavor" } else { "PassFavor" };
        RuleError::reject_if(!has_stage_fields(package, &[field]),
            "当前原包缺少关卡对应通关评级的信赖字段（PassFavor / CompleteFavor）")
    }

    /// These activity branches previously awarded estimates in place of their
    /// original reward groups. Do not charge for runs we cannot settle completely.
    pub(in super::super) fn require_event_drops(
        package: &Package, stage: &super::super::StandardBattleStage, started_at: i64, first: bool,
    ) -> RuleResult {
        if stage.ap_cost <= 0 {
            return Ok(());
        }
        crate::act24side::require_battle_drops(package, &stage.stage_id, started_at, first)?;
        crate::act29side::require_battle_drops(package, &stage.stage_id, started_at, first)?;
        crate::activities::shared::require_native_settlement(package, &stage.stage_id, started_at, first)
    }

    pub fn battle_policy_diagnostics(package: &Package) -> Value {
        let has_table = package.table("stage_table").is_some();
        let has = |fields: &[&str]| has_table && has_stage_fields(package, fields);
        json!({
            "source": "stage_table",
            "valid": has(&["PracticeTicketCost", "ApFailReturn", "PassFavor", "CompleteFavor"]),
            "practiceTicketCost": has(&["PracticeTicketCost"]),
            "failureApReturn": has(&["ApFailReturn"]),
            "rankFavor": has(&["PassFavor", "CompleteFavor"]),
            "globalFreePractice": "notDerived",
            "globalFullFailureRefund": "notDerived",
            "netApFavor": "notDerived",
            "displayOnlyDrops": "notGrantedWithoutQuantityOrWeight"
        })
    }

    /// Only old, already-started battles may contain this start receipt.
    pub(in super::super) fn legacy_flag(pending: &Value, key: &str) -> RuleResult<Option<bool>> {
        let Some(snapshot) = pending.get("historicalRules").filter(|value| !value.is_null()) else {
            return Ok(None);
        };
        snapshot.get(key).and_then(Value::as_bool).map(Some).or_internal("invalid battle policy snapshot")
    }
    pub(in super::super) fn agreed_value(snapshot: Option<bool>, authored: i64, alternative: i64, message: &str) -> RuleResult<i64> {
        match snapshot {
            Some(true) => Ok(alternative),
            Some(false) => Ok(authored),
            None if authored == alternative => Ok(authored),
            None => Err(RuleError::bad_request(message)),
        }
    }
}

pub mod compatibility {
    use super::super::{
        COMPLETE_STATE, PENDING_BATTLE, STAGE_TABLE, STAGES_CONTAINER, StandardBattleFinishOutcome,
        StandardBattleStage, ext_set, grant_rewards, resolve_player_stage_at, resolve_stage_at,
        stage_conditions_satisfied, stage_progress,
    };
    use dtnext_rules_core::activity::stage_state;
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::reward::merge_items;
    use dtnext_state::DungeonStageField;
    use serde::{Deserialize, Serialize};
    use std::collections::BTreeMap;

    const RECEIPT: &str = "mainlineCompatibility";
    const DIFFICULTY_ENUM: &str = "enum__Torappu_StageDiffGroup";
    const STAGE_TYPE_ENUM: &str = "enum__Torappu_StageType";

    #[derive(Default)]
    struct LinkIndex(BTreeMap<String, Option<Link>>);

    struct Link {
        lower: String,
        selected_rank: &'static str,
        lower_rank: &'static str,
    }

    impl LinkIndex {
        fn load(package: &Package) -> Self {
            let mut links = BTreeMap::new();
            for (_, row) in package.indexed_records(STAGE_TABLE, "DiffGroupTable") {
                let (Some(easy), Some(normal)) =
                    (row.nonempty_str("EasyId"), row.nonempty_str("NormalId"))
                else {
                    continue;
                };
                if easy == normal {
                    continue;
                }
                let tough = row.nonempty_str("ToughId").filter(|&id| id != normal && id != easy);
                for (selected, lower, selected_rank, lower_rank) in
                    [(Some(normal), easy, "NORMAL", "EASY"), (tough, normal, "TOUGH", "NORMAL")]
                {
                    let Some(selected) = selected else { continue };
                    // Do not pick an arbitrary group when the package gives a stage multiple links.
                    links.entry(selected.to_owned()).and_modify(|link| *link = None)
                        .or_insert_with(|| Some(Link { lower: lower.to_owned(), selected_rank, lower_rank }));
                }
            }
            Self(links)
        }
    }

    fn authored_lower(
        package: &Package, selected: &StandardBattleStage, now: i64,
    ) -> Option<StandardBattleStage> {
        let selected_row = package.record(STAGE_TABLE, STAGES_CONTAINER, &selected.stage_id)?;
        let selected_rank = package.enum_name(DIFFICULTY_ENUM, selected_row.native_enum_i32("DiffGroup")?)?;
        if !matches!(selected_rank, "NORMAL" | "TOUGH") {
            return None;
        }
        let rule = dtnext_rules_core::gamedata::root(package)?.nonempty_str("MainlineCompatibleDesc")?;
        if !["对应更低作战环境未获得三星评价", "将自动开启", "同时消耗", "会同步作战进度"]
            .into_iter().all(|clause| rule.contains(clause))
        {
            return None;
        }
        let index = package.cached_projection(|| LinkIndex::load(package));
        let link = index.0.get(&selected.stage_id)?.as_ref()?;
        if link.selected_rank != selected_rank {
            return None;
        }
        let row = package.record(STAGE_TABLE, STAGES_CONTAINER, &link.lower)?;
        let eligible_row = |row: Record<'_>| {
            row.native_enum_i32("StageType").and_then(|kind| package.enum_name(STAGE_TYPE_ENUM, kind))
                .is_some_and(|kind| matches!(kind, "MAIN" | "SUB"))
                && row.native_bool("IsStoryOnly") == Some(false)
                && row.nonempty_str("LevelId").is_some()
        };
        if !eligible_row(selected_row) || !eligible_row(row)
            || selected_row.str("StageId") != Some(selected.stage_id.as_str())
            || selected_row.str("ZoneId") != Some(selected.zone_id.as_str())
            || selected_row.native_enum_i32("ApCost") != Some(selected.ap_cost)
            || row.str("StageId") != Some(link.lower.as_str())
            || row.str("ZoneId") != Some(selected.zone_id.as_str())
            || package.enum_name(DIFFICULTY_ENUM, row.native_enum_i32("DiffGroup")?) != Some(link.lower_rank)
        {
            return None;
        }
        let lower = resolve_stage_at(package, &link.lower, now)?;
        (lower.stage_id == link.lower && lower.zone_id == selected.zone_id
            && row.native_enum_i32("ApCost") == Some(lower.ap_cost)
            && row.native_enum_i32("ApFailReturn") == Some(lower.ap_fail_return))
            .then_some(lower)
    }

    pub(in super::super) struct Quote {
        pub(in super::super) lower: StandardBattleStage,
    }

    impl Quote {
        pub(in super::super) fn supports_sync(&self) -> bool {
            // The current standard request cannot identify a paid-compatible start.
            // Never charge or settle the paid lower environment without that evidence.
            self.lower.ap_cost == 0 && self.lower.ap_fail_return == 0
        }

        pub(in super::super) fn freeze(self, state: &mut PlayerState) -> RuleResult {
            RuleError::internal_if(!self.supports_sync(), "未确认的主线兼容费用不能写入开战凭证")?;
            let receipt = Receipt { stage: self.lower.stage_id, ap: self.lower.ap_cost };
            ext_set(state, &["battle", PENDING_BATTLE, RECEIPT], serde_json::to_value(receipt)?)?;
            Ok(())
        }
    }

    pub(in super::super) fn quote(
        state: &mut PlayerState, package: &Package, selected: &StandardBattleStage, now: i64,
    ) -> Option<Quote> {
        let lower = authored_lower(package, selected, now)?;
        if stage_state(state, &lower.stage_id) >= COMPLETE_STATE
            || !stage_conditions_satisfied(state, &lower.unlock_conditions)
            || !matches!(resolve_player_stage_at(state, package, &lower.stage_id, now), Some((_, None)))
        {
            return None;
        }
        Some(Quote { lower })
    }

    #[derive(Deserialize, Serialize)]
    struct Receipt {
        stage: String,
        ap: i64,
    }

    /// Only a settled three-star manual battle may synchronize its frozen lower
    /// environment. Do not simulate a second battle or copy its battle statistics.
    pub(in super::super) fn sync_completed(
        state: &mut PlayerState, package: &Package, selected: &StandardBattleStage,
        pending: &Value, started_at: i64, now: i64, outcome: &mut StandardBattleFinishOutcome,
    ) -> RuleResult {
        let Some(raw) = pending.get(RECEIPT) else { return Ok(()) };
        let receipt = Receipt::deserialize(raw)?;
        let lower = authored_lower(package, selected, started_at)
            .filter(|stage| stage.stage_id == receipt.stage && stage.ap_cost == receipt.ap
                && receipt.ap == 0 && stage.ap_fail_return == 0)
            .or_internal("主线兼容开战凭证与原包档位或费用不一致")?;
        let mut progress = state.dungeon_stage_entry_with_defaults(&lower.stage_id)?;
        let before = progress.get(DungeonStageField::State);
        if before >= COMPLETE_STATE {
            return Ok(());
        }
        progress.set(DungeonStageField::State, COMPLETE_STATE);
        let count = progress.get(DungeonStageField::CompleteTimes).saturating_add(1);
        progress.set(DungeonStageField::CompleteTimes, count);
        state.put_dungeon_stage_entry(progress)?;
        for unlocked in stage_progress::on_stage_clear(state, package, &lower.stage_id, COMPLETE_STATE, now)? {
            if !outcome.unlock_stages.contains(&unlocked) {
                outcome.unlock_stages.push(unlocked);
            }
        }

        let mut first = lower.first_rewards;
        if before < 2 {
            first.extend(lower.first_pass_rewards);
        }
        if first.iter().any(|reward| reward.count <= 0) || !lower.drop_entries.is_empty() {
            outcome.drop_coverage.get_or_insert_with(Default::default).unavailable += 1;
        }
        first.retain(|reward| reward.count > 0);
        if !first.is_empty() {
            merge_items(&mut outcome.first_rewards, grant_rewards(state, Some(package), now, &first)?);
        }
        Ok(())
    }
}
