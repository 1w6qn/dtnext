use super::*;

mod battle;
mod comments;
mod graph;
mod history;
mod rewards;
mod snapshot;
mod squad;

pub(super) use battle::pending_current;
pub(super) use squad::ProfessionMasks;
pub use battle::{v2_battle_finish, v2_battle_start_live};
pub(super) use history::{Season as HistorySeason, load as load_history};
pub use rewards::v2_confirm_missions;
pub use snapshot::get as v2_get_snapshot;

fn six_array(value: Option<&Value>) -> [i64; 6] {
    let mut out = [0i64; 6];
    if let Some(list) = value.and_then(Value::as_array) {
        for (idx, item) in list.iter().take(6).enumerate() {
            out[idx] = item.as_i64().unwrap_or(0);
        }
    }
    out
}

fn six_json(values: &[i64; 6]) -> Value {
    json!(values)
}

fn ensure_crisis_v2_root(mut root: Value) -> Value {
    if !root.is_object() {
        root = json!({});
    }
    let map = root.as_object_mut().expect("object");
    map.entry("current").or_insert_with(|| json!(""));
    map.remove("currentSeason");
    map.entry("seasons").or_insert_with(|| json!({}));
    map.entry("shop")
        .or_insert_with(|| json!({ "coin": 0, "info": [], "progressInfo": {} }));
    // 官服初值都是 -1（无「上次新纪录」「下次刷新」）。
    map.entry("newRecordTs").or_insert_with(|| json!(-1));
    map.entry("nst").or_insert_with(|| json!(-1));
    root
}

fn read_crisis_v2(state: &mut PlayerState) -> Value {
    ensure_crisis_v2_root(state.get(&["crisisV2"]).unwrap_or_else(|| json!({})))
}

fn store_crisis_v2(state: &mut PlayerState, root: &Value) -> Result<bool, RuleError> {
    Ok(state.set_value(&["crisisV2"], root.clone())?)
}

/// 取（必要时创建）V2 赛季记录，补齐 permanent 子块（CS PlayerCrisisV2Season 形状）。
fn ensure_v2_season<'a>(root: &'a mut Value, season_id: &str) -> &'a mut Value {
    let seasons = ensure_obj_child(root, "seasons");
    let season = ensure_obj_child(seasons, season_id);
    if !season.is_object() {
        *season = json!({});
    }
    let map = season.as_object_mut().expect("season");
    map.entry("permanent").or_insert_with(|| json!({}));
    map.entry("temporary").or_insert_with(|| json!({}));
    map.entry("social")
        .or_insert_with(|| json!({ "assistCnt": 0, "maxPnt": "0", "chars": [] }));
    let perm = ensure_obj_child(season, "permanent");
    if !perm.is_object() {
        *perm = json!({});
    }
    let pm = perm.as_object_mut().expect("permanent");
    pm.entry("state").or_insert_with(|| json!(false));
    pm.entry("scoreTotal")
        .or_insert_with(|| json!([0, 0, 0, 0, 0, 0]));
    pm.entry("scoreSingle")
        .or_insert_with(|| json!([0, 0, 0, 0, 0, 0]));
    pm.entry("comment").or_insert_with(|| json!([]));
    pm.entry("rune").or_insert_with(|| json!({}));
    pm.entry("exRunes").or_insert_with(|| json!({}));
    pm.entry("runePack").or_insert_with(|| json!({}));
    pm.entry("challenge").or_insert_with(|| json!({}));
    pm.entry("reward").or_insert_with(|| json!({}));
    season
}

/// 地图作战类型：PERMANENT / TEMPORARY / None（非本季地图或缺 stageType）。
fn map_stage_type<'a>(info: &'a Value, map_id: &str) -> Option<&'a str> {
    if map_id.is_empty() {
        return None;
    }
    let stage = child(info, "mapStageDataMap")?.get(map_id)?;
    match json_str(stage, "stageType") {
        "PERMANENT" => Some("PERMANENT"),
        "TEMPORARY" => Some("TEMPORARY"),
        _ => None,
    }
}

