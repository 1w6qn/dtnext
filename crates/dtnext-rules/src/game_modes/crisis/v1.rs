use super::*;
use serde::{Deserialize, Serialize};

mod catalog;
mod rewards;

pub(super) use catalog::Rules;
pub use rewards::{v1_claim_live, v1_get_all_items_live, v1_unlock_map_rank_live, V1Claim};

const UNLOCK: i64 = 1;
const COMPLETE: i64 = 2;
const MAX_CLIENT: i64 = i32::MAX as i64;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub enum StageKind {
    Temporary = 0,
    Permanent = 1,
    Training = 2,
}

impl TryFrom<i64> for StageKind {
    type Error = RuleError;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::Temporary),
            1 => Ok(Self::Permanent),
            2 => Ok(Self::Training),
            _ => Err(RuleError::bad_request("危机合约 V1 关卡类型非法")),
        }
    }
}

fn season_data(tables: &CrisisTables) -> Result<(&Value, &Value, &str), RuleError> {
    let data = tables
        .v1_data()
        .ok_or_else(|| RuleError::bad_request("危机合约 V1 赛季目录缺失"))?;
    let season = &data["seasonInfo"][0];
    Ok((data, season, json_str(season, "seasonId")))
}

fn check_season(requested: &str, current: &str) -> Result<(), RuleError> {
    if current.is_empty() {
        return Err(RuleError::bad_request("危机合约 V1 当前仅开放训练场"));
    }
    if !requested.is_empty() && requested != current {
        return Err(RuleError::bad_request("危机合约 V1 赛季不属于当前目录"));
    }
    Ok(())
}

pub(super) fn check_entry(state: &mut PlayerState) -> Result<(), RuleError> {
    if state
        .get_i64(&["dungeon", "stages", "main_02-10", "state"])
        .unwrap_or(0)
        < 2
    {
        return Err(RuleError::bad_request("危机合约 V1 需要先通关主线 2-10"));
    }
    Ok(())
}

fn point_at(value: &Value) -> i64 {
    value["point"].as_i64().unwrap_or(-1)
}

fn challenge_state() -> Value {
    json!({"point":-1,"challenge":{"taskList":{},"topPoint":-1,"pointList":{}}})
}

fn sync_challenges(record: &mut Value, group: &Value, now: i64) {
    let challenge = ensure_obj_child(record, "challenge");
    if !challenge["topPoint"].is_number() {
        challenge["topPoint"] = json!(-1);
    }
    let points = ensure_obj_child(challenge, "pointList")
        .as_object_mut()
        .expect("pointList");
    for (id, _) in catalog::point_entries(group) {
        points.entry(id.to_string()).or_insert(json!(-1));
    }
    let tasks = ensure_obj_child(challenge, "taskList")
        .as_object_mut()
        .expect("taskList");
    for task in catalog::tasks(group).filter(|task| json_i64(task, "unlockTime") <= now) {
        tasks
            .entry(json_str(task, "challengeId").to_string())
            .or_insert_with(|| json!({"fts":-1,"rts":-1}));
    }
}

fn unlock_rule(tables: &CrisisTables, rune: &Value) -> Option<(usize, i64, i64)> {
    let id = json_str(rune, "runeId");
    if let Some(policy) = tables.v1_rules.rune_unlocks.get(id) {
        return Some((policy.completed, policy.cost, policy.start_ts));
    }
    let data = tables.v1_data()?;
    let group = catalog::permanent(&data["seasonInfo"][0])?;
    let risk = json_i64(&data["stageRune"][json_str(group, "stageId")][id], "points");
    let completed = usize::try_from(rune["unlockPercent"].as_i64()?).ok()?;
    let cost = if risk == 3 {
        tables.v1_level_three_cost?
    } else {
        0
    };
    Some((completed, cost, 0))
}

fn available_at(tables: &CrisisTables, rune: &Value, now: i64) -> bool {
    unlock_rule(tables, rune).is_none_or(|(_, _, start)| now >= start)
}

fn rune_mask(value: &Value) -> i64 {
    value
        .as_i64()
        .filter(|mask| (0..=3).contains(mask))
        .unwrap_or(0)
}

