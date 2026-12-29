use super::super::*;
use dtnext_rules_core::ext::{ext_remove, ext_set};

#[derive(Debug, Clone, Copy)]
pub(in super::super) struct PityState {
    pub(in super::super) cnt: i64,
    pub(in super::super) max_cnt: i64,
    pub(in super::super) avail: bool,
    pub(in super::super) non_hit: i64,
}

/// 抽前保底来源由服务端确定，None 表示历史未知。
pub(in super::super) struct GachaPityRecord {
    pub(in super::super) scope: String,
    pub(in super::super) non_hit_before: Option<i64>,
    pub(in super::super) source: String,
    pub(in super::super) source_ts: i64,
}

// 同一规则枚举可能同时包含标准和限定池。只有明确的跨池延续文案才能证明共享关系。
pub(crate) fn captured_scope(pool: &PoolInfo, detail: &Value) -> published::Scope {
    use published::Scope;

    if pool.rule_type == "BACKFLOW" {
        return Scope::Pool;
    }
    let mut text = String::new();
    if let Some(list) = detail.get("gachaObjList") {
        guarantee::plain_text(list, &mut text);
    }
    match (
        text.contains("该次数不会因为【标准寻访】的结束而清零"),
        text.contains("该次数不会因为【中坚寻访】的结束而清零"),
    ) {
        (true, false) => Scope::Standard,
        (false, true) => Scope::Classic,
        _ => Scope::Pool,
    }
}

pub fn gacha_pity_scope(tables: &GachaTables, pool_id: &str) -> RuleResult<String> {
    tables
        .pool(pool_id)
        .ok_or_else(|| RuleError::bad_request(format!("卡池不存在：{pool_id}")))?;
    Ok(match tables.rules.get(pool_id).map(|rules| rules.scope) {
        Some(published::Scope::Classic) => "classic".to_owned(),
        Some(published::Scope::Standard) => "standard".to_owned(),
        Some(published::Scope::Pool) | None => format!("pool:{pool_id}"),
    })
}

// 已用的独立账本无法仅凭计数并入标准账本，保留原隔离关系。
pub(in super::super) fn live_gacha_pity_scope(
    tables: &GachaTables,
    state: &mut PlayerState,
    pool_id: &str,
) -> RuleResult<String> {
    if tables.published_kind(pool_id).is_some()
        || tables
            .pool(pool_id)
            .is_some_and(|pool| matches!(pool.rule_type.as_str(), "SINGLE" | "CLASSIC_DOUBLE"))
    {
        let isolated = format!("pool:{pool_id}");
        if state.contains(&["dnExt", "gacha", "pityV3", &isolated]) {
            return Ok(isolated);
        }
    }
    gacha_pity_scope(tables, pool_id)
}

fn validate_pity_record(record: &GachaPityRecord, pool_id: &str) -> RuleResult {
    let scope_valid = matches!(record.scope.as_str(), "standard" | "classic")
        || record.scope == format!("pool:{pool_id}");
    let count_valid = record
        .non_hit_before
        .map(|count| count >= 0)
        .unwrap_or(true);
    let source_valid = match record.source.as_str() {
        "unknown" => record.non_hit_before.is_none(),
        "fresh" | "wal" | "six_star" => record.non_hit_before.is_some(),
        _ => false,
    };
    RuleError::internal_if(
        !scope_valid || !count_valid || !source_valid || record.source_ts < 0,
        "v3 寻访保底来源记录无效",
    )?;
    Ok(())
}

pub fn reset_return_pity(
    state: &mut PlayerState,
    pool_id: &str,
    now: i64,
) -> RuleResult {
    state.remove_value_with_delta(&["gacha", "backflow", pool_id])?;
    state.remove_value_with_delta(&["gacha", "normal", pool_id])?;
    ext_remove(state, &["gacha", "normal", pool_id])?;
    fresh_origin_v3(state)?;
    store_pity_record(
        state,
        &GachaPityRecord {
            scope: format!("pool:{pool_id}"),
            non_hit_before: Some(0),
            source: "wal".into(),
            source_ts: now,
        },
    )
}

pub(in super::super) fn store_pity_record(
    state: &mut PlayerState,
    record: &GachaPityRecord,
) -> RuleResult {
    let path = ["gacha", "pityV3", record.scope.as_str()];
    ext_set_i64(state, &[path[0], path[1], path[2], "version"], 3)?;
    ext_set(
        state,
        &[path[0], path[1], path[2], "source"],
        json!(record.source),
    )?;
    ext_set_i64(
        state,
        &[path[0], path[1], path[2], "sourceTs"],
        record.source_ts,
    )?;
    if let Some(count) = record.non_hit_before {
        ext_set_i64(state, &[path[0], path[1], path[2], "nonHit"], count)?;
    } else {
        ext_remove(state, &[path[0], path[1], path[2], "nonHit"])?;
    }
    Ok(())
}