const RUNE_LOCKED: i64 = 1;
const RUNE_UNLOCKED: i64 = 2;
const RUNE_FINISHED: i64 = 3;

#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    start_ts: i64,
    battle_end_ts: i64,
    reward_end_ts: i64,
    #[serde(skip)]
    offset: i64,
}

impl Schedule {
    pub(super) fn load(doc: &Value) -> anyhow::Result<Self> {
        let info = doc
            .get("info")
            .ok_or_else(|| anyhow::anyhow!("missing info"))?;
        let stages =
            child(info, "mapStageDataMap").ok_or_else(|| anyhow::anyhow!("missing stages"))?;
        let details = child(info, "mapDetailDataMap")
            .ok_or_else(|| anyhow::anyhow!("missing stage details"))?;
        anyhow::ensure!(!json_str(info, "seasonId").is_empty(), "missing season id");
        anyhow::ensure!(
            stages.as_object().unwrap().iter().all(|(id, stage)| {
                map_stage_type(info, id).is_some()
                    && !json_str(stage, "stageId").is_empty()
                    && child(details, id).is_some()
            }),
            "invalid map catalog"
        );
        anyhow::ensure!(
            stages
                .as_object()
                .unwrap()
                .values()
                .filter(|stage| { json_str(stage, "stageType") == "PERMANENT" })
                .count()
                == 1,
            "expected one permanent map"
        );
        let schedule = if let Some(rules) = doc.get("serverRules") {
            serde_json::from_value(rules.clone())?
        } else {
            let rotations = stages
                .as_object()
                .unwrap()
                .values()
                .filter(|stage| json_str(stage, "stageType") == "TEMPORARY");
            let start_ts = rotations
                .clone()
                .map(|stage| json_i64(stage, "startTime"))
                .min()
                .unwrap_or(0);
            let end = rotations
                .map(|stage| json_i64(stage, "rewardEndTime"))
                .max()
                .unwrap_or(0);
            let end = end
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("season window overflow"))?;
            Self {
                start_ts,
                battle_end_ts: end,
                reward_end_ts: end,
                offset: 0,
            }
        };
        anyhow::ensure!(
            schedule.start_ts > 0
                && schedule.battle_end_ts > schedule.start_ts
                && schedule.reward_end_ts >= schedule.battle_end_ts,
            "invalid season window"
        );
        Ok(schedule)
    }

    pub(super) fn reschedule(&mut self, start: i64) -> anyhow::Result<()> {
        anyhow::ensure!(
            start > 0 && self.start_ts > 0,
            "expected a positive Unix timestamp"
        );
        let offset = start - self.start_ts;
        anyhow::ensure!(
            self.reward_end_ts.checked_add(offset).is_some(),
            "season window overflow"
        );
        self.offset = offset;
        Ok(())
    }

    pub fn shift_time(&self, ts: i64) -> i64 {
        if ts <= 0 {
            ts
        } else {
            ts.saturating_add(self.offset)
        }
    }

    pub fn reference_now(&self, now: i64) -> i64 {
        now.saturating_sub(self.offset)
    }

    pub fn shop_start(&self) -> i64 {
        self.shift_time(self.start_ts)
    }

    pub fn shop_end(&self) -> i64 {
        self.shift_time(self.reward_end_ts).saturating_sub(1)
    }

    pub fn shop_open(&self, now: i64) -> bool {
        self.start_ts > 0 && (self.shop_start()..=self.shop_end()).contains(&now)
    }

    fn battle_open(&self, now: i64) -> bool {
        self.start_ts > 0 && (self.shop_start()..self.shift_time(self.battle_end_ts)).contains(&now)
    }

    fn map_open(&self, stage: &Value, now: i64) -> bool {
        self.battle_open(now) && self.shift_time(json_i64(stage, "startTime")) <= now
    }

    fn limited_rewards_open(&self, stage: &Value, now: i64) -> bool {
        let end = self.shift_time(json_i64(stage, "rewardEndTime"));
        end <= 0 || now <= end
    }

    fn next_refresh(&self, info: &Value, now: i64) -> i64 {
        let stage_times = info["mapStageDataMap"]
            .as_object()
            .into_iter()
            .flat_map(|stages| stages.values())
            .flat_map(|stage| {
                [
                    json_i64(stage, "startTime"),
                    json_i64(stage, "rewardEndTime").saturating_add(1),
                ]
            });
        // 额外槽可能晚于来源地图开放，轮询必须在槽自身的开放时间重新判定。
        let rune_times = main_map(info)
            .and_then(|map| info["mapDetailDataMap"][map]["dailyRuneUnlcokDataMap"].as_object())
            .into_iter()
            .flat_map(|slots| slots.values())
            .map(|slot| json_i64(slot, "startTs"));
        [self.start_ts, self.battle_end_ts, self.reward_end_ts]
            .into_iter()
            .chain(stage_times)
            .chain(rune_times)
            .filter(|ts| *ts > 0)
            .map(|ts| self.shift_time(ts))
            .filter(|ts| *ts > now)
            .min()
            .unwrap_or(-1)
    }
}

