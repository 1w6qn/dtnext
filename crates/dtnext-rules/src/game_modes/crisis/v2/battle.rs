use super::*;

#[derive(Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pending {
    battle_id: String,
    season_id: String,
    map_id: String,
    ts: i64,
    login_time: i64,
    rune_slots: Vec<String>,
    squad: Vec<Value>,
    assist: Option<Value>,
}

fn six_array(value: &Value) -> [i64; 6] {
    std::array::from_fn(|index| value[index].i64_or_zero())
}

pub(in crate::game_modes::crisis) fn pending_current(tables: &CrisisTables, now: i64, value: &Value) -> bool {
    Pending::deserialize(value).is_ok_and(|pending| valid_pending(tables, now, &pending))
}

fn valid_pending(tables: &CrisisTables, now: i64, pending: &Pending) -> bool {
    pending.season_id == tables.v2_season_id()
        && pending.ts <= now
        && pending.ts.saturating_add(ONE_DAY_SECONDS) > now
        && tables.v2_schedule.battle_open(pending.ts)
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrisisV2Finish {
    pub map_id: String,
    pub rune_ids: Vec<String>,
    pub is_new_record: bool,
    pub score_record: [i64; 6],
    pub score_current: [i64; 6],
    pub rune_count: [i64; 2],
    pub comment_new: Vec<String>,
    pub comment_old: Vec<String>,
    pub ts: i64,
}

pub fn v2_battle_start_live(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    map_id: &str,
    rune_slots: &[String],
    squad: &Value,
    assist: &Value,
    battle_id: &str,
) -> RuleResult {
    let info = tables.v2_info().or_bad_request("危机合约 V2 赛季目录缺失")?;
    let permanent = map_stage_type(info, map_id).or_bad_request("危机合约 V2 地图不属于当前赛季")?
        == "PERMANENT";
    let schedule = &tables.v2_schedule;
    RuleError::reject_if(!schedule.map_open(&info["mapStageDataMap"][map_id], now), "危机合约 V2 地图未开放")?;

    state.try_update(|draft| {
        v2_refresh(draft, tables, now)?;
        if draft.get_str(&["crisisV2", "current"]).as_deref() != Some(json_str(info, "seasonId")) {
            return Err(RuleError::bad_request("危机合约 V2 需要先通关主线 2-10"));
        }
        discard_obsolete_pending(draft, tables, now)?;
        RuleError::reject_if(ext_get(draft, &["crisis", "v1Pending"]).is_some(), "已有未结束的经典危机合约战斗")?;
        let login_time = dtnext_rules_core::report::login_time_of(draft);
        if let Some(active) = ext_get(draft, &["crisis", "v2Pending"]) {
            RuleError::reject_if(json_i64(&active, "loginTime") == login_time, "已有未结束的危机合约 V2 战斗")?;
        }

        let season_id = json_str(info, "seasonId");
        let mut root = read_crisis_v2(draft);
        let record = stage_record(ensure_v2_season(&mut root, season_id), map_id, permanent);
        let detail = &info["mapDetailDataMap"][map_id];
        let rune_slots = graph::selection(detail, record, rune_slots)?;
        let squad = squad::capture(draft, squad, assist)?;
        squad::check_restrictions(detail, &rune_slots, &squad, assist, &tables.v2_professions)?;
        let pending = Pending {
            battle_id: battle_id.to_owned(),
            season_id: season_id.to_owned(),
            map_id: map_id.to_owned(),
            ts: now,
            login_time,
            rune_slots,
            squad,
            assist: (!assist.is_null()).then(|| assist.clone()),
        };
        let pending = serde_json::to_value(pending)?;
        ext_set(draft, &["crisis", "v2Pending"], pending)?;
        store_crisis_v2(draft, &root)?;
        Ok(())
    })
}

fn report(data: &str, battle_id: &str, login_time: i64) -> RuleResult<Value> {
    let report = dtnext_rules_core::report::decrypt_battle_data(data, login_time)
        .map_err(|_| RuleError::bad_request("危机合约 V2 战斗数据解密失败"))?;
    RuleError::reject_if(report["battleId"].as_str() != Some(battle_id), "危机合约 V2 战斗号不匹配")?;
    RuleError::reject_if(!matches!(report["completeState"].as_i64(), Some(1..=3)), "危机合约 V2 战斗结果非法")?;
    Ok(report)
}

pub fn v2_battle_finish(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    data: &str,
    battle_data: Option<&Value>,
) -> RuleResult<CrisisV2Finish> {
    RuleError::reject_if(data.is_empty(), "危机合约 V2 战斗数据缺失")?;
    let active = crate::ext::ext_read::<Pending>(state, &["crisis", "v2Pending"])?;
    if let Some(last) = ext_get(state, &["crisis", "v2LastFinish"]) {
        if active
            .as_ref()
            .is_none_or(|p| p.battle_id != json_str(&last, "battleId"))
            && report(
                data,
                json_str(&last, "battleId"),
                json_i64(&last, "loginTime"),
            )
            .is_ok()
        {
            return CrisisV2Finish::deserialize(&last["outcome"])
                .map_err(|error| RuleError::internal(error.to_string()));
        }
    }
    let pending = active
        .filter(|pending| valid_pending(tables, now, pending))
        .or_bad_request("危机合约 V2 战斗凭证已失效")?;
    let mut report = report(data, &pending.battle_id, pending.login_time)?;
    dtnext_rules_core::report::merge_activity_battle_stats(&mut report, battle_data);
    let stats = report.pointer("/battleData/stats");
    state.try_update(|draft| {
        let out = settle(draft, package, tables, now, &pending, &report, stats)?;
        ext_remove(draft, &["crisis", "v2Pending"])?;
        ext_set(
            draft,
            &["crisis", "v2LastFinish"],
            json!({
                "battleId": pending.battle_id, "loginTime": pending.login_time, "outcome": out,
            }),
        )?;
        Ok(out)
    })
}

fn settle(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    pending: &Pending,
    report: &Value,
    stats: Option<&Value>,
) -> RuleResult<CrisisV2Finish> {
    let info = tables.v2_info().or_internal("危机合约 V2 赛季目录缺失")?;
    let map_id = &pending.map_id;
    let detail = child(&info["mapDetailDataMap"], map_id).or_bad_request("危机合约 V2 地图详情缺失")?;
    let stage = &info["mapStageDataMap"][map_id];
    if report["stageId"]
        .as_str()
        .is_some_and(|id| !id.is_empty() && id != json_str(stage, "stageId"))
    {
        return Err(RuleError::bad_request("危机合约 V2 战报关卡不匹配"));
    }
    let permanent = json_str(stage, "stageType") == "PERMANENT";
    let mut root = read_crisis_v2(state);
    let season = ensure_v2_season(&mut root, &pending.season_id);
    let record = stage_record(season, map_id, permanent);
    let scored = graph::score(detail, &pending.rune_slots);
    let old_count = completed_count(record, detail);
    let old_comments = record["comment"].array_items()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut out = CrisisV2Finish {
        map_id: map_id.clone(),
        rune_ids: scored.rune_ids.clone(),
        score_record: six_array(&record["scoreTotal"]),
        rune_count: [old_count, old_count],
        ts: now,
        ..Default::default()
    };
    if !matches!(json_i64(report, "completeState"), 2 | 3)
        || abandoned(report)
    {
        return Ok(out);
    }

    out.score_current = scored.current;
    record["state"] = json!(true);
    let total: i64 = scored.current.iter().sum();
    out.is_new_record = total > out.score_record.iter().sum::<i64>();
    if out.is_new_record {
        record["scoreTotal"] = json!(scored.current);
    }
    if permanent {
        let mut peaks = six_array(&record["scoreSingle"]);
        for (peak, score) in peaks.iter_mut().zip(scored.current) {
            *peak = (*peak).max(score);
        }
        record["scoreSingle"] = json!(peaks);
    }

    for slot in &pending.rune_slots {
        let key = if detail["dailyRuneUnlcokDataMap"].get(slot).is_some() {
            "exRunes"
        } else {
            "rune"
        };
        ensure_obj_child(record, key)[slot] = json!(RUNE_FINISHED);
    }
    out.rune_count[1] = completed_count(record, detail);

    for id in graph::challenges(detail, &scored.current, &pending.rune_slots) {
        mark_ready(ensure_obj_child(record, "challenge"), id);
    }
    if permanent {
        for id in &scored.packs {
            if detail["bagDataMap"][id]["slotPackRewards"]
                .as_array()
                .is_some_and(|rewards| !rewards.is_empty())
            {
                mark_ready(ensure_obj_child(record, "runePack"), id);
            }
        }
        apply_treasures(record, detail, &scored.packs);
        let earned = comments::evaluate(
            package,
            detail,
            &scored.current,
            &pending.rune_slots,
            stats,
            &pending.squad,
            pending.assist.as_ref(),
        );
        (out.comment_old, out.comment_new) =
            earned.into_iter().partition(|id| old_comments.contains(id));
        let all = old_comments
            .iter()
            .chain(&out.comment_new)
            .collect::<Vec<_>>();
        record["comment"] = json!(all);

        if out.is_new_record {
            let snapshot = snapshot::build(
                &out.score_current,
                &out.score_current,
                &out.comment_old,
                &out.comment_new,
                &out.rune_ids,
                now,
                comments::left_hp(stats),
                &pending.squad,
                pending.assist.as_ref(),
            );
            snapshot::record(state, &pending.season_id, snapshot)?;
        }
    } else if let Some(main) = main_map(info) {
        refresh_runes(
            season,
            &info["mapDetailDataMap"],
            main,
            &tables.v2_schedule,
            now,
        );
    }

    let social = ensure_obj_child(season, "social");
    record_social(social, total, pending.assist.as_ref());
    if pending.assist.is_some() {
        crate::medal_progress::record_crisis_assist(state, "CrisisV2UseAssist", &pending.season_id);
    }
    if permanent && out.is_new_record {
        root["newRecordTs"] = json!(now);
    }
    store_crisis_v2(state, &root)?;
    if let Some(package) = package {
        crate::medal_progress::settle_crisis_v2_medals(state, package, now, &pending.season_id)?;
    }
    Ok(out)
}

fn completed_count(record: &Value, detail: &Value) -> i64 {
    ["rune", "exRunes"]
        .into_iter()
        .flat_map(|key| {
            record[key].object_entries()
        })
        .filter(|(slot, entry)| {
            entry.as_i64() == Some(RUNE_FINISHED)
                && json_str(&detail["nodeDataMap"][*slot], "nodeType") == "NORMAL"
        })
        .count() as i64
}

fn mark_ready(entries: &mut Value, id: &str) {
    if json_i64(entries, id) < CRISIS_V2_STATE_READY {
        entries[id] = json!(CRISIS_V2_STATE_READY);
    }
}

fn apply_treasures(record: &mut Value, detail: &Value, packs: &BTreeSet<String>) {
    let progress = ensure_obj_child(record, "reward");
    for (id, target) in detail["rewardNodeDataMap"].object_entries()
    {
        let current = &progress[id];
        let need = json_i64(target, "requestBagCnt");
        if need <= 0 || json_i64(current, "state") >= CRISIS_V2_STATE_READY {
            continue;
        }
        let count = target["requestBagIdList"].array_items()
            .filter_map(Value::as_str)
            .filter(|id| packs.contains(*id))
            .count() as i64;
        if count > json_i64(current, "progress") {
            progress[id] = json!({
                "state": if count >= need { CRISIS_V2_STATE_READY } else { 0 },
                "progress": count,
            });
        }
    }
}

fn record_social(social: &mut Value, total: i64, assist: Option<&Value>) {
    let Some(assist) = assist else { return };
    let char_id = json_str(assist, "charId");
    social["assistCnt"] = json!(json_i64(social, "assistCnt").saturating_add(1));
    let old = json_str(social, "maxPnt")
        .parse::<i64>()
        .unwrap_or_default();
    social["maxPnt"] = json!(old.max(total).to_string());
    if !social["chars"].is_array() {
        social["chars"] = json!([]);
    }
    let chars = social["chars"].as_array_mut().unwrap();
    if let Some(record) = chars
        .iter_mut()
        .find(|record| json_str(record, "charId") == char_id)
    {
        record["cnt"] = json!(json_i64(record, "cnt").saturating_add(1));
    } else {
        chars.push(json!({ "charId": char_id, "cnt": 1 }));
    }
}
