mod materials {
    // 先预留全部直接费用，以免合成和升级重复使用同一份材料。
    use dtnext_rules_core::prelude::*;
    use dtnext_rules_core::item::Resource;
    use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    use dtnext_rules_core::character;
    use crate::char_ops::{self, UpgradeTarget};
    use crate::{equip, RewardBundle, WorkshopFormula};
    use crate::battle::{self, GOLD_ID};

    struct Sources(BTreeMap<String,Vec<String>>);

    fn drop_index(package: &Package) -> Sources {
        let mut map = BTreeMap::<String,BTreeSet<(i64,String)>>::new();
        for (key,row) in package.indexed_records(STAGE_TABLE,STAGES_CONTAINER) {
            let Ok(id) = std::str::from_utf8(key) else { continue };
            let Some(ap) = row.i64("ApCost") else { continue };
            if row.bool("IsStoryOnly") == Some(true) || ap <= 0 {continue}
            let zone = row.str("ZoneId").unwrap_or("");
            let kind = row.enum_name("StageType", dtnext_data::enums::STAGE_TYPE);
            if !(zone.starts_with("main_") || matches!(kind,Some("MAIN"|"DAILY"))) {continue}
            let Some(info) = row.table("StageDropInfo") else {continue};
            for entry in info.records("DisplayDetailRewards") {
                if !matches!(entry.enum_name("DropType", dtnext_data::enums::STAGE_DROP_TYPE),
                    Some("NORMAL" | "SPECIAL" | "ADDITIONAL")) {continue}
                if let Some(item) = entry.nonempty_str("Id") {
                    map.entry(item.into()).or_default().insert((ap,id.into()));
                }
            }
        }
        Sources(map.into_iter().map(|(item,rows)| {
            (item,rows.into_iter().map(|(_,id)| id).collect())
        }).collect())
    }

