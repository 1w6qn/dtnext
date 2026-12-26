use std::collections::{BTreeMap, BTreeSet};

use dtnext_rules_core::prelude::*;

use super::{
    ensure_obj_child, json_i64, json_str, CRISIS_V2_STATE_READY, RUNE_FINISHED, RUNE_UNLOCKED,
};

pub(super) struct RuneGraph<'a> {
    pub detail: &'a Value,
    nodes: &'a Value,
    runes: &'a Value,
    extra: &'a Value,
}

#[derive(Default)]
pub(super) struct Score<'a> {
    pub current: [i64; 6],
    pub rune_ids: Vec<String>,
    pub packs: BTreeSet<&'a str>,
}

impl<'a> RuneGraph<'a> {
    pub fn new(detail: &'a Value) -> Self {
        Self {
            detail,
            nodes: &detail["nodeDataMap"],
            runes: &detail["runeDataMap"],
            extra: &detail["dailyRuneUnlcokDataMap"],
        }
    }

    pub fn select(&self, record: &Value, slots: &[String]) -> RuleResult<Vec<&'a Value>> {
        let nodes = self
            .nodes
            .as_object()
            .or_internal("危机合约 V2 指标目录缺失")?;
        let mut selected = BTreeSet::new();
        let mut groups = BTreeSet::new();
        let mut runes = Vec::with_capacity(slots.len());
        for slot in slots {
            RuleError::reject_if(!selected.insert(slot.as_str()), "危机合约 V2 指标重复")?;
            let node = nodes
                .get(slot)
                .or_bad_request("危机合约 V2 指标不属于本地图")?;
            RuleError::reject_if(
                json_str(node, "nodeType") != "NORMAL",
                "危机合约 V2 节点不可选",
            )?;
            let id = json_str(node, "runeId");
            let rune = self
                .runes
                .get(id)
                .filter(|_| !id.is_empty())
                .or_bad_request("危机合约 V2 指标定义缺失")?;
            let group = json_str(node, "mutualExclusionGroup");
            RuleError::reject_if(
                !group.is_empty() && !groups.insert(group),
                "危机合约 V2 指标互斥",
            )?;
            RuleError::reject_if(
                self.extra.get(slot).is_some()
                    && json_i64(&record["exRunes"], slot) < RUNE_UNLOCKED,
                "危机合约 V2 额外指标尚未解锁",
            )?;
            runes.push(rune);
        }
        check_connected(nodes, record, &selected)?;
        Ok(runes)
    }

    pub fn score(&self, selected: &[String]) -> Score<'a> {
        let mut score = Score::default();
        for slot in selected {
            let id = json_str(&self.nodes[slot], "runeId");
            if !id.is_empty() {
                score.add(&self.runes[id], "score");
                score.rune_ids.push(id.to_owned());
            }
        }
        let slots = selected.iter().map(String::as_str).collect();
        for id in self.completed_packs(&slots) {
            let bag = &self.detail["bagDataMap"][id];
            if !bag.is_null() {
                score.add(bag, "rewardScore");
                score.packs.insert(id);
            }
        }
        score
    }

    fn completed_packs(&self, slots: &BTreeSet<&str>) -> impl Iterator<Item = &'a str> {
        let mut packs = BTreeMap::<&'a str, BTreeMap<&'a str, PackChoice>>::new();
        for (slot, node) in self.nodes.object_entries() {
            let id = json_str(node, "slotPackId");
            if id.is_empty() || json_str(node, "nodeType") != "NORMAL" {
                continue;
            }
            // 轮换追加指标归属扩展集，不参与原指标集的达成判定。
            if self.extra.get(slot).is_some() {
                continue;
            }
            let group = match json_str(node, "mutualExclusionGroup") {
                "" => slot.as_str(),
                group => group,
            };
            let choice = PackChoice {
                score: json_i64(&self.runes[json_str(node, "runeId")], "score"),
                selected: slots.contains(slot.as_str()),
            };
            let best = packs.entry(id).or_default().entry(group).or_insert(choice);
            *best = (*best).max(choice);
        }
        packs
            .into_iter()
            .filter_map(|(id, groups)| groups.values().all(|choice| choice.selected).then_some(id))
    }

    pub fn completed_count(&self, record: &Value) -> i64 {
        ["rune", "exRunes"]
            .into_iter()
            .flat_map(|key| record[key].object_entries())
            .filter(|(slot, entry)| {
                entry.as_i64() == Some(RUNE_FINISHED)
                    && json_str(&self.nodes[*slot], "nodeType") == "NORMAL"
            })
            .count() as i64
    }

    pub fn complete(&self, record: &mut Value, selected: &[String], score: &[i64; 6]) -> i64 {
        for slot in selected {
            let key = if self.extra.get(slot).is_some() {
                "exRunes"
            } else {
                "rune"
            };
            ensure_obj_child(record, key)[slot] = json!(RUNE_FINISHED);
        }
        let count = self.completed_count(record);
        for (id, node) in self.detail["challengeNodeDataMap"].object_entries() {
            if challenge_met(node, selected, score) == Some(true) {
                mark_ready(ensure_obj_child(record, "challenge"), id);
            }
        }
        count
    }

    pub fn apply_packs(&self, record: &mut Value, packs: &BTreeSet<&str>) {
        for &id in packs {
            if self.detail["bagDataMap"][id]["slotPackRewards"]
                .as_array()
                .is_some_and(|rewards| !rewards.is_empty())
            {
                mark_ready(ensure_obj_child(record, "runePack"), id);
            }
        }

        let progress = ensure_obj_child(record, "reward");
        for (id, target) in self.detail["rewardNodeDataMap"].object_entries() {
            let current = &progress[id];
            let need = json_i64(target, "requestBagCnt");
            if need <= 0 || json_i64(current, "state") >= CRISIS_V2_STATE_READY {
                continue;
            }
            let count = strings(&target["requestBagIdList"])
                .filter(|id| packs.contains(*id))
                .count() as i64;
            if count > json_i64(current, "progress") {
                progress[id] = json!({
                    "state": if count >= need { CRISIS_V2_STATE_READY } else { 0 },
                    "progress": count,
                });
            }
        }
    }
}

