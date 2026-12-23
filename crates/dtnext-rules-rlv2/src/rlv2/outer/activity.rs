use super::super::{event, lifecycle};
use super::*;

fn basic<'a>(d: Record<'a>, id: &str) -> Option<Record<'a>> {
    d.table("Activity")?
        .dict_record("BasicDatas", id)
        .filter(|r| r.i64("Type") == Some(1))
}
fn available(row: Record<'_>, now: i64) -> bool {
    row.i64("StartTime")
        .zip(row.i64("EndTime"))
        .is_some_and(|(start, end)| (start..=end).contains(&now))
}
fn selected(d: Record<'_>, id: &str, seed: &str, t: &str) -> Option<i64> {
    let list = d
        .table("Activity")?
        .table("ActivityTable")?
        .dict_record("SeedModeDict", id)?;
    let value = list
        .records("OfficialSeedDataList")
        .find(|r| r.str("Seed") == Some(seed))?
        .str("Seed")?;
    let (_, suffix) = value.split_once(',')?;
    let (theme, grade) = suffix.split_once(',')?;
    (theme == t).then(|| grade.parse().ok()).flatten()
}
fn ensure_entry(s: &mut PlayerState, t: &str, id: &str) -> RuleResult {
    let path = ["rlv2", "outer", t, "activity", "SEED_MODE", id];
    if !s.contains(&path) {
        s.set_value(
            &path,
            json!({"unlockState":{"state":1,"progress":null},"seed":""}),
        )?;
    }
    Ok(())
}
pub fn sync_seed_activities(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult {
    for t in p.keys(RLV2_TABLE, "Topics").unwrap_or_default() {
        let Some(activity) = p
            .record(RLV2_TABLE, "Details", &t)
            .and_then(|d| d.table("Activity"))
        else {
            continue;
        };
        for (id, r) in dtnext_data::record::key_values(activity.list("BasicDatas")) {
            if r.i64("Type") == Some(1) && available(r, now) {
                ensure_entry(s, &t, id)?;
            }
        }
    }
    Ok(())
}
pub fn set_activity_seed(
    s: &mut PlayerState,
    p: &Package,
    now: i64,
    t: &str,
    id: &str,
    seed: &str,
) -> RuleResult<i64> {
    let d = detail(p, t)?;
    if !basic(d, id).is_some_and(|r| available(r, now)) {
        return Ok(4);
    }
    if !seed.is_empty() && selected(d, id, seed, t).is_none() {
        return Ok(6);
    }
    ensure_entry(s, t, id)?;
    if s.get_i64_or_zero(&[
        "rlv2",
        "outer",
        t,
        "activity",
        "SEED_MODE",
        id,
        "unlockState",
        "state",
    ]) == 0
    {
        return Ok(4);
    }
    s.set_value(
        &["rlv2", "outer", t, "activity", "SEED_MODE", id, "seed"],
        json!(seed),
    )?;
    Ok(0)
}
fn store_policy(s: &mut PlayerState, r: Record<'_>) -> RuleResult {
    let end = r.i64("EndTime").or_internal("活动缺少截止时间")?;
    ext_set(
        s,
        &["rlv2", "run", "activity"],
        json!({"id":r.nonempty_str("Id").or_internal("缺少主题活动编号")?,"end":end,"badge":r.bool("IsUnlockBadge")==Some(true)}),
    )?;
    Ok(())
}
pub(super) fn bind(
    s: &mut PlayerState,
    d: Record<'_>,
    now: i64,
    t: &str,
    id: &str,
    mode: &str,
    grade: i64,
) -> RuleResult {
    let r = basic(d, id)
        .filter(|&v| available(v, now))
        .or_bad_request("预设参数活动已关闭")?;
    RuleError::reject_if(r.i64("ValidMode") != Some(mode_id(mode)?), "活动模式不匹配")?;
    let seed = s
        .get_str(&["rlv2", "outer", t, "activity", "SEED_MODE", id, "seed"])
        .or_bad_request("未选择预设参数")?;
    RuleError::reject_if(
        selected(d, id, &seed, t) != Some(grade),
        "预设参数与难度不匹配",
    )?;
    s.set_i64(
        &[
            "rlv2",
            "outer",
            t,
            "activity",
            "SEED_MODE",
            id,
            "unlockState",
            "state",
        ],
        2,
    )?;
    ext_set(s, &["rlv2", "run", "seed"], json!(seed))?;
    store_policy(s, r)
}
fn in_flight(s: &mut PlayerState) -> Option<String> {
    let id = s
        .get_str(&["rlv2", "current", "game", "activity"])
        .filter(|v| !v.is_empty())?;
    (!s.get(&["rlv2", "current", "player", "pending"])
        .is_some_and(|q| q.array_items().any(|e| e["type"] == "GAME_SETTLE")))
    .then_some(id)
}
pub fn seed_needs_recovery(s: &mut PlayerState, p: &Package) -> bool {
    let Some(id) = in_flight(s) else { return false };
    ext_get_i64(s, &["rlv2", "run", "activity", "end"]).is_none()
        && s.get_str(&["rlv2", "current", "game", "theme"])
            .and_then(|t| p.record(RLV2_TABLE, "Details", &t))
            .and_then(|r| basic(r, &id))
            .is_some()
}
pub fn seed_expiry_due(s: &mut PlayerState, now: i64) -> bool {
    ext_get_i64(s, &["rlv2", "run", "activity", "end"]).is_some_and(|end| now > end)
        && in_flight(s).is_some()
}
pub fn expire_seed_activity(s: &mut PlayerState, p: &Package, now: i64) -> RuleResult {
    let Some(id) = in_flight(s) else {
        return Ok(());
    };
    if ext_get_i64(s, &["rlv2", "run", "activity", "end"]).is_none() {
        let theme = super::super::runtime::theme(s)?;
        let r = basic(detail(p, &theme)?, &id).or_internal("当前探索的活动配置不存在")?;
        store_policy(s, r)?;
    }
    if seed_expiry_due(s, now) && event::phase(s)? != event::Phase::Settle {
        lifecycle::terminate(s, p, now, false, None, "ActivityExpired")?;
    }
    Ok(())
}
