mod settlement;

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::report::{decrypt_battle_data, login_time_of, merge_activity_battle_stats};
use serde::{Deserialize, Serialize};

use super::super::{V1_PENDING, V2_PENDING};
use super::graph::RuneGraph;
use super::squad::{self, Squad};
use super::{
    discard_obsolete_pending, json_i64, json_str, refresh_current, CrisisTables, MapKind,
    ONE_DAY_SECONDS,
};
use crate::ext::{ext_get, ext_read, ext_remove, ext_set, ext_write};
use settlement::Settlement;

const LAST_FINISH: &[&str] = &["crisis", "v2LastFinish"];

pub struct V2BattleRequest<'a> {
    pub map_id: &'a str,
    pub rune_slots: &'a [String],
    pub squad: &'a Value,
    pub assist: &'a Value,
    pub battle_id: &'a str,
}

#[derive(Serialize, Deserialize)]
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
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
    request: V2BattleRequest<'_>,
) -> RuleResult {
    let info = tables
        .v2_info()
        .or_bad_request("危机合约 V2 赛季目录缺失")?;
    let map_id = request.map_id;
    let kind = MapKind::lookup(info, map_id).or_bad_request("危机合约 V2 地图不属于当前赛季")?;
    let stage = &info["mapStageDataMap"][map_id];
    RuleError::reject_if(
        !tables.v2_schedule.map_open(stage, now),
        "危机合约 V2 地图未开放",
    )?;

    state.try_update(|draft| {
        let season = refresh_current(draft, tables, now)?
            .or_bad_request("危机合约 V2 需要先通关主线 2-10")?;
        let login_time = check_session(draft, tables, now)?;
        let graph = RuneGraph::new(&info["mapDetailDataMap"][map_id]);
        let runes = graph.select(kind.record(&season, map_id), request.rune_slots)?;
        let squad = squad::capture(draft, request.squad, request.assist)?;
        let pending = Pending {
            battle_id: request.battle_id.to_owned(),
            season_id: json_str(info, "seasonId").to_owned(),
            map_id: map_id.to_owned(),
            ts: now,
            login_time,
            rune_slots: request.rune_slots.to_vec(),
            squad,
            assist: (!request.assist.is_null()).then(|| request.assist.clone()),
        };
        pending
            .squad()
            .check_restrictions(&runes, &tables.v2_professions)?;
        ext_write(draft, V2_PENDING, &pending)?;
        Ok(())
    })
}

fn check_session(state: &mut PlayerState, tables: &CrisisTables, now: i64) -> RuleResult<i64> {
    discard_obsolete_pending(state, tables, now)?;
    RuleError::reject_if(
        ext_get(state, V1_PENDING).is_some(),
        "已有未结束的经典危机合约战斗",
    )?;
    let login_time = login_time_of(state);
    if let Some(active) = ext_get(state, V2_PENDING) {
        RuleError::reject_if(
            json_i64(&active, "loginTime") == login_time,
            "已有未结束的危机合约 V2 战斗",
        )?;
    }
    Ok(login_time)
}

pub(in crate::game_modes::crisis) fn pending_current(
    tables: &CrisisTables,
    now: i64,
    value: &Value,
) -> bool {
    Pending::deserialize(value).is_ok_and(|pending| pending.current(tables, now))
}

impl Pending {
    fn squad(&self) -> Squad<'_> {
        Squad {
            operators: &self.squad,
            assist: self.assist.as_ref(),
        }
    }

    fn current(&self, tables: &CrisisTables, now: i64) -> bool {
        self.season_id == tables.v2_season_id()
            && self.ts <= now
            && self.ts.saturating_add(ONE_DAY_SECONDS) > now
            && tables.v2_schedule.battle_open(self.ts)
    }

    fn close(&self, state: &mut PlayerState, outcome: &CrisisV2Finish) -> RuleResult {
        ext_remove(state, V2_PENDING)?;
        ext_set(
            state,
            LAST_FINISH,
            json!({
                "battleId": self.battle_id, "loginTime": self.login_time, "outcome": outcome,
            }),
        )?;
        Ok(())
    }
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
    let active = ext_read::<Pending>(state, V2_PENDING)?;
    if let Some(outcome) = previous_finish(state, active.as_ref(), data)? {
        return Ok(outcome);
    }
    let pending = active
        .filter(|pending| pending.current(tables, now))
        .or_bad_request("危机合约 V2 战斗凭证已失效")?;
    let mut report = report(data, &pending.battle_id, pending.login_time)?;
    merge_activity_battle_stats(&mut report, battle_data);
    state.try_update(|draft| {
        let battle = Settlement::new(&pending, tables, now, &report)?;
        let outcome = battle.apply(draft, package)?;
        pending.close(draft, &outcome)?;
        Ok(outcome)
    })
}

fn previous_finish(
    state: &mut PlayerState,
    active: Option<&Pending>,
    data: &str,
) -> RuleResult<Option<CrisisV2Finish>> {
    let Some(last) = ext_get(state, LAST_FINISH) else {
        return Ok(None);
    };
    let id = json_str(&last, "battleId");
    if active.is_some_and(|pending| pending.battle_id == id)
        || report(data, id, json_i64(&last, "loginTime")).is_err()
    {
        return Ok(None);
    }
    CrisisV2Finish::deserialize(&last["outcome"])
        .map(Some)
        .map_err(|error| RuleError::internal(error.to_string()))
}

fn report(data: &str, battle_id: &str, login_time: i64) -> RuleResult<Value> {
    let report = decrypt_battle_data(data, login_time)
        .map_err(|_| RuleError::bad_request("危机合约 V2 战斗数据解密失败"))?;
    RuleError::reject_if(
        report["battleId"].as_str() != Some(battle_id),
        "危机合约 V2 战斗号不匹配",
    )?;
    RuleError::reject_if(
        !matches!(report["completeState"].as_i64(), Some(1..=3)),
        "危机合约 V2 战斗结果非法",
    )?;
    Ok(report)
}
