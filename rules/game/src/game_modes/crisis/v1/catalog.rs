mod validation;

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use dtnext_rules_core::prelude::*;
use serde::Deserialize;

use super::{json_str, StageKind};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::game_modes::crisis) struct Rules {
    pub start_ts: i64,
    pub battle_end_ts: Option<i64>,
    pub reward_end_ts: Option<i64>,
    pub permanent_shop_season_id: Option<String>,
    pub rotations: Vec<Rotation>,
    pub training: Vec<TrainingPeriod>,
    pub ranks: BTreeMap<i64, Rank>,
    pub rune_unlocks: BTreeMap<String, Unlock>,
    classic_missions: Option<ClassicMissions>,
}

impl Default for Rules {
    fn default() -> Self {
        let ranks = [(1, 0, 20), (2, 2, 30), (3, 4, 50)]
            .into_iter()
            .map(|(level, unlock_point, bounty)| {
                let mut rewards = vec![RewardBundle::new(
                    "CRISIS_SHOP_COIN",
                    bounty,
                    "CRS_SHOP_COIN",
                )];
                if level == 3 {
                    rewards.push(RewardBundle::new("randomMaterial_1", 5, "VOUCHER_MGACHA"));
                }
                (
                    level,
                    Rank {
                        unlock_point,
                        rewards,
                    },
                )
            })
            .collect();
        Self {
            start_ts: 0,
            battle_end_ts: None,
            reward_end_ts: None,
            permanent_shop_season_id: None,
            rotations: Vec::new(),
            training: Vec::new(),
            ranks,
            rune_unlocks: BTreeMap::new(),
            classic_missions: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::game_modes::crisis) struct Rotation {
    pub id: String,
    pub start_ts: i64,
    pub end_ts: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::game_modes::crisis) struct TrainingPeriod {
    pub stages: Vec<String>,
    pub start_ts: i64,
    pub end_ts: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::game_modes::crisis) struct Rank {
    pub unlock_point: i64,
    #[serde(default)]
    pub rewards: Vec<RewardBundle>,
}

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::game_modes::crisis) struct Unlock {
    pub completed: usize,
    pub cost: i64,
    #[serde(default)]
    pub start_ts: i64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ClassicMissions {
    unlock_time: i64,
    runes: [Vec<String>; 8],
}

impl ClassicMissions {
    // 经典赛季常驻任务共用黄铁、起源两份完整目录核实的档位和奖励。
    fn expand(self, group: &mut Value) -> anyhow::Result<()> {
        ensure!(
            self.unlock_time > 0
                && group["stagePointLevelInfo"].as_object().is_some_and(Map::is_empty)
                && group["stageChallengeInfo"].as_array().is_some_and(Vec::is_empty),
            "危机合约 V1 常驻任务排期非法或重复定义"
        );
        let mut points = Map::new();
        for level in 1..=18 {
            let bounty = [160, 120, 80, 60, 40, 20][(level - 1) / 3];
            points.insert(level.to_string(), json!({
                "pointCount": level, "shopCoin": bounty,
                "runeCoin": i64::from(matches!(level, 4 | 8)),
                "itemReward": null, "descrption": "",
            }));
        }
        let second_week = crate::reset::latest_game_day_start(self.unlock_time)
            .checked_add(7 * super::ONE_DAY_SECONDS).context("危机合约 V1 次周时间溢出")?;
        let stage = json_str(group, "stageId");
        let tasks = self.runes.into_iter().enumerate().map(|(slot, runes)| json!({
            "challengeId": format!("normalTask_{}", slot + 1), "slotIndex": slot,
            "shopCoin": 100, "runeCoin": 0, "itemReward": null, "descrption": "",
            "ableToUseBenefit": false, "stageId": stage, "runes": runes,
            "unlockTime": if slot < 6 { self.unlock_time } else { second_week },
        })).collect();
        group["stagePointLevelInfo"] = Value::Object(points);
        group["stageChallengeInfo"] = Value::Array(tasks);
        Ok(())
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Reward {
    pub shop_coin: i64,
    pub rune_coin: i64,
    pub item_reward: Option<RewardBundle>,
}

pub(super) fn permanent(season: &Value) -> Option<&Value> {
    season["permStageGroup"].array_items().next()
}

pub(super) fn rotation_group<'a>(season: &'a Value, id: &str) -> Option<&'a Value> {
    season["tempStageGroup"]
        .array_items()
        .find(|group| json_str(group, "runeGroupId") == id)
}

pub(super) fn runes(group: &Value) -> impl Iterator<Item = (&str, &Value)> {
    group["runeList"].array_items().filter_map(|rune| {
        let id = rune.as_str().or_else(|| rune["runeId"].as_str())?;
        Some((id, rune))
    })
}

pub(super) fn stage<'a>(
    data: &'a Value,
    season: &'a Value,
    id: &str,
    kind: StageKind,
) -> Option<&'a Value> {
    let stage = match kind {
        StageKind::Training => &data["trainingInfo"]["stages"][id],
        _ => &season["stages"][id],
    };
    let expected = match kind {
        StageKind::Permanent => "PERMANENT",
        StageKind::Temporary => "TEMPORARY",
        StageKind::Training => "TRAINING",
    };
    (stage["stageId"].as_str() == Some(id)
        && !json_str(stage, "mapId").is_empty()
        && (stage["type"].as_str() == Some(expected)
            || stage["type"].as_i64() == Some(kind as i64)))
    .then_some(stage)
}

