use super::*;
use anyhow::{ensure, Context};
use serde::Deserialize;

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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(in crate::game_modes::crisis) struct Unlock {
    pub completed: usize,
    pub cost: i64,
    #[serde(default)]
    pub start_ts: i64,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Reward {
    pub shop_coin: i64,
    pub rune_coin: i64,
    pub item_reward: Option<RewardBundle>,
}

pub(super) fn groups<'a>(season: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    season[key].as_array().into_iter().flatten()
}

pub(super) fn permanent(season: &Value) -> Option<&Value> {
    groups(season, "permStageGroup").next()
}

pub(super) fn rotation_group<'a>(season: &'a Value, id: &str) -> Option<&'a Value> {
    groups(season, "tempStageGroup").find(|group| json_str(group, "runeGroupId") == id)
}

pub(super) fn group_runes(group: &Value) -> impl Iterator<Item = &str> {
    groups(group, "runeList").filter_map(|rune| rune.as_str().or_else(|| rune["runeId"].as_str()))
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
        .as_object()
        .into_iter()
        .flatten()
        .map(|(key, value)| (key.as_str(), value))
}

pub(super) fn tasks(group: &Value) -> impl Iterator<Item = &Value> {
    groups(group, "stageChallengeInfo")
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
        let rules = match document.get("serverRules") {
            Some(raw) => {
                serde_json::from_value::<Self>(raw.clone()).context("危机合约 V1 serverRules")?
            }
            None => Self::default(),
        };
        let data = document.get_mut("data").context("缺少危机合约 V1 data")?;
        let seasons = data
            .get_mut("seasonInfo")
            .and_then(Value::as_array_mut)
            .context("缺少危机合约 V1 seasonInfo")?;
        ensure!(seasons.len() <= 1, "危机合约 V1 目录最多包含一个赛季");
        if let Some(season) = seasons.first_mut() {
            ensure!(
                rules.permanent_shop_season_id.is_none(),
                "危机合约 V1 有赛季时常设商店沿用赛季目录"
            );
            ensure!(
                !json_str(season, "seasonId").is_empty(),
                "危机合约 V1 赛季 ID 为空"
            );
            if season["permStageGroup"].is_object() {
                season["permStageGroup"] = json!([std::mem::take(&mut season["permStageGroup"])]);
            }
            if let Some(runes) = season["permStageGroup"]
                .get_mut(0)
                .and_then(|group| group.get_mut("runeList"))
                .and_then(Value::as_array_mut)
            {
                for rune in runes {
                    if let Some(rule) = rules.rune_unlocks.get(json_str(rune, "runeId")) {
                        rune["unlockPercent"] = json!(rule.completed);
                    }
                }
            }
        } else {
            ensure!(
                data["trainingInfo"]["stages"]
                    .as_object()
                    .is_some_and(|stages| !stages.is_empty()),
                "危机合约 V1 无赛季目录缺少训练关"
            );
            ensure!(
                rules.start_ts == 0
                    && rules.battle_end_ts.is_none()
                    && rules.reward_end_ts.is_none(),
                "危机合约 V1 无赛季目录不能设赛季时间"
            );
        }
        let season = &data["seasonInfo"][0];
        rules.validate(data, season)?;
        if let Some(document) = document.as_object_mut() {
            document.remove("playerDataDelta");
        }
        Ok(rules)
    }

    fn validate(&self, data: &Value, season: &Value) -> anyhow::Result<()> {
        ensure!(
            self.start_ts >= 0
                && self.battle_end_ts.is_none_or(|end| end > self.start_ts)
                && self
                    .reward_end_ts
                    .is_none_or(|end| self.battle_end_ts.is_some_and(|battle| end >= battle)),
            "危机合约 V1 赛季时间窗非法"
        );
        ensure!(
            groups(season, "permStageGroup").count() <= 1,
            "危机合约 V1 有多份常驻配置"
        );
        if let Some(group) = permanent(season) {
            Self::validate_group(data, season, group, StageKind::Permanent)?;
        }
        let mut rotation_ids = BTreeSet::new();
        let mut previous_end = self.start_ts;
        for rotation in &self.rotations {
            ensure!(
                !rotation.id.is_empty()
                    && rotation_ids.insert(rotation.id.as_str())
                    && previous_end <= rotation.start_ts
                    && rotation.start_ts < rotation.end_ts
                    && self.battle_end_ts.is_none_or(|end| rotation.end_ts <= end),
                "危机合约 V1 轮换时间或 ID 非法"
            );
            let group =
                rotation_group(season, &rotation.id).context("危机合约 V1 缺少轮换合约组")?;
            Self::validate_group(data, season, group, StageKind::Temporary)?;
            previous_end = rotation.end_ts;
        }
        let mut previous_end = 0;
        for period in &self.training {
            ensure!(
                period.start_ts >= previous_end
                    && period.start_ts < period.end_ts
                    && !period.stages.is_empty()
                    && period.stages.iter().collect::<BTreeSet<_>>().len() == period.stages.len(),
                "危机合约 V1 训练时间或关卡列表非法"
            );
            for id in &period.stages {
                Self::validate_training(data, season, id)?;
            }
            previous_end = period.end_ts;
        }
        for id in groups(season, "trainStageGroup") {
            Self::validate_training(
                data,
                season,
                id.as_str().context("危机合约 V1 训练关 ID 非法")?,
            )?;
        }
        for id in data["trainingInfo"]["stages"]
            .as_object()
            .into_iter()
            .flat_map(|stages| stages.keys())
        {
            Self::validate_training(data, season, id)?;
        }
        for ((expected, (&rank, rule)), previous) in (1..)
            .zip(&self.ranks)
            .zip(std::iter::once(-1).chain(self.ranks.values().map(|rank| rank.unlock_point)))
        {
            ensure!(
                rank == expected
                    && rank <= 3
                    && rule.unlock_point > previous
                    && rule.unlock_point <= i64::from(i32::MAX)
                    && rule.rewards.iter().all(valid_item),
                "危机合约 V1 地图等级奖励非法"
            );
        }
        for (id, unlock) in &self.rune_unlocks {
            let group = permanent(season).context("危机合约 V1 解锁目录缺少常驻合约组")?;
            ensure!(
                group_runes(group).any(|rune| rune == id)
                    && unlock.completed <= group_runes(group).count()
                    && (0..=i64::from(i32::MAX)).contains(&unlock.cost)
                    && unlock.start_ts >= 0,
                "危机合约 V1 解锁定义非法：{id}"
            );
        }
        Ok(())
    }

    fn validate_training(data: &Value, season: &Value, id: &str) -> anyhow::Result<()> {
        stage(data, season, id, StageKind::Training).context("危机合约 V1 训练关定义非法")?;
        let runes = data["trainingInfo"]["runeInfo"][id]
            .as_array()
            .context("危机合约 V1 缺少训练合约组")?;
        Self::validate_runes(
            data,
            id,
            runes.iter().map(|v| v.as_str().unwrap_or_default()),
        )
    }

    fn validate_group(
        data: &Value,
        season: &Value,
        group: &Value,
        kind: StageKind,
    ) -> anyhow::Result<()> {
        let id = json_str(group, "stageId");
        stage(data, season, id, kind).context("危机合约 V1 关卡定义非法")?;
        ensure!(group["runeList"].is_array(), "危机合约 V1 缺少合约列表");
        if kind == StageKind::Permanent {
            ensure!(
                groups(group, "runeList").all(|rune| rune["runeId"].is_string()
                    && rune["unlockPercent"]
                        .as_i64()
                        .is_some_and(|count| count >= 0)),
                "危机合约 V1 常驻合约解锁表非法"
            );
        } else {
            ensure!(
                groups(group, "runeList").all(Value::is_string),
                "危机合约 V1 轮换选约列表非法"
            );
        }
        Self::validate_runes(data, id, group_runes(group))?;
        ensure!(
            group["stagePointLevelInfo"].is_object() && group["stageChallengeInfo"].is_array(),
            "危机合约 V1 奖励定义形状非法"
        );
        for (key, entry) in point_entries(group) {
            let point = key.parse::<i32>().context("危机合约 V1 积分档 ID 非法")?;
            ensure!(
                point >= 0
                    && key == point.to_string()
                    && entry["pointCount"].as_i64() == Some(i64::from(point)),
                "危机合约 V1 积分档与门槛不一致"
            );
            validate_reward(entry)?;
        }
        let mut task_ids = BTreeSet::new();
        for task in tasks(group) {
            let task_id = json_str(task, "challengeId");
            let required = task["runes"]
                .as_array()
                .context("危机合约 V1 缺少挑战组合")?;
            ensure!(
                !task_id.is_empty()
                    && task_ids.insert(task_id)
                    && task["stageId"].as_str() == Some(id)
                    && !required.is_empty()
                    && required.iter().all(|v| v
                        .as_str()
                        .is_some_and(|rune| group_runes(group).any(|allowed| allowed == rune)))
                    && task["unlockTime"].as_i64().is_some_and(|time| time >= 0),
                "危机合约 V1 挑战定义非法：{task_id}"
            );
            Self::validate_runes(
                data,
                id,
                required.iter().map(|v| v.as_str().unwrap_or_default()),
            )?;
            validate_reward(task)?;
        }
        Ok(())
    }

    fn validate_runes<'a>(
        data: &Value,
        stage: &str,
        runes: impl Iterator<Item = &'a str>,
    ) -> anyhow::Result<()> {
        let defs = data["stageRune"][stage]
            .as_object()
            .context("危机合约 V1 缺少合约定义")?;
        let mut seen = BTreeSet::new();
        for id in runes {
            let rune = defs.get(id).context("危机合约 V1 找不到合约定义")?;
            ensure!(
                !id.is_empty()
                    && seen.insert(id)
                    && json_str(rune, "id") == id
                    && rune["points"]
                        .as_i64()
                        .is_some_and(|points| (0..=i64::from(i32::MAX)).contains(&points)),
                "危机合约 V1 合约定义非法：{id}"
            );
        }
        Ok(())
    }

    pub(super) fn rotation_at(&self, now: i64) -> Option<&Rotation> {
        self.rotations
            .iter()
            .find(|r| r.start_ts <= now && now < r.end_ts)
    }

    pub(super) fn training_at<'a>(
        &'a self,
        data: &'a Value,
        season: &'a Value,
        now: i64,
    ) -> Vec<&'a str> {
        if self.training.is_empty() {
            let schedule: Vec<_> = groups(season, "trainStageGroup")
                .filter_map(Value::as_str)
                .collect();
            if !schedule.is_empty() && self.battle_open(now) {
                return schedule;
            }
            if let Some(stages) = data["trainingInfo"]["stages"]
                .as_object()
                .filter(|stages| !stages.is_empty())
            {
                let day = crate::reset::latest_game_day_start(now).div_euclid(ONE_DAY_SECONDS);
                let index = day.rem_euclid(stages.len() as i64) as usize;
                return stages
                    .keys()
                    .nth(index)
                    .map(String::as_str)
                    .into_iter()
                    .collect();
            }
            return Vec::new();
        }
        self.training
            .iter()
            .find(|r| r.start_ts <= now && now < r.end_ts)
            .map(|r| r.stages.iter().map(String::as_str).collect())
            .unwrap_or_default()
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

fn valid_item(item: &RewardBundle) -> bool {
    !item.id.is_empty()
        && !item.item_type.is_empty()
        && (1..=i64::from(i32::MAX)).contains(&item.count)
}

fn validate_reward(entry: &Value) -> anyhow::Result<()> {
    let reward: Reward =
        serde_json::from_value(entry.clone()).context("危机合约 V1 奖励形状非法")?;
    ensure!(
        (0..=i64::from(i32::MAX)).contains(&reward.shop_coin)
            && (0..=i64::from(i32::MAX)).contains(&reward.rune_coin)
            && reward.item_reward.as_ref().is_none_or(valid_item),
        "危机合约 V1 奖励数值非法"
    );
    Ok(())
}
