use super::*;

fn increment(v: &mut Value, delta: i64) {
    *v = json!(v.i64_or_zero() + delta);
}
fn merge(dst: &mut Value, src: &Value) {
    if let Some(n) = src.as_i64().filter(|n| *n > 0) {
        increment(dst, n);
    }
    for (key, child) in src.object_entries() {
        merge(&mut dst[key], child)
    }
}
pub(super) fn train(s: &mut PlayerState, run: &Value, b: &Value, r: &Value) -> RuleResult {
    let t = b["theme"].str_or_empty();
    let Some(id) = run["owned"][t].as_str() else {
        return Ok(());
    };
    let grade = b["modeGrade"].to_string();
    let path = [
        "rlv2",
        "training",
        id,
        "modes",
        b["mode"].str_or_empty(),
        &grade,
    ];
    let mut total = ext_get(s, &path).unwrap_or_default();
    merge(&mut total, &run["facts"]);
    if b["success"] == 1 {
        let clear =
            &mut total["endings"][b["ending"].str_or_empty()]["bands"][b["band"].str_or_empty()];
        increment(&mut clear["count"], 1);
        for unit in r["troopChars"].array_items() {
            let Some(id) = unit.field_str("charId") else {
                continue;
            };
            let member = &mut clear["recruited"][id];
            increment(&mut member["count"], 1);
            for (key, event) in [
                ("maxCandleChars", "candleChars"),
                ("maxSpBattles", "spBattles"),
            ] {
                member[key] = json!(member[key]
                    .i64_or_zero()
                    .max(run["facts"][event].i64_or_zero()));
            }
        }
    }
    ext_set(s, &path, total)?;
    Ok(())
}

fn unlock_bands(outer: &mut Value, t: &str, b: &Value, r: &Value, stats: &Value) {
    let win = b["success"] == 1;
    let classes = &r["cntRecruitProfession"];
    let team = |jobs: &[&str]| jobs.iter().map(|&k| classes[k].i64_or_zero()).sum::<i64>();
    let mut unlock = |n, ok: bool| {
        let id = format!("{t}_band_{n}");
        if ok && outer["collect"]["band"].get(&id).is_some() {
            outer["collect"]["band"][id]["state"] = json!(1)
        }
    };
    let start = match t {
        "rogue_4" | "rogue_6" => 8,
        "rogue_5" => 7,
        _ => {
            unlock(2, stats["passedZone3"].i64_or_zero() > 0);
            unlock(3, stats["goldGained"].i64_or_zero() >= 200);
            unlock(4, win && b["endProperty"]["hp"].i64_or_zero() >= 10);
            unlock(9, stats["expGained"].i64_or_zero() >= 1000);
            unlock(
                10,
                win && r["troopChars"].array_items().len() >= if t == "rogue_3" { 15 } else { 20 },
            );
            5
        }
    };
    for (i, jobs) in [
        ["PIONEER", "WARRIOR"],
        ["TANK", "SUPPORT"],
        ["MEDIC", "SNIPER"],
        ["SPECIAL", "CASTER"],
    ]
    .iter()
    .enumerate()
    {
        unlock(start + i, win && team(jobs) >= 5);
    }
    if matches!(t, "rogue_5" | "rogue_6") {
        unlock(
            start + 4,
            win && team(&["CASTER", "SNIPER", "MEDIC", "SUPPORT"]) >= 4,
        );
        unlock(
            start + 5,
            win && team(&["PIONEER", "WARRIOR", "TANK", "SPECIAL"]) >= 4,
        );
    }
    if t == "rogue_4" {
        unlock(20, stats["goldSpent"].i64_or_zero() >= 20);
        unlock(21, stats["relics"].i64_or_zero() >= 10);
    }
    if t == "rogue_6" {
        unlock(23, win);
        unlock(24, win);
    }
}

