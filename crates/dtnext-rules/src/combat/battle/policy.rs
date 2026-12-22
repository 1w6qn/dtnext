use dtnext_rules_core::prelude::*;

fn has_stage_fields(package: &Package, fields: &[&str]) -> bool {
    package.class("clz_Torappu_StageData").is_some_and(|class| {
        fields.iter().all(|name| class.field(name).is_some_and(|field| {
            matches!(field.kind, dtnext_data::Kind::Int(_))
        }))
    })
}

pub(super) fn practice_cost(stage: Record<'_>) -> RuleResult<i64> {
    // A correctly typed, omitted FlatBuffers scalar is zero; an unknown
    // schema or malformed row does not authorize a free practice attempt.
    stage.native_enum_i32("PracticeTicketCost")
        .filter(|&amount| amount >= 0)
        .or_bad_request("当前原包缺少有效的关卡演习券费用（PracticeTicketCost）")
}

pub(super) fn require_refund(package: &Package) -> RuleResult {
    RuleError::reject_if(!has_stage_fields(package, &["ApFailReturn"]),
        "当前原包缺少关卡失败理智返还字段（ApFailReturn）")
}

pub(super) fn require_favor(package: &Package, rank: i64) -> RuleResult {
    let field = if rank == super::COMPLETE_STATE { "CompleteFavor" } else { "PassFavor" };
    RuleError::reject_if(!has_stage_fields(package, &[field]),
        "当前原包缺少关卡对应通关评级的信赖字段（PassFavor / CompleteFavor）")
}

/// These activity branches previously awarded estimates in place of their
/// original reward groups. Do not charge for runs we cannot settle completely.
pub(super) fn require_event_drops(
    package: &Package, stage: &super::StandardBattleStage, started_at: i64, first: bool,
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
pub(super) fn legacy_flag(pending: &Value, key: &str) -> RuleResult<Option<bool>> {
    let Some(snapshot) = pending.get("historicalRules").filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    snapshot.get(key).and_then(Value::as_bool).map(Some).or_internal("invalid battle policy snapshot")
}
pub(super) fn agreed_value(snapshot: Option<bool>, authored: i64, alternative: i64, message: &str) -> RuleResult<i64> {
    match snapshot {
        Some(true) => Ok(alternative),
        Some(false) => Ok(authored),
        None if authored == alternative => Ok(authored),
        None => Err(RuleError::bad_request(message)),
    }
}