fn completeness(tables: &CrisisTables, group: &Value, runes: &Value, now: i64) -> i64 {
    catalog::groups(group, "runeList")
        .filter(|rune| {
            available_at(tables, rune, now)
                && rune_mask(&runes[json_str(rune, "runeId")]) & COMPLETE != 0
        })
        .count() as i64
}

fn refresh_unlocks(
    tables: &CrisisTables,
    permanent: &mut Value,
    group: &Value,
    now: i64,
) -> Vec<String> {
    let runes = ensure_obj_child(permanent, "rune")
        .as_object_mut()
        .expect("rune");
    let completed = catalog::groups(group, "runeList")
        .filter(|rune| {
            available_at(tables, rune, now)
                && runes
                    .get(json_str(rune, "runeId"))
                    .is_some_and(|value| rune_mask(value) & COMPLETE != 0)
        })
        .count();
    let mut unlocked = Vec::new();
    for rune in catalog::groups(group, "runeList") {
        let id = json_str(rune, "runeId");
        if !available_at(tables, rune, now) {
            continue;
        }
        let value = runes.entry(id.to_string()).or_insert(json!(0));
        let mask = rune_mask(value);
        if mask & UNLOCK == 0
            && unlock_rule(tables, rune)
                .is_some_and(|(need, cost, _)| cost == 0 && completed >= need)
        {
            *value = json!(mask | UNLOCK);
            unlocked.push(id.to_string());
        }
    }
    unlocked
}

fn next_sync(tables: &CrisisTables, now: i64) -> i64 {
    let rules = &tables.v1_rules;
    let next_day = crate::reset::latest_game_day_start(now).saturating_add(ONE_DAY_SECONDS);
    [
        rules.start_ts,
        rules.battle_end_ts.unwrap_or(0),
        rules.reward_end_ts.unwrap_or(0),
    ]
    .into_iter()
    .chain(rules.rotations.iter().flat_map(|r| [r.start_ts, r.end_ts]))
    .chain(rules.training.iter().flat_map(|r| [r.start_ts, r.end_ts]))
    .chain(rules.rune_unlocks.values().map(|r| r.start_ts))
    .filter(|ts| *ts > now)
    .min()
    .unwrap_or(next_day)
    .min(next_day)
}

fn active_rotation(tables: &CrisisTables, now: i64) -> Option<&catalog::Rotation> {
    tables.v1_rules.rotation_at(now).or_else(|| {
        let battle_end = tables.v1_rules.battle_end_ts?;
        if now >= battle_end && tables.v1_rules.rewards_open(now) {
            return tables
                .v1_rules
                .rotations
                .last()
                .filter(|r| r.end_ts == battle_end);
        }
        None
    })
}

fn refresh_root(
    root: &mut Value,
    tables: &CrisisTables,
    data: &Value,
    season: &Value,
    season_id: &str,
    now: i64,
) {
    let next = catalog::permanent(season)
        .into_iter()
        .flat_map(catalog::tasks)
        .map(|task| json_i64(task, "unlockTime"))
        .filter(|ts| *ts > now)
        .fold(next_sync(tables, now), i64::min);
    let season_open = !season_id.is_empty() && tables.v1_rules.rewards_open(now);
    root["current"] = json!(if season_open { season_id } else { "" });
    if root["nst"].as_i64() != Some(next) || !root["lst"].is_number() {
        root["lst"] = json!(now);
        root["nst"] = json!(next);
    }
    let training = ensure_obj_child(root, "training");
    training["nst"] = json!(next);
    let training_stages = tables.v1_rules.training_at(data, season, now);
    let training_maps: Vec<_> = training_stages
        .iter()
        .map(|stage| json_str(&data["trainingInfo"]["stages"][stage], "mapId"))
        .collect();
    training["currentStage"] = json!(training_stages);
    let saved_stages = ensure_obj_child(training, "stage")
        .as_object_mut()
        .expect("training stage");
    for stage in training_stages {
        saved_stages
            .entry(stage.to_string())
            .or_insert_with(|| json!({"point":-1}));
    }
    for map_id in training_maps.into_iter().chain(
        active_rotation(tables, now)
            .and_then(|r| catalog::rotation_group(season, &r.id))
            .map(|group| json_str(&season["stages"][json_str(group, "stageId")], "mapId")),
    ) {
        ensure_obj_child(root, "map")
            .as_object_mut()
            .expect("map")
            .entry(map_id.to_string())
            .or_insert_with(|| json!({"rank":0,"confirmed":0}));
    }
    if season_id.is_empty() {
        return;
    }
    let season_state = ensure_v1_season(root, season_id);
    if let Some(group) = catalog::permanent(season).filter(|_| season_open) {
        let permanent = &mut season_state["permanent"];
        permanent["nst"] = json!(next);
        sync_challenges(permanent, group, now);
        refresh_unlocks(tables, permanent, group, now);
    }
    if let Some(rotation) = active_rotation(tables, now) {
        if let Some(group) = catalog::rotation_group(season, &rotation.id) {
            let record = &mut season_state["temporary"];
            if record["schedule"].as_str() != Some(&rotation.id) {
                *record = challenge_state();
                record["schedule"] = json!(rotation.id);
            }
            record["nst"] = json!(rotation.end_ts);
            sync_challenges(record, group, now);
        }
    }
}

