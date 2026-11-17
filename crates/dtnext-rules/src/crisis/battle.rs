use super::*;

/// 实时选约校验。历史 WAL 沿用旧入口，避免既有凭证被新校验丢弃。
pub fn v2_battle_start_live(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    map_id: &str,
    rune_slots: &[String],
    used_assist: bool,
    battle_id: &str,
) -> Result<(), RuleError> {
    let mut draft = state.fork();
    discard_obsolete_pending(&mut draft, tables)?;
    start(
        &mut draft,
        tables,
        now,
        map_id,
        rune_slots,
        used_assist,
        battle_id,
    )?;
    *state = draft;
    Ok(())
}

fn start(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    map_id: &str,
    rune_slots: &[String],
    used_assist: bool,
    battle_id: &str,
) -> Result<(), RuleError> {
    if ext_get(state, &["crisis", "v2Pending"]).is_some()
        || ext_get(state, &["crisis", "v1Pending"]).is_some()
    {
        return Err(RuleError::bad_request("已有未结束的危机合约V2战斗"));
    }
    let info = tables
        .v2_info()
        .ok_or_else(|| RuleError::bad_request("危机合约V2赛季数据缺失"))?;
    let detail = child(info, "mapDetailDataMap")
        .and_then(|maps| maps.get(map_id))
        .ok_or_else(|| RuleError::bad_request("危机合约V2地图详情缺失"))?;
    let nodes = child(detail, "nodeDataMap")
        .and_then(Value::as_object)
        .ok_or_else(|| RuleError::bad_request("危机合约V2指标目录缺失"))?;
    let mut selected = BTreeSet::new();
    let mut groups = BTreeSet::new();
    for slot in rune_slots {
        if !selected.insert(slot.as_str()) {
            return Err(RuleError::bad_request("危机合约V2指标重复"));
        }
        let node = nodes
            .get(slot)
            .ok_or_else(|| RuleError::bad_request("危机合约V2指标不属于本地图"))?;
        let group = json_str(node, "mutualExclusionGroup");
        if !group.is_empty() && !groups.insert(group) {
            return Err(RuleError::bad_request("危机合约V2指标互斥"));
        }
        if let Some(rune) = node
            .get("runeId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        {
            if child(detail, "runeDataMap")
                .and_then(|runes| runes.get(rune))
                .is_none()
            {
                return Err(RuleError::bad_request("危机合约V2指标定义缺失"));
            }
        }
        if child(detail, "dailyRuneUnlcokDataMap")
            .and_then(|daily| daily.get(slot))
            .map(|daily| json_i64(daily, "startTs") > now)
            .unwrap_or(false)
        {
            return Err(RuleError::bad_request("危机合约V2指标尚未开放"));
        }
    }
    if battle_id.is_empty() {
        return Err(RuleError::internal("危机合约V2开局未分配战斗号"));
    }
    let mut draft = state.fork();
    v2_battle_start(&mut draft, tables, now, map_id, rune_slots, used_assist)?;
    ext_set(
        &mut draft,
        &["crisis", "v2Pending", "battleId"],
        json!(battle_id),
    )?;
    ext_set(
        &mut draft,
        &["crisis", "v2Pending", "rulesVersion"],
        json!(2),
    )?;
    *state = draft;
    Ok(())
}

/// 新开局仅接受开局时的加密锚点；旧凭证缺锚点时才回退当前登录值。
pub(super) fn report(
    state: &mut PlayerState,
    data: &str,
    pending: &Value,
) -> Result<Value, RuleError> {
    let anchor = pending
        .get("loginTime")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| crate::tower::login_time_of(state));
    let report = crate::tower::decrypt_battle_data(data, anchor)
        .map_err(|_| RuleError::bad_request("危机合约V2战斗数据解密失败"))?;
    if let Some(id) = pending.get("battleId").and_then(Value::as_str) {
        if report.get("battleId").and_then(Value::as_str) != Some(id) {
            return Err(RuleError::bad_request("危机合约V2战斗号不匹配"));
        }
    }
    if !matches!(
        report.get("completeState").and_then(Value::as_i64),
        Some(1..=3)
    ) {
        return Err(RuleError::bad_request("危机合约V2战斗结果非法"));
    }
    Ok(report)
}

/// 缺少官方商品目录时不能记一次没有发货的购买。
pub fn v2_buy_good_live(
    _state: &mut PlayerState,
    _good_id: &str,
    _count: i64,
) -> Result<CrisisEmptyOutcome, RuleError> {
    Err(RuleError::bad_request("危机合约V2商品目录缺失，暂不可购买"))
}
