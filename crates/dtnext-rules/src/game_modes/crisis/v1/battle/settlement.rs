use std::collections::BTreeSet;

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::report::decrypt_battle_data;
use serde::Deserialize;

use super::super::{ensure_obj_child, maps, runes, settle_medals};
use super::{
    catalog, json_i64, json_str, progress, CrisisTables, CrisisV1Finish, Pending, Season, Stage,
    MAX_CLIENT, V1_PENDING,
};
use crate::ext::{ext_get, ext_read, ext_remove, ext_set};
use crate::game_modes::crisis::abandoned;

const RECEIPT_PATH: &[&str] = &["crisis", "v1Finished"];

pub fn v1_battle_finish_live(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    battle_data: &str,
) -> RuleResult<CrisisV1Finish> {
    let out = match previous_finish(state, battle_data) {
        Some(result) => result?,
        None => {
            let pending = ext_read::<Pending>(state, V1_PENDING)?
                .filter(|pending| pending.current(state, tables, now))
                .or_bad_request("危机合约 V1 没有可结算的战斗凭证")?;
            pending.finish(state, tables, now, battle_data)?
        }
    };
    if out.cleared {
        settle_medals(state, package, now, &tables.v1_season_id())?;
    }
    Ok(out)
}

fn previous_finish(
    state: &mut PlayerState,
    battle_data: &str,
) -> Option<RuleResult<CrisisV1Finish>> {
    let receipt = ext_get(state, RECEIPT_PATH)?;
    let report = decrypt_battle_data(battle_data, json_i64(&receipt, "loginTime")).ok()?;
    if report["battleId"].as_str() != receipt["battleId"].as_str()
        || !receipt["battleId"].is_string()
        || report["completeState"].as_i64() != receipt["rank"].as_i64()
    {
        return None;
    }
    Some(
        CrisisV1Finish::deserialize(&receipt["out"])
            .map_err(|_| RuleError::internal("危机合约 V1 结算回执损坏")),
    )
}

impl Pending {
    fn finish(
        &self,
        state: &mut PlayerState,
        tables: &CrisisTables,
        now: i64,
        battle_data: &str,
    ) -> RuleResult<CrisisV1Finish> {
        let report = decrypt_battle_data(battle_data, self.login_time)
            .map_err(|_| RuleError::bad_request("危机合约 V1 战斗数据解密失败"))?;
        RuleError::reject_if(
            report["battleId"].as_str() != Some(&self.battle_id),
            "危机合约 V1 战斗标识不匹配",
        )?;
        let rank = report["completeState"]
            .as_i64()
            .filter(|rank| (1..=3).contains(rank))
            .or_bad_request("危机合约 V1 战斗完成状态非法")?;
        let season = Season::load(tables, now)?;
        RuleError::reject_if(
            report
                .get("stageId")
                .is_some_and(|id| id.as_str() != Some(&self.stage_id)),
            "危机合约 V1 战报关卡不匹配",
        )?;
        let stage = season.stage(&self.stage_id, self.stage_kind, self.ts)?;
        RuleError::reject_if(
            stage.rotation() != self.rotation.as_deref(),
            "危机合约 V1 战斗凭证的轮换已变更",
        )?;

        let cleared = rank == 3 && !abandoned(&report);
        let mut root = progress::read(state, season.id, false);
        let mut out = CrisisV1Finish {
            ts: now,
            cleared,
            score: if cleared { self.total_risks } else { 0 },
            ..Default::default()
        };
        stage.record(&season, &mut root, self, &mut out)?;
        if cleared && !matches!(stage, Stage::Training { .. }) {
            self.record_season(state, &mut root)?;
        }
        progress::store(state, &root)?;
        ext_remove(state, V1_PENDING)?;
        // 只保留重试比对所需的字段，战报正文不会写入 WAL。
        ext_set(
            state,
            RECEIPT_PATH,
            json!({
                "battleId": self.battle_id, "loginTime": self.login_time, "rank": rank, "out": out
            }),
        )?;
        Ok(out)
    }

