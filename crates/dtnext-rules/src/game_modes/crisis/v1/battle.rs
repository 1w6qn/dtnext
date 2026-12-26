mod settlement;

use std::collections::{BTreeMap, BTreeSet};

use dtnext_rules_core::prelude::*;
use dtnext_rules_core::report::login_time_of;
use serde::{Deserialize, Serialize};

use super::super::{discard_obsolete_pending, V1_PENDING, V2_PENDING};
use super::{
    catalog, json_i64, json_str, progress, CrisisTables, Season, StageKind, MAX_CLIENT,
    ONE_DAY_SECONDS,
};
use crate::ext::{ext_get, ext_write};
pub use settlement::v1_battle_finish_live;

const PENDING_V1: &str = "v1";

pub struct V1BattleRequest<'a> {
    pub stage_id: &'a str,
    pub runes: &'a [String],
    pub used_assist: bool,
    pub battle_id: &'a str,
    pub stage_type: StageKind,
    pub start_ts: Option<i64>,
}

#[derive(Debug, Clone, Default)]
pub struct CrisisBattleStart {
    pub total_risks: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CrisisV1Finish {
    pub score: i64,
    pub before: i64,
    pub after: i64,
    pub cleared: bool,
    pub ts: i64,
    pub completeness_before: i64,
    pub completeness_after: i64,
    pub unlocked: Vec<String>,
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

enum Stage<'a> {
    Permanent {
        group: &'a Value,
    },
    Temporary {
        group: &'a Value,
        rotation: &'a str,
        map: &'a str,
    },
    Training {
        runes: &'a Value,
        map: &'a str,
    },
}

pub fn v1_battle_start_live(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    request: V1BattleRequest<'_>,
) -> RuleResult<CrisisBattleStart> {
    let season = Season::enter(state, tables, now)?;
    RuleError::reject_if(
        request.start_ts.is_some_and(|ts| ts < 0),
        "危机合约 V1 开战时间非法",
    )?;
    let kind = request.stage_type;
    let stage = season.stage(request.stage_id, kind, now)?;
    let login_time = login_time_of(state);
    discard_obsolete_pending(state, tables, now)?;
    if ext_get(state, V2_PENDING).is_some_and(|p| !p.is_null())
        || ext_get(state, V1_PENDING).is_some_and(|p| !p.is_null())
    {
        return Err(RuleError::bad_request("已有未结束的危机合约战斗"));
    }

    let root = season.refresh(state, false);
    let (total_risks, used_benefit) = stage.score(&season, &root, &request)?;
    let pending = Pending {
        version: 2,
        kind: PENDING_V1.to_owned(),
        battle_id: request.battle_id.to_owned(),
        season_id: season.id.to_owned(),
        stage_id: request.stage_id.to_owned(),
        stage_kind: kind,
        rotation: stage.rotation().map(str::to_owned),
        rune: request.runes.to_vec(),
        total_risks,
        used_benefit,
        used_assist: request.used_assist,
        login_time,
        ts: now,
    };
    progress::store(state, &root)?;
    ext_write(state, V1_PENDING, &pending)?;
    Ok(CrisisBattleStart { total_risks })
}

pub(in crate::game_modes::crisis) fn pending_current(
    state: &mut PlayerState,
    tables: &CrisisTables,
    now: i64,
    value: Value,
) -> bool {
    serde_json::from_value::<Pending>(value)
        .is_ok_and(|pending| pending.current(state, tables, now))
}

impl Pending {
    fn current(&self, state: &mut PlayerState, tables: &CrisisTables, now: i64) -> bool {
        self.version == 2
            && self.kind == PENDING_V1
            && self.season_id == tables.v1_season_id()
            && self.login_time == login_time_of(state)
            && self.ts <= now
            && self.ts.saturating_add(ONE_DAY_SECONDS) > now
            && (self.stage_kind != StageKind::Temporary
                || tables
                    .v1_rules
                    .active_rotation(now)
                    .is_some_and(|r| Some(r.id.as_str()) == self.rotation.as_deref()))
    }
}

impl<'a> Season<'a> {
    fn stage(&self, id: &str, kind: StageKind, ts: i64) -> RuleResult<Stage<'a>> {
        let stage = catalog::stage(self.data, self.info, id, kind)
            .or_bad_request("危机合约 V1 关卡与类型不匹配")?;
        RuleError::reject_if(
            kind != StageKind::Training && !self.rules.battle_open(ts),
            "危机合约 V1 作战期未开放",
        )?;
        let map = json_str(stage, "mapId");
        let current = |group: &&Value| group["stageId"].as_str() == Some(id);
        match kind {
            StageKind::Permanent => {
                let group = self
                    .permanent
                    .filter(current)
                    .or_bad_request("危机合约 V1 关卡当前未开放")?;
                Ok(Stage::Permanent { group })
            }
            StageKind::Temporary => {
                let rotation = self
                    .rules
                    .rotation_at(ts)
                    .or_bad_request("危机合约 V1 没有开放的轮换关")?;
                let group = catalog::rotation_group(self.info, &rotation.id)
                    .filter(current)
                    .or_bad_request("危机合约 V1 关卡当前未开放")?;
                Ok(Stage::Temporary {
                    group,
                    rotation: &rotation.id,
                    map,
                })
            }
            StageKind::Training => {
                RuleError::reject_if(
                    !self.training_at(ts).contains(&id),
                    "危机合约 V1 训练关当前未开放",
                )?;
                Ok(Stage::Training {
                    runes: &self.data["trainingInfo"]["runeInfo"][id],
                    map,
                })
            }
        }
    }
}

