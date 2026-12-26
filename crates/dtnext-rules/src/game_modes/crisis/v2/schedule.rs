use anyhow::{ensure, Context};
use dtnext_rules_core::prelude::*;
use serde::Deserialize;

use super::{json_i64, json_str, main_map, MapKind};

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    start_ts: i64,
    battle_end_ts: i64,
    reward_end_ts: i64,
    #[serde(skip)]
    offset: i64,
    #[serde(skip)]
    refresh_times: Vec<i64>,
}

impl Schedule {
    pub(in crate::game_modes::crisis) fn load(doc: &Value) -> anyhow::Result<Self> {
        let info = doc.get("info").context("missing info")?;
        let stages = info
            .field_object("mapStageDataMap")
            .context("missing stages")?;
        let details = info
            .field_object("mapDetailDataMap")
            .context("missing stage details")?;
        ensure!(!json_str(info, "seasonId").is_empty(), "missing season id");
        ensure!(
            stages.iter().all(|(id, stage)| {
                !id.is_empty()
                    && MapKind::from_stage(stage).is_some()
                    && !json_str(stage, "stageId").is_empty()
                    && details.field_object(id).is_some()
            }),
            "invalid map catalog"
        );
        ensure!(
            stages
                .values()
                .filter(|stage| MapKind::from_stage(stage) == Some(MapKind::Permanent))
                .count()
                == 1,
            "expected one permanent map"
        );
        let mut schedule = match doc.get("serverRules") {
            Some(rules) => Self::deserialize(rules)?,
            None => Self::from_rotations(stages)?,
        };
        ensure!(
            schedule.start_ts > 0
                && schedule.battle_end_ts > schedule.start_ts
                && schedule.reward_end_ts >= schedule.battle_end_ts,
            "invalid season window"
        );
        schedule.index_refresh_times(info);
        Ok(schedule)
    }

    fn from_rotations(stages: &Map<String, Value>) -> anyhow::Result<Self> {
        let rotations = stages
            .values()
            .filter(|stage| MapKind::from_stage(stage) == Some(MapKind::Temporary));
        let start_ts = rotations
            .clone()
            .map(|stage| json_i64(stage, "startTime"))
            .min()
            .unwrap_or(0);
        let end = rotations
            .map(|stage| json_i64(stage, "rewardEndTime"))
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .context("season window overflow")?;
        Ok(Self {
            start_ts,
            battle_end_ts: end,
            reward_end_ts: end,
            ..Self::default()
        })
    }

    pub(in crate::game_modes::crisis) fn reschedule(&mut self, start: i64) -> anyhow::Result<()> {
        ensure!(
            start > 0 && self.start_ts > 0,
            "expected a positive Unix timestamp"
        );
        let offset = start - self.start_ts;
        ensure!(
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

    pub(super) fn battle_open(&self, now: i64) -> bool {
        self.start_ts > 0 && (self.shop_start()..self.shift_time(self.battle_end_ts)).contains(&now)
    }

    pub(super) fn map_open(&self, stage: &Value, now: i64) -> bool {
        self.battle_open(now) && self.shift_time(json_i64(stage, "startTime")) <= now
    }

    pub(super) fn limited_rewards_open(&self, stage: &Value, now: i64) -> bool {
        let end = self.shift_time(json_i64(stage, "rewardEndTime"));
        end <= 0 || now <= end
    }

    // 目录时间保持原值。改期开赛只调整 offset，按同一偏移查找下一次刷新。
    fn index_refresh_times(&mut self, info: &Value) {
        let mut times = vec![self.start_ts, self.battle_end_ts, self.reward_end_ts];
        for stage in info["mapStageDataMap"].object_values() {
            times.push(json_i64(stage, "startTime"));
            times.push(json_i64(stage, "rewardEndTime").saturating_add(1));
        }
        if let Some(map) = main_map(info) {
            let slots = &info["mapDetailDataMap"][map]["dailyRuneUnlcokDataMap"];
            times.extend(slots.object_values().map(|slot| json_i64(slot, "startTs")));
        }
        times.retain(|ts| *ts > 0);
        times.sort_unstable();
        times.dedup();
        self.refresh_times = times;
    }

    pub(super) fn next_refresh(&self, now: i64) -> i64 {
        let index = self
            .refresh_times
            .partition_point(|&ts| self.shift_time(ts) <= now);
        self.refresh_times
            .get(index)
            .map_or(-1, |&ts| self.shift_time(ts))
    }

    pub(super) fn project(&self, info: &Value) -> Value {
        let mut view = info.clone();
        if let Some(stages) = view["mapStageDataMap"].as_object_mut() {
            for stage in stages.values_mut() {
                self.shift_field(stage, "startTime");
                self.shift_field(stage, "rewardEndTime");
            }
        }
        if let Some(details) = view["mapDetailDataMap"].as_object_mut() {
            for detail in details.values_mut() {
                if let Some(extra) = detail
                    .get_mut("dailyRuneUnlcokDataMap")
                    .and_then(Value::as_object_mut)
                {
                    for node in extra.values_mut() {
                        self.shift_field(node, "startTs");
                    }
                }
            }
        }
        view
    }

    fn shift_field(&self, value: &mut Value, field: &str) {
        if let Some(ts) = value.get(field).and_then(Value::as_i64) {
            value[field] = json!(self.shift_time(ts));
        }
    }
}
