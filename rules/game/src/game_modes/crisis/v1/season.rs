use dtnext_rules_core::prelude::*;

use super::catalog::{self, Rotation};
use super::{
    challenges, check_entry, ensure_obj_child, json_i64, json_str, progress, CrisisTables, Rules,
    ONE_DAY_SECONDS,
};

pub(super) struct Season<'a> {
    pub data: &'a Value,
    pub info: &'a Value,
    pub id: &'a str,
    pub permanent: Option<&'a Value>,
    pub rotation: Option<(&'a Rotation, &'a Value)>,
    pub rules: &'a Rules,
    pub level_three_cost: Option<i64>,
    pub now: i64,
}

impl<'a> Season<'a> {
    pub(super) fn load(tables: &'a CrisisTables, now: i64) -> RuleResult<Self> {
        let data = tables
            .v1_data()
            .or_bad_request("危机合约 V1 赛季目录缺失")?;
        let info = &data["seasonInfo"][0];
        let rules = &tables.v1_rules;
        let rotation = rules.active_rotation(now).and_then(|rotation| {
            catalog::rotation_group(info, &rotation.id).map(|group| (rotation, group))
        });
        Ok(Self {
            data,
            info,
            id: json_str(info, "seasonId"),
            permanent: catalog::permanent(info),
            rotation,
            rules,
            level_three_cost: tables.v1_level_three_cost,
            now,
        })
    }

    pub(super) fn enter(
        state: &mut PlayerState,
        tables: &'a CrisisTables,
        now: i64,
    ) -> RuleResult<Self> {
        let season = Self::load(tables, now)?;
        check_entry(state)?;
        Ok(season)
    }

    pub(super) fn check_id(&self, requested: &str) -> RuleResult {
        RuleError::reject_if(self.id.is_empty(), "危机合约 V1 当前仅开放训练场")?;
        RuleError::reject_if(
            !requested.is_empty() && requested != self.id,
            "危机合约 V1 赛季不属于当前目录",
        )?;
        Ok(())
    }

    pub(super) fn refresh(&self, state: &mut PlayerState, collect_boxes: bool) -> Value {
        let mut root = progress::read(state, self.id, collect_boxes);
        let next = self.next_sync();
        let open = !self.id.is_empty() && self.rules.rewards_open(self.now);
        root["current"] = json!(if open { self.id } else { "" });
        if root["nst"].as_i64() != Some(next) || !root["lst"].is_number() {
            root["lst"] = json!(self.now);
            root["nst"] = json!(next);
        }
        self.refresh_training_and_maps(&mut root, next);
        if self.id.is_empty() {
            return root;
        }

        let season = progress::ensure_season(&mut root, self.id);
        if let Some(group) = self.permanent.filter(|_| open) {
            let permanent = &mut season["permanent"];
            permanent["nst"] = json!(next);
            challenges::sync(permanent, group, self.now);
            self.refresh_unlocks(permanent, group);
        }
        if let Some((rotation, group)) = self.rotation {
            let record = &mut season["temporary"];
            if record["schedule"].as_str() != Some(&rotation.id) {
                *record = json!({
                    "point": -1,
                    "challenge": {"taskList": {}, "topPoint": -1, "pointList": {}},
                    "schedule": rotation.id,
                });
            }
            record["nst"] = json!(rotation.end_ts);
            challenges::sync(record, group, self.now);
        }
        root
    }

    fn refresh_training_and_maps(&self, root: &mut Value, next: i64) {
        let training = ensure_obj_child(root, "training");
        training["nst"] = json!(next);
        let stages = self.training_at(self.now);
        training["currentStage"] = json!(stages);
        let saved = ensure_obj_child(training, "stage")
            .as_object_mut()
            .expect("training stage");
        for &stage in &stages {
            saved
                .entry(stage.to_owned())
                .or_insert_with(|| json!({"point":-1}));
        }
        let training_maps = stages
            .iter()
            .map(|&id| json_str(&self.data["trainingInfo"]["stages"][id], "mapId"));
        let rotation_map = self
            .rotation
            .map(|(_, group)| json_str(&self.info["stages"][json_str(group, "stageId")], "mapId"));
        for map_id in training_maps.chain(rotation_map) {
            ensure_obj_child(root, "map")
                .as_object_mut()
                .expect("map")
                .entry(map_id.to_owned())
                .or_insert_with(|| json!({"rank":0,"confirmed":0}));
        }
    }

    pub(super) fn training_at(&self, ts: i64) -> Vec<&'a str> {
        if !self.rules.training.is_empty() {
            return self
                .rules
                .training
                .iter()
                .find(|period| period.start_ts <= ts && ts < period.end_ts)
                .map(|period| period.stages.iter().map(String::as_str).collect())
                .unwrap_or_default();
        }
        if self.rules.battle_open(ts) {
            let schedule: Vec<_> = self.info["trainStageGroup"]
                .array_items()
                .filter_map(Value::as_str)
                .collect();
            if !schedule.is_empty() {
                return schedule;
            }
        }
        let Some(stages) = self.data["trainingInfo"]["stages"]
            .as_object()
            .filter(|stages| !stages.is_empty())
        else {
            return Vec::new();
        };
        let day = crate::reset::latest_game_day_start(ts).div_euclid(ONE_DAY_SECONDS);
        let index = day.rem_euclid(stages.len() as i64) as usize;
        stages
            .keys()
            .nth(index)
            .map(String::as_str)
            .into_iter()
            .collect()
    }

    fn next_sync(&self) -> i64 {
        let rules = self.rules;
        let next_day =
            crate::reset::latest_game_day_start(self.now).saturating_add(ONE_DAY_SECONDS);
        let challenges = self
            .permanent
            .into_iter()
            .flat_map(catalog::tasks)
            .map(|task| json_i64(task, "unlockTime"));
        [
            rules.start_ts,
            rules.battle_end_ts.unwrap_or(0),
            rules.reward_end_ts.unwrap_or(0),
        ]
        .into_iter()
        .chain(rules.rotations.iter().flat_map(|r| [r.start_ts, r.end_ts]))
        .chain(rules.training.iter().flat_map(|r| [r.start_ts, r.end_ts]))
        .chain(rules.rune_unlocks.values().map(|r| r.start_ts))
        .chain(challenges)
        .filter(|ts| *ts > self.now)
        .fold(next_day, i64::min)
    }
}

impl Rules {
    pub(super) fn rotation_at(&self, now: i64) -> Option<&Rotation> {
        self.rotations
            .iter()
            .find(|r| r.start_ts <= now && now < r.end_ts)
    }

    // 领奖期保留恰好在作战期结束时关闭的最后一组轮换。
    pub(super) fn active_rotation(&self, now: i64) -> Option<&Rotation> {
        self.rotation_at(now).or_else(|| {
            let battle_end = self.battle_end_ts?;
            if now >= battle_end && self.rewards_open(now) {
                return self
                    .rotations
                    .last()
                    .filter(|rotation| rotation.end_ts == battle_end);
            }
            None
        })
    }

    pub(super) fn battle_open(&self, now: i64) -> bool {
        self.start_ts <= now && self.battle_end_ts.is_none_or(|end| now < end)
    }

    pub(in crate::game_modes::crisis) fn rewards_open(&self, now: i64) -> bool {
        self.start_ts <= now
            && self
                .reward_end_ts
                .or(self.battle_end_ts)
                .is_none_or(|end| now < end)
    }
}
