use dtnext_rules_core::prelude::*;

use super::super::comments::Evaluation;
use super::super::graph::{RuneGraph, Score};
use super::super::{
    abandoned, child, ensure_obj_child, json_i64, json_str, main_map, prepare_root, refresh_runes,
    season_progress, snapshot, CrisisTables, MapKind, Schedule, ROOT,
};
use super::{CrisisV2Finish, Pending};
use crate::game_modes::progress;
use crate::medal_progress::{record_crisis_assist, settle_crisis_v2_medals};

pub(super) struct Settlement<'a> {
    pending: &'a Pending,
    now: i64,
    info: &'a Value,
    schedule: &'a Schedule,
    kind: MapKind,
    graph: RuneGraph<'a>,
    cleared: bool,
    stats: Option<&'a Value>,
}

impl<'a> Settlement<'a> {
    pub(super) fn new(
        pending: &'a Pending,
        tables: &'a CrisisTables,
        now: i64,
        report: &'a Value,
    ) -> RuleResult<Self> {
        let info = tables.v2_info().or_internal("危机合约 V2 赛季目录缺失")?;
        let detail = child(&info["mapDetailDataMap"], &pending.map_id)
            .or_bad_request("危机合约 V2 地图详情缺失")?;
        let stage = &info["mapStageDataMap"][&pending.map_id];
        RuleError::reject_if(
            report["stageId"]
                .as_str()
                .is_some_and(|id| !id.is_empty() && id != json_str(stage, "stageId")),
            "危机合约 V2 战报关卡不匹配",
        )?;
        Ok(Self {
            pending,
            now,
            info,
            schedule: &tables.v2_schedule,
            kind: MapKind::from_stage(stage).unwrap_or(MapKind::Temporary),
            graph: RuneGraph::new(detail),
            cleared: matches!(json_i64(report, "completeState"), 2 | 3) && !abandoned(report),
            stats: report.pointer("/battleData/stats"),
        })
    }

    pub(super) fn apply(
        self,
        state: &mut PlayerState,
        package: Option<&Package>,
    ) -> RuleResult<CrisisV2Finish> {
        let pending = self.pending;
        let mut season = season_progress(state, &pending.season_id);
        let record = self.kind.record_mut(&mut season, &pending.map_id);
        let Score {
            current,
            rune_ids,
            packs,
        } = self.graph.score(&pending.rune_slots);
        let old_count = self.graph.completed_count(record);
        let mut outcome = CrisisV2Finish {
            map_id: pending.map_id.clone(),
            rune_ids,
            score_record: dimensions(&record["scoreTotal"]),
            rune_count: [old_count, old_count],
            ts: self.now,
            ..Default::default()
        };
        if !self.cleared {
            return Ok(outcome);
        }

        let total = outcome.record_score(record, self.kind, current);
        outcome.rune_count[1] = self.graph.complete(record, &pending.rune_slots, &current);
        match self.kind {
            MapKind::Permanent => {
                self.graph.apply_packs(record, &packs);
                self.record_comments(state, package, record, &mut outcome)?;
            }
            MapKind::Temporary => {
                if let Some(main) = main_map(self.info) {
                    refresh_runes(
                        &mut season,
                        &self.info["mapDetailDataMap"],
                        main,
                        self.schedule,
                        self.now,
                    );
                }
            }
        }

        let social = ensure_obj_child(&mut season, "social");
        if let Some(assist) = pending.assist.as_ref() {
            record_social(social, total, assist);
            record_crisis_assist(state, "CrisisV2UseAssist", &pending.season_id);
        }
        prepare_root(state, None)?;
        progress::write(state, &[ROOT, "seasons", &pending.season_id], season)?;
        if self.kind == MapKind::Permanent && outcome.is_new_record {
            progress::write(state, &[ROOT, "newRecordTs"], json!(self.now))?;
        }
        if let Some(package) = package {
            settle_crisis_v2_medals(state, package, self.now, &pending.season_id)?;
        }
        Ok(outcome)
    }

    fn record_comments(
        &self,
        state: &mut PlayerState,
        package: Option<&Package>,
        record: &mut Value,
        outcome: &mut CrisisV2Finish,
    ) -> RuleResult {
        let squad = self.pending.squad();
        let evaluation = Evaluation::new(
            package,
            squad,
            &self.pending.rune_slots,
            &outcome.score_current,
            self.stats,
        );
        let earned = evaluation.earned(self.graph.detail);
        let old = record["comment"]
            .array_items()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>();
        (outcome.comment_old, outcome.comment_new) = earned
            .into_iter()
            .partition(|id| old.contains(&id.as_str()));
        let all = old
            .into_iter()
            .chain(outcome.comment_new.iter().map(String::as_str))
            .collect::<Vec<_>>();
        record["comment"] = json!(all);

        if outcome.is_new_record {
            snapshot::record(
                state,
                &self.pending.season_id,
                outcome,
                squad,
                evaluation.left_hp(),
            )?;
        }
        Ok(())
    }
}

impl CrisisV2Finish {
    fn record_score(&mut self, record: &mut Value, kind: MapKind, current: [i64; 6]) -> i64 {
        self.score_current = current;
        record["state"] = json!(true);
        let total = current.iter().sum::<i64>();
        self.is_new_record = total > self.score_record.iter().sum::<i64>();
        if self.is_new_record {
            record["scoreTotal"] = json!(current);
        }
        if kind == MapKind::Permanent {
            let mut peaks = dimensions(&record["scoreSingle"]);
            for (peak, score) in peaks.iter_mut().zip(current) {
                *peak = (*peak).max(score);
            }
            record["scoreSingle"] = json!(peaks);
        }
        total
    }
}

fn dimensions(value: &Value) -> [i64; 6] {
    std::array::from_fn(|index| value[index].i64_or_zero())
}

fn record_social(social: &mut Value, total: i64, assist: &Value) {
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
