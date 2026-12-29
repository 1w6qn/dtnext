use std::collections::{BTreeMap, BTreeSet};

use dtnext_rules_core::prelude::*;

use super::catalog::{self, Unlock};
use super::{ensure_obj_child, json_i64, json_str, progress, settle_medals, CrisisTables, Season};

const UNLOCK: i64 = 1;
const COMPLETE: i64 = 2;

pub fn v1_unlock_rune_live(
    state: &mut PlayerState,
    package: Option<&Package>,
    tables: &CrisisTables,
    now: i64,
    requested: &str,
    stage_id: Option<&str>,
    rune_ids: &[String],
) -> RuleResult {
    let season = Season::enter(state, tables, now)?;
    season.check_id(requested)?;
    RuleError::reject_if(
        !season.rules.battle_open(now) || rune_ids.is_empty(),
        "危机合约 V1 合约解锁未开放或列表为空",
    )?;
    let group = season
        .permanent
        .filter(|group| stage_id.is_none_or(|id| group["stageId"].as_str() == Some(id)))
        .or_bad_request("危机合约 V1 常驻关卡非法")?;

    let mut root = season.refresh(state, false);
    let saved = &mut root["season"][season.id];
    let cost = season.unlock_selected(&mut saved["permanent"], group, rune_ids)?;
    let balance = json_i64(saved, "coin");
    RuleError::reject_if(balance < cost, "危机合约 V1 行动协议不足")?;
    saved["coin"] = json!(balance - cost);
    progress::store(state, &root)?;
    settle_medals(state, package, now, season.id)
}

impl Season<'_> {
    fn unlock_rule(&self, rune: &Value) -> Option<Unlock> {
        let id = json_str(rune, "runeId");
        if let Some(policy) = self.rules.rune_unlocks.get(id) {
            return Some(*policy);
        }
        let stage = json_str(self.permanent?, "stageId");
        let risk = json_i64(&self.data["stageRune"][stage][id], "points");
        let completed = usize::try_from(rune["unlockPercent"].as_i64()?).ok()?;
        let cost = if risk == 3 { self.level_three_cost? } else { 0 };
        Some(Unlock {
            completed,
            cost,
            start_ts: 0,
        })
    }

    fn available(&self, rune: &Value) -> bool {
        self.unlock_rule(rune)
            .is_none_or(|rule| self.now >= rule.start_ts)
    }

    pub(super) fn can_select(&self, rune: &Value, saved: &Value) -> bool {
        self.available(rune) && rune_mask(saved) & UNLOCK != 0
    }

    pub(super) fn client_data(&self) -> Value {
        let mut projection = self.data.clone();
        if let Some(runes) = projection["seasonInfo"]
            .get_mut(0)
            .and_then(|season| season.get_mut("permStageGroup"))
            .and_then(|groups| groups.get_mut(0))
            .and_then(|group| group.get_mut("runeList"))
            .and_then(Value::as_array_mut)
        {
            runes.retain(|rune| self.available(rune));
        }
        projection
    }

    pub(super) fn completeness(&self, group: &Value, saved: &Value) -> usize {
        catalog::runes(group)
            .filter(|(id, rune)| self.available(rune) && rune_mask(&saved[*id]) & COMPLETE != 0)
            .count()
    }

    pub(super) fn refresh_unlocks(&self, permanent: &mut Value, group: &Value) -> Vec<String> {
        let saved = ensure_obj_child(permanent, "rune");
        let completed = self.completeness(group, saved);
        let saved = saved.as_object_mut().expect("rune");
        let mut unlocked = Vec::new();
        for (id, rune) in catalog::runes(group) {
            let rule = self.unlock_rule(rune);
            if rule.is_some_and(|rule| self.now < rule.start_ts) {
                continue;
            }
            let value = saved.entry(id.to_owned()).or_insert_with(|| json!(0));
            let mask = rune_mask(value);
            if mask & UNLOCK == 0
                && rule.is_some_and(|rule| rule.cost == 0 && completed >= rule.completed)
            {
                *value = json!(mask | UNLOCK);
                unlocked.push(id.to_owned());
            }
        }
        unlocked
    }

    fn unlock_selected(
        &self,
        permanent: &mut Value,
        group: &Value,
        ids: &[String],
    ) -> RuleResult<i64> {
        let saved = &mut permanent["rune"];
        let completed = self.completeness(group, saved);
        let runes: BTreeMap<_, _> = catalog::runes(group).collect();
        let mut unique = BTreeSet::new();
        let mut cost = 0;
        for id in ids {
            RuleError::reject_if(!unique.insert(id), "危机合约 V1 解锁列表包含重复合约")?;
            let rune = runes
                .get(id.as_str())
                .or_bad_request("危机合约 V1 合约不在当前开放列表")?;
            let rule = self.unlock_rule(rune);
            RuleError::reject_if(
                rule.is_some_and(|rule| self.now < rule.start_ts),
                "危机合约 V1 合约不在当前开放列表",
            )?;
            let mask = rune_mask(&saved[id]);
            if mask & UNLOCK == 0 {
                let rule = rule
                    .filter(|rule| completed >= rule.completed)
                    .or_bad_request("危机合约 V1 合约未达到解锁条件")?;
                cost += rule.cost;
                saved[id] = json!(mask | UNLOCK);
            }
        }
        Ok(cost)
    }
}

pub(super) fn complete(saved: &mut Value, selected: &[String]) {
    for id in selected {
        saved[id] = json!(rune_mask(&saved[id]) | UNLOCK | COMPLETE);
    }
}

fn rune_mask(value: &Value) -> i64 {
    value
        .as_i64()
        .filter(|mask| (0..=3).contains(mask))
        .unwrap_or(0)
}
