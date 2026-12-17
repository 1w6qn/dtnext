//! Player-facing projections shared by live and stopped saves. Never return raw extensions.
use dtnext_data::Package;
use dtnext_state::PlayerState;
use crate::ext::{ext_get, ext_get_i64, ext_write};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub fn catalog(package: &Package) -> Value {
    let mut stages = serde_json::Map::new();
    for id in package.keys("stage_table", "Stages").into_iter().flatten().take(20_000) {
        let Some(row) = package.record("stage_table", "Stages", &id) else { continue };
        if let Some(cost) = row.i64("ApCost") {
            stages.insert(id.to_string(), Value::from(cost.max(0)));
        }
    }
    json!({"costs": stages})
}

pub fn project(status: &Value, dungeon: Option<&Value>, ext: Option<&Value>, now: Option<i64>) -> Value {
    let cleared = dungeon.and_then(|d| d["stages"].as_object()).map(|stages| {
        stages.values().filter(|row| row["completeTimes"].as_i64().unwrap_or(0) > 0).count()
    });
    json!({
        "serverTime": now, "registered": status["registerTs"].as_i64(),
        "lastRefresh": status["lastRefreshTs"].as_i64(), "cleared": cleared,
        "phase": ext.and_then(|e| e.pointer("/onboarding/phase")).and_then(Value::as_i64),
        "battle": ext.and_then(|e| e.pointer("/battle/pendingBattle")).and_then(pending_view),
        "receipts": ext.and_then(|e| e.pointer("/playerJourney/receipts")).map(receipts),
    })
}

fn pending_view(row: &Value) -> Option<Value> {
    if row["entry"] != "quest" { return None; }
    let stage = row["stageId"].as_str()?;
    let paid = row["apCharged"].as_i64().filter(|v| *v >= 0);
    let standard = row.get("continuous").is_none() && row.get("multipleTimes").is_none()
        && row.get("sixStarSimulation").is_none() && row.get("obsidian").is_none();
    let loss = if standard {
        paid.zip(row["apFailReturn"].as_i64()).map(|(a,r)| a - r.clamp(0, a))
    } else { None };
    Some(json!({
        "stage": short(stage), "started": row["ts"].as_i64(),
        "settled": row["settled"].as_i64().map(|v| v == 1),
        "receipt": row["finishReceipt"].is_object(),
        "practice": row["isPractice"].as_bool(), "replay": row["isReplay"].as_i64(),
        "ordinary": standard, "charged": paid, "failureCost": loss,
        "assist": row["assistFriend"].as_str().map(short),
    }))
}

/// Read only the same whitelisted fields as the snapshot, not the full extension partition.
pub fn live(state: &mut PlayerState, package: Option<&Package>, now: i64) -> Value {
    let status = state.get(&["status"]).unwrap_or_default();
    let dungeon = state.get(&["dungeon","stages"]).unwrap_or_default();
    let pending = ext_get(state, &["battle", super::PENDING_BATTLE]);
    let mut out = project(&status, Some(&json!({"stages": dungeon})), None, Some(now));
    out["phase"] = json!(ext_get_i64(state, &["onboarding", "phase"]));
    out["contentHash"] = json!(package.map(|pkg| &pkg.content_hash));
    out["ap"] = json!(crate::item::current_ap(state, now));
    out["battle"] = json!(pending.as_ref().and_then(pending_view));
    if let Some(row) = pending.filter(|_| out["battle"].is_object()) {
        let login = super::report::login_time_of(state);
        out["battle"]["sameSession"] = json!(row["loginTime"].as_i64()
            .filter(|_| login > 0).map(|t| t == login));
        out["battle"]["samePackage"] = json!(package.and_then(|pkg| {
            row["replayOrigin"]["contentHash"].as_str().map(|_| row["replayOrigin"] == super::archive::origin(Some(pkg)))
        }));
    }
    out["receipts"] = json!(ext_get(state, RECEIPTS).as_ref().map(receipts).unwrap_or_default());
    let day = crate::reset::game_day_key(now);
    let check_in = ext_get_i64(state, &["checkIn", "refreshDay"])
        .or_else(|| state.get_i64(&["checkIn", "checkInRefreshDay"]));
    out["calendar"] = json!({
        "nextDay": crate::reset::game_day_start_from_key(day + 1),
        "nextWeek": crate::reset::game_day_start_from_key(crate::reset::game_week_start_day(now) + 7),
        "checkInCurrent": check_in.map(|saved| saved == day),
        "canCheckIn": state.get_i64(&["checkIn","canCheckIn"]).map(|v| v == 1),
        "creditCurrent": ext_get_i64(state, &["shop","socialDay"]).map(|v| v == day),
    });
    let missions = state.get(&["mission","missions"]).unwrap_or_default();
    out["missions"] = json!(missions.as_object().map(|buckets| buckets.iter().take(32).filter_map(|(key, rows)| {
        let rows = rows.as_object()?;
        let count = |flag: i64| rows.values().filter(|v| v["state"].as_i64() == Some(flag)).count();
        Some(json!([short(key),count(crate::mission::MISSION_STATE_ACTIVE),count(crate::mission::MISSION_STATE_CLAIMED)]))
    }).collect::<Vec<_>>()));
    out
}