pub fn v1_get_info(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
) -> Result<CrisisV1Info, RuleError> {
    let (data, season, season_id) = season_data(tables)?;
    check_entry(state)?;
    let mut root = read_crisis(state);
    refresh_root(&mut root, tables, data, season, season_id, now);
    root["lst"] = json!(now);
    rewards::queue_season_boxes(package, tables, &mut root, now)?;
    let changed = store_crisis(state, &root)?;
    let mut projection = data.clone();
    if let Some(runes) = projection["seasonInfo"]
        .get_mut(0)
        .and_then(|season| season.get_mut("permStageGroup"))
        .and_then(|groups| groups.get_mut(0))
        .and_then(|group| group.get_mut("runeList"))
        .and_then(Value::as_array_mut)
    {
        runes.retain(|rune| available_at(tables, rune, now));
    }
    Ok(CrisisV1Info {
        ts: now,
        data: projection,
        changed,
    })
}

struct Selection<'a> {
    stage: &'a Value,
    group: Option<&'a Value>,
    runes: BTreeSet<&'a str>,
    rotation: Option<&'a str>,
}

fn selection<'a>(
    tables: &'a CrisisTables,
    data: &'a Value,
    season: &'a Value,
    now: i64,
    stage_id: &str,
    kind: StageKind,
) -> Result<Selection<'a>, RuleError> {
    let stage = catalog::stage(data, season, stage_id, kind)
        .ok_or_else(|| RuleError::bad_request("危机合约 V1 关卡与类型不匹配"))?;
    if kind != StageKind::Training && !tables.v1_rules.battle_open(now) {
        return Err(RuleError::bad_request("危机合约 V1 作战期未开放"));
    }
    let (group, rotation) = match kind {
        StageKind::Permanent => (catalog::permanent(season), None),
        StageKind::Temporary => {
            let r = tables
                .v1_rules
                .rotation_at(now)
                .ok_or_else(|| RuleError::bad_request("危机合约 V1 没有开放的轮换关"))?;
            (catalog::rotation_group(season, &r.id), Some(r.id.as_str()))
        }
        StageKind::Training => {
            if !tables
                .v1_rules
                .training_at(data, season, now)
                .contains(&stage_id)
            {
                return Err(RuleError::bad_request("危机合约 V1 训练关当前未开放"));
            }
            let runes = catalog::groups(&data["trainingInfo"]["runeInfo"], stage_id)
                .filter_map(Value::as_str)
                .collect();
            return Ok(Selection {
                stage,
                group: None,
                runes,
                rotation: None,
            });
        }
    };
    let group = group
        .filter(|group| group["stageId"].as_str() == Some(stage_id))
        .ok_or_else(|| RuleError::bad_request("危机合约 V1 关卡当前未开放"))?;
    Ok(Selection {
        stage,
        group: Some(group),
        runes: catalog::group_runes(group).collect(),
        rotation,
    })
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Pending {
    version: u8,
    kind: String,
    battle_id: String,
    season_id: String,
    stage_id: String,
    stage_kind: StageKind,
    rotation: Option<String>,
    rune: Vec<String>,
    total_risks: i64,
    used_benefit: bool,
    used_assist: bool,
    login_time: i64,
    ts: i64,
}

pub(super) fn pending_current(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    value: Value,
) -> bool {
    serde_json::from_value::<Pending>(value)
        .is_ok_and(|pending| valid_pending(state, tables, now, &pending))
}

