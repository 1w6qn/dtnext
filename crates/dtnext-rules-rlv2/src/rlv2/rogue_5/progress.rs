use crate::rlv2::development::effects::{self as native_growth, Effect as Growth};
use dtnext_rules_core::prelude::*;
use super::super::*;

pub(in crate::rlv2) const THEME: &str = "rogue_5";
const OUTER: &[&str] = &["rlv2", "outer", THEME];

fn difficulty<'a>(detail: &Record<'a>, mode: &str, grade: i64) -> Option<Record<'a>> {
    let rows = detail.list("Difficulties")?;
    rows.records().find(|row| {
        row.i64("ModeDifficulty") == Some(mode_id(mode))
            && row.i64_or_zero("Grade") == grade
    })
}

fn highest_clear(outer: &Value) -> Option<i64> {
    let medals = outer["record"]["bandGrade"].as_object().into_iter().flat_map(|bands| {
        bands.values().filter_map(Value::as_object).flat_map(|grades| {
            grades.iter().filter_map(|(id, grade)| {
                id.starts_with("ro5_ending_").then(|| grade.as_i64()).flatten()
            })
        })
    });
    let history = outer["record"]["history"].array_items()
        .filter(|row| row["result"].as_i64() == Some(1) && row["mode"].as_str() == Some("NORMAL"))
        .filter_map(|row| row["modeGrade"].as_i64());
    medals.chain(history).filter(|grade| *grade >= 0).max()
}

fn played_normal(outer: &Value) -> bool {
    outer["buff"]["score"].i64_or_zero() > 0
        || outer["record"]["history"].array_items()
            .any(|row| row["mode"].as_str() == Some("NORMAL"))
}

fn challenges<'a>(detail: &Record<'a>) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    dtnext_data::record::key_values(detail.list("Challenges"))
}

fn challenge_status(detail: &Record<'_>, outer: &Value, id: &str, challenge: &Record<'_>) -> i64 {
    let saved = outer["challenge"]["grade"][id].i64_or_zero();
    if saved > 0 {
        return saved;
    }
    let group = challenge.i64("ChallengeGroup").unwrap_or(1);
    i64::from(group <= 1 || challenges(detail).any(|(prior_id, prior)| {
        prior.i64("ChallengeGroup") == Some(group - 1)
            && outer["challenge"]["grade"][prior_id].as_i64() == Some(2)
    }))
}

pub(in crate::rlv2) fn check_entry(
    state: &mut PlayerState,
    pkg: &Package,
    detail: &Record<'_>,
    args: &CreateGameArgs,
    mode: &str,
    now: i64,
) -> RuleResult<Option<Value>> {
    RuleError::reject_if(current_theme(state).is_some(), "请先结算当前集成战略对局")?;
    let row = difficulty(detail, mode, args.mode_grade)
        .filter(|row| common::enrollment_open(detail, row.str("EnrollId"), now))
        .or_bad_request("该界园行动模式或难度尚未开放")?;
    RuleError::reject_if(authored_reopen_cooldown_active(state, pkg, THEME, mode, now), "岁的界园志异仍在打扫园林冷却中")?;
    let outer = state.get(OUTER).unwrap_or(Value::Null);
    let grade = row.i64_or_zero("Grade");
    let predefined = args.predefined_id.as_deref().unwrap_or_default();
    let saved = |mode: &str, grade: i64| {
        outer["collect"]["modeGrade"][mode][grade.to_string()]["state"].i64_or_zero()
    };
    match mode {
        "NORMAL" if predefined.is_empty() => {
            if grade > 0 && saved(mode, grade) == 0
                && highest_clear(&outer).is_none_or(|clear| grade > clear.saturating_add(1))
            {
                return Err(RuleError::bad_request("请先通关上一级请君入园难度"));
            }
        }
        "MONTH_TEAM" if grade == 0 => {
            RuleError::reject_if(!played_normal(&outer) && saved(mode, grade) == 0, "请先进行一次常规行动")?;
            let member = monthly::monthly_member(pkg, detail, THEME, predefined, now)
                .or_bad_request("该界园游客尚未开放")?;
            return monthly::build_character(pkg, THEME, member).map(Some);
        }
        "CHALLENGE" if grade == 0 => {
            if highest_clear(&outer).is_none() && saved(mode, grade) == 0
                && !super::super::rogue_5_mechanics::ended(state, "any")
            {
                return Err(RuleError::bad_request("请先在常规行动完成一次结局"));
            }
            let challenge = detail.dict_record("Challenges", predefined)
                .or_bad_request("未知界园探索条目")?;
            RuleError::reject_if(challenge_status(detail, &outer, predefined, &challenge) == 0, "请先完成上一类的一个探索条目")?;
        }
        _ => return Err(RuleError::bad_request("未知界园行动模式")),
    }
    Ok(None)
}