    fn record_season(&self, state: &mut PlayerState, root: &mut Value) -> RuleResult {
        let path = [
            "crisis",
            "v1Progress",
            self.season_id.as_str(),
            "scores",
            &self.stage_id,
        ];
        if ext_get(state, &path)
            .and_then(|value| value.as_i64())
            .is_none_or(|score| score < self.total_risks)
        {
            ext_set(state, &path, json!(self.total_risks))?;
        }
        let social = &mut root["season"][&self.season_id]["sInfo"];
        social["maxPnt"] = json!(json_i64(social, "maxPnt").max(self.total_risks));
        if self.used_assist {
            social["assistCnt"] = json!(json_i64(social, "assistCnt")
                .saturating_add(1)
                .min(MAX_CLIENT));
            crate::medal_progress::record_crisis_assist(state, "CrisisUseAssist", &self.season_id)?;
        }
        Ok(())
    }

    fn record_clear(&self, record: &mut Value, group: &Value, now: i64) {
        record["point"] = json!(point_at(record).max(self.total_risks));
        let challenge = &mut record["challenge"];
        challenge["topPoint"] = json!(json_i64(challenge, "topPoint").max(self.total_risks));
        let selected: BTreeSet<_> = self.rune.iter().map(String::as_str).collect();
        for task in catalog::tasks(group) {
            let id = json_str(task, "challengeId");
            if json_i64(task, "unlockTime") <= self.ts
                && (!self.used_benefit || task["ableToUseBenefit"].as_bool() == Some(true))
                && task["runes"]
                    .array_items()
                    .all(|rune| rune.as_str().is_some_and(|id| selected.contains(id)))
                && challenge["taskList"][id]["fts"].as_i64() == Some(-1)
            {
                challenge["taskList"][id]["fts"] = json!(now);
            }
        }
    }
}

impl Stage<'_> {
    fn record(
        &self,
        season: &Season<'_>,
        root: &mut Value,
        pending: &Pending,
        out: &mut CrisisV1Finish,
    ) -> RuleResult {
        match self {
            Self::Permanent { group } => {
                let permanent = &mut progress::ensure_season(root, season.id)["permanent"];
                out.before = point_at(permanent);
                out.completeness_before = season.completeness(group, &permanent["rune"]) as i64;
                if out.cleared {
                    pending.record_clear(permanent, group, season.now);
                    if !pending.used_benefit {
                        runes::complete(&mut permanent["rune"], &pending.rune);
                    }
                    out.unlocked = season.refresh_unlocks(permanent, group);
                }
                out.after = point_at(permanent);
                out.completeness_after = season.completeness(group, &permanent["rune"]) as i64;
            }
            Self::Temporary { group, .. } => {
                let current = &mut progress::ensure_season(root, season.id)["temporary"];
                RuleError::reject_if(
                    current["schedule"].as_str() != pending.rotation.as_deref(),
                    "危机合约 V1 开战轮换已刷新",
                )?;
                out.before = point_at(current);
                if out.cleared {
                    pending.record_clear(current, group, season.now);
                }
                out.after = point_at(current);
            }
            Self::Training { .. } => {
                let stages = ensure_obj_child(&mut root["training"], "stage");
                let record = ensure_obj_child(stages, &pending.stage_id);
                out.before = point_at(record);
                if out.cleared {
                    record["point"] = json!(out.before.max(out.score));
                }
                out.after = point_at(record);
            }
        }
        if let Self::Temporary { map, .. } | Self::Training { map, .. } = self {
            if out.cleared {
                maps::update_rank(root, season.rules, map, out.score);
            }
        }
        Ok(())
    }
}

fn point_at(value: &Value) -> i64 {
    value["point"].as_i64().unwrap_or(-1)
}