// 仅新建账号可初始化共享保底，空寻访表不足以证明是新账号。
pub fn initialize_fresh_gacha_pity(state: &mut PlayerState) -> RuleResult {
    if no_pity_v3_ledger(state) {
        ext_set_i64(state, &["gacha", "freshOriginV3"], 1)?;
    }
    fresh_origin_v3(state)?;
    for scope in ["standard", "classic"] {
        if !state.contains(&["dnExt", "gacha", "pityV3", scope]) {
            store_pity_record(
                state,
                &GachaPityRecord {
                    scope: scope.to_string(),
                    non_hit_before: Some(0),
                    source: "fresh".to_string(),
                    source_ts: 0,
                },
            )?;
        }
    }
    Ok(())
}

fn no_pity_v3_ledger(state: &mut PlayerState) -> bool {
    state.object_row(&["dnExt", "gacha", "pityV3"]).is_none_or(|row| row.field_count() == Some(0))
}

pub(in super::super) fn fresh_origin_v3(state: &mut PlayerState) -> RuleResult<bool> {
    match state.object_row(&["dnExt", "gacha", "freshOriginV3"]) {
        None => Ok(false),
        Some(value) if value.as_i64() == Some(1) => Ok(true),
        _ => Err(RuleError::internal("v3 寻访新档来源见证无效")),
    }
}

pub(in super::super) fn read_pity_record_v3(
    state: &mut PlayerState,
    scope: String,
    pool_id: &str,
) -> RuleResult<Option<GachaPityRecord>> {
    let Some(row) = state.object_row(&["dnExt", "gacha", "pityV3", &scope]) else {
        return Ok(None);
    };
    let non_hit_before = row.member("nonHit")
        .map(|value| value.as_i64().or_internal("v3 寻访保底计数类型无效"))
        .transpose()?;
    let source = row.get_str("source").unwrap_or_default().into_owned();
    let source_ts = row.get_i64("sourceTs");
    let version = row.get_i64("version");
    fresh_origin_v3(state)?;
    let record = GachaPityRecord {
        non_hit_before,
        source,
        source_ts: source_ts.or_internal("v3 寻访保底来源时间缺失")?,
        scope,
    };
    if version != Some(3) {
        return Err(RuleError::internal("v3 寻访保底账本版本无效"));
    }
    validate_pity_record(&record, pool_id)?;
    Ok(Some(record))
}

pub(in super::super) fn prepare_pity_v3(
    state: &mut PlayerState,
    tables: &GachaTables,
    pool_id: &str,
    now: i64,
) -> RuleResult<GachaPityRecord> {
    let scope = live_gacha_pity_scope(tables, state, pool_id)?;
    if let Some(record) = read_pity_record_v3(state, scope.clone(), pool_id)? {
        return Ok(record);
    }
    let fresh_origin = fresh_origin_v3(state)?;
    let record = GachaPityRecord {
        scope,
        non_hit_before: fresh_origin.then_some(0),
        source: if fresh_origin { "fresh" } else { "unknown" }.to_string(),
        source_ts: if fresh_origin { 0 } else { now },
    };
    validate_pity_record(&record, pool_id)?;
    Ok(record)
}

pub(in super::super) fn advance_pity_v3(
    record: &mut GachaPityRecord,
    rank: i64,
    now: i64,
) -> RuleResult {
    if rank == SIX_STAR {
        record.non_hit_before = Some(0);
        record.source = "six_star".to_string();
        record.source_ts = now;
    } else if let Some(count) = record.non_hit_before {
        record.non_hit_before = Some(count.checked_add(1).or_internal("v3 寻访连续计数溢出")?);
    }
    Ok(())
}

pub(in super::super) fn read_pity(state: &mut PlayerState, pool: &PoolInfo) -> PityState {
    let pool_id = &pool.pool_id;
    let row = state.object_row(&["gacha", "normal", pool_id]);
    PityState {
        cnt: row.and_then(|row| row.get_i64("cnt")).unwrap_or_default(),
        max_cnt: pool.guarantee_five_count.unwrap_or(0),
        avail: pool.guarantee_five && row.and_then(|row| row.get_bool("avail")).unwrap_or(true),
        non_hit: ext_get_i64(state, &["gacha", "normal", pool_id, "nonHit"]).unwrap_or(0),
    }
}

pub(in super::super) fn write_pity(
    state: &mut PlayerState,
    pool_id: &str,
    pity: &PityState,
) -> RuleResult {
    let initialize = !state.contains(&["gacha", "normal", pool_id]);
    state.set_i64(&["gacha", "normal", pool_id, "cnt"], pity.cnt)?;
    if initialize {
        state.set_i64(&["gacha", "normal", pool_id, "maxCnt"], pity.max_cnt)?;
        state.set_i64(&["gacha", "normal", pool_id, "rarity"], FIVE_STAR)?;
    }
    ext_set_i64(state, &["gacha", "normal", pool_id, "nonHit"], pity.non_hit)?;
    state.set_value(
        &["gacha", "normal", pool_id, "avail"],
        Value::Bool(pity.avail),
    )?;
    Ok(())
}