pub(in crate::rlv2) fn opening_relics(
    pkg: &Package, detail: &Record<'_>, mode: &str, id: &str,
) -> RuleResult<Vec<String>> {
    if mode == "CHALLENGE" {
        let items = super::super::opening::challenge_holdings(pkg, detail, THEME, id)?.items;
        return Ok(items);
    }
    let monthly: &[&str] = if mode == "MONTH_TEAM" {
        match id {
            "month_team_1" => &["rogue_5_relic_fight_15"],
            "month_team_2" => &["rogue_5_relic_blockg_2"],
            "month_team_3" => &["rogue_5_relic_legacy_18"],
            "month_team_4" => &["rogue_5_relic_legacy_46"],
            "month_team_5" => &["rogue_5_relic_fight_2"],
            "month_team_6" => &["rogue_5_relic_legacy_80"],
            "month_team_7" => &["rogue_5_relic_fight_4"],
            "month_team_8" => &["rogue_5_relic_legacy_57"],
            _ => &[],
        }
    } else {
        &[]
    };
    Ok(monthly.iter().map(|id| (*id).to_owned()).collect())
}

pub(in crate::rlv2) fn monthly_tickets(
    theme: &str, select: &str, now: i64, pool: Option<&RunPoolConfig>,
) -> Vec<String> {
    let melee = ["pioneer", "warrior", "tank", "special"];
    let ranged = ["sniper", "caster", "support", "medic"];
    [ranged, melee].into_iter().enumerate().flat_map(|(slot, professions)| {
        let tickets: Vec<_> = professions.into_iter().map(|p| format!("{theme}_recruit_ticket_{p}")).collect();
        pick_pool_n(seed(now, theme, &format!("{select}|{slot}")), &tickets, 1, pool, PoolKind::RecruitTicket)
    }).collect()
}

pub(in crate::rlv2) fn record_month_floor(
    state: &mut PlayerState, pkg: &Package, current: &Value, floor: i64,
) -> RuleResult {
    if current["game"]["mode"].as_str() != Some("MONTH_TEAM") {
        return Ok(());
    }
    let id = current["game"]["predefined"].str_or_empty();
    let Some(chat) = pkg.rogue_detail(THEME)
        .and_then(|detail| detail.dict_record("MonthSquad", id))
        .and_then(|row| row.str("ChatId"))
    else { return Ok(()) };
    let segments = [1, 3, 5].into_iter().filter(|&threshold| floor >= threshold).count() as i64;
    let path = ["rlv2", "outer", THEME, "collect", "chat", chat];
    if state.get_i64_or_zero(&path) < segments {
        state.set_value(&path, json!(segments))?;
    }
    Ok(())
}

fn challenge_tasks<'a>(challenge: &Record<'a>) -> impl Iterator<Item = (&'a str, Record<'a>)> {
    dtnext_data::record::key_values(challenge.list("ChallengeTasks"))
}