pub(super) fn update(
    s: &mut PlayerState,
    c: &Context<'_>,
    now: i64,
    run: &Value,
    b: &Value,
    r: &Value,
    archive: bool,
) -> RuleResult<i64> {
    let t = b["theme"].str_or_empty();
    let d = outer::detail(c, t)?;
    let mode = b["mode"].str_or_empty();
    let band = b["band"].str_or_empty();
    let grade = b["modeGrade"].i64_or_zero();
    let ending = b["ending"].str_or_empty();
    let mut outer = s.get(&["rlv2", "outer", t]).or_internal("缺少主题记录")?;
    let counted = run["activity"].is_null() || run["activity"]["badge"] == true;
    let success = b["success"] == 1;
    let normal = mode == "NORMAL" && run["activity"].is_null();
    let rec = &mut outer["record"];
    merge(&mut rec["stageCnt"], &run["facts"]["stages"]);
    let cfg = d.table("DetailConst").or_internal("缺少主题常量")?;
    let count = cfg.i64_or_zero("HistoricalRecordsCount");
    if mode == "NORMAL" && count > 0 && now >= cfg.i64_or_zero("HistoricalRecordsStartTime") {
        let mut history = rec["history"].as_array().cloned().unwrap_or_default();
        history.insert(0,json!({"seed":run["seed"],"bandId":band,"mode":mode,"modeGrade":grade,"ending":ending,
            "failEnding":if success{""}else{run["terminalCause"].str_or_empty()},"result":b["success"],"endTs":b["endTs"]}));
        history.truncate(count as usize);
        rec["history"] = Value::Array(history);
    }
    if success && counted {
        increment(&mut rec["modeCnt"][mode], 1);
        increment(&mut rec["endingCnt"][mode][ending], 1);
        if normal && !band.is_empty() {
            increment(&mut rec["bandCnt"][band][ending], 1);
            let best = &mut rec["bandGrade"][band][ending];
            *best = json!(best.i64_or_zero().max(grade));
        }
        let path = ["rlv2", "progress", t, "endings", mode, ending];
        let old = ext_get_i64(s, &path).unwrap_or_default();
        ext_set_i64(s, &path, old.max(grade))?;
        if normal {
            let next = grade + 1;
            if outer::difficulty(d, mode, next).is_ok_and(|v| outer::enroll(d, v, now)) {
                let entry = &mut outer["collect"]["modeGrade"][mode][next.to_string()];
                let status = if matches!(t, "rogue_2" | "rogue_3") {
                    2
                } else {
                    1
                };
                entry["state"] = json!(entry["state"].i64_or_zero().max(status));
            }
            for new_mode in ["CHALLENGE", "MONTH_TEAM", "HARD"] {
                if !outer["collect"]["mode"][new_mode].is_null() {
                    outer["collect"]["mode"][new_mode]["state"] = json!(1);
                }
            }
            outer["collect"]["recruitSet"]["recruit_group_random"]["state"] = json!(1);
        }
        super::super::maintenance::repair_ending_progress(c, t, &mut outer);
    }
    let mut samples = 0;
    if archive {
        let path = ["rlv2", "progress", t, "stats"];
        let mut stats = ext_get(s, &path).unwrap_or_default();
        for (key, n) in [
            ("passedNodes", r["cntArrivedNode"].i64_or_zero()),
            ("passedZone3", run["facts"]["zones"]["zone_3"].i64_or_zero()),
            ("recruits", r["cntRecruitChar"].i64_or_zero()),
            ("nodeMissions", run["nodeMissions"].i64_or_zero()),
            ("highmoreWins", run["record"]["highmoreWins"].i64_or_zero()),
            ("goldGained", run["facts"]["goldGained"].i64_or_zero()),
            ("goldSpent", run["facts"]["goldSpent"].i64_or_zero()),
            ("expGained", run["facts"]["expGained"].i64_or_zero()),
            ("relics", r["relicList"].array_items().len() as i64),
        ] {
            increment(&mut stats[key], n)
        }
        ext_set(s, &path, stats.clone())?;
        unlock_bands(&mut outer, t, b, r, &stats);
        let reward = outer::root(c)?
            .table("Constant")
            .and_then(|r| r.i64("RelicTokenRatio"))
            .or_internal("缺少首次收集积分")?;
        for (category, list) in [
            ("relic", "relicList"),
            ("capsule", "capsuleList"),
            ("activeTool", "activeToolList"),
            ("fragment", "fragmentList"),
            ("copper", "copperList"),
            ("scrap", "scrapList"),
        ] {
            for id in r[list].array_items().filter_map(Value::as_str) {
                let cell = &mut outer["collect"][category][id];
                if cell["state"] == 2 {
                    continue;
                }
                *cell = json!({"state":2,"progress":null});
                if category == "relic" {
                    samples += reward;
                }
            }
        }
    }
    s.set_value(&["rlv2", "outer", t], outer)?;
    Ok(samples)
}

pub(super) fn collection(
    s: &mut PlayerState,
    c: &Context<'_>,
    now: i64,
    run: &Value,
    b: &Value,
    r: &Value,
) -> RuleResult {
    let t = b["theme"].str_or_empty();
    let facts = &run["facts"];
    for activity in (c.services.collection_editions)(s, c, now) {
        let mut advance =
            |template: &str, n: i64, filter: &dyn Fn(&[String]) -> bool| -> RuleResult {
                if n > 0 {
                    (c.services.advance_collection)(s, c, now, &activity, template, n, filter)?;
                }
                Ok(())
            };
        advance(
            "Rlv2RecruitChar",
            r["cntRecruitChar"].i64_or_zero(),
            &|_| true,
        )?;
        advance(
            "Rlv2PerfectBattle",
            r["cntPerfectBattle"].i64_or_zero(),
            &|_| true,
        )?;
        advance(
            "Rlv2PassZone",
            run["passedZones"].array_items().len() as i64,
            &|_| true,
        )?;
        advance(
            "Rlv2FreezeCopper",
            run["record"]["freezeCopper"].i64_or_zero(),
            &|a| a.get(1).is_some_and(|v| v == t),
        )?;
        for (kind, list) in [("RELIC", "relicList"), ("CAPSULE", "capsuleList")] {
            advance("Rlv2GainItem", r[list].array_items().len() as i64, &|a| {
                a.get(2).is_some_and(|v| v == kind)
            })?;
        }
        for (id, count) in facts["nodes"].object_entries() {
            advance("Rlv2PassNodeType", count.i64_or_zero(), &|a| {
                a.get(2) == Some(id)
            })?;
        }
        for (template, field) in [
            ("Rlv2RecruitSpecificChar", "recruits"),
            ("Rlv2KillCertainEnemy", "kills"),
        ] {
            for (id, count) in facts[field].object_entries() {
                advance(template, count.i64_or_zero(), &|a| {
                    a.get(1).is_some_and(|v| v == t) && a.get(2) == Some(id)
                })?;
            }
        }
        advance("Rlv2PassEnding", b["success"].i64_or_zero(), &|a| {
            a.get(1).is_some_and(|v| v == t) && a.get(2).map(String::as_str) == b["mode"].as_str()
        })?;
        if let Some(id) = run["activity"].field_str("id") {
            advance("Rlv2SettleWithAct", 1, &|a| {
                a.get(1).is_some_and(|v| v == t) && a.get(3).is_some_and(|v| v == id)
            })?;
        }
    }
    Ok(())
}