fn check_connected(
    nodes: &Map<String, Value>,
    record: &Value,
    selected: &BTreeSet<&str>,
) -> RuleResult {
    let mut queue: Vec<&str> = nodes
        .iter()
        .filter_map(|(id, node)| match json_str(node, "nodeType") {
            "START" => Some(id.as_str()),
            "KEYPOINT" if json_i64(&record["challenge"], id) >= CRISIS_V2_STATE_READY => {
                Some(id.as_str())
            }
            _ => None,
        })
        .collect();
    let mut reached: BTreeSet<_> = queue.iter().copied().collect();
    while let Some(id) = queue.pop() {
        for next in strings(&nodes[id]["adjacentNodeList"]) {
            // 阵眼可经过，达成后还可作为独立起点。
            let on_path = selected.contains(next)
                || nodes
                    .get(next)
                    .is_some_and(|node| json_str(node, "nodeType") == "KEYPOINT");
            if on_path && reached.insert(next) {
                queue.push(next);
            }
        }
    }
    RuleError::reject_if(
        !selected.is_subset(&reached),
        "危机合约 V2 指标未连接到可用起点",
    )
}

// 互斥组只认可最高分项，最高分并列时任选其一。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct PackChoice {
    score: i64,
    selected: bool,
}

impl Score<'_> {
    fn add(&mut self, node: &Value, field: &str) {
        if let Some(dimension) = node["dimension"].as_u64().filter(|n| *n < 6) {
            self.current[dimension as usize] += json_i64(node, field);
        }
    }
}

fn challenge_met(node: &Value, selected: &[String], score: &[i64; 6]) -> Option<bool> {
    let mut params = strings(&node["missionParamList"]);
    let fields = params.next()?.split(';');
    let need = params.next()?.parse::<i64>().ok()?;
    let count = match json_str(node, "missionType") {
        "PassWithDimScore" => fields
            .filter_map(|idx| score.get(idx.parse::<usize>().ok()?))
            .sum(),
        "PassWithRunes" => fields
            .filter(|slot| selected.iter().any(|id| id == *slot))
            .count() as i64,
        _ => return None,
    };
    Some(count >= need)
}

fn mark_ready(entries: &mut Value, id: &str) {
    if json_i64(entries, id) < CRISIS_V2_STATE_READY {
        entries[id] = json!(CRISIS_V2_STATE_READY);
    }
}

fn strings(list: &Value) -> impl Iterator<Item = &str> {
    list.array_items().filter_map(Value::as_str)
}