pub(in crate::rlv2) fn challenge_missions(state: &mut PlayerState, pkg: &Package) -> Option<Value> {
    let game = state.run_part("game")?;
    if game["theme"].as_str() != Some(THEME) || game["mode"].as_str() != Some("CHALLENGE") {
        return None;
    }
    let id = game["predefined"].as_str()?;
    let detail = pkg.rogue_detail(THEME)?;
    let challenge = detail.dict_record("Challenges", id)?;
    let missions: Vec<_> = challenge_tasks(&challenge).filter_map(|(id, task)| {
        let [value, target] = progress(state, &task)?;
        Some(json!({"tmpl":task.str("CompletionClass")?, "id":id, "progress":[value.min(target), target]}))
    }).collect();
    Some(Value::Array(missions))
}

pub(crate) fn update_challenge(state: &mut PlayerState, pkg: &Package) -> RuleResult {
    let missions = some_or!(challenge_missions(state, pkg), return Ok(()));
    let path = ["rlv2", "current", "player", "innerMission"];
    if state.get(&path).as_ref() != Some(&missions) {
        state.set_value(&path, missions)?;
    }
    Ok(())
}

fn progress(state: &mut PlayerState, task: &Record<'_>) -> Option<[i64; 2]> {
    let params = task.list("CompletionParams")?;
    let target = params.str(0)?.parse::<i64>().ok()?;
    let param = params.str(1).unwrap_or_default();
    let read = |state: &mut PlayerState, path: &[&str]| {
        crate::ext::ext_get_i64(state, &[&["rlv2", "run"][..], path].concat()).unwrap_or(0)
    };
    let keyed = |state: &mut PlayerState, key| {
        param.split(',').filter(|id| !id.is_empty())
            .map(|id| read(state, &[key, id])).fold(0, i64::saturating_add)
    };
    let value = match (task.str("CompletionClass")?, param) {
        ("ITEM_GET", "GOLD") => read(state, &["goldGained"]),
        ("ITEM_COST", "GOLD") => read(state, &["goldSpent"]),
        ("ITEM_COST", "HP") => read(state, &["hpSpent"]),
        ("NODE_ENTER", _) => keyed(state, "visitedNodeTypes"),
        ("CERTAIN_ENEMY_KILL", _) => keyed(state, "enemyKills"),
        ("CERTAIN_ZONE_ENTER", _) => keyed(state, "enteredZones"),
        ("SPZONE_NODE_UNLOCK", _) => read(state, &["skyUnlockedNodes"]),
        ("ENEMY_ESCAPE", _) => read(state, &["enemyEscapes"]),
        _ => return None,
    };
    Some([value, target])
}

pub(in crate::rlv2) fn settled_tasks(state: &mut PlayerState, row: &Record<'_>) -> Vec<Value> {
    challenge_tasks(row).filter_map(|(id, task)| {
        let [value, target] = progress(state, &task)?;
        Some(json!({"taskId":id,"progress":[value.min(target), target]}))
    }).collect()
}

pub(in crate::rlv2) fn sync_challenges(detail: &Record<'_>, outer: &mut Value) {
    for (id, row) in challenges(detail) {
        let status = challenge_status(detail, outer, id, &row);
        outer["challenge"]["grade"][id] = json!(status);
    }
}