fn valid_pending(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    pending: &Pending,
) -> bool {
    pending.version == 2
        && pending.kind == PENDING_V1
        && pending.season_id == tables.v1_season_id()
        && pending.login_time == dtnext_rules_core::report::login_time_of(state)
        && pending.ts <= now
        && pending.ts.saturating_add(ONE_DAY_SECONDS) > now
        && (pending.stage_kind != StageKind::Temporary
            || active_rotation(tables, now)
                .is_some_and(|r| Some(r.id.as_str()) == pending.rotation.as_deref()))
}

pub fn v1_battle_start_live(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    stage_id: &str,
    runes: &[String],
    used_assist: bool,
    battle_id: &str,
    stage_type: Option<i64>,
    start_ts: Option<i64>,
) -> Result<CrisisBattleStart, RuleError> {
    let (data, season, season_id) = season_data(tables)?;
    check_entry(state)?;
    if start_ts.is_some_and(|ts| ts < 0) {
        return Err(RuleError::bad_request("危机合约 V1 开战时间非法"));
    }
    let kind = stage_type
        .map(StageKind::try_from)
        .transpose()?
        .unwrap_or(StageKind::Permanent);
    let selection = selection(tables, data, season, now, stage_id, kind)?;
    let login_time = dtnext_rules_core::report::login_time_of(state);
    discard_obsolete_pending(state, tables, now)?;
    if ext_get(state, &["crisis", "v2Pending"]).is_some_and(|p| !p.is_null())
        || ext_get(state, &["crisis", "v1Pending"]).is_some_and(|p| !p.is_null())
    {
        return Err(RuleError::bad_request("已有未结束的危机合约战斗"));
    }
    let mut root = read_crisis(state);
    refresh_root(&mut root, tables, data, season, season_id, now);
    let mut selected = BTreeSet::new();
    let mut mutex = BTreeSet::new();
    let mut score = 0i64;
    let mut used_benefit = false;
    for id in runes {
        if !selection.runes.contains(id.as_str()) || !selected.insert(id.as_str()) {
            return Err(RuleError::bad_request(
                "危机合约 V1 合约重复或不属于当前关卡",
            ));
        }
        let definition = &data["stageRune"][stage_id][id];
        let key = json_str(definition, "mutexGroupKey");
        if !key.is_empty() && !mutex.insert(key) {
            return Err(RuleError::bad_request("危机合约 V1 选择了互斥合约"));
        }
        let points = json_i64(definition, "points");
        match kind {
            StageKind::Permanent => {
                let rune = selection
                    .group
                    .into_iter()
                    .flat_map(|g| catalog::groups(g, "runeList"))
                    .find(|rune| rune["runeId"].as_str() == Some(id));
                if !rune.is_some_and(|rune| available_at(tables, rune, now))
                    || rune_mask(&root["season"][season_id]["permanent"]["rune"][id]) & UNLOCK == 0
                {
                    return Err(RuleError::bad_request("危机合约 V1 合约尚未解锁"));
                }
            }
            _ => {
                let map_id = json_str(selection.stage, "mapId");
                let confirmed = json_i64(&root["map"][map_id], "confirmed").clamp(0, 3);
                if points > confirmed {
                    return Err(RuleError::bad_request(
                        "危机合约 V1 合约超过当前地图开放等级",
                    ));
                }
            }
        }
        used_benefit |= points == 0;
        score += points;
        if score > MAX_CLIENT {
            return Err(RuleError::bad_request("危机合约 V1 总风险溢出"));
        }
    }
    if used_benefit {
        score = 0;
    }
    let pending = Pending {
        version: 2,
        kind: PENDING_V1.to_string(),
        battle_id: battle_id.to_string(),
        season_id: season_id.to_string(),
        stage_id: stage_id.to_string(),
        stage_kind: kind,
        rotation: selection.rotation.map(str::to_string),
        rune: runes.to_vec(),
        total_risks: score,
        used_benefit,
        used_assist,
        login_time,
        ts: now,
    };
    store_crisis(state, &root)?;
    ext_set(
        state,
        &["crisis", "v1Pending"],
        serde_json::to_value(pending)?,
    )?;
    Ok(CrisisBattleStart { total_risks: score })
}