    struct Goal<'a> {
        state: &'a mut PlayerState,
        package: &'a Package,
        now: i64,
        formulas: &'a HashMap<String, WorkshopFormula>,
        sources: BTreeMap<String,Vec<String>>,
    }

    impl Goal<'_> {
        fn available(&mut self, item: &str) -> Vec<String> {
            if let Some(cached) = self.sources.get(item) {return cached.clone()}
            let index = self.package.cached_projection(|| drop_index(self.package));
            let mut rows = Vec::new();
            for id in index.0.get(item).into_iter().flatten() {
                // Show the native catalogue, not a server drop probability. Exclude
                // locked and time-gated entries and items removed by event overrides.
                let Some((stage, None)) = battle::resolve_player_stage_at(self.state,self.package,id,self.now) else {continue};
                if !stage.drop_entries.iter().any(|entry| entry.item_id == item && entry.occ_percent != 5)
                    || !battle::stage_conditions_satisfied(self.state,&stage.unlock_conditions)
                    || !crate::open_server::v3::resource_zone_available(self.state,self.package,&stage.zone_id,self.now)
                    || stage.is_campaign() {continue}
                rows.push(id.clone());
                if rows.len() == 4 {break}
            }
            self.sources.insert(item.to_owned(),rows.clone());
            rows
        }

        fn balance(&mut self, id: &str) -> i64 {
            Resource::material(id,id==GOLD_ID).balance(self.state).max(0)
        }

        fn cost(&mut self, costs: &[RewardBundle]) -> Option<Vec<Value>> {
            let mut need = BTreeMap::<String,i64>::new();
            for item in costs.iter().filter(|c| c.count > 0) {
                let key = if item.item_type == "GOLD" {GOLD_ID.to_string()} else {item.id.clone()};
                let n = need.entry(key).or_default();
                *n = n.checked_add(item.count)?;
            }
            let mut free = BTreeMap::<String,i64>::new();
            for (id,&n) in &need {free.insert(id.clone(),(self.balance(id)-n).max(0));}
            let mut rows = Vec::new();
            let mut next_batches = vec![];
            for (id,required) in need {
                let held = self.balance(&id);
                let missing = (required-held).max(0);
                let mut best = 0;
                let mut picked = String::new();
                let mut inputs = BTreeMap::<String,i64>::new();
                let mut batch = BTreeMap::<String,i64>::new();
                let mut locked = false;
                if missing > 0 {
                    let mut recipes = self.formulas.values().filter(|f| f.item_id == id && f.count > 0)
                        .collect::<Vec<_>>();
                    recipes.sort_by_key(|f| &f.formula_id);
                    for formula in recipes {
                        if !crate::formula_unlocked(self.state, formula) {locked = true; continue}
                        let mut per = BTreeMap::<String,i64>::new();
                        for input in formula.costs.iter().filter(|i| i.count > 0) {
                            let key = if input.ty == crate::construction::ITEM_TYPE_GOLD {GOLD_ID} else {&input.id};
                            let x = per.entry(key.into()).or_default();
                            *x = x.checked_add(input.count)?;
                        }
                        if formula.gold_cost > 0 {
                            let gold = per.entry(GOLD_ID.into()).or_default();
                            *gold = gold.checked_add(formula.gold_cost)?;
                        }
                        if per.is_empty() || per.contains_key(&id) {continue}
                        let mut times = 1+(missing-1)/formula.count;
                        for (material,&count) in &per {
                            let left = free.entry(material.clone()).or_insert_with(|| {
                                Resource::material(material,material == GOLD_ID).balance(self.state).max(0)
                            });
                            times = times.min(*left/count);
                        }
                        let made = times.checked_mul(formula.count)?;
                        if made < best || (made == best && !picked.is_empty()) {continue}
                        best = made;
                        picked = formula.formula_id.clone();
                        inputs = per.iter().filter(|_| times > 0).map(|(k,n)| (k.clone(),n*times)).collect();
                        batch = per;
                    }
                }
                for (key,n) in &inputs { *free.get_mut(key)? -= *n; }
                let left = (missing-best).max(0);
                let stages = if left > 0 {self.available(&id)} else {vec![]};
                if left > 0 && !batch.is_empty() { next_batches.push((rows.len(),batch)); }
                rows.push(json!({"id":id,"need":required,"owned":held,"craft":best,"left":left,
                    "formula":picked,"inputs":inputs,"locked":locked && best==0,"stages":stages}));
            }
            // 完成可合成批次的材料预留后再展示缺口。下一批的提示互为备选。
            for (row,recipe) in next_batches {
                let mut ingredients = Vec::new();
                for (id,per) in recipe {
                    let missing = per.saturating_sub(*free.get(&id)?);
                    if missing <= 0 {continue}
                    let stages = self.available(&id);
                    ingredients.push(json!({"id":id,"missing":missing,"stages":stages}));
                }
                rows[row]["nextInputs"] = Value::Array(ingredients);
            }
            Some(rows)
        }
    }

    pub fn target(
        state: &mut PlayerState, package: &Package, now: i64, instance: i64,
    ) -> Option<Value> {
        let operator = character::char_row(state, instance)?;
        let profile = character::ProfileRow::active(operator)?;
        let base = profile.base_id.to_string();
        let active = profile.id().to_owned();
        let mut choices = Vec::new();
        if !crate::special_operator::is_special_operator(package, &base) {
            let grade = character::grade(operator);
            let grade_blocker = |required: (i64, i64)| {
                (grade < required).then(|| {
                    let (phase, level) = required;
                    if level > 1 { format!("需精英 {phase} 等级 {level}") } else { format!("需精英 {phase}") }
                })
            };
            let current = operator.get_i64("mainSkillLvl").unwrap_or(1).max(1);
            let limit = package.character(&base)
                .and_then(|r| r.list("AllSkillLvlup")).map(|v| v.len() as i64 + 1).unwrap_or(1);
            let mut prior = Vec::new();
            for level in current.saturating_add(1)..=limit.min(20) {
                let Some(plan) = char_ops::skill_upgrade_plan(package, &base, current, level) else { continue };
                let blockers = grade_blocker(plan.required_grade).into_iter().collect();
                if level == limit {
                    prior.clone_from(&plan.costs);
                }
                choices.push(("level", UpgradeTarget {
                    id: String::new(), level, costs: plan.costs, blockers,
                }));
            }
            let skills = profile.skills().unwrap_or_default();
            let equipment = equip::Equipment::read(operator, &profile);
            let training = state.object_rows(&["building", "roomSlots"]).into_iter().flatten()
                .filter(|(_, room)| room.get_str("roomId").as_deref() == Some("TRAINING"))
                .filter_map(|(_, room)| room.get_i64("level"))
                .max().unwrap_or_default();
            for (index, skill) in skills.iter().enumerate() {
                let Some(id) = skill["skillId"].as_str() else { continue };
                let current_spec = skill["specializeLevel"].i64_or_zero().clamp(0, 3);
                let mut sum = prior.clone();
                for level in (current_spec + 1)..=3 {
                    let Some(spec) = crate::spec_cond(package, &active, index as i64, level) else { break };
                    char_ops::merge_costs(&mut sum, spec.costs);
                    let mut blockers = Vec::new();
                    if current < limit { blockers.push(format!("含普通技能升至 {limit} 级所需材料")); }
                    blockers.extend(grade_blocker(spec.required_grade));
                    if skill["unlock"] == 0 { blockers.push("技能未解锁".into()); }
                    if training < level { blockers.push(format!("需 {level} 级训练室")); }
                    choices.push(("mastery", UpgradeTarget {
                        id: id.to_owned(), level, costs: sum.clone(), blockers,
                    }));
                }
            }
            let modules = equip::upgrade_targets(state, package, &base, &active, &equipment);
            choices.extend(modules.into_iter().map(|target| ("module", target)));
        }
        let workshop = crate::workshop_synth::WorkshopCatalog::load(package);
        let mut plan = Goal { state, package, now, formulas: &workshop.formulas, sources: BTreeMap::new() };
        let goals: Vec<_> = choices.into_iter().take(48).map(|(kind, target)| {
            json!({
                "kind": kind, "id": target.id, "to": target.level,
                "blockers": target.blockers, "costs": plan.cost(&target.costs),
            })
        }).collect();
        Some(json!({"serverTime":now,"contentHash":package.content_hash,"instance":instance,
            "base":base,"active":active,"goals":goals}))
    }
}
pub use materials::target;
use dtnext_rules_core::prelude::*;
use dtnext_rules_core::activity::stage_cleared;
use dtnext_rules_core::stage::{STAGES_CONTAINER, STAGE_TABLE};
use crate::ext::{ext_get, ext_get_i64};
use crate::journey_receipts::{receipts, record, short, Receipt, RECEIPTS};
use serde::{Deserialize, Serialize};