impl Stage<'_> {
    fn rotation(&self) -> Option<&str> {
        match self {
            Self::Temporary { rotation, .. } => Some(rotation),
            _ => None,
        }
    }

    fn runes(&self) -> BTreeMap<&str, &Value> {
        match self {
            Self::Permanent { group } | Self::Temporary { group, .. } => {
                catalog::runes(group).collect()
            }
            Self::Training { runes, .. } => runes
                .array_items()
                .filter_map(|rune| Some((rune.as_str()?, rune)))
                .collect(),
        }
    }

    fn score(
        &self,
        season: &Season<'_>,
        root: &Value,
        request: &V1BattleRequest<'_>,
    ) -> RuleResult<(i64, bool)> {
        let runes = self.runes();
        let definitions = &season.data["stageRune"][request.stage_id];
        let mut selected = BTreeSet::new();
        let mut mutex = BTreeSet::new();
        let mut score = 0;
        let mut used_benefit = false;
        for id in request.runes {
            let rune = runes
                .get(id.as_str())
                .filter(|_| selected.insert(id))
                .or_bad_request("危机合约 V1 合约重复或不属于当前关卡")?;
            let definition = &definitions[id];
            let key = json_str(definition, "mutexGroupKey");
            RuleError::reject_if(
                !key.is_empty() && !mutex.insert(key),
                "危机合约 V1 选择了互斥合约",
            )?;
            let points = json_i64(definition, "points");
            match self {
                Self::Permanent { .. } => {
                    let saved = &root["season"][season.id]["permanent"]["rune"][id];
                    RuleError::reject_if(
                        !season.can_select(rune, saved),
                        "危机合约 V1 合约尚未解锁",
                    )?;
                }
                Self::Temporary { map, .. } | Self::Training { map, .. } => {
                    let confirmed = json_i64(&root["map"][*map], "confirmed").clamp(0, 3);
                    RuleError::reject_if(
                        points > confirmed,
                        "危机合约 V1 合约超过当前地图开放等级",
                    )?;
                }
            }
            used_benefit |= points == 0;
            score += points;
            RuleError::reject_if(score > MAX_CLIENT, "危机合约 V1 总风险溢出")?;
        }
        Ok((if used_benefit { 0 } else { score }, used_benefit))
    }
}
