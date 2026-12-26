use std::collections::BTreeSet;

use anyhow::{ensure, Context};
use dtnext_rules_core::prelude::*;
use serde::Deserialize;

use super::super::MAX_CLIENT;
use super::{
    json_str, permanent, point_entries, rotation_group, runes, stage, tasks, Reward, Rules,
    StageKind,
};

impl Rules {
    pub(super) fn validate(&self, data: &Value, season: &Value) -> anyhow::Result<()> {
        ensure!(
            self.start_ts >= 0
                && self.battle_end_ts.is_none_or(|end| end > self.start_ts)
                && self
                    .reward_end_ts
                    .is_none_or(|end| self.battle_end_ts.is_some_and(|battle| end >= battle)),
            "危机合约 V1 赛季时间窗非法"
        );
        ensure!(
            season["permStageGroup"].array_items().len() <= 1,
            "危机合约 V1 有多份常驻配置"
        );
        let permanent_runes = permanent(season)
            .map(|group| validate_group(data, season, group, StageKind::Permanent))
            .transpose()?;
        self.validate_rotations(data, season)?;
        self.validate_training_schedule(data, season)?;
        self.validate_ranks()?;
        for (id, unlock) in &self.rune_unlocks {
            let allowed = permanent_runes
                .as_ref()
                .context("危机合约 V1 解锁目录缺少常驻合约组")?;
            ensure!(
                allowed.contains(id.as_str())
                    && unlock.completed <= allowed.len()
                    && (0..=MAX_CLIENT).contains(&unlock.cost)
                    && unlock.start_ts >= 0,
                "危机合约 V1 解锁定义非法：{id}"
            );
        }
        Ok(())
    }

    fn validate_rotations(&self, data: &Value, season: &Value) -> anyhow::Result<()> {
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
            validate_group(data, season, group, StageKind::Temporary)?;
            previous_end = rotation.end_ts;
        }
        Ok(())
    }

    fn validate_training_schedule(&self, data: &Value, season: &Value) -> anyhow::Result<()> {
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
                validate_training(data, season, id)?;
            }
            previous_end = period.end_ts;
        }
        for id in season["trainStageGroup"].array_items() {
            validate_training(
                data,
                season,
                id.as_str().context("危机合约 V1 训练关 ID 非法")?,
            )?;
        }
        for (id, _) in data["trainingInfo"]["stages"].object_entries() {
            validate_training(data, season, id)?;
        }
        Ok(())
    }

    fn validate_ranks(&self) -> anyhow::Result<()> {
        let mut previous = -1;
        for (expected, (&rank, rule)) in (1..).zip(&self.ranks) {
            ensure!(
                rank == expected
                    && rank <= 3
                    && rule.unlock_point > previous
                    && rule.unlock_point <= MAX_CLIENT
                    && rule.rewards.iter().all(valid_item),
                "危机合约 V1 地图等级奖励非法"
            );
            previous = rule.unlock_point;
        }
        Ok(())
    }
}

fn validate_training(data: &Value, season: &Value, id: &str) -> anyhow::Result<()> {
    stage(data, season, id, StageKind::Training).context("危机合约 V1 训练关定义非法")?;
    let runes = data["trainingInfo"]["runeInfo"][id]
        .as_array()
        .context("危机合约 V1 缺少训练合约组")?;
    validate_runes(data, id, runes.iter().map(|v| v.str_or_empty()))?;
    Ok(())
}

fn validate_group<'a>(
    data: &Value,
    season: &Value,
    group: &'a Value,
    kind: StageKind,
) -> anyhow::Result<BTreeSet<&'a str>> {
    let id = json_str(group, "stageId");
    stage(data, season, id, kind).context("危机合约 V1 关卡定义非法")?;
    ensure!(group["runeList"].is_array(), "危机合约 V1 缺少合约列表");
    if kind == StageKind::Permanent {
        ensure!(
            group["runeList"]
                .array_items()
                .all(|rune| rune["runeId"].is_string()
                    && rune["unlockPercent"]
                        .as_i64()
                        .is_some_and(|count| count >= 0)),
            "危机合约 V1 常驻合约解锁表非法"
        );
    } else {
        ensure!(
            group["runeList"].array_items().all(Value::is_string),
            "危机合约 V1 轮换选约列表非法"
        );
    }
    let allowed = validate_runes(data, id, runes(group).map(|(id, _)| id))?;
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
    validate_tasks(group, id, &allowed)?;
    Ok(allowed)
}

fn validate_tasks(group: &Value, id: &str, allowed: &BTreeSet<&str>) -> anyhow::Result<()> {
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
                && required
                    .iter()
                    .all(|v| v.as_str().is_some_and(|rune| allowed.contains(rune)))
                && task["unlockTime"].as_i64().is_some_and(|time| time >= 0),
            "危机合约 V1 挑战定义非法：{task_id}"
        );
        let mut selected = BTreeSet::new();
        for rune in required {
            let id = rune.str_or_empty();
            ensure!(selected.insert(id), "危机合约 V1 合约定义非法：{id}");
        }
        validate_reward(task)?;
    }
    Ok(())
}

fn validate_runes<'a>(
    data: &Value,
    stage: &str,
    runes: impl Iterator<Item = &'a str>,
) -> anyhow::Result<BTreeSet<&'a str>> {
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
                    .is_some_and(|points| (0..=MAX_CLIENT).contains(&points)),
            "危机合约 V1 合约定义非法：{id}"
        );
    }
    Ok(seen)
}

fn valid_item(item: &RewardBundle) -> bool {
    !item.id.is_empty() && !item.item_type.is_empty() && (1..=MAX_CLIENT).contains(&item.count)
}

fn validate_reward(entry: &Value) -> anyhow::Result<()> {
    let reward = Reward::deserialize(entry).context("危机合约 V1 奖励形状非法")?;
    ensure!(
        (0..=MAX_CLIENT).contains(&reward.shop_coin)
            && (0..=MAX_CLIENT).contains(&reward.rune_coin)
            && reward.item_reward.as_ref().is_none_or(valid_item),
        "危机合约 V1 奖励数值非法"
    );
    Ok(())
}