fn main_map(info: &Value) -> Option<&str> {
    info.get("mapStageDataMap")?
        .as_object()?
        .iter()
        .find(|(_, stage)| json_str(stage, "stageType") == "PERMANENT")
        .map(|(id, _)| id.as_str())
}

fn stage_record<'a>(season: &'a mut Value, map_id: &str, permanent: bool) -> &'a mut Value {
    if permanent {
        return ensure_obj_child(season, "permanent");
    }
    let map = ensure_obj_child(ensure_obj_child(season, "temporary"), map_id);
    let obj = map.as_object_mut().unwrap();
    obj.entry("state").or_insert_with(|| json!(false));
    obj.entry("scoreTotal").or_insert_with(|| json!([]));
    obj.entry("rune").or_insert_with(|| json!({}));
    obj.entry("challenge").or_insert_with(|| json!({}));
    map
}

fn refresh_runes(season: &mut Value, details: &Value, map_id: &str, schedule: &Schedule, now: i64) {
    let Some(extra) = details[map_id]["dailyRuneUnlcokDataMap"].as_object() else {
        return;
    };
    for (slot, entry) in extra {
        let rotation = json_str(entry, "mapAttachOn");
        let complete = details[rotation]["challengeNodeDataMap"]
            .as_object()
            .is_some_and(|targets| {
                !targets.is_empty()
                    && targets.keys().all(|id| {
                        json_i64(&season["temporary"][rotation]["challenge"], id)
                            >= CRISIS_V2_STATE_READY
                    })
            });
        let current = season["permanent"]["exRunes"][slot].as_i64().unwrap_or(0);
        let unlock = if complete && schedule.shift_time(json_i64(entry, "startTs")) <= now {
            RUNE_UNLOCKED
        } else {
            RUNE_LOCKED
        };
        ensure_obj_child(&mut season["permanent"], "exRunes")[slot] = json!(current.max(unlock));
    }
}

fn unlocked(state: &mut PlayerState) -> bool {
    state
        .get_i64(&["dungeon", "stages", "main_02-10", "state"])
        .unwrap_or_default()
        >= 2
}

pub fn v2_extra_rune_unlocks(state: &mut PlayerState, tables: &CrisisTables) -> Vec<(String,String,String,Vec<String>)> {
    let Some(info) = tables.v2_info() else { return Vec::new() };
    let season = json_str(info,"seasonId");
    let Some(permanent) = main_map(info) else { return Vec::new() };
    if state.get_str(&["crisisV2","current"]).as_deref() != Some(season) { return Vec::new() }
    let actual = state.get(&["crisisV2","seasons",season,"permanent","exRunes"]).unwrap_or_default();
    let mut groups = std::collections::BTreeMap::<&str,Vec<String>>::new();
    for (slot,row) in info["mapDetailDataMap"][permanent]["dailyRuneUnlcokDataMap"]
        .as_object().into_iter().flatten() {
        let temporary = json_str(row,"mapAttachOn");
        if !temporary.is_empty() && json_i64(&actual,slot) >= RUNE_UNLOCKED {
            groups.entry(temporary).or_default().push(slot.clone());
        }
    }
    groups.into_iter().map(|(t,slots)| (season.to_owned(),permanent.to_owned(),t.to_owned(),slots)).collect()
}

