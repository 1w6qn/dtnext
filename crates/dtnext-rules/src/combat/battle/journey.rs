//! Player-facing projections shared by live and stopped saves. Never return raw extensions.
mod materials;
pub use materials::target;
use dtnext_data::Package;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use dtnext_state::PlayerState;
use crate::ext::{ext_get, ext_get_i64, ext_write};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub fn catalog(package: &Package) -> Value {
    let mut stages = serde_json::Map::new();
    for id in package.keys(STAGE_TABLE, STAGES_CONTAINER).into_iter().flatten().take(20_000) {
        let Some(row) = package.record(STAGE_TABLE, STAGES_CONTAINER, &id) else { continue };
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
        "providerFriend": row["providerIsFriend"].as_bool(),
        "borrowed": serde_json::from_value::<BorrowedOperator>(row["verifiedBorrow"].clone()).ok(),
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
    out["ap"] = json!(dtnext_rules_core::item::current_ap(state, now));
    out["battle"] = json!(pending.as_ref().and_then(pending_view));
    if let Some(row) = pending.filter(|_| out["battle"].is_object()) {
        let login = dtnext_rules_core::report::login_time_of(state);
        out["battle"]["sameSession"] = json!(row["loginTime"].as_i64()
            .filter(|_| login > 0).map(|t| t == login));
        out["battle"]["samePackage"] = json!(package.and_then(|pkg| {
            super::archive::origin_matches(&row["replayOrigin"], pkg)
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
        Some(json!([short(key),count(dtnext_rules_core::mission::MISSION_STATE_ACTIVE),count(dtnext_rules_core::mission::MISSION_STATE_CLAIMED)]))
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
        .filter(|row| matches!(row.kind.as_str(), "battle" | "draw" | "shop" | "store" | "squad"))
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

/// Match the business package, player prerequisites and actual resource balances. This does
/// not claim a map is startable: final squad, route-specific rules and settlement remain in game.
pub fn gate(state: &mut PlayerState, package: &Package, now: i64, id: &str) -> Value {
    let mut view = json!({"serverTime":now, "contentHash":package.content_hash, "id":id});
    let Some(stage) = super::resolve_stage_at(package, id, now) else {
        view["issue"] = json!("服务所用内容包没有此关，先到版本与资源核对。");
        return view;
    };
    let rule = super::stage_record_at(package, id, now);
    let flag = |name| rule.as_ref().and_then(|r| r.bool(name)) == Some(true);
    let rank = state.get_i64(&["dungeon","stages",id,"state"]).unwrap_or(0);
    let missing: Vec<_> = stage.unlock_conditions.iter().filter(|(pre, need)| {
        state.get_i64(&["dungeon","stages",pre.as_str(),"state"]).unwrap_or(0) < *need
    }).collect();
    view["prerequisites"] = json!(missing);
    view["rank"] = json!(rank);
    view["requirements"] = json!(super::stage_start_cond(package, id)
        .filter(|cond| !(cond.is_not_pass && rank >= 2)).map(|cond| cond.require_chars));
    let ap = dtnext_rules_core::item::current_ap(state, now);
    view["ap"] = json!(ap);
    let pending = ext_get(state, &["battle", super::PENDING_BATTLE]);
    let login = dtnext_rules_core::report::login_time_of(state);
    if let Some(row) = pending.filter(|row| row["entry"] == "quest" && row["settled"] != 1
        && row.pointer("/act24side/activityId").is_none() && row["loginTime"].as_i64() == Some(login))
    {
        view["busy"] = json!(row["stageId"].as_str().map(short));
    }
    if stage.is_campaign() {
        view["campaign"] = json!(true);
        view["sweep"] = json!(crate::campaign::sweep_preview(state,package,now,id));
        return view;
    }
    if flag("IsStoryOnly") {
        view["issue"] = json!("这是剧情节点，请从剧情进入，不走普通战斗入口。");
        return view;
    }
    if super::paradox_meta(package,id).is_some() {
        view["issue"] = json!("这是悖论模拟，请从对应干员档案进入。");
        return view;
    }
    if super::stage_not_open_yet(package, id, now) {
        view["issue"] = json!("此关不在当前服务的开放期，请核对活动和服务时间。");
        return view;
    }
    let resolved = super::resolve_player_stage_at(state, package, id, now);
    if resolved.is_none() || crate::act13side::stage_available(state, package,now,id) == Some(false)
        || !crate::open_server::v3::resource_zone_available(state,package,&stage.zone_id,now) {
        view["issue"] = json!("当前档未满足玩法入口、区域开放或活动进度条件，请先到对应章节或活动确认。");
        return view;
    }
    if let Some((_, Some(entry))) = resolved {
        if !super::obsidian::can_pay(state, &entry) {
            view["issue"] = json!("活动入场券不足，请先查看活动补给。");
        }
    }
    let Ok(policy) = super::policy::at_start(package, now) else {
        view["issue"] = json!("当前版本的理智规则不完整，暂不能估算。");
        return view;
    };
    let fee = super::battle_fee(state,package,now,&stage,&policy,false,false,super::ApMode::Standard);
    let charged = fee.ap_charged.max(0);
    view["cost"] = json!(charged);
    view["fail"] = json!(charged - fee.ap_fail_return.clamp(0,charged));
    let ticket = if policy.free_practice {0} else {stage.practice_ticket_cost.max(0)};
    let held = state.get_i64(&["status","practiceTicket"]).unwrap_or(0);
    view["practice"] = json!(if !flag("CanPractice") { "此关不支持演习".to_owned() }
        else if held < ticket { format!("还差 {} 张演习券",ticket - held) }
        else { format!("演习券 {ticket} 张，不消耗理智") });
    let replay = !super::load_battle_replay(state,id).is_empty();
    let single = if !flag("CanBattleReplay") { "此关不支持代理" }
        else if rank < 2 { "还未通关，请先手动作战并保存代理" }
        else if !replay { "没有可读取的代理记录，请手动完成并保存" }
        else { "有代理记录，请核对录像版本和原编队" };
    view["replay"] = json!(single);
    let multi = if !super::continuous::eligible_stage(package,id,now) {
        "本关或当前活动期不支持连续代理".to_owned()
    } else if state.get_i64(&["dungeon","stages","tr_06","state"]).unwrap_or(0) < 2 {
        "请先完成 TR-6 教学".to_owned()
    } else if rank != super::COMPLETE_STATE {
        "需要三星通关".to_owned()
    } else if !replay || !flag("CanBattleReplay") {
        single.to_owned()
    } else {
        let times = ap.checked_div(stage.ap_cost).unwrap_or(0).min(super::continuous::MAX_ROUNDS);
        if times < 2 { "理智不够连续两场".to_owned() }
        else { format!("理智可支撑 {times} 场；不能带助战或使用演习券") }
    };
    view["multi"] = json!(multi);
    view
}

/// Keep only gameplay details validated against the provider's offered slot. Never carry the
/// provider's profile, name or account identifier into a player-facing inspection result.
#[derive(Deserialize, Serialize)]
#[serde(rename_all="camelCase")]
pub struct BorrowedOperator {
    pub base: String,
    pub phase: i64,
    pub level: i64,
    pub skill_level: i64,
    pub skill_index: i64,
    pub mastery: Option<i64>,
    pub module: Option<String>,
    pub module_level: Option<i64>,
}

impl BorrowedOperator {
    pub fn checked(offered: &Value, request: &Value) -> Option<Self> {
        let base = offered["charId"].as_str()?;
        if request["charId"].as_str()? != base { return None; }
        // Omitted native optional fields are not evidence of a conflict. An explicit changed
        // level, selected skill, mastery or module, however, must lead back to the chooser.
        for key in ["level","evolvePhase","mainSkillLvl","potentialRank"] {
            if request.get(key).is_some_and(|v| !v.is_null() && *v != offered[key]) { return None; }
        }
        let template = offered["currentTmpl"].as_str().unwrap_or_default();
        if template != request["currentTmpl"].as_str().unwrap_or_default() { return None; }
        let (build, requested) = if template.is_empty() {
            (offered, request)
        } else {
            let view = offered["tmpl"].get(template).filter(|row| row.is_object())?;
            let selected = request["tmpl"].get(template).unwrap_or(&Value::Null);
            (view, selected)
        };
        let index = build["skillIndex"].as_i64().unwrap_or(0);
        if index < -1 || requested.get("skillIndex").is_some_and(|v| !v.is_null() && v.as_i64()!=Some(index)) {
            return None;
        }
        let mastery = if index < 0 { None } else {
            let i = usize::try_from(index).ok()?;
            let skill = build["skills"].get(i)?;
            if skill["unlock"].as_i64() != Some(1) { return None; }
            if let Some(picked) = requested["skills"].get(i) {
                for key in ["skillId","specializeLevel","unlock"] {
                    if picked.get(key).is_some_and(|v| !v.is_null() && *v != skill[key]) { return None; }
                }
            }
            skill["specializeLevel"].as_i64()
        };
        let module = build["currentEquip"].as_str().filter(|id| !id.is_empty());
        if requested.get("currentEquip").is_some_and(|v| v.as_str().filter(|id| !id.is_empty()) != module) {
            return None;
        }
        let module_level = if let Some(id) = module {
            let equip = &build["equip"][id];
            if equip["locked"].as_i64() != Some(0) { return None; }
            let level = equip["level"].as_i64();
            if requested["equip"][id].get("level").is_some_and(|v| v.as_i64() != level) { return None; }
            level
        } else { None };
        Some(Self {
            base: short(base), phase: offered["evolvePhase"].as_i64()?,
            level: offered["level"].as_i64()?, skill_level: offered["mainSkillLvl"].as_i64()?,
            skill_index: index, mastery, module: module.map(short), module_level,
        })
    }
}
