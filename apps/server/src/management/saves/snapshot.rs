use super::{decode_partition, snapshot_scope, validate_snapshot, Source};
use anyhow::{Context, Result};
use dtnext_rules::battle::archive;
use dtnext_store::{PlayerSnapshotReader, SnapshotPartition};
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

struct Partitions<'a> {
    reader: PlayerSnapshotReader<'a>,
    unavailable: BTreeMap<&'static str, &'static str>,
}

impl Partitions<'_> {
    // 缺少分区按空值展示，超限或损坏的可选分区则单独告知调用方。
    fn read(&self, key: &str) -> Result<Option<Value>> {
        match self.reader.partition(key)? {
            SnapshotPartition::Missing => Ok(Some(Value::Null)),
            SnapshotPartition::TooLarge => Ok(None),
            SnapshotPartition::Json(bytes) => decode_partition(key, &bytes).map(Some),
        }
    }

    fn required(&self, key: &str) -> Result<Value> {
        self.read(key)?
            .with_context(|| format!("{key} 分区超过读取限制"))
    }

    fn optional(&mut self, key: &'static str) -> Option<Value> {
        let reason = match self.read(key) {
            Ok(Some(value)) => return Some(value),
            Ok(None) => "tooLarge",
            Err(_) => "readFailed",
        };
        self.unavailable.insert(key, reason);
        None
    }
}

fn saved_replay<'a>(dungeon: &'a Value, ext: &'a Value, stage: &str) -> Option<&'a str> {
    if dungeon["stages"][stage]["hasBattleReplay"].as_i64() != Some(1) {
        return None;
    }
    [
        ext["battle"]["replays"][stage].as_str(),
        dungeon["battleReplays"][stage].as_str(),
    ]
    .into_iter()
    .flatten()
    .find(|raw| !raw.trim().is_empty())
}

fn stage_progress(dungeon: &Value, ext: Option<&Value>, id: &str) -> Value {
    let stage = &dungeon["stages"][id];
    let found = saved_replay(dungeon, ext.unwrap_or(&Value::Null), id).is_some();
    // 标记已置位但扩展分区超限时，不能据此断定录像正文丢失。
    let known = found || ext.is_some() || stage["hasBattleReplay"].as_i64() != Some(1);
    json!({
        "stageId": id, "state": stage["state"].as_i64(),
        "starts": stage["startTimes"].as_i64(), "clears": stage["completeTimes"].as_i64(),
        "replayFlag": stage["hasBattleReplay"].as_i64(),
        "replayAvailable": known.then_some(found),
    })
}

struct ModeHistory {
    journey: Option<Value>,
    solo_runs: Value,
}

impl Partitions<'_> {
    fn project_history(
        &mut self,
        path: &Path,
        uid: &str,
        status: &Value,
        overview: &mut Value,
        progress: &mut Value,
    ) -> Result<ModeHistory> {
        let mut history = self.optional("dnExt");
        if let Some(history) = &history {
            overview["drawHistory"] = history
                .pointer("/gacha/localDrawHistory")
                .filter(|value| value.is_array())
                .cloned()
                .unwrap_or_else(|| json!([]));
            progress["onboardingPhase"] =
                json!(history.pointer("/onboarding/phase").and_then(Value::as_i64));
        } else {
            overview["drawHistory"] = Value::Null;
        }
        let dungeon = self.optional("dungeon");
        if let Some(dungeon) = &dungeon {
            progress["stages"] = json!(["main_00-01", "tr_01", "main_00-02", "main_01-07"]
                .map(|id| stage_progress(dungeon, history.as_ref(), id)));
        }
        let scope = snapshot_scope(path)?;
        overview["replays"] =
            json!(dungeon
                .as_ref()
                .zip(history.as_ref())
                .map(|(dungeon, history)| archive::recordings(
                    dungeon,
                    &history["battle"],
                    &scope,
                    uid,
                    None
                )
                .into_iter()
                .map(|item| item.row)
                .collect::<Vec<_>>()));
        let solo_runs = history
            .as_mut()
            .and_then(|ext| ext.pointer_mut("/autochess/runs"))
            .map(Value::take)
            .unwrap_or(Value::Null);
        overview["journey"] = dtnext_rules::battle::journey::project(
            status,
            dungeon.as_ref(),
            history.as_ref(),
            None,
        );
        let journey = history
            .as_mut()
            .and_then(|ext| ext.pointer_mut("/rlv2/journey"))
            .map(Value::take);
        Ok(ModeHistory { journey, solo_runs })
    }

    fn project_modes(&mut self, overview: &mut Value, history: ModeHistory) {
        if let Some(rogue) = self.optional("rlv2") {
            overview["rogue"] = dtnext_rules::rlv2::inspection::project_with_journey(
                &rogue["current"],
                history.journey,
                None,
            );
        }
        if let Some(root) = self.optional("autochessPerm") {
            overview["stronghold"] = dtnext_rules::autochess::save_inspection::view(
                &root,
                None,
                0,
                &history.solo_runs,
                None,
            );
        }
        if let Some(building) = self.optional("building") {
            overview["building"] = dtnext_rules::base_inspection::project(&building, None);
        }
    }
}

fn claimed_missions(mission: &Value) -> Value {
    let Some(buckets) = mission["missions"].as_object() else {
        return Value::Null;
    };
    Value::Object(
        buckets
            .iter()
            .filter_map(|(key, rows)| {
                let claimed = rows
                    .as_object()?
                    .values()
                    .filter(|row| row["state"] == dtnext_rules::mission::MISSION_STATE_CLAIMED)
                    .count();
                Some((key.clone(), json!(claimed)))
            })
            .collect(),
    )
}

pub fn print_snapshot(path: &Path, uid: &str) -> Result<()> {
    validate_snapshot(path, uid)?;
    let Some(reader) = PlayerSnapshotReader::open(path, uid)? else {
        println!("{}", json!({"found": false, "source":"snapshot"}));
        return Ok(());
    };
    let source = Source::Snapshot {
        uid,
        seq: reader.seq,
    };
    let mut partitions = Partitions {
        reader,
        unavailable: BTreeMap::new(),
    };
    let status = partitions.required("status")?;
    let troop = partitions.required("troop")?;
    let inventory = partitions.required("inventory")?;
    let mut overview = source.project(&status, &troop, &inventory);
    let mut progress = json!({
        "registerTs": status["registerTs"].as_i64(),
        "lastRefreshTs": status["lastRefreshTs"].as_i64(),
        "named": status["nickName"].as_str().map(|name| !name.is_empty()),
        "stages": null, "claimedMissions": null,
    });
    let history = partitions.project_history(path, uid, &status, &mut overview, &mut progress)?;
    overview["shopStatus"] = partitions
        .optional("shop")
        .filter(Value::is_object)
        .unwrap_or(Value::Null);
    if let Some(mission) = partitions.optional("mission") {
        progress["claimedMissions"] = claimed_missions(&mission);
    }
    overview["progress"] = progress;
    partitions.project_modes(&mut overview, history);
    if !partitions.unavailable.is_empty() {
        overview["unavailablePartitions"] = json!(partitions.unavailable);
    }
    println!("{overview}");
    Ok(())
}