pub fn v2_check_entry(state: &mut PlayerState) -> Result<(), RuleError> {
    if !unlocked(state) {
        return Err(RuleError::bad_request("危机合约 V2 需要先通关主线 2-10"));
    }
    Ok(())
}

fn projection<'a>(state: &mut PlayerState, tables: &'a CrisisTables, now: i64) -> (&'a str, i64) {
    let Some(info) = tables.v2_info().filter(|_| unlocked(state)) else {
        return ("", -1);
    };
    let current = if tables.v2_schedule.shop_open(now) {
        json_str(info, "seasonId")
    } else {
        ""
    };
    (current, tables.v2_schedule.next_refresh(info, now))
}

pub fn v2_needs_refresh(state: &mut PlayerState, tables: &CrisisTables, now: i64) -> bool {
    let (current, nst) = projection(state, tables, now);
    state.get_str(&["crisisV2", "current"]).as_deref() != Some(current)
        || state.get_i64(&["crisisV2", "nst"]) != Some(nst)
        || (!current.is_empty() && !state.contains(&["crisisV2", "seasons", current]))
}

pub fn v2_refresh(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
) -> Result<(), RuleError> {
    let (current, nst) = projection(state, tables, now);
    let mut root = read_crisis_v2(state);
    root["current"] = json!(current);
    root["nst"] = json!(nst);
    if let Some(info) = tables.v2_info().filter(|_| !current.is_empty()) {
        let season = ensure_v2_season(&mut root, current);
        for (map_id, stage) in info["mapStageDataMap"].as_object().into_iter().flatten() {
            if json_str(stage, "stageType") == "TEMPORARY" {
                stage_record(season, map_id, false);
            }
        }
        if let Some(map) = main_map(info) {
            refresh_runes(
                season,
                &info["mapDetailDataMap"],
                map,
                &tables.v2_schedule,
                now,
            );
        }
    }
    store_crisis_v2(state, &root)?;
    Ok(())
}

pub fn v2_get_info(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
) -> Result<Value, RuleError> {
    v2_refresh(state, tables, now)?;
    let Some(info) = tables.v2_info() else {
        return Ok(json!({}));
    };
    let mut view = info.clone();
    let schedule = &tables.v2_schedule;
    if let Some(stages) = view["mapStageDataMap"].as_object_mut() {
        for stage in stages.values_mut() {
            shift_field(schedule, stage, "startTime");
            shift_field(schedule, stage, "rewardEndTime");
        }
    }
    if let Some(details) = view["mapDetailDataMap"].as_object_mut() {
        for detail in details.values_mut() {
            if let Some(extra) = detail
                .get_mut("dailyRuneUnlcokDataMap")
                .and_then(Value::as_object_mut)
            {
                for node in extra.values_mut() {
                    shift_field(schedule, node, "startTs");
                }
            }
        }
    }
    let seasons = state.get(&["crisisV2", "seasons"]).unwrap_or(Value::Null);
    let mut history = serde_json::Map::new();
    for (id, archive) in &tables.v2_history {
        if let Some(player) = seasons[id].get("permanent") {
            if seasons[id]["permanent"]["state"].as_bool() == Some(true)
                || json_i64(player, "state") > 0
            {
                history.insert(id.clone(), archive.project(player));
            }
        }
    }
    view["achievementDataMap"] = Value::Object(history);
    Ok(view)
}

fn shift_field(schedule: &Schedule, value: &mut Value, field: &str) {
    if let Some(ts) = value.get(field).and_then(Value::as_i64) {
        value[field] = json!(schedule.shift_time(ts));
    }
}