pub fn catalog(package: &Package) -> Value {
    let mut stages = serde_json::Map::new();
    for id in package.keys(STAGE_TABLE, STAGES_CONTAINER).into_iter().flatten().take(20_000) {
        let Some(row) = package.stage(&id) else { continue };
        if let Some(cost) = row.i64("ApCost") {
            stages.insert(id.to_string(), Value::from(cost.max(0)));
        }
    }
    json!({"costs": stages})
}

pub fn project(status: &Value, dungeon: Option<&Value>, ext: Option<&Value>, now: Option<i64>) -> Value {
    let cleared = dungeon.and_then(|d| d["stages"].as_object()).map(|stages| {
        stages.values().filter(|row| rank_passed(row["state"].i64_or_zero())).count()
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
        "borrowed": BorrowedOperator::deserialize(&row["verifiedBorrow"]).ok(),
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
    out["ap"] = json!(dtnext_rules_core::item::current_ap(state, package, now));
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
    let check_in = crate::checkin::daily_status(state, now);
    out["calendar"] = json!({
        "nextDay": crate::reset::game_day_start_from_key(day + 1),
        "nextWeek": crate::reset::game_day_start_from_key(crate::reset::game_week_start_day(now) + 7),
        "checkInCurrent": check_in.refreshed_today,
        "canCheckIn": check_in.can_claim(),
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

pub fn record_finish(
    state: &mut PlayerState, now: i64, pending: Option<&Value>, result: &super::StandardBattleFinishOutcome,
) -> RuleResult {
    if !result.applied { return Ok(()); }
    let Some(id) = &result.stage_id else { return Ok(()) };
    let mode = if result.is_practice { "演习" } else if result.first_clear { "首通" }
        else if pending.is_some_and(|r| r["isReplay"] == 1) { "代理" } else { "作战" };
    let rewards = result.drop_rewards.iter().chain(&result.unusual_rewards)
        .chain(&result.override_rewards).chain(&result.additional_rewards)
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

// 此处只核对基础资格和余额，编队及各入口条件仍须在开战时校验。
pub fn gate(state: &mut PlayerState, package: &Package, now: i64, id: &str) -> Value {
    let mut view = json!({"serverTime":now, "contentHash":package.content_hash, "id":id});
    let Some(stage) = super::resolve_stage_at(package, id, now) else {
        view["issue"] = json!("服务所用内容包没有此关，先到版本与资源核对。");
        return view;
    };
    let rule = super::stage_record_at(package, id, now);
    let flag = |name| rule.as_ref().and_then(|r| r.bool(name)) == Some(true);
    let rank = state.get_i64_or_zero(&["dungeon","stages",id,"state"]);
    let missing: Vec<_> = stage.unlock_conditions.iter().filter(|(pre, need)| {
        state.get_i64_or_zero(&["dungeon","stages",pre.as_str(),"state"]) < *need
    }).collect();
    view["prerequisites"] = json!(missing);
    view["rank"] = json!(rank);
    view["requirements"] = json!(super::stage_start_cond(package, id).ok().flatten()
        .filter(|cond| !(cond.is_not_pass && rank_passed(rank))).map(|cond| cond.require_chars));
    let ap = dtnext_rules_core::item::current_ap(state, Some(package), now);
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
    if resolved.is_none()
        || !crate::open_server::v3::resource_zone_available(state,package,&stage.zone_id,now) {
        view["issue"] = json!("当前档未满足玩法入口、区域开放或活动进度条件，请先到对应章节或活动确认。");
        return view;
    }
    if let Some((_, Some(entry))) = resolved {
        if !super::obsidian::can_pay(state, &entry) {
            view["issue"] = json!("活动入场券不足，请先查看活动补给。");
        }
    }
    let Ok(progress) = state.dungeon_stage_entry_with_defaults(&stage.stage_id) else {
        view["issue"] = json!("关卡进度数据无效，暂不能估算理智消耗。");
        return view;
    };
    let mut fee = super::battle_fee(&progress, package, now, &stage, false, super::ApMode::Standard, false);
    let Ok(linked) = super::compatibility::quote(state, package, &stage, now) else {
        view["issue"] = json!("主线兼容关卡数据无效，暂不能估算理智消耗。");
        return view;
    };
    if let Some(lower) = linked.stages.first() {
        let base = fee.ap_charged;
        if fee.include(state, package, now, linked.paid()).is_err() {
            view["issue"] = json!("兼容关卡进度数据无效，暂不能估算理智消耗。");
            return view;
        }
        view["compatibility"] = json!({
            "lowerStage": lower.stage_id,
            "lowerStages": linked.stages.iter().map(|stage| &stage.stage_id).collect::<Vec<_>>(),
            "nativeAdditionalAp": fee.ap_charged - base,
            "supported": true,
        });
    }
    if super::policy::require_event_drops(package, &stage, now, rank != super::COMPLETE_STATE).is_err()
        && view["issue"].is_null()
    {
        view["issue"] = json!("当前原包未提供本活动关卡的完整结算数量，不可开启消耗理智的作战。");
    }
    if (!stage.drop_entries.is_empty() || stage.first_rewards.iter().any(|reward| reward.count == 0))
        && view["issue"].is_null()
    {
        view["issue"] = json!("原包仅展示部分掉落项目，缺少结算数量或概率的项目不会发放。");
    }
    let charged = fee.ap_charged.max(0);
    view["cost"] = json!(charged);
    if charged == 0 || super::policy::require_refund(package).is_ok() {
        view["fail"] = json!(charged - fee.ap_fail_return.clamp(0,charged));
    }
    let ticket = rule.and_then(|record| super::policy::practice_cost(record, now).ok());
    let held = dtnext_rules_core::item::practice::balance_at(state, package, now);
    view["practice"] = json!(match (flag("CanPractice"), ticket) {
        (false, _) => "此关不支持演习".to_owned(),
        (true, None) => "当前原包没有有效的演习券费用，暂不开启演习".to_owned(),
        (true, Some(0)) => "不消耗演习券或理智".to_owned(),
        (true, Some(cost)) if held < cost => format!("还差 {} 张演习券", cost.saturating_sub(held)),
        (true, Some(cost)) => format!("演习券 {cost} 张，不消耗理智"),
    });
    let replay = !super::load_battle_replay(state,id).is_empty();
    let single = if !flag("CanBattleReplay") { "此关不支持代理" }
        else if !rank_passed(rank) { "还未通关，请先手动作战并保存代理" }
        else if !replay { "没有可读取的代理记录，请手动完成并保存" }
        else { "有代理记录，请核对录像版本和原编队" };
    view["replay"] = json!(single);
    use super::continuous::{batch_policy, BatchPolicy};
    let policy = batch_policy(package);
    let multi = match policy.bounds() {
        None if policy == BatchPolicy::Disabled => "当前内容包未开放连战".to_owned(),
        None => "当前内容包的连战配置不完整，暂不能连战".to_owned(),
        Some(_) if !super::continuous::eligible_stage(package, id, now) => {
            "本关或当前活动期不支持连续代理".to_owned()
        }
        Some(_) if !stage_cleared(state, "tr_06") => {
            "请先完成 TR-6 教学".to_owned()
        }
        Some(_) if rank != super::COMPLETE_STATE => "需要三星通关".to_owned(),
        Some(_) if !replay || !flag("CanBattleReplay") => single.to_owned(),
        Some(bounds) => {
            let min = *bounds.start();
            let times = ap.checked_div(stage.ap_cost).unwrap_or(0).min(*bounds.end());
            if times < min {
                format!("理智不足以开启最少 {min} 场连战")
            } else {
                format!("可连战 {min}～{times} 场；不能带助战或使用演习券")
            }
        }
    };
    view["multi"] = json!(multi);
    view
}

// 仅展示已核实的助战槽位详情，不能暴露提供者资料或账号标识。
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
        // 原生可选字段省略不表示失效，只有显式冲突才要求重选助战。
        for key in ["level","evolvePhase","mainSkillLvl","potentialRank"] {
            if request.get(key).is_some_and(|v| !v.is_null() && *v != offered[key]) { return None; }
        }
        let template = offered["currentTmpl"].str_or_empty();
        if template != request["currentTmpl"].str_or_empty() { return None; }
        let (build, requested) = if template.is_empty() {
            (offered, request)
        } else {
            let view = offered["tmpl"].get(template).filter(|row| row.is_object())?;
            let selected = request["tmpl"].get(template).unwrap_or(&Value::Null);
            (view, selected)
        };
        let index = build["skillIndex"].i64_or_zero();
        if index < -1 || requested.get("skillIndex").is_some_and(|v| !v.is_null() && v.as_i64()!=Some(index)) {
            return None;
        }
        let mastery = if index < 0 { None } else {
            let i = usize::try_from(index).ok()?;
            let skill = build["skills"].get(i)?;
            if !dtnext_rules_core::character::skill_unlocked(skill) { return None; }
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
            if !dtnext_rules_core::equipment::selectable(equip) { return None; }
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