const RECEIPTS: &[&str] = &["playerJourney", "receipts"];
const CAP: usize = 48;
const BYTE_CAP: usize = 80 * 1024;

fn short(value: &str) -> String {
    value.chars().filter(|c| !c.is_control()).take(96).collect()
}

#[derive(Deserialize, Serialize, Default)]
#[serde(rename_all="camelCase")]
pub struct Receipt {
    pub seq: u64,
    pub at: i64,
    pub kind: String,
    pub subject: String,
    pub action: String,
    pub amounts: Vec<(String, i64, i64)>,
    pub gifts: Vec<(String, i64)>,
    pub first: Vec<(String, i64)>,
    pub shortened: bool,
}

impl Receipt {
    fn bounded(mut self) -> Self {
        self.subject = short(&self.subject);
        self.action = short(&self.action);
        self.kind = short(&self.kind);
        self.shortened |= self.gifts.len() > 24 || self.first.len() > 16 || self.amounts.len() > 8;
        self.gifts.truncate(24);
        self.first.truncate(16);
        self.amounts.truncate(8);
        for (id, _) in self.gifts.iter_mut().chain(&mut self.first) { *id = short(id); }
        for (id, _, _) in &mut self.amounts { *id = short(id); }
        self
    }
}

fn receipts(value: &Value) -> Vec<Receipt> {
    let mut rows = value.as_array().into_iter().flatten().rev().take(CAP)
        .filter_map(|row| serde_json::from_value::<Receipt>(row.clone()).ok())
        .filter(|row| matches!(row.kind.as_str(), "battle" | "draw" | "shop" | "store"))
        .map(Receipt::bounded).collect::<Vec<_>>();
    rows.reverse();
    rows
}

/// Called only on the candidate of an already successful business operation. WAL and receipt
/// are committed together. No random seed, UID, raw client request or complete player delta.
pub fn record(state: &mut PlayerState, mut row: Receipt) -> Result<(), crate::RuleError> {
    let mut rows = ext_get(state, RECEIPTS).as_ref().map(receipts).unwrap_or_default();
    row.seq = rows.last().map_or(1, |prev| prev.seq.saturating_add(1));
    rows.push(row.bounded());
    let mut size = 0;
    let keep = rows.iter().rev().take(CAP).take_while(|row| {
        size += serde_json::to_vec(row).map_or(BYTE_CAP, |b| b.len() + 1);
        size <= BYTE_CAP
    }).count();
    rows.drain(..rows.len() - keep);
    ext_write(state, RECEIPTS, &rows)?;
    Ok(())
}

pub fn record_finish(
    state: &mut PlayerState, now: i64, pending: Option<&Value>, result: &super::StandardBattleFinishOutcome,
) -> Result<(), crate::RuleError> {
    if !result.applied { return Ok(()); }
    let Some(id) = &result.stage_id else { return Ok(()) };
    let mode = if result.is_practice { "演习" } else if result.first_clear { "首通" }
        else if pending.is_some_and(|r| r["isReplay"] == 1) { "代理" } else { "作战" };
    let rewards = result.drop_rewards.iter().chain(&result.unusual_rewards).chain(&result.additional_rewards)
        .chain(&result.furniture_rewards).map(|r| (r.id.clone(),r.count)).collect();
    let first = result.first_rewards.iter().map(|r| (r.id.clone(),r.count)).collect();
    let mut amounts = vec![];
    if let Some(row) = pending.filter(|r| r.get("continuous").is_none() && r.get("multipleTimes").is_none()) {
        if let Some(cost) = row["apCharged"].as_i64() {
            amounts.push(("预扣/退回理智".into(),cost,result.ap_fail_return));
        }
    }
    amounts.push(("经验/龙门币".into(),result.exp_gain,result.gold_gain));
    record(state, Receipt {
        at: now, kind: "battle".into(), subject: id.clone(),
        action: format!("{mode} · 评级 {} · 通关计数 +{}", result.complete_state,result.complete_times_delta),
        amounts, gifts: rewards, first, ..Default::default()
    })
}