pub(super) fn point_entries(group: &Value) -> impl Iterator<Item = (&str, &Value)> {
    group["stagePointLevelInfo"]
        .object_entries()
        .map(|(key, value)| (key.as_str(), value))
}

pub(super) fn tasks(group: &Value) -> impl Iterator<Item = &Value> {
    group["stageChallengeInfo"].array_items()
}

impl Rules {
    pub(in crate::game_modes::crisis) fn attach_training(
        document: &mut Value,
        training: &Value,
    ) -> anyhow::Result<()> {
        let source = training.get("data").unwrap_or(training);
        let stages = source["trainingInfo"]["stages"]
            .as_object()
            .context("危机合约 V1 缺少训练关目录")?;
        let runes = source["trainingInfo"]["runeInfo"]
            .as_object()
            .context("危机合约 V1 缺少训练选约目录")?;
        let info = source["runeInfoList"]
            .as_object()
            .context("危机合约 V1 缺少训练合约展示目录")?;
        let definitions = source["stageRune"]
            .as_object()
            .context("危机合约 V1 缺少训练合约定义")?;
        let data = document
            .get_mut("data")
            .filter(|value| value.is_object())
            .context("缺少危机合约 V1 data")?;
        for key in ["trainingInfo", "runeInfoList", "stageRune"] {
            ensure!(
                data[key].is_null() || data[key].is_object(),
                "危机合约 V1 {key} 形状非法"
            );
        }
        for key in ["stages", "runeInfo"] {
            ensure!(
                data["trainingInfo"][key].is_null() || data["trainingInfo"][key].is_object(),
                "危机合约 V1 训练 {key} 形状非法"
            );
        }
        for (id, stage) in stages {
            ensure!(
                data["trainingInfo"]["stages"].get(id).is_none()
                    && data["stageRune"].get(id).is_none(),
                "危机合约 V1 训练关重复：{id}"
            );
            data["trainingInfo"]["stages"][id] = stage.clone();
            data["trainingInfo"]["runeInfo"][id] =
                runes.get(id).context("危机合约 V1 训练选约缺失")?.clone();
            data["runeInfoList"][id] = info
                .get(id)
                .context("危机合约 V1 训练合约展示缺失")?
                .clone();
            data["stageRune"][id] = definitions
                .get(id)
                .context("危机合约 V1 训练合约定义缺失")?
                .clone();
        }
        Ok(())
    }

    pub(in crate::game_modes::crisis) fn load(document: &mut Value) -> anyhow::Result<Self> {
        let mut rules = match document.get("serverRules") {
            Some(raw) => Self::deserialize(raw).context("危机合约 V1 serverRules")?,
            None => Self::default(),
        };
        let data = document.get_mut("data").context("缺少危机合约 V1 data")?;
        rules.prepare(data)?;
        rules.validate(data, &data["seasonInfo"][0])?;
        if let Some(document) = document.as_object_mut() {
            document.remove("playerDataDelta");
        }
        Ok(rules)
    }

    fn prepare(&mut self, data: &mut Value) -> anyhow::Result<()> {
        let seasons = data
            .get_mut("seasonInfo")
            .and_then(Value::as_array_mut)
            .context("缺少危机合约 V1 seasonInfo")?;
        ensure!(seasons.len() <= 1, "危机合约 V1 目录最多包含一个赛季");
        if let Some(season) = seasons.first_mut() {
            ensure!(
                self.permanent_shop_season_id.is_none(),
                "危机合约 V1 有赛季时常设商店沿用赛季目录"
            );
            ensure!(
                !json_str(season, "seasonId").is_empty(),
                "危机合约 V1 赛季 ID 为空"
            );
            if season["permStageGroup"].is_object() {
                season["permStageGroup"] = json!([std::mem::take(&mut season["permStageGroup"])]);
            }
            if let Some(missions) = self.classic_missions.take() {
                let group = season["permStageGroup"].get_mut(0).context("危机合约 V1 缺少常驻任务关卡")?;
                missions.expand(group)?;
            }
            if let Some(runes) = season["permStageGroup"]
                .get_mut(0)
                .and_then(|group| group.get_mut("runeList"))
                .and_then(Value::as_array_mut)
            {
                for rune in runes {
                    if let Some(rule) = self.rune_unlocks.get(json_str(rune, "runeId")) {
                        rune["unlockPercent"] = json!(rule.completed);
                    }
                }
            }
        } else {
            ensure!(self.classic_missions.is_none(), "危机合约 V1 常驻任务缺少赛季");
            ensure!(
                data["trainingInfo"]["stages"]
                    .as_object()
                    .is_some_and(|stages| !stages.is_empty()),
                "危机合约 V1 无赛季目录缺少训练关"
            );
            ensure!(
                self.start_ts == 0 && self.battle_end_ts.is_none() && self.reward_end_ts.is_none(),
                "危机合约 V1 无赛季目录不能设赛季时间"
            );
        }
        Ok(())
    }
}
