use dtnext_rules_core::prelude::*;

use super::rewards::Rewards;
use super::{
    catalog, ensure_obj_child, json_i64, json_str, progress, settle_medals, CrisisTables, Season,
    StageKind,
};
use crate::ext::ext_set;

#[derive(Clone, Debug)]
pub enum V1Claim {
    Point(i64),
    Task(String),
    All,
}

pub fn v1_claim_live(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    requested_season: &str,
    kind: StageKind,
    claim: &V1Claim,
) -> RuleResult<Vec<RewardBundle>> {
    let season = Season::enter(state, tables, now)?;
    season.check_id(requested_season)?;
    RuleError::reject_if(!season.rules.rewards_open(now), "危机合约 V1 领奖期未开放")?;
    let (record, group) = match kind {
        StageKind::Permanent => ("permanent", season.permanent),
        StageKind::Temporary => ("temporary", season.rotation.map(|(_, group)| group)),
        StageKind::Training => {
            return Err(RuleError::bad_request("危机合约 V1 训练奖励由地图等级领取"))
        }
    };
    let group = group.or_bad_request("危机合约 V1 缺少当前关卡的挑战目录")?;

    let mut root = season.refresh(state, false);
    let challenge = &mut root["season"][season.id][record]["challenge"];
    let entries = claim.collect(group, challenge, now)?;
    let claimed = !entries.is_empty();
    let items = Rewards::new(state, package, &mut root, &season).challenges(entries)?;
    if kind == StageKind::Temporary {
        record_rotation(state, season.id, group, &root["season"][season.id][record])?;
    }
    progress::store(state, &root)?;
    if claimed {
        state.record_rule("领取危机合约已达成的积分档位或挑战奖励");
    }
    if !items.is_empty() {
        settle_medals(state, package, now, season.id)?;
    }
    Ok(items)
}

pub(super) fn sync(record: &mut Value, group: &Value, now: i64) {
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
    for task in open_tasks(group, now) {
        tasks
            .entry(json_str(task, "challengeId").to_string())
            .or_insert_with(|| json!({"fts":-1,"rts":-1}));
    }
}

impl V1Claim {
    fn collect<'a>(
        &self,
        group: &'a Value,
        challenge: &mut Value,
        now: i64,
    ) -> RuleResult<Vec<&'a Value>> {
        let score = challenge["topPoint"].as_i64().unwrap_or(-1);
        let mut pending = Vec::new();
        match self {
            Self::Point(requested) => {
                let key = requested.to_string();
                let entry = group["stagePointLevelInfo"]
                    .get(key.as_str())
                    .filter(|_| *requested <= score)
                    .or_bad_request("危机合约 V1 积分档不存在或未达成")?;
                if claim(&mut challenge["pointList"], &key, now) {
                    pending.push(entry);
                }
            }
            Self::Task(requested) => {
                let task = open_tasks(group, now)
                    .find(|task| task["challengeId"].as_str() == Some(requested))
                    .or_bad_request("危机合约 V1 挑战不存在或未完成")?;
                let record = &mut challenge["taskList"][requested];
                RuleError::reject_if(!completed(record), "危机合约 V1 挑战不存在或未完成")?;
                if claim(record, "rts", now) {
                    pending.push(task);
                }
            }
            Self::All => {
                let mut points: Vec<_> = catalog::point_entries(group).collect();
                points.sort_by_key(|(_, entry)| json_i64(entry, "pointCount"));
                for (id, entry) in points {
                    if json_i64(entry, "pointCount") <= score
                        && claim(&mut challenge["pointList"], id, now)
                    {
                        pending.push(entry);
                    }
                }
                for task in open_tasks(group, now) {
                    let record = &mut challenge["taskList"][json_str(task, "challengeId")];
                    if completed(record) && claim(record, "rts", now) {
                        pending.push(task);
                    }
                }
            }
        }
        Ok(pending)
    }
}

fn open_tasks(group: &Value, now: i64) -> impl Iterator<Item = &Value> {
    catalog::tasks(group).filter(move |task| json_i64(task, "unlockTime") <= now)
}

fn completed(record: &Value) -> bool {
    record["fts"].as_i64().is_some_and(|ts| ts >= 0)
}

fn claim(record: &mut Value, key: &str, now: i64) -> bool {
    if record[key].as_i64() != Some(-1) {
        return false;
    }
    record[key] = json!(now);
    true
}

fn record_rotation(
    state: &mut PlayerState,
    season_id: &str,
    group: &Value,
    record: &Value,
) -> RuleResult {
    let claims = &record["challenge"];
    let mut tasks = catalog::tasks(group).peekable();
    if claims["pointList"]["8"].as_i64().is_some_and(|ts| ts >= 0)
        && tasks.peek().is_some()
        && tasks.all(|task| {
            claims["taskList"][json_str(task, "challengeId")]["rts"]
                .as_i64()
                .is_some_and(|ts| ts >= 0)
        })
    {
        ext_set(
            state,
            &[
                "crisis",
                "v1Progress",
                season_id,
                "completedRotations",
                json_str(record, "schedule"),
            ],
            json!(true),
        )?;
    }
    Ok(())
}
