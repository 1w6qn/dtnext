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