fn record_clear(record: &mut Value, group: &Value, pending: &Pending, now: i64) {
    record["point"] = json!(point_at(record).max(pending.total_risks));
    let challenge = &mut record["challenge"];
    challenge["topPoint"] = json!(json_i64(challenge, "topPoint").max(pending.total_risks));
    for task in catalog::tasks(group) {
        let id = json_str(task, "challengeId");
        if json_i64(task, "unlockTime") <= pending.ts
            && (!pending.used_benefit || task["ableToUseBenefit"].as_bool() == Some(true))
            && catalog::groups(task, "runes").all(|id| {
                pending
                    .rune
                    .iter()
                    .any(|selected| id.as_str() == Some(selected))
            })
            && challenge["taskList"][id]["fts"].as_i64() == Some(-1)
        {
            challenge["taskList"][id]["fts"] = json!(now);
        }
    }
}

pub fn v1_battle_finish_live(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    battle_data: &str,
) -> Result<CrisisV1Finish, RuleError> {
    let previous = ext_get(state, &["crisis", "v1Finished"]);
    if let Some(receipt) = previous.as_ref() {
        let login_time = json_i64(receipt, "loginTime");
        if dtnext_rules_core::report::decrypt_battle_data(battle_data, login_time).is_ok_and(|report| {
            report["battleId"].as_str() == receipt["battleId"].as_str()
                && receipt["battleId"].is_string()
                && report["completeState"].as_i64() == receipt["rank"].as_i64()
        }) {
            return serde_json::from_value(receipt["out"].clone())
                .map_err(|_| RuleError::internal("危机合约 V1 结算回执损坏"));
        }
    }
    let pending: Pending = ext_get(state, &["crisis", "v1Pending"])
        .and_then(|value| serde_json::from_value(value).ok())
        .filter(|pending| valid_pending(state, tables, now, pending))
        .ok_or_else(|| RuleError::bad_request("危机合约 V1 没有可结算的战斗凭证"))?;
    let report = dtnext_rules_core::report::decrypt_battle_data(battle_data, pending.login_time)
        .map_err(|_| RuleError::bad_request("危机合约 V1 战斗数据解密失败"))?;
    if report["battleId"].as_str() != Some(&pending.battle_id) {
        return Err(RuleError::bad_request("危机合约 V1 战斗标识不匹配"));
    }
    let rank = report["completeState"]
        .as_i64()
        .filter(|rank| (1..=3).contains(rank))
        .ok_or_else(|| RuleError::bad_request("危机合约 V1 战斗完成状态非法"))?;
    let (data, season, season_id) = season_data(tables)?;
    if report
        .get("stageId")
        .is_some_and(|id| id.as_str() != Some(&pending.stage_id))
    {
        return Err(RuleError::bad_request("危机合约 V1 战报关卡不匹配"));
    }
    let selection = selection(
        tables,
        data,
        season,
        pending.ts,
        &pending.stage_id,
        pending.stage_kind,
    )?;
    if selection.rotation != pending.rotation.as_deref() {
        return Err(RuleError::bad_request("危机合约 V1 战斗凭证的轮换已变更"));
    }
    let cleared = rank == 3 && !super::abandoned(&report);
    let mut root = read_crisis(state);
    let mut out = CrisisV1Finish {
        ts: now,
        cleared,
        score: if cleared { pending.total_risks } else { 0 },
        ..Default::default()
    };
    match pending.stage_kind {
        StageKind::Permanent => {
            let season_state = ensure_v1_season(&mut root, season_id);
            let group = selection.group.expect("permanent group");
            let permanent = &mut season_state["permanent"];
            out.before = point_at(permanent);
            out.completeness_before = completeness(tables, group, &permanent["rune"], now);
            if cleared {
                record_clear(permanent, group, &pending, now);
                if !pending.used_benefit {
                    for id in &pending.rune {
                        permanent["rune"][id] =
                            json!(rune_mask(&permanent["rune"][id]) | UNLOCK | COMPLETE);
                    }
                }
                out.unlocked = refresh_unlocks(tables, permanent, group, now);
            }
            out.after = point_at(permanent);
            out.completeness_after = completeness(tables, group, &permanent["rune"], now);
        }
        StageKind::Temporary => {
            let season_state = ensure_v1_season(&mut root, season_id);
            let current = &mut season_state["temporary"];
            if current["schedule"].as_str() != pending.rotation.as_deref() {
                return Err(RuleError::bad_request("危机合约 V1 开战轮换已刷新"));
            }
            out.before = point_at(current);
            if cleared {
                record_clear(
                    current,
                    selection.group.expect("temporary group"),
                    &pending,
                    now,
                );
            }
            out.after = point_at(current);
        }
        StageKind::Training => {
            let stages = ensure_obj_child(&mut root["training"], "stage");
            let record = ensure_obj_child(stages, &pending.stage_id);
            out.before = point_at(record);
            if cleared {
                record["point"] = json!(out.before.max(out.score));
            }
            out.after = point_at(record);
        }
    }
    if cleared && pending.stage_kind != StageKind::Permanent {
        rewards::update_map_rank(
            &mut root,
            tables,
            json_str(selection.stage, "mapId"),
            out.score,
        );
    }
    if cleared && pending.stage_kind != StageKind::Training {
        let path = [
            "crisis",
            "v1Progress",
            season_id,
            "scores",
            &pending.stage_id,
        ];
        if ext_get(state, &path)
            .and_then(|value| value.as_i64())
            .is_none_or(|score| score < out.score)
        {
            ext_set(state, &path, json!(out.score))?;
        }
        let social = &mut root["season"][season_id]["sInfo"];
        social["maxPnt"] = json!(json_i64(social, "maxPnt").max(out.score));
        if pending.used_assist {
            social["assistCnt"] = json!(json_i64(social, "assistCnt")
                .saturating_add(1)
                .min(MAX_CLIENT));
            crate::medal_progress::record_crisis_assist(state, "CrisisUseAssist", season_id);
        }
    }
    store_crisis(state, &root)?;
    ext_remove(state, &["crisis", "v1Pending"])?;
    // 只保留重试比对所需的字段，战报正文不会写入 WAL。
    ext_set(
        state,
        &["crisis", "v1Finished"],
        json!({"battleId":pending.battle_id,"loginTime":pending.login_time,"rank":rank,"out":out}),
    )?;
    Ok(out)
}

