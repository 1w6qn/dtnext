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

    pub(in super::super) fn stage_start_cond(package: &Package, stage_id: &str) -> RuleResult<Option<StageStartCond>> {
        let Some(record) = package.record(STAGE_TABLE, STAGE_START_CONDS_CONTAINER, stage_id) else {
            return Ok(None);
        };
        let list = record.list("RequireChars").or_internal("关卡编队条件缺失")?;
        let mut require_chars = Vec::with_capacity(list.len());
        for index in 0..list.len() {
            let entry = list.table(index).or_internal("关卡编队条件无效")?;
            let char_id = entry.nonempty_str("CharId").or_internal("关卡编队干员缺失")?;
            let phase = entry.enum_value("EvolvePhase").or_internal("关卡编队精英阶段无效")?;
            require_chars.push((char_id.to_owned(), phase));
        }
        Ok(Some(StageStartCond {
            require_chars,
            is_not_pass: record.require_bool("IsNotPass")?,
        }))
    }

    pub(in super::super) fn ap_protect_period(package: &Package, zone_id: &str, now: i64) -> bool {
        if zone_id.trim().is_empty() {
            return false;
        }
        let record = some_or!(package.record(STAGE_TABLE, AP_PROTECT_ZONE_CONTAINER, zone_id), return false);
        let list = some_or!(record.list("TimeRanges"), return false);
        list.records()
            .any(|entry| {
                entry.i64("StartTs").zip(entry.i64("EndTs"))
                    .is_some_and(|(start, end)| start > 0 && (start..=end).contains(&now))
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
        state.object_rows(&["troop", "chars"]).is_some_and(|mut chars| {
            chars.find(|(_, row)| row.get_str("charId").as_deref() == Some(meta.char_id.as_str()))
                .is_some_and(|(_, row)| {
                    row.get_i64_or_zero("evolvePhase") >= meta.unlock_phase
                        && row.get_i64_or_zero("level") >= meta.unlock_level
                })
        })
    }
}

pub mod policy {
    use dtnext_rules_core::prelude::*;

    // 国服 2025 夏日嘉年华更新（公告 6277）和「未许之地」更新，均按开战时间生效。
    pub(in super::super) const FREE_PRACTICE_AND_REFUND: i64 = 1_754_121_600;
    pub(in super::super) const NET_AP_FAVOR: i64 = 1_764_907_200;

    fn has_stage_fields(package: &Package, fields: &[&str]) -> bool {
        package.class("clz_Torappu_StageData").is_some_and(|class| {
            fields.iter().all(|name| class.field(name).is_some_and(|field| {
                field.kind.is_integer()
            }))
        })
    }

    pub(in super::super) fn practice_cost(stage: Record<'_>, now: i64) -> RuleResult<i64> {
        if now >= FREE_PRACTICE_AND_REFUND {
            return Ok(0);
        }
        stage.i64("PracticeTicketCost")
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
        crate::act29side::require_battle_drops(package, stage, started_at)?;
        crate::activities::shared::require_native_settlement(package, stage, started_at, first)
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
            "freePracticeSince": FREE_PRACTICE_AND_REFUND,
            "fullFailureRefundSince": FREE_PRACTICE_AND_REFUND,
            "netApFavorSince": NET_AP_FAVOR,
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
}

pub mod compatibility {
    use super::super::{
        COMPLETE_STATE, PENDING_BATTLE, STAGE_TABLE, StandardBattleStage, ext_set, resolve_stage_at,
    };
    use dtnext_rules_core::activity::stage_state;
    use dtnext_rules_core::prelude::*;
    use std::collections::BTreeMap;

    const RECEIPT: &str = "mainlineCompatibility";

    #[derive(Default)]
    pub(in super::super) struct Links<T = StandardBattleStage> {
        pub stages: Vec<T>,
        pub first_only: bool,
    }

    impl Links {
        pub fn paid(&self) -> &[StandardBattleStage] {
            if self.first_only { &[] } else { &self.stages }
        }
    }

    struct LinkIndex(BTreeMap<String, Links<String>>);

    impl LinkIndex {
        fn load(package: &Package) -> Self {
            let mut links = BTreeMap::new();
            for (_, row) in package.indexed_records(STAGE_TABLE, "DiffGroupTable") {
                let mut lower = Vec::<String>::new();
                for field in ["EasyId", "NormalId", "ToughId"] {
                    let Some(id) = row.nonempty_str(field) else { continue };
                    if lower.iter().any(|stage| stage == id) { continue; }
                    if !lower.is_empty() {
                        links.insert(id.to_owned(), Links {
                            stages: lower.iter().rev().cloned().collect(),
                            first_only: false,
                        });
                    }
                    lower.push(id.to_owned());
                }
            }
            let rows = package.root(STAGE_TABLE).and_then(|root| root.list("SixStarCompatibleInfo"));
            for (id, info) in dtnext_data::record::key_values(rows) {
                if info.str("StageId") != Some(id)
                    || info.enum_name("DropType", "enum__Torappu_SixStarStageCompatibleDropType") != Some("COMPLETE_ONLY")
                    || info.i64("ApCost") != Some(0) || info.i64("ApFailReturn") != Some(0)
                {
                    continue;
                }
                let Some(hard) = package.stage(id).and_then(|row| row.nonempty_str("SixStarStageId")) else {
                    continue;
                };
                links.insert(hard.to_owned(), Links { stages: vec![id.to_owned()], first_only: true });
            }
            Self(links)
        }
    }

    // 险地没有独立样本时，只复用同一关卡、同消耗、同掉落清单的常规样本。
    pub(in super::super) fn sample_source(
        package: &Package, selected: &StandardBattleStage, now: i64,
    ) -> Option<String> {
        let index = package.cached_projection(|| LinkIndex::load(package));
        let link = index.0.get(&selected.stage_id).filter(|link| link.first_only)?;
        let regular = resolve_stage_at(package, link.stages.first()?, now)?;
        (selected.zone_id == regular.zone_id
            && selected.ap_cost == regular.ap_cost
            && selected.drop_entries == regular.drop_entries).then_some(regular.stage_id)
    }

    pub(in super::super) fn quote(
        state: &mut PlayerState, package: &Package, selected: &StandardBattleStage, now: i64,
    ) -> RuleResult<Links> {
        let index = package.cached_projection(|| LinkIndex::load(package));
        let Some(lower) = index.0.get(&selected.stage_id) else { return Ok(Links::default()) };
        let stages = lower.stages.iter()
            .filter(|id| stage_state(state, id) < COMPLETE_STATE)
            .map(|id| {
                resolve_stage_at(package, id, now)
                    .filter(|stage| stage.zone_id == selected.zone_id)
                    .or_internal("主线兼容环境缺少同区域关卡")
            })
            .collect::<RuleResult<_>>()?;
        Ok(Links { stages, first_only: lower.first_only })
    }

    // 兼容由关卡组和开战时的评级决定，结算不能用更新后的进度重新选档。
    pub(in super::super) fn freeze(state: &mut PlayerState, linked: &Links) -> RuleResult {
        let Some((first, rest)) = linked.stages.split_first() else { return Ok(()) };
        let receipt = json!({
            "stage": first.stage_id, "ap": first.ap_cost, "firstOnly": linked.first_only,
            "additional": rest.iter().map(|stage| (&stage.stage_id, stage.ap_cost)).collect::<Vec<_>>(),
        });
        ext_set(state, &["battle", PENDING_BATTLE, RECEIPT], receipt)?;
        Ok(())
    }

    #[derive(serde::Deserialize)]
    struct Receipt {
        stage: String,
        ap: i64,
        #[serde(rename = "firstOnly", default)]
        first_only: bool,
        #[serde(default)]
        additional: Vec<(String, i64)>,
    }

    pub(in super::super) fn restore(
        package: &Package, pending: &Value, started_at: i64,
    ) -> RuleResult<Links> {
        let Some(raw) = pending.get(RECEIPT) else { return Ok(Links::default()) };
        let Receipt { stage, ap, first_only, additional } = serde::Deserialize::deserialize(raw)?;
        let stages = std::iter::once((stage, ap)).chain(additional)
            .map(|(id, cost)| {
                resolve_stage_at(package, &id, started_at)
                    .filter(|stage| stage.ap_cost == cost)
                    .or_internal("主线兼容开战凭证与原包档位或费用不一致")
            })
            .collect::<RuleResult<_>>()?;
        Ok(Links { stages, first_only })
    }
}