pub(crate) fn settle_normal(
    state: &mut PlayerState,
    pkg: &Package,
    outer: &mut Value,
    brief: &Value,
    success: bool,
    now: i64,
) -> RuleResult {
    let detail = common::theme_detail(pkg, THEME)?;
    common::record_won_stages(state, outer);
    let band = brief["band"].str_or_empty();
    let ending = brief["ending"].str_or_empty();
    let grade = brief["modeGrade"].i64_or_zero();
    if success && !ending.is_empty() && !band.is_empty() {
        let root = band_ref_rows(&detail).into_iter().find(|(id, _)| id == band)
            .map(|(_, row)| row.normal_band_id).filter(|id| !id.is_empty())
            .unwrap_or_else(|| band.to_owned());
        common::record_band(outer, &root, ending, grade, grade);
    }
    common::record_history(outer, &detail, THEME, brief, success, now);
    for kind in ["copper", "relic"] {
        if let Some(Value::Object(entries)) =
            crate::ext::ext_get(state, &["rlv2", "run", "archive", kind])
        {
            for (id, attained) in entries {
                if attained.as_i64().is_some_and(|count| count > 0) {
                    outer["collect"][kind][id] = json!({"state":2,"progress":null});
                }
            }
        }
    }
    if success {
        let mut bonus = native_growth::run(state, pkg, THEME, Growth::EndingInvestment);
        if let Some(current) = state.get(&["rlv2", "current"]) {
            if detail.dict_record("Endings", ending).is_some() {
                crate::rlv2::endbook::project_clear(pkg, &detail, outer, &current, ending, now);
            }
            if let Some(effect) = content::inventory_buffs(pkg, &current, THEME, false)
                .find(|effect| effect.key == "game_pass_count_item_to_bank")
            {
                let gold_id = super::super::economy::NativeResource::Gold.require(&detail)?;
                RuleError::reject_if(effect.label_value("id") != Some(gold_id),
                    "原包结算投资效果不是本主题的源石锭")?;
                let ratio = effect.num("ratio").filter(|n| (0.0..=1.0).contains(n))
                    .or_internal("原包结算投资比例无效")?;
                let limit = effect.num("limit").filter(|n| n.fract() == 0.0 && *n >= 0.0 && *n < i64::MAX as f64)
                    .or_internal("原包结算投资上限无效")?;
                let gold = current["player"]["property"]["gold"].i64_or_zero().max(0);
                // A bank unit is integral. Don't credit a fraction or exceed the
                // native per-run cap, even if an old run contains a duplicate slot.
                bonus = bonus.saturating_add(((gold as f64 * ratio).min(limit)).floor() as i64);
            }
        }
        trader::credit_bank_bonus(outer, &detail, bonus)?;
    }
    sync_modes(outer, &detail, now);
    Ok(())
}

pub fn sync(state: &mut PlayerState, pkg: &Package, now: i64) -> RuleResult {
    let Some(detail) = pkg.rogue_detail(THEME) else { return Ok(()) };
    let Some(mut outer) = state.get(OUTER).filter(Value::is_object) else { return Ok(()) };
    if !played_normal(&outer) {
        return Ok(());
    }
    let before = outer.clone();
    sync_modes(&mut outer, &detail, now);
    if outer != before {
        state.set_value(OUTER, outer)?;
    }
    if current_theme(state).as_deref() != Some(THEME) {
        monthly::initialise_theme_missions(state, pkg, THEME, now)?;
    }
    Ok(())
}

fn sync_modes(outer: &mut Value, detail: &Record<'_>, now: i64) {
    let cleared = highest_clear(outer);
    if let Some(difficulties) = detail.list("Difficulties") {
        for row in difficulties.records().filter(|row| common::enrollment_open(detail, row.str("EnrollId"), now)) {
            let grade = row.i64_or_zero("Grade");
            match row.i64("ModeDifficulty") {
                Some(2) => {
                    let slot = &mut outer["collect"]["modeGrade"]["NORMAL"][grade.to_string()]["state"];
                    let status = if cleared.is_some_and(|clear| grade <= clear) { 2 }
                        else { i64::from(grade == 0 || cleared.is_some_and(|clear| grade <= clear.saturating_add(1))) };
                    *slot = json!(slot.as_i64().unwrap_or(0).max(status));
                }
                Some(5) => outer["collect"]["modeGrade"]["MONTH_TEAM"]["0"]["state"] = json!(1),
                Some(6) if cleared.is_some() => {
                    outer["collect"]["modeGrade"]["CHALLENGE"]["0"]["state"] = json!(1);
                    for (id, challenge) in challenges(detail) {
                        let status = challenge_status(detail, outer, id, &challenge);
                        outer["challenge"]["grade"][id] = json!(status);
                    }
                }
                _ => {}
            }
        }
    }
}