pub fn v1_unlock_rune_live(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    requested: &str,
    stage_id: Option<&str>,
    rune_ids: &[String],
) -> Result<(), RuleError> {
    let (data, season, season_id) = season_data(tables)?;
    check_entry(state)?;
    check_season(requested, season_id)?;
    if !tables.v1_rules.battle_open(now) || rune_ids.is_empty() {
        return Err(RuleError::bad_request(
            "危机合约 V1 合约解锁未开放或列表为空",
        ));
    }
    let group = catalog::permanent(season)
        .filter(|g| stage_id.is_none_or(|id| g["stageId"].as_str() == Some(id)))
        .ok_or_else(|| RuleError::bad_request("危机合约 V1 常驻关卡非法"))?;
    let mut root = read_crisis(state);
    refresh_root(&mut root, tables, data, season, season_id, now);
    let season_state = &mut root["season"][season_id];
    let permanent = &mut season_state["permanent"];
    let completed = completeness(tables, group, &permanent["rune"], now) as usize;
    let mut unique = BTreeSet::new();
    let mut cost = 0;
    for id in rune_ids {
        if !unique.insert(id) {
            return Err(RuleError::bad_request("危机合约 V1 解锁列表包含重复合约"));
        }
        let rune = catalog::groups(group, "runeList")
            .find(|rune| rune["runeId"].as_str() == Some(id))
            .filter(|rune| available_at(tables, rune, now))
            .ok_or_else(|| RuleError::bad_request("危机合约 V1 合约不在当前开放列表"))?;
        let mask = rune_mask(&permanent["rune"][id]);
        if mask & UNLOCK == 0 {
            let (_, price, _) = unlock_rule(tables, rune)
                .filter(|(need, _, _)| completed >= *need)
                .ok_or_else(|| RuleError::bad_request("危机合约 V1 合约未达到解锁条件"))?;
            cost += price;
            permanent["rune"][id] = json!(mask | UNLOCK);
        }
    }
    let balance = json_i64(season_state, "coin");
    if balance < cost {
        return Err(RuleError::bad_request("危机合约 V1 行动协议不足"));
    }
    season_state["coin"] = json!(balance - cost);
    store_crisis(state, &root)?;
    Ok(())
}
